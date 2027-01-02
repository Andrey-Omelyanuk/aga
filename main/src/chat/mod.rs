//! Модель чата: пользователи, чаты и нити, сообщения, станции
//! и сессии. Разбита по доменам:
//! - `types` — типы и константы;
//! - `users` — пользователи чата;
//! - `chats` — чаты: чтение, список пользователя;
//! - `members` — участники чата: кого и как в него зовут, закрепление;
//! - `archive` — архив, возврат и удаление чата;
//! - `messages` — сообщения и нити;
//! - `schedule` — задачи по расписанию: когда запускать, прогоны, отчёты;
//! - `overview` — сводка списка чатов: последняя реплика, непрочитанное;
//! - `passes` — пропуск бота-админа в API ядра;
//! - `sessions` — сессии (чат проекта);
//! - `stations` — станции: папки доступа, описание;
//! - `commands` — команда чата (`#end`) и `@упоминания`;
//! - `files` — файлы ядра: области (проект, чат, пользователь), папки, адреса;
//! - `talk` — режим «Общение»: чьи сообщения из него и кому слышен ответ.
//!
//! `impl ChatStore` разнесён по файлам: Rust позволяет несколько impl-блоков
//! одного типа в одном модуле, поэтому методы живут рядом со своим доменом,
//! а тип — здесь. Схема БД — `migrations/`.

use sqlx::SqlitePool;

mod archive;
mod chats;
mod commands;
pub mod files;
mod members;
mod messages;
mod overview;
mod passes;
mod schedule;
mod sessions;
mod stations;
mod talk;
mod types;
mod users;

pub use commands::*;
pub use files::{FileArea, FileEntry, Resolved, Upload};
pub use overview::*;
pub use passes::Pass;
pub use schedule::*;
pub use types::*;
pub use users::{LoginAttempt, MAX_FAILED_LOGINS};

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub struct ChatStore {
    pool: SqlitePool,
}

impl ChatStore {
    pub async fn new(db_path: &str) -> Result<Self, sqlx::Error> {
        let store = Self {
            pool: crate::db::open(db_path).await?,
        };
        // Аноним-суперпользователь создаётся автоматически.
        if !store.user_exists_by_kind("anonymous").await? {
            store
                .insert_user("anonymous", "anonymous", true, None)
                .await?;
        }
        store.adopt_members().await?;

        Ok(store)
    }

    async fn user_exists_by_kind(&self, kind: &str) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM chat_users WHERE kind = ?)")
            .bind(kind)
            .fetch_one(&self.pool)
            .await
    }

    #[cfg(test)]
    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}
