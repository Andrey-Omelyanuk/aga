use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;

use crate::chat::ChatStore;

/// Верификатор JWT против JWKS (RS256). Собран один раз при старте;
/// подпись токена проверяется настоящая (Keycloak).
#[derive(Debug, Clone)]
pub struct JwtVerifier {
    keys: serde_json::Value,
}

/// Полезная нагрузка JWT от Keycloak.
#[derive(Debug, Deserialize)]
pub struct Claims {
    pub sub: String,
    /// Логин пользователя в Keycloak (alice/bob) — отображаемое имя учётки.
    #[serde(default)]
    pub preferred_username: Option<String>,
    #[serde(default)]
    pub realm_access: Option<RealmAccess>,
}

#[derive(Debug, Deserialize)]
pub struct RealmAccess {
    #[serde(default)]
    pub roles: Vec<String>,
}

impl JwtVerifier {
    /// Собрать верификатор из JWKS-документа (JSON).
    pub fn from_jwks_json(jwks: &str) -> Result<Self, serde_json::Error> {
        let keys: serde_json::Value = serde_json::from_str(jwks)?;
        Ok(Self { keys })
    }

    /// Проверить подпись токена RS256 и вернуть claims. Недействительный
    /// токен (плохая подпись, нет ключа по kid, истёк) — ошибка.
    pub fn verify(&self, token: &str) -> Result<Claims, jsonwebtoken::errors::Error> {
        let header = jsonwebtoken::decode_header(token)?;
        let keys = self
            .keys
            .get("keys")
            .and_then(|k| k.as_array())
            .cloned()
            .unwrap_or_default();
        let key = keys
            .iter()
            .find(|k| k.get("kid").and_then(|v| v.as_str()) == header.kid.as_deref())
            .or_else(|| keys.first())
            .ok_or(jsonwebtoken::errors::Error::from(
                jsonwebtoken::errors::ErrorKind::InvalidToken,
            ))?;
        // RSA-only поддержка (Keycloak по умолчанию RS256). n/e base64url из JWK.
        let n = key.get("n").and_then(|v| v.as_str()).ok_or_else(|| {
            jsonwebtoken::errors::Error::from(jsonwebtoken::errors::ErrorKind::InvalidKeyFormat)
        })?;
        let e = key.get("e").and_then(|v| v.as_str()).ok_or_else(|| {
            jsonwebtoken::errors::Error::from(jsonwebtoken::errors::ErrorKind::InvalidKeyFormat)
        })?;
        let decoding_key = jsonwebtoken::DecodingKey::from_rsa_components(n, e)?;
        let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
        // Не требуем issuer/audience — минимальная проверка подписи и sub.
        validation.validate_aud = false;
        validation.validate_exp = true;
        let data = jsonwebtoken::decode::<Claims>(token, &decoding_key, &validation)?;
        Ok(data.claims)
    }
}

/// Локальный вход (без SSO): короткий access-токен и refresh-токен — JWT
/// HS256 с секретом из БД. Роль/активность всегда берутся из БД при запросе.
#[derive(Debug, Clone)]
pub struct LocalAuth {
    secret: Vec<u8>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct LocalClaims {
    sub: String,
    iss: String,
    typ: String,
    exp: usize,
}

pub const LOCAL_ACCESS_TTL_SECS: i64 = 3600;
pub const LOCAL_REFRESH_TTL_SECS: i64 = 30 * 24 * 3600;

impl LocalAuth {
    pub fn new(secret: Vec<u8>) -> Self {
        Self { secret }
    }

    fn sign(&self, user_id: i64, typ: &str, ttl: i64) -> String {
        let now = chrono::Utc::now().timestamp();
        let claims = LocalClaims {
            sub: user_id.to_string(),
            iss: "aga-local".into(),
            typ: typ.into(),
            exp: (now + ttl) as usize,
        };
        jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(&self.secret),
        )
        .unwrap_or_default()
    }

    pub fn access_token(&self, user_id: i64) -> String {
        self.sign(user_id, "access", LOCAL_ACCESS_TTL_SECS)
    }

    pub fn refresh_token(&self, user_id: i64) -> String {
        self.sign(user_id, "refresh", LOCAL_REFRESH_TTL_SECS)
    }

    fn verify(&self, token: &str, expected: &str) -> Option<i64> {
        let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
        validation.validate_aud = false;
        validation.validate_exp = true;
        let data = jsonwebtoken::decode::<LocalClaims>(
            token,
            &jsonwebtoken::DecodingKey::from_secret(&self.secret),
            &validation,
        )
        .ok()?;
        if data.claims.iss != "aga-local" || data.claims.typ != expected {
            return None;
        }
        data.claims.sub.parse::<i64>().ok()
    }

