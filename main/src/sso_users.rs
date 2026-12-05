//! Пользователи Keycloak в aga: список пользователей realm подтягивается в
//! `chat_users`, даже если человек ни разу не входил. Нужно учёткам агентов —
//! их обычно заводят в Keycloak без пароля, войти под ними нельзя, а иначе
//! пользователь появляется в aga только при первом входе.
//!
//! Токен — client credentials клиента aga (сервисная учётка клиента с ролью
//! `realm-management/view-users`); адрес списка — `sso.users_url`. Не задан —
//! синхронизации нет. Сбой Keycloak не ломает запрос, только логируется.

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

/// Подтянуть пользователей realm: новых — завести (sso_subject = id
/// Keycloak, имя — логин), у известных — обновить имя. Роль суперпользователя
/// не трогаем: её выставляет вход по realm-ролям токена. Возвращает число
/// пользователей realm.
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
            match chat.find_user_by_sso(&user.id).await {
                Ok(Some(known)) if known.name != user.username => {
                    let _ = chat.update_user_name(known.id, &user.username).await;
                }
                Ok(Some(_)) => {}
                Ok(None) => {
                    chat.insert_user(&user.username, "human", false, Some(&user.id), None)
                        .await
                        .map_err(|e| e.to_string())?;
                }
                Err(e) => return Err(e.to_string()),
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
