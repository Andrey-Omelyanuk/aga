//! Трассировка (`TraceStore`): что делали агенты. Разбито по доменам:
//! - `types` — публичные типы;
//! - `tasks` — задачи, трасса, токены LLM, прерванные задачи;
//! - `runs` — чьи агенты работают прямо сейчас и в каком чате;
//! - `human` — human-запросы (`ask_human`).

use sqlx::SqlitePool;

mod human;
mod runs;
mod tasks;
mod types;

pub use types::*;

#[cfg(test)]
mod tests;

/// Закрытые чаты (без сессии, а значит, и без проекта) с их нитями.
const PRIVATE_CHATS: &str = "SELECT c.id FROM chats c \
     LEFT JOIN sessions s ON s.chat_id = c.root_id WHERE s.chat_id IS NULL";

#[derive(Clone)]
pub struct TraceStore {
    pool: SqlitePool,
}

impl TraceStore {
    pub async fn new(db_path: &str) -> Result<Self, sqlx::Error> {
        let pool = crate::db::open(db_path).await?;
        Ok(Self { pool })
    }
}
