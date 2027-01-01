//! Ошибка хендлеров HTTP API: код ответа или внутренний сбой, причина
//! которого уходит в лог, а не клиенту.
//!
//! # Error handling в API
//!
//! Хендлеры возвращают `Result<_, AppError>` (`server/error.rs`) и пробрасывают
//! ошибки через `?`. Код ответа (`StatusCode`) уходит как есть с пустым телом.
//! Сбой хранилища или exec (`sqlx::Error`, git/Centrifugo/заголовки,
//! `FileError::Exec`) — 500 без деталей наружу; причина и место `?`
//! (`#[track_caller]`) пишутся в лог `tracing::error!`. Отказ, причину которого
//! человек или агент должен увидеть, — текстом (`AppError::Text`). Записи нет —
//! 404: `store.get_x(id).await.found()?`. Ошибки прогонов агентов — ещё
//! и в БД (trace_entries с entry_type = "error").

use std::fmt::Display;
use std::panic::Location;

use axum::{
    http::{header::InvalidHeaderValue, StatusCode},
    response::{IntoResponse, Response},
};

use crate::centrifuge::CentrifugeError;
use crate::chat::{SessionError, UserError};
use crate::git_changes::ChangesError;
use crate::platform::{AgentError, EnvError, TeamError};

/// Ошибка хендлера.
#[derive(Debug)]
pub enum AppError {
    /// Ответ с этим кодом и пустым телом.
    Status(StatusCode),
    /// Ответ с этим кодом и причиной текстом.
    Text(StatusCode, String),
    /// Внутренний сбой: клиенту — 500 без деталей, причина — в лог.
    Internal {
        cause: String,
        at: &'static Location<'static>,
    },
}

impl AppError {
    /// Отказ с причиной: человеку её покажет интерфейс, модели — рантайм.
    pub fn refuse(code: StatusCode, reason: impl Into<String>) -> Self {
        Self::Text(code, reason.into())
    }

    /// Внутренний сбой с причиной для лога. Место — вызов этой функции, а
    /// из `From` — оператор `?` в хендлере (`#[track_caller]`).
    #[track_caller]
    pub fn internal(cause: impl Display) -> Self {
        Self::Internal {
            cause: cause.to_string(),
            at: Location::caller(),
        }
    }

    /// Код ответа; причина внутреннего сбоя пишется в лог.
    fn into_status(self) -> StatusCode {
        match self {
            Self::Status(code) | Self::Text(code, _) => code,
            Self::Internal { cause, at } => {
                tracing::error!("internal error at {at}: {cause}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        match self {
            Self::Text(code, text) => (code, text).into_response(),
            other => other.into_status().into_response(),
        }
    }
}

/// Код ответа — тот же код с пустым телом.
impl From<StatusCode> for AppError {
    fn from(code: StatusCode) -> Self {
        Self::Status(code)
    }
}

/// Сбои, причина которых клиенту не нужна: БД, подпись connection-JWT, git на
/// станции, несобранный заголовок ответа.
macro_rules! internal {
    ($($error:ty),*) => {$(
        impl From<$error> for AppError {
            #[track_caller]
            fn from(e: $error) -> Self {
                Self::internal(e)
            }
        }
    )*};
}
internal!(
    sqlx::Error,
    CentrifugeError,
    ChangesError,
    InvalidHeaderValue
);

/// Имя занято — 409.
impl From<UserError> for AppError {
    #[track_caller]
    fn from(e: UserError) -> Self {
        match e {
            UserError::NameTaken => Self::refuse(StatusCode::CONFLICT, e.to_string()),
            UserError::Db(e) => Self::internal(e),
        }
    }
}

impl From<SessionError> for AppError {
    #[track_caller]
    fn from(e: SessionError) -> Self {
        match e {
            SessionError::NotFound => StatusCode::NOT_FOUND.into(),
            SessionError::Forbidden => StatusCode::FORBIDDEN.into(),
            SessionError::NotArchived => Self::Text(StatusCode::CONFLICT, e.to_string()),
            SessionError::Db(e) => Self::internal(e),
        }
    }
}

/// У пользователя уже есть агент — 409.
impl From<AgentError> for AppError {
    #[track_caller]
    fn from(e: AgentError) -> Self {
        match e {
            AgentError::UserTaken => Self::refuse(StatusCode::CONFLICT, e.to_string()),
            AgentError::Db(e) => Self::internal(e),
        }
    }
}

impl From<TeamError> for AppError {
    #[track_caller]
    fn from(e: TeamError) -> Self {
        match e {
            TeamError::NotFound => Self::refuse(StatusCode::NOT_FOUND, e.to_string()),
            TeamError::AlreadyMember => Self::refuse(StatusCode::CONFLICT, e.to_string()),
            TeamError::Db(e) => Self::internal(e),
        }
    }
}

impl From<EnvError> for AppError {
    #[track_caller]
    fn from(e: EnvError) -> Self {
        let code = match e {
            EnvError::BadName(_) => StatusCode::BAD_REQUEST,
            EnvError::IsSecret(_) | EnvError::IsVariable(_) => StatusCode::CONFLICT,
            EnvError::Db(e) => return Self::internal(e),
        };
        Self::Text(code, e.to_string())
    }
}

/// Файлы ядра: плохой путь — 400, файла нет — 404.
impl From<crate::chat::files::FileError> for AppError {
    #[track_caller]
    fn from(e: crate::chat::files::FileError) -> Self {
        use crate::chat::files::FileError;
        let code = match e {
            FileError::NotFound(_) => StatusCode::NOT_FOUND,
            FileError::BadPath(_) | FileError::IsDir(_) | FileError::NotDir(_) => {
                StatusCode::BAD_REQUEST
            }
            FileError::Db(e) => return Self::internal(e),
        };
        Self::Text(code, e.to_string())
    }
}

/// Чтение содержимого проекта: недопустимый путь — 400, пути нет — 404,
/// сбой самого exec (нет kubectl) — 500.
impl From<crate::project_files::FileError> for AppError {
    #[track_caller]
    fn from(e: crate::project_files::FileError) -> Self {
        use crate::project_files::FileError;
        match e {
            FileError::InvalidPath(_) => Self::Status(StatusCode::BAD_REQUEST),
            FileError::NotFound => Self::Status(StatusCode::NOT_FOUND),
            FileError::Exec(_) => Self::internal(e),
        }
    }
}

/// Запись, без которой хендлеру отвечать нечем: нет её — 404.
pub(super) trait Found<T> {
    fn found(self) -> Result<T, AppError>;
}

impl<T> Found<T> for Result<Option<T>, sqlx::Error> {
    #[track_caller]
    fn found(self) -> Result<T, AppError> {
        self?.ok_or(StatusCode::NOT_FOUND.into())
    }
}

/// Правка или удаление: хранилище отвечает, была ли запись.
impl Found<()> for Result<bool, sqlx::Error> {
    #[track_caller]
    fn found(self) -> Result<(), AppError> {
        self?.then_some(()).ok_or(StatusCode::NOT_FOUND.into())
    }
}
