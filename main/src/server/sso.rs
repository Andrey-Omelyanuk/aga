//! Вход веб-клиента: локальный логин/пароль (`POST /auth/login`) и
//! опциональный SSO (Keycloak): `/auth/login` GET, `/auth/callback`,
//! `/auth/refresh`, `/auth/logout` — плюс `/auth/config` с режимами входа.
//!
//! # Вход веб-клиента — локальный (по умолчанию) и опциональный SSO
//!
//! `auth.local: true` включает локальные учётки — логин/пароль в
//! `chat_users.password_hash` (PBKDF2-HMAC-SHA256), access/refresh-токены —
//! HMAC-JWT (HS256, секрет в `auth_settings` БД). `POST /auth/login` проверяет
//! пару и возвращает токены + cookie `aga_token`; `POST /auth/refresh`
//! обновляет локальную пару; `GET /auth/config` отдаёт `{local_enabled,
//! sso_enabled, needs_admin}` для страницы входа. Админ заводит людей (`POST /users/local`,
//! `POST /users/:id/password`) и ботов (`POST /users`).
//!
//! # Первый админ
//!
//! В пустой aga войти не под кем, а завести учётку может только админ. Пока
//! учёток с паролем нет (`needs_admin`), первого админа создаёт тот, кто открыл
//! веб-клиент первым: `POST /auth/first-admin` — без входа, один раз, сразу с
//! токенами. При включённом SSO — 404: админа назначает роль в Keycloak, а
//! открытая форма отдала бы админство любому, кто успел раньше.
//!
//! # SSO (Keycloak, опционален)
//!
//! `JwtVerifier` проверяет подпись RS256 по JWKS; роли из realm-ролей Keycloak
//! (`participant`/`admin`). Включённый SSO без `jwks_url` — ошибка запуска
//! (`Config::sso_jwks_url`, fail-closed), а не анонимный доступ. Вход через SSO
//! — `GET /auth/login` (редирект в Keycloak: authorization code + PKCE S256;
//! случайный `state` и верификатор — в HttpOnly-cookie `aga_oauth` на путь
//! колбэка, 10 мин), `/auth/callback` (нет cookie или `state` не совпал — 400,
//! защита от login-CSRF; обмен code→token с `code_verifier`, `redirect_uri` —
//! только из `Host`/`X-Forwarded-Proto`, допустимые адреса держит realm;
//! веб-клиенту токены возвращаются фрагментом URL `#token=...&refresh=...`;
//! silent-iframe режима нет; за https кукам добавляется `Secure`), молчаливое
//! обновление токена — `/auth/refresh` (локальный refresh или обмен у
//! Keycloak), выход — `/auth/logout` (сброс cookie `aga_token`, при заданном
//! `end_session_url` — редирект на end-session Keycloak). Имя учётки —
//! `preferred_username` из JWT (логин), не UUID `sub`. Текущий пользователь —
//! `GET /users/me`. API принимает токен из `Authorization: Bearer` или cookie
//! `aga_token` (см. `auth.rs`). Если выключены и локальный вход, и SSO —
//! аноним-суперпользователь (только локальная разработка).

