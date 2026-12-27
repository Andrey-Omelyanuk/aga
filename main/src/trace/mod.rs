//! Трассировка (`TraceStore`): что делали агенты. Разбито по доменам:
//! - `types` — публичные типы;
//! - `tasks` — задачи, трасса, токены LLM, прерванные задачи;
//! - `runs` — чьи агенты работают прямо сейчас и в каком чате;
//! - `human` — human-запросы (`ask_human`).

use sqlx::SqlitePool;

use crate::db::PRIVATE_CHATS;

mod human;
mod runs;
mod tasks;
mod types;

pub use types::*;

#[cfg(test)]
mod tests;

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
