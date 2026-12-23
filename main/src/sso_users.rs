//! Пользователи Keycloak в aga: список пользователей realm подтягивается в
//! `chat_users`, даже если человек ни разу не входил: админ добавляет его в
//! команду, а имя бота не может совпасть с логином из realm. Иначе
//! пользователь появляется в aga только при первом входе. Боты заводятся в
//! самой aga, в Keycloak их нет.
//!
//! Токен — client credentials клиента aga (сервисная учётка клиента с ролью
//! `realm-management/view-users`); адрес списка — `sso.users_url`. Не задан —
//! синхронизации нет. Сбой Keycloak не ломает запрос, только логируется.
//!
//! # Пользователи realm без входа
//!
//! С SSO `GET /users` сначала подтягивает пользователей realm Keycloak (Admin
//! API `sso.users_url`, токен — client credentials клиента aga, сервисная
//! учётка с `realm-management/view-users`): новые заводятся с `sso_subject` =
//! id Keycloak и логином, у известных обновляется имя, роль суперпользователя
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
                Ok(None) => match chat.find_user_by_name(&user.username).await {
                    // Логин бота: учётка realm — это вход под ботом.
                    Ok(Some(bot)) if bot.kind == crate::chat::USER_BOT => {
                        let _ = chat.bind_bot_to_sso(bot.id, &user.id).await;
                    }
                    // Имя занято не ботом — имена уникальны, пропускаем.
                    Ok(Some(_)) => {
                        tracing::warn!("пользователь Keycloak {}: имя занято", user.username);
                    }
                    Ok(None) => {
                        chat.insert_user(
                            &user.username,
                            crate::chat::USER_HUMAN,
                            false,
                            Some(&user.id),
                            None,
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    }
                    Err(e) => return Err(e.to_string()),
                },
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