    pub fn verify_access(&self, token: &str) -> Option<i64> {
        self.verify(token, "access")
    }

    pub fn verify_refresh(&self, token: &str) -> Option<i64> {
        self.verify(token, "refresh")
    }
}

/// Разрешить текущего пользователя из заголовков, SSO и локальной авторизации.
///
/// Если не включено ни то, ни другое — аноним-суперпользователь (локальный
/// режим). С локальным входом — Bearer/кука проверяется по HMAC-токену,
/// с SSO — по JWKS; из `sub` берётся (создаётся) учётка человека-участника.
/// Недействительный/отсутствующий токен — 401.
pub async fn resolve_user(
    headers: &HeaderMap,
    chat_store: &ChatStore,
    sso_verifier: Option<&JwtVerifier>,
    local_auth: Option<&LocalAuth>,
) -> Result<i64, StatusCode> {
    if sso_verifier.is_none() && local_auth.is_none() {
        return Ok(chat_store.anonymous_id().await.unwrap_or(1));
    }
    let token = token_from(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    if let Some(local) = local_auth {
        if let Some(user_id) = local.verify_access(&token) {
            let exists = chat_store
                .get_user(user_id)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .is_some();
            if !exists {
                return Err(StatusCode::UNAUTHORIZED);
            }
            return Ok(user_id);
        }
    }
    let verifier = sso_verifier.ok_or(StatusCode::UNAUTHORIZED)?;
    let claims = verifier
        .verify(&token)
        .map_err(|_| StatusCode::UNAUTHORIZED)?;
    let is_admin = claims
        .realm_access
        .as_ref()
        .map(|r| r.roles.iter().any(|r| r == "admin"))
        .unwrap_or(false);
    // Отображаемое имя — логин из Keycloak (preferred_username), не UUID sub.
    let name = claims.preferred_username.as_deref().unwrap_or(&claims.sub);
    if let Some(user) = chat_store
        .find_user_by_sso(&claims.sub)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        // Роль в Keycloak могла измениться — обновляем флаг суперпользователя.
        let _ = chat_store.set_super_user(user.id, is_admin).await;
        // Имя тоже могло быть создано из sub (UUID) до появления
        // preferred_username — приводим к логину.
        if user.name != name {
            let _ = chat_store.update_user_name(user.id, name).await;
        }
        return Ok(user.id);
    }
    // Логин совпал с ботом, заведённым в aga (у бота своей учётки в
    // Keycloak нет): человек входит под этим ботом — привязываем
    // учётку. Интерфейс предупреждает, что это пользователь бота.
    if let Some(bot) = chat_store
        .find_user_by_name(name)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        let bound = bot.kind == crate::chat::USER_BOT
            && chat_store
                .bind_bot_to_sso(bot.id, &claims.sub)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if !bound {
            // Имя занято не ботом — имена уникальны, второго не завести.
            return Err(StatusCode::CONFLICT);
        }
        let _ = chat_store.set_super_user(bot.id, is_admin).await;
        return Ok(bot.id);
    }
    chat_store
        .insert_user(
            name,
            crate::chat::USER_HUMAN,
            is_admin,
            Some(&claims.sub),
            None,
        )
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// Проверка токена без обращения к БД — гейт роутера (`server::require_token`):
/// без SSO и локального входа пропускает всё (аноним-суперпользователь),
/// иначе нужен действительный токен.
pub fn check_token(
    headers: &HeaderMap,
    sso_verifier: Option<&JwtVerifier>,
    local_auth: Option<&LocalAuth>,
) -> Result<(), StatusCode> {
    if sso_verifier.is_none() && local_auth.is_none() {
        return Ok(());
    }
    let token = token_from(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    if local_auth.and_then(|l| l.verify_access(&token)).is_some() {
        return Ok(());
    }
    if let Some(verifier) = sso_verifier {
        if verifier.verify(&token).is_ok() {
            return Ok(());
        }
    }
    Err(StatusCode::UNAUTHORIZED)
}

/// Хеш пароля локальной учётки: PBKDF2-HMAC-SHA256 (100000 итераций).
/// Формат: `pbkdf2-sha256$<iter>$<salt_b64>$<hash_b64>`.
const PBKDF2_ITERATIONS: u32 = 100_000;

fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    type HmacSha256 = Hmac<Sha256>;
    let prf = |data: &[u8]| -> [u8; 32] {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(password).expect("hmac key");
        mac.update(data);
        let out = mac.finalize().into_bytes();
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&out);
        arr
    };
    let mut msg = Vec::with_capacity(salt.len() + 4);
    msg.extend_from_slice(salt);
    msg.extend_from_slice(&1u32.to_be_bytes());
    let mut u = prf(&msg);
    let mut t = u;
    for _ in 1..iterations {
        u = prf(&u);
        for i in 0..32 {
            t[i] ^= u[i];
        }
    }
    t
}

