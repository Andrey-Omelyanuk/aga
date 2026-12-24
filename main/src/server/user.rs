//! Кто пришёл с запросом — параметром хендлера: тип параметра и есть проверка
//! прав, без него пользователя не получить. Ставь его первым: отказ раньше
//! разбора тела.

use axum::{async_trait, extract::FromRequestParts, http::request::Parts, http::StatusCode};

use super::{AppError, AppState};

/// Вошедший пользователь (id): без SSO — аноним-суперпользователь, иначе —
/// участник из токена. Недействительный токен — 401.
pub(super) struct User(pub i64);

/// Пользователь, которому можно писать: деактивированный — 403.
pub(super) struct ActiveUser(pub i64);

/// Глобальный админ (суперпользователь чата: realm-роль `admin`, без SSO —
/// аноним); не админ или деактивирован — 403. Настройки платформы меняет только
/// он: подменой url LLM участник мог бы уводить контекст всех агентов.
pub(super) struct Admin(pub i64);

/// Активный пользователь с именем для истории: имя фиксируется в момент правки,
/// чтобы историю не исказили переименования.
pub(super) struct Author(pub i64, pub String);

#[async_trait]
impl FromRequestParts<AppState> for User {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let verifier = state.sso_verifier.read().await;
        let id = crate::auth::resolve_user(
            &parts.headers,
            &state.chat_store,
            verifier.as_ref(),
            state.local_auth.as_ref(),
        )
        .await?;
        Ok(Self(id))
    }
}

#[async_trait]
impl FromRequestParts<AppState> for ActiveUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let User(id) = User::from_request_parts(parts, state).await?;
        if !state.chat_store.is_active(id).await? {
            return Err(StatusCode::FORBIDDEN.into());
        }
        Ok(Self(id))
    }
}

#[async_trait]
impl FromRequestParts<AppState> for Admin {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let ActiveUser(id) = ActiveUser::from_request_parts(parts, state).await?;
        if !state.chat_store.is_super_user(id).await? {
            return Err(StatusCode::FORBIDDEN.into());
        }
        Ok(Self(id))
    }
}

#[async_trait]
impl FromRequestParts<AppState> for Author {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let ActiveUser(id) = ActiveUser::from_request_parts(parts, state).await?;
        let user = state.chat_store.get_user(id).await?;
        Ok(Self(id, user.map_or_else(|| format!("#{id}"), |u| u.name)))
    }
}