use axum::{
    extract::{Query, State},
    http::{
        header::{COOKIE, HOST, SET_COOKIE},
        HeaderMap, StatusCode,
    },
    response::{AppendHeaders, IntoResponse, Redirect, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use super::chat::login_name;
use super::{AppError, AppState};
use crate::auth;
use crate::chat::MAX_FAILED_LOGINS;
use crate::config::SsoConfig;

// === Вход веб-клиента: локальный и SSO ===

/// Публичные режимы входа для страницы входа SPA. `needs_admin` — войти ещё
/// не под кем: страница предлагает создать первого админа.
pub(super) async fn auth_config(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, AppError> {
    let needs_admin =
        first_admin_auth(&state).is_some() && !state.chat_store.has_password_users().await?;
    Ok(Json(serde_json::json!({
        "local_enabled": state.config.local_auth_enabled() && state.local_auth.is_some(),
        "sso_enabled": state.config.enabled_sso().is_some(),
        "needs_admin": needs_admin,
    })))
}

/// Локальный вход, если первого админа создают в самой aga (без SSO).
fn first_admin_auth(state: &AppState) -> Option<&auth::LocalAuth> {
    state
        .local_auth
        .as_ref()
        .filter(|_| state.config.local_auth_enabled() && state.config.enabled_sso().is_none())
}

/// Создать первого админа и сразу войти под ним (ответ — как у входа). Пустые
/// логин или пароль, пробел в логине — 400; учётка с паролем уже есть или имя
/// занято — 409; первого админа заводят не здесь (см. `//!`) — 404.
pub(super) async fn create_first_admin(
    State(state): State<AppState>,
    Json(payload): Json<LocalLoginRequest>,
) -> Result<Response, AppError> {
    let local = first_admin_auth(&state).ok_or(StatusCode::NOT_FOUND)?;
    let name = login_name(&payload.username)?;
    if payload.password.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    // До хеширования: оно дорогое, а роут открыт всем.
    if state.chat_store.has_password_users().await? {
        return Err(StatusCode::CONFLICT.into());
    }
    let hash = auth::hash_password(&payload.password);
    let created = state.chat_store.insert_first_admin(name, &hash).await?;
    Ok(local_session(local, created.ok_or(StatusCode::CONFLICT)?))
}

/// Токены входа: ими отвечает Keycloak, их же получает веб-клиент.
#[derive(Serialize, Deserialize)]
struct Tokens {
    access_token: String,
    /// Живёт дольше access-токена: веб-клиент обновляет им токен молча
    /// (`/auth/refresh`), не завися от SSO-куки Keycloak.
    refresh_token: Option<String>,
    expires_in: Option<i64>,
}

impl Tokens {
    /// Cookie `aga_token` — для прямых клиентов API.
    fn cookie(&self) -> String {
        let token = &self.access_token;
        format!("aga_token={token}; Path=/; HttpOnly; SameSite=Lax")
    }
}

impl IntoResponse for Tokens {
    fn into_response(self) -> Response {
        ([(SET_COOKIE, self.cookie())], Json(self)).into_response()
    }
}

/// Ответ успешного локального входа.
fn local_session(local: &auth::LocalAuth, user_id: i64) -> Response {
    let tokens = Tokens {
        access_token: local.access_token(user_id),
        refresh_token: Some(local.refresh_token(user_id)),
        expires_in: Some(auth::LOCAL_ACCESS_TTL_SECS),
    };
    tokens.into_response()
}

#[derive(Deserialize)]
pub struct LocalLoginRequest {
    pub username: String,
    pub password: String,
}

/// Локальный вход по логину/паролю из БД (своя страница входа веб-клиента).
/// Возвращает пару токенов (access/refresh) и ставит cookie `aga_token` для
/// прямых клиентов API. Неверная пара — 401; забанен после неверных паролей — 403;
/// локальный вход выключен — 404.
pub(super) async fn auth_local_login(
    State(state): State<AppState>,
    Json(payload): Json<LocalLoginRequest>,
) -> Result<Response, AppError> {
    let local = state.local_auth.as_ref().ok_or(StatusCode::NOT_FOUND)?;
    let username = payload.username.trim();
    if username.is_empty() || payload.password.is_empty() {
        return Err(StatusCode::UNAUTHORIZED.into());
    }
    match auth::authenticate_local(&state.chat_store, username, &payload.password).await? {
        auth::LocalLogin::User(id) => Ok(local_session(local, id)),
        auth::LocalLogin::Wrong => Err(StatusCode::UNAUTHORIZED.into()),
        auth::LocalLogin::Banned => Err(AppError::refuse(
            StatusCode::FORBIDDEN,
            format!(
                "вход закрыт: {MAX_FAILED_LOGINS} неверных паролей подряд; снять бан может админ"
            ),
        )),
    }
}

/// Абсолютный `redirect_uri` для SSO-флоу: `{scheme}://{host}/auth/callback`.
/// scheme берётся из `X-Forwarded-Proto` (когда запрос идёт через ingress/прокси),
/// иначе http; host — из заголовка `Host`. Относительный redirect_uri Keycloak
/// резолвит в свой собственный хост (auth.localhost) — после входа браузер
/// попадает на Keycloak и получает 404 "Page not found". Поэтому хост обязателен.
fn sso_redirect_uri(headers: &HeaderMap) -> Option<String> {
    let host = headers.get(HOST)?.to_str().ok()?;
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http");
    Some(format!("{scheme}://{host}/auth/callback"))
}

/// Cookie с `state` и PKCE-верификатором между `/auth/login` и
/// `/auth/callback`: HttpOnly, только для пути колбэка, живёт 10 минут.
const OAUTH_COOKIE: &str = "aga_oauth";
const OAUTH_COOKIE_TTL_SECS: u64 = 600;

/// Атрибут `Secure` для кук, когда ядро снаружи доступно по https (прокси
/// передаёт `X-Forwarded-Proto`): по http-стенду браузер такую куку не вернёт.
pub(super) fn cookie_secure_attr(redirect_uri: &str) -> &'static str {
    if redirect_uri.starts_with("https://") {
        "; Secure"
    } else {
        ""
    }
}

/// PKCE S256: `code_challenge = BASE64URL(SHA256(code_verifier))` без паддинга.
pub(super) fn pkce_challenge(verifier: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(sha2::Sha256::digest(verifier.as_bytes()))
}

/// `state` и PKCE-верификатор, которые `/auth/login` положил в cookie.
fn oauth_cookie(headers: &HeaderMap) -> Option<(String, String)> {
    let cookie = headers.get(COOKIE)?.to_str().ok()?;
    let value = cookie
        .split(';')
        .find_map(|part| part.trim().strip_prefix(&format!("{OAUTH_COOKIE}=")))?;
    let (state, verifier) = value.split_once('.')?;
    (!state.is_empty() && !verifier.is_empty()).then(|| (state.to_string(), verifier.to_string()))
}

/// Начать вход: редирект на authorize-эндпоинт Keycloak (authorization code +
/// PKCE S256). Случайный `state` и верификатор PKCE уходят в HttpOnly-cookie
/// `aga_oauth` — колбэк сверяет `state` (защита от login-CSRF: чужой code не
/// подсунуть) и отдаёт верификатор Keycloak при обмене кода. Токен после входа
/// возвращается веб-клиенту (front_url/#token=...) — см. auth_callback.
pub(super) async fn auth_login(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let sso = state.config.enabled_sso().ok_or(StatusCode::NOT_FOUND)?;
    let authorize_url = sso.authorize_url.as_deref().ok_or(StatusCode::NOT_FOUND)?;
    let client_id = sso.client_id.as_deref().ok_or(StatusCode::NOT_FOUND)?;
    // Куда Keycloak вернёт после входа — абсолютный адрес из заголовка Host
    // (Origin при обычной навигации браузер не шлёт). Список допустимых
    // адресов держит Keycloak (redirectUris клиента в realm).
    let redirect_uri = sso_redirect_uri(&headers).ok_or(StatusCode::NOT_FOUND)?;
    let oauth_state = Uuid::new_v4().simple();
    // 64 символа [0-9a-f] — в пределах 43..128 из RFC 7636.
    let verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let mut url = Url::parse(authorize_url).map_err(|_| StatusCode::NOT_FOUND)?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("scope", "openid")
        .append_pair("state", &oauth_state.to_string())
        .append_pair("code_challenge", &pkce_challenge(&verifier))
        .append_pair("code_challenge_method", "S256");
    let cookie = format!(
        "{OAUTH_COOKIE}={oauth_state}.{verifier}; Path=/auth/callback; HttpOnly; SameSite=Lax; Max-Age={OAUTH_COOKIE_TTL_SECS}{}",
        cookie_secure_attr(&redirect_uri)
    );
    Ok(([(SET_COOKIE, cookie)], Redirect::temporary(url.as_str())).into_response())
}

/// Получить токены у Keycloak. `refused` — ответ, когда он отказал: код уже
/// использован или истёк, не сошёлся PKCE, refresh-токен недействителен. До
/// Keycloak не достучаться или ответ не разобрать — 502.
async fn exchange(
    sso: &SsoConfig,
    grant: &[(&str, &str)],
    refused: StatusCode,
) -> Result<Tokens, StatusCode> {
    let token_url = sso.token_url.as_deref().ok_or(StatusCode::NOT_FOUND)?;
    let client = [
        ("client_id", sso.client_id.as_deref()),
        ("client_secret", sso.client_secret.as_deref()),
    ];
    let mut form = grant.to_vec();
    for (field, value) in client {
        form.push((field, value.ok_or(StatusCode::NOT_FOUND)?));
    }
    let sent = reqwest::Client::new().post(token_url).form(&form).send();
    let resp = sent.await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !resp.status().is_success() {
        return Err(refused);
    }
    resp.json().await.map_err(|_| StatusCode::BAD_GATEWAY)
}

/// Обработчик возврата из Keycloak: сверить `state` с cookie `aga_oauth`,
/// обменять code на токен (с PKCE-верификатором) и вернуть его веб-клиенту
/// (redirect на front_url с токеном во фрагменте URL). Нет cookie или `state`
/// не совпал — 400: вход начинался не в этом браузере.
pub(super) async fn auth_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Response, AppError> {
    let sso = state.config.enabled_sso().ok_or(StatusCode::NOT_FOUND)?;
    // Keycloak вернул ошибку вместо кода (отказ, отменённый вход).
    if params.contains_key("error") {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    let code = params.get("code").ok_or(StatusCode::BAD_REQUEST)?;
    let (expected_state, verifier) = oauth_cookie(&headers).ok_or(StatusCode::BAD_REQUEST)?;
    if params.get("state") != Some(&expected_state) {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    // Keycloak не эхоит redirect_uri в колбэке — вычисляем из Host так же,
    // как на authorize-шаге (значения должны совпасть).
    let redirect_uri = sso_redirect_uri(&headers).ok_or(StatusCode::BAD_REQUEST)?;
    let grant = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", &redirect_uri),
        ("code_verifier", &verifier),
    ];
    let tokens = exchange(sso, &grant, StatusCode::BAD_REQUEST).await?;

    // Веб-клиент (front/) получает токены фрагментом URL — фрагмент не уходит
    // на сервер и не остаётся в логах.
    let refresh = tokens.refresh_token.as_ref();
    let refresh = refresh.map(|rt| format!("&refresh={rt}"));
    let target = format!(
        "{}#token={}{}",
        state.front_url,
        tokens.access_token,
        refresh.unwrap_or_default()
    );
    let secure = cookie_secure_attr(&redirect_uri);
    // Cookie флоу входа одноразовая — стираем.
    let cookies = AppendHeaders([
        (SET_COOKIE, format!("{}{secure}", tokens.cookie())),
        (
            SET_COOKIE,
            format!(
                "{OAUTH_COOKIE}=; Path=/auth/callback; HttpOnly; SameSite=Lax; Max-Age=0{secure}"
            ),
        ),
    ]);
    Ok((cookies, Redirect::temporary(&target)).into_response())
}

/// Выход: сбрасываем cookie `aga_token` (HttpOnly — JS его сам не удалит) и,
/// если задан end-session эндпоинт Keycloak, редиректим туда (завершение
/// SSO-сессии, возврат на фронт), иначе — просто на фронт. Веб-клиент перед
/// этим удаляет токен из localStorage.
pub(super) async fn auth_logout(State(state): State<AppState>) -> Result<Response, AppError> {
    let mut target = state.front_url.clone();
    if let Some(sso) = state.config.enabled_sso() {
        if let Some(end_session) = &sso.end_session_url {
            let mut url = Url::parse(end_session).map_err(|_| StatusCode::NOT_FOUND)?;
            url.query_pairs_mut()
                .append_pair("client_id", sso.client_id.as_deref().unwrap_or_default())
                .append_pair("post_logout_redirect_uri", &state.front_url);
            target = url.into();
        }
    }
    let cookie = "aga_token=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0";
    Ok(([(SET_COOKIE, cookie)], Redirect::temporary(&target)).into_response())
}

#[derive(Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

/// Молча обновить access-токен: веб-клиент шлёт refresh-токен, ядро меняет его
/// у Keycloak (`grant_type=refresh_token`) и возвращает свежие токены JSON'ом
/// плюс кладёт access-токен в cookie `aga_token` (прямые api.localhost-клиенты).
/// В отличие от silent-iframe, браузерные куки и их кросс-сайтовая блокировка
/// не участвуют. Недействительный/истёкший refresh-токен — 401.
pub(super) async fn auth_refresh(
    State(state): State<AppState>,
    Json(payload): Json<RefreshRequest>,
) -> Result<Response, AppError> {
    let old = payload.refresh_token;
    // Локальный refresh-токен (HMAC-JWT из БД-секрета) — без Keycloak.
    if let Some(local) = &state.local_auth {
        if let Some(user_id) = local.verify_refresh(&old) {
            let user = state.chat_store.get_user(user_id).await?;
            return Ok(local_session(
                local,
                user.ok_or(StatusCode::UNAUTHORIZED)?.id,
            ));
        }
    }
    let sso = state.config.enabled_sso().ok_or(StatusCode::NOT_FOUND)?;
    let grant = [("grant_type", "refresh_token"), ("refresh_token", &old)];
    // Отказ Keycloak для клиента — «войдите заново».
    let mut tokens = exchange(sso, &grant, StatusCode::UNAUTHORIZED).await?;
    // Keycloak ротирует refresh-токен; не прислал новый — остаётся прежний.
    tokens.refresh_token.get_or_insert(old);
    Ok(tokens.into_response())
}
