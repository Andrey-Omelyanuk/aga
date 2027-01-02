//! Кто пришёл с запросом — параметром хендлера: тип параметра и есть проверка
//! прав, без него пользователя не получить. Ставь его первым: отказ раньше
//! разбора тела.
//!
//! Просьбу человека-админа может выполнять бот-админ — с пропуском на один
//! вызов (`chat/passes.rs`). Права проверяются у того, кто попросил: для `User`,
//! `ActiveUser` и `Admin` пришёл он. Где важно, кто правит на самом деле, — в
//! историях и отказах, которые касаются одного бота-админа, — хендлер берёт `Author`.

use axum::{async_trait, extract::FromRequestParts, http::request::Parts, http::StatusCode};

use super::{AppError, AppState, Found};
use crate::chat::Pass;
use crate::platform::{Actor, Editor, Project};

/// Вошедший пользователь (id): без SSO — аноним-суперпользователь, иначе —
/// участник из токена. Недействительный токен — 401.
pub(super) struct User(pub i64);

/// Пользователь, которому можно писать: деактивированный — 403.
pub(super) struct ActiveUser(pub i64);

/// Глобальный админ (суперпользователь чата: realm-роль `admin`, без SSO —
/// аноним); не админ или деактивирован — 403. Настройки платформы меняет только
/// он: подменой url LLM участник мог бы уводить контекст всех агентов.
pub(super) struct Admin;

/// Вошедший пользователь; `true` — он админ (`Admin`) и видит больше остальных.
pub(super) struct IsAdmin(pub bool);

/// Активный пользователь с именем для истории: имя фиксируется в момент правки,
/// чтобы историю не исказили переименования.
pub(super) struct Author {
    /// Чьи права: сам автор правки или тот, кто попросил о ней бота-админа.
    pub id: i64,
    name: String,
    /// Пропуск и имя бота-админа, который выполняет просьбу.
    admin_bot: Option<(Pass, String)>,
}

impl Author {
    /// Пользователь `id`, который правит сам.
    pub async fn of(state: &AppState, id: i64) -> Result<Self, AppError> {
        Ok(Self {
            id,
            name: state.chat_store.user_name(id).await?,
            admin_bot: None,
        })
    }

    /// Чьи права.
    fn owner(&self) -> Actor<'_> {
        Actor {
            id: self.id,
            name: &self.name,
        }
    }

    /// Кто правит.
    pub fn actor(&self) -> Actor<'_> {
        self.editor().actor
    }

    /// Кто правит и по чьей просьбе — для историй команды и проекта.
    pub fn editor(&self) -> Editor<'_> {
        match &self.admin_bot {
            None => self.owner().into(),
            Some((pass, name)) => Editor {
                actor: Actor {
                    id: pass.admin_id,
                    name,
                },
                asked_by: Some(self.owner()),
            },
        }
    }

    /// Бот-админ, если правит он.
    pub fn admin_bot(&self) -> Option<i64> {
        self.admin_bot.as_ref().map(|(pass, _)| pass.admin_id)
    }

    /// Просят ли бота-админа в чате проекта, а не в чате настроек.
    pub fn asked_in_project(&self) -> bool {
        let pass = self.admin_bot.as_ref();
        pass.is_some_and(|(pass, _)| pass.project_id.is_some())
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
    /// Проект чата, где работает агент.
    pub async fn project(&self, state: &AppState) -> Result<Project, AppError> {
        let chat = state.chat_store.get_chat(self.chat_id).await.found()?;
        let project = chat.project_id.ok_or(StatusCode::NOT_FOUND)?;
        state.platform.get_project(project).await.found()
    }
}

/// Пропуск бота-админа в запросе.
pub(super) async fn pass(
    headers: &axum::http::HeaderMap,
    state: &AppState,
) -> Result<Option<Pass>, AppError> {
    match crate::auth::bearer_token(headers) {
        Some(token) => Ok(state.chat_store.pass(token.trim()).await?),
        None => Ok(None),
    }
}

#[async_trait]
impl FromRequestParts<AppState> for User {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        if let Some(pass) = pass(&parts.headers, state).await? {
            return Ok(Self(pass.asker_id));
        }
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
        Ok(Self)
    }
}

#[async_trait]
impl FromRequestParts<AppState> for IsAdmin {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let User(id) = User::from_request_parts(parts, state).await?;
        let user = state.chat_store.get_user(id).await.found()?;
        Ok(Self(user.is_super_user && user.active))
    }
}

#[async_trait]
impl FromRequestParts<AppState> for Author {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let ActiveUser(id) = ActiveUser::from_request_parts(parts, state).await?;
        let mut author = Self::of(state, id).await?;
        if let Some(pass) = pass(&parts.headers, state).await? {
            let name = state.chat_store.user_name(pass.admin_id).await?;
            author.admin_bot = Some((pass, name));
        }
        Ok(author)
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
