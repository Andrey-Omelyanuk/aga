//! Модель чата: пользователи, чаты и нити, сообщения, артефакты, станции
//! и сессии. Разбита по доменам:
//! - `types` — типы и константы;
//! - `users` — пользователи чата;
//! - `chats` — чаты, участники, закрытие;
//! - `messages` — сообщения, нити, шаринг, артефакты;
//! - `overview` — сводка списка чатов: последняя реплика, непрочитанное;
//! - `sessions` — сессии (чат проекта);
//! - `stations` — станции: папки доступа, описание;
//! - `rows` — мапперы строк SQL → типы;
//! - `commands` — команда чата (`#end`) и `@упоминания`;
//! - `files` — файлы ядра: области (проект, чат, пользователь), папки, адреса.
//!
//! `impl ChatStore` разнесён по файлам: Rust позволяет несколько impl-блоков
//! одного типа в одном модуле, поэтому методы живут рядом со своим доменом,
//! а тип — здесь. Схема БД — `schema.sql`.

use sqlx::{Row, SqlitePool};

mod chats;
mod commands;
pub mod files;
mod messages;
mod overview;
mod rows;
mod sessions;
mod stations;
mod types;
mod users;

pub use commands::*;
pub use files::{FileArea, FileEntry, Resolved};
pub use overview::*;
pub use types::*;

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
                .insert_user("anonymous", "anonymous", true, None, None)
                .await?;
        }

        Ok(store)
    }

    async fn user_exists_by_kind(&self, kind: &str) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT COUNT(*) as c FROM chat_users WHERE kind = ?")
            .bind(kind)
            .fetch_one(&self.pool)
            .await?;
        let c: i64 = row.get("c");
        Ok(c > 0)
    }

    #[cfg(test)]
    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}
