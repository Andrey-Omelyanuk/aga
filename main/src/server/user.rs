//! Кто пришёл с запросом — параметром хендлера: тип параметра и есть проверка
//! прав, без него пользователя не получить. Ставь его первым: отказ раньше
//! разбора тела.

use axum::{async_trait, extract::FromRequestParts, http::request::Parts, http::StatusCode};

use super::{AppError, AppState, Found};
use crate::platform::{Actor, Project};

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

impl Author {
    pub fn actor(&self) -> Actor<'_> {
        Actor {
            id: self.0,
            name: &self.1,
        }
    }
}

/// Команда агента на станции (`Authorization: Bearer $AGA_TOKEN`): за какого
/// пользователя и в каком чате работает агент. Доступ рантайм выдаёт на время
/// команды; нет его — 401 с причиной.
pub(super) struct Station {
    pub user_id: i64,
    pub chat_id: i64,
}

impl Station {
    /// Проект чата, где работает агент; у закрытого чата его нет — 404.
    pub async fn project(&self, state: &AppState) -> Result<Project, AppError> {
        let chat = state.chat_store.get_chat(self.chat_id).await.found()?;
        let project = chat.project_id.ok_or(StatusCode::NOT_FOUND)?;
        state.platform.get_project(project).await.found()
    }
}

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
        Ok(Self(id, state.chat_store.user_name(id).await?))
    }
}

#[async_trait]
impl FromRequestParts<AppState> for Station {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let token = crate::auth::bearer_token(&parts.headers).unwrap_or_default();
        let access = state.chat_store.station_token(token.trim()).await?;
        let (user_id, chat_id) = access.ok_or_else(|| {
            let reason = "нужен доступ команды агента на станции (AGA_TOKEN): он выдаётся \
                          на время команды";
            AppError::Text(StatusCode::UNAUTHORIZED, reason.into())
        })?;
        Ok(Self { user_id, chat_id })
    }
}