pub fn hash_password(password: &str) -> String {
    use base64::Engine;
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let salt = uuid::Uuid::new_v4();
    let hash = pbkdf2_sha256(password.as_bytes(), salt.as_bytes(), PBKDF2_ITERATIONS);
    format!(
        "pbkdf2-sha256${}${}${}",
        PBKDF2_ITERATIONS,
        engine.encode(salt.as_bytes()),
        engine.encode(hash)
    )
}

pub fn verify_password(password: &str, stored: &str) -> bool {
    use base64::Engine;
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let mut parts = stored.split('$');
    let (Some("pbkdf2-sha256"), Some(iter), Some(salt), Some(hash)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let Ok(iterations) = iter.parse::<u32>() else {
        return false;
    };
    let (Ok(salt), Ok(expected)) = (engine.decode(salt), engine.decode(hash)) else {
        return false;
    };
    let actual = pbkdf2_sha256(password.as_bytes(), &salt, iterations);
    expected.len() == actual.len()
        && expected
            .iter()
            .zip(actual.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

/// Проверить пару логин/пароль локальной учётки. Возвращает id пользователя.
pub async fn authenticate_local(
    chat_store: &ChatStore,
    username: &str,
    password: &str,
) -> Result<Option<i64>, sqlx::Error> {
    let Some((user_id, hash)) = chat_store.find_user_password(username).await? else {
        return Ok(None);
    };
    if verify_password(password, &hash) {
        Ok(Some(user_id))
    } else {
        Ok(None)
    }
}

/// Извлечь Bearer-токен из заголовка Authorization.
fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    auth.strip_prefix("Bearer ").map(|s| s.to_string())
}

/// Токен из Authorization Bearer или cookie `aga_token` (веб-клиент после
/// логина через Keycloak шлёт токен cookie).
fn token_from(headers: &HeaderMap) -> Option<String> {
    if let Some(t) = bearer_token(headers) {
        return Some(t);
    }
    let cookie = headers.get(axum::http::header::COOKIE)?.to_str().ok()?;
    for part in cookie.split(';') {
        if let Some(v) = part.trim().strip_prefix("aga_token=") {
            return Some(v.to_string());
        }
    }
    None
}

#[cfg(test)]
pub(crate) const TEST_PRIV_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQDMJ+/HsZNAy08B\nA7sxG/td1C9whtiFgtjwPlptwsFAMUYicPFWv0pk3P3jxd87/KRs9QQ3Q5/RQbIk\noyzS114+ximSMp25S3GP4Aua4s5bMSwuktIotxQOaT2D6cQYrLjb8tnCvccjAT0m\n680YHi8F0vVnv+7pB48kYhBRvJhGVg41hJ7o5uOYk77OW9pkd3MFGIKU8tYbyqGd\nFUebLSvl3ew4K5y0mRT5QmqeGdwespj2GwRHp1Jx2/t4w+mg7lbkMHgOw3f2F9lm\n0dNNNhQiIB08O79EmVkjwI9Z4OJwv+GLk8+H+FtJRoLg8uNdtp73+OVAe2iJWa8p\nOI18/ysFAgMBAAECggEADN7Bp3mi2lVWzC4TiXOFo7MiMHpXwQbwLSkJI11BOI5C\nqR4soLbbdkNWQBszyQDSzsmdc+xv8U2ucM/Wng4Us2ljqoNFXS6L4LGTmbaNosMV\nUXRRCl8MRSJOTfgZNCMDXl5Paw7ytFq6I69+1PPmK/xSGzHG2mrvE7CY7cYxZVGf\nrPE3iURbZeBJt8KGAyP/QBcJwzNtQo1xWNpP25qgkl3uJiHnJXb1V8Ae6cg5Sisz\ntU6yMJCMk1+5B7NOC+UVp9Dxgxu8u9wJNchKKh4oK0jVbj3Hj8rkXIgk817WrQlr\no/uAai+s8nOF5favsIPVDIJMjHkdZN0sAvXLPUkhuwKBgQDn2AXt2TGPGBjKPT08\nMkPA0DBtwWuqHCrvsZx/B99QEIeKYo63dhWXhn4QGci0Qd4mwXD/N1Grx2VchRmE\ne0C/3FVNOgHHpTdS1KIcdayZjFQa4qKVz51N4uNIAv2fs7jJoqOZdukJ2/LhKy/O\nED8PnskPcrvwlQir39WZOM0LMwKBgQDhbWUiHSFCZO0dxO/JvvNC6nCwFzX4yZRc\nq+NQ1lFpI+gGb2bYtHQimQAbUhZpDeexeCXSbIVKt7R3RPC1MOKgjFOqOUaryWDY\nvsTM6A+sQIkjR1ZQ7EQg2ikPepdqR0rG5jvvsjBd93mX48OpkUi+M8VJSSsDdx2/\nBrn4Ap2w5wKBgQCMPNVJS+l4XuEP4/8YXGczSDsjCK5xVVx7ZHn/NOnVakoyYO9m\n9dyVrVqvrokC0BzqYHRTTEjwmUosrq4CvvMpmsNWVVIiS0OtrMTqZhujPYjaQmCK\nMe064ZUNSBHV+kY6YVCIUa8gsZS2swLVqGocrrV7zLD2E5ANNvXjGsKclQKBgQC+\nWWxbWPObp7NdPs0nstigeWv8FS1azYQ8mFwTB1WpDUvAG1Nhy0aBbGZdq3wG61no\nTkbJnx8ST3rQd2M17HiBDt0a0NBvAFWJz9RIHfAWCEyEgJlPLaH9h5nCW0b91AM9\nXm3f4bvbrLt82TN/vJELIpYFYwYyH+P7SMfBtxvGowKBgEhMr6Q9al/GNluyEU5y\nI7JiA2psYe4t2kZSP7cINFA4zFrBzdORukiNdPuS4uw5Vz/mljg8rzwhwamJ0AQT\n0hyA5h8RnHQ8vFYpY0NtVvT6tnWFBPqtaQbugUbU9/wOlh25Pwfqgur32qkfkmgq\nSFpuWNa2eg+nXHhxKWNJQG+n\n-----END PRIVATE KEY-----\n";

#[cfg(test)]
pub(crate) const TEST_JWKS: &str = r#"{"keys":[{"kty":"RSA","kid":"test-key","use":"sig","alg":"RS256","n":"zCfvx7GTQMtPAQO7MRv7XdQvcIbYhYLY8D5abcLBQDFGInDxVr9KZNz948XfO_ykbPUEN0Of0UGyJKMs0tdePsYpkjKduUtxj-ALmuLOWzEsLpLSKLcUDmk9g-nEGKy42_LZwr3HIwE9JuvNGB4vBdL1Z7_u6QePJGIQUbyYRlYONYSe6ObjmJO-zlvaZHdzBRiClPLWG8qhnRVHmy0r5d3sOCuctJkU-UJqnhncHrKY9hsER6dScdv7eMPpoO5W5DB4DsN39hfZZtHTTTYUIiAdPDu_RJlZI8CPWeDicL_hi5PPh_hbSUaC4PLjXbae9_jlQHtoiVmvKTiNfP8rBQ","e":"AQAB"}]}"#;

#[cfg(test)]
pub(crate) fn test_sign_token(sub: &str, roles: &[&str]) -> String {
    test_sign_token_as(sub, None, roles)
}

/// Токен с логином (`preferred_username`), отличным от `sub` — как у
/// Keycloak, где `sub` — UUID учётки.
#[cfg(test)]
pub(crate) fn test_sign_token_as(sub: &str, username: Option<&str>, roles: &[&str]) -> String {
    use jsonwebtoken::{Algorithm, EncodingKey, Header};
    let exp = (chrono::Utc::now() + chrono::Duration::hours(1)).timestamp();
    let mut claims = serde_json::json!({
        "sub": sub,
        "exp": exp,
        "realm_access": { "roles": roles },
    });
    if let Some(username) = username {
        claims["preferred_username"] = serde_json::json!(username);
    }
    jsonwebtoken::encode(
        &Header::new(Algorithm::RS256),
        &claims,
        &EncodingKey::from_rsa_pem(TEST_PRIV_PEM.as_bytes()).unwrap(),
    )
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Тестовый RSA-ключ: подпись токена (приватный) и JWKS (публичный).

    const JWKS: &str = TEST_JWKS;

    fn verifier() -> JwtVerifier {
        JwtVerifier::from_jwks_json(JWKS).unwrap()
    }

    fn sign_token(sub: &str, roles: &[&str]) -> String {
        test_sign_token(sub, roles)
    }

    #[test]
    fn verifies_valid_token_and_extracts_sub_and_roles() {
        let v = verifier();
        let claims = v.verify(&sign_token("andrey", &["participant"])).unwrap();
        assert_eq!(claims.sub, "andrey");
        assert_eq!(
            claims.realm_access.unwrap().roles,
            vec!["participant".to_string()]
        );
    }

    #[test]
    fn rejects_invalid_token() {
        let v = verifier();
        // Испорченная подпись.
        let mut token = sign_token("andrey", &["participant"]);
        token.pop();
        token.push('x');
        assert!(v.verify(&token).is_err());
    }

    #[test]
    fn rejects_tampered_payload() {
        use base64::Engine;
        let v = verifier();
        let token = sign_token("andrey", &["participant"]);
        let mut parts: Vec<String> = token.split('.').map(|s| s.to_string()).collect();
        let tampered_payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(br#"{"sub":"evil","exp":9999999999}"#);
        parts[1] = tampered_payload;
        let tampered = parts.join(".");
        assert!(v.verify(&tampered).is_err());
    }

    async fn chat_store() -> (crate::chat::ChatStore, std::path::PathBuf) {
        let path =
            crate::testing::temp_dir().join(format!("aga_auth_test_{}.db", uuid::Uuid::new_v4()));
        let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
            .await
            .unwrap();
        let store = crate::chat::ChatStore::new(path.to_str().unwrap())
            .await
            .unwrap();
        (store, path)
    }

    #[tokio::test]
    async fn participant_resolves_from_valid_token() {
        let (store, file) = chat_store().await;
        let v = verifier();
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {}", sign_token("andrey", &["participant"]))
                .parse()
                .unwrap(),
        );
        let id = resolve_user(&headers, &store, Some(&v), None)
            .await
            .unwrap();
        let user = store.get_user(id).await.unwrap().unwrap();
        assert_eq!(user.kind, "human");
        assert!(!user.is_super_user);
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
        let _ = std::fs::remove_file(format!("{}-shm", file.display()));
        let _ = std::fs::remove_file(&file);
    }

    #[tokio::test]
    async fn invalid_token_rejected() {
        let (store, file) = chat_store().await;
        let v = verifier();
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer not.a.jwt".parse().unwrap(),
        );
        assert_eq!(
            resolve_user(&headers, &store, Some(&v), None)
                .await
                .unwrap_err(),
            StatusCode::UNAUTHORIZED
        );
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
        let _ = std::fs::remove_file(format!("{}-shm", file.display()));
        let _ = std::fs::remove_file(&file);
    }

    #[tokio::test]
    async fn anonymous_superuser_without_sso() {
        let (store, file) = chat_store().await;
        let headers = HeaderMap::new();
        let id = resolve_user(&headers, &store, None, None).await.unwrap();
        assert!(store.is_super_user(id).await.unwrap());
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
        let _ = std::fs::remove_file(format!("{}-shm", file.display()));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn password_hash_roundtrip() {
        let hash = hash_password("secret");
        assert!(verify_password("secret", &hash));
        assert!(!verify_password("wrong", &hash));
        assert!(!verify_password("secret", "garbage"));
    }

    #[tokio::test]
    async fn local_token_resolves_user_without_sso() {
        let (store, file) = chat_store().await;
        let id = store
            .insert_local_user("local", false, &hash_password("pw"))
            .await
            .unwrap();
        let local = LocalAuth::new(vec![7u8; 32]);
        let token = local.access_token(id);
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        assert_eq!(
            resolve_user(&headers, &store, None, Some(&local))
                .await
                .unwrap(),
            id
        );
        // Без токена — 401.
        assert_eq!(
            resolve_user(&HeaderMap::new(), &store, None, Some(&local))
                .await
                .unwrap_err(),
            StatusCode::UNAUTHORIZED
        );
        assert!(check_token(&headers, None, Some(&local)).is_ok());
        assert!(check_token(&HeaderMap::new(), None, Some(&local)).is_err());
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
        let _ = std::fs::remove_file(format!("{}-shm", file.display()));
        let _ = std::fs::remove_file(&file);
    }

    #[tokio::test]
    async fn admin_role_maps_to_super_user() {
        let (store, file) = chat_store().await;
        let v = verifier();
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {}", sign_token("boss", &["admin", "participant"]))
                .parse()
                .unwrap(),
        );
        let id = resolve_user(&headers, &store, Some(&v), None)
            .await
            .unwrap();
        assert!(store.is_super_user(id).await.unwrap());
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
        let _ = std::fs::remove_file(format!("{}-shm", file.display()));
        let _ = std::fs::remove_file(&file);
    }
}
