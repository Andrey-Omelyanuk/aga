//! # Пользователи realm без входа
//!
//! С SSO `GET /users` сначала подтягивает пользователей realm Keycloak в
//! `chat_users` (Admin API `sso.users_url`, не задан — синхронизации нет;
//! токен — client credentials клиента aga, сервисная учётка с
//! `realm-management/view-users`): новые заводятся с `sso_subject` = id
//! Keycloak и логином, у известных обновляется имя, роль суперпользователя
//! не трогается (её ставит вход); логин бота привязывается к боту, имя, занятое
//! не ботом, пропускается. Нужно, чтобы админ мог добавить человека в команду
//! до его первого входа. Сбой Keycloak список не ломает — только лог.

use serde::Deserialize;

use crate::chat::ChatStore;
use crate::config::SsoConfig;

/// Сколько пользователей realm брать за запрос (страница Admin API).
const PAGE: usize = 500;

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}

#[derive(Deserialize)]
struct KeycloakUser {
    id: String,
    username: String,
}

/// Подтянуть пользователей realm; возвращает их число.
pub async fn sync(sso: &SsoConfig, chat: &ChatStore) -> Result<usize, String> {
    let Some(users_url) = sso.users_url.as_deref().filter(|u| !u.trim().is_empty()) else {
        return Ok(0);
    };
    let token_url = sso.token_url.as_deref().ok_or("sso.token_url не задан")?;
    let client_id = sso.client_id.as_deref().ok_or("sso.client_id не задан")?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let token: TokenResponse = client
        .post(token_url)
        .form(&[
            ("grant_type", "client_credentials"),
            ("client_id", client_id),
            ("client_secret", sso.client_secret.as_deref().unwrap_or("")),
        ])
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("токен Keycloak: {e}"))?
        .json()
        .await
        .map_err(|e| format!("токен Keycloak: {e}"))?;

    let mut total = 0;
    let mut first = 0;
    loop {
        let page: Vec<KeycloakUser> = client
            .get(users_url)
            .bearer_auth(&token.access_token)
            .query(&[
                ("briefRepresentation", "true".to_string()),
                ("first", first.to_string()),
                ("max", PAGE.to_string()),
            ])
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("пользователи Keycloak: {e}"))?
            .json()
            .await
            .map_err(|e| format!("пользователи Keycloak: {e}"))?;
        let n = page.len();
        for user in page {
            let known = chat.sso_user(&user.id, &user.username).await;
            if known.map_err(|e| e.to_string())?.is_none() {
                tracing::warn!("пользователь Keycloak {}: имя занято", user.username);
            }
        }
        total += n;
        if n < PAGE {
            break;
        }
        first += PAGE;
    }
    Ok(total)
}
