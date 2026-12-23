//! Трассировка (`TraceStore`): что делали агенты. Разбито по доменам:
//! - `types` — публичные типы;
//! - `migrations` — миграции старых БД;
//! - `tasks` — задачи, трасса, токены LLM, прерванные задачи;
//! - `runs` — чьи агенты работают прямо сейчас и в каком чате;
//! - `human` — human-запросы (`ask_human`).

use sqlx::SqlitePool;

mod human;
mod migrations;
mod runs;
mod tasks;
mod types;

use migrations::*;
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

        // Создаём таблицы
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                role TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                completed_at DATETIME
            )
            "#,
        )
        .execute(&pool)
        .await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS trace_entries (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                step INTEGER NOT NULL,
                entry_type TEXT NOT NULL,
                content TEXT NOT NULL,
                metadata TEXT,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                FOREIGN KEY (task_id) REFERENCES tasks(id)
            )
            "#,
        )
        .execute(&pool)
        .await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS human_requests (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                question TEXT NOT NULL,
                answer TEXT,
                status TEXT NOT NULL DEFAULT 'pending',
                chat_id INTEGER,
                question_message_id INTEGER,
                agent_name TEXT NOT NULL DEFAULT '',
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                answered_at DATETIME,
                FOREIGN KEY (task_id) REFERENCES tasks(id)
            )
            "#,
        )
        .execute(&pool)
        .await?;

        // Идущие прогоны агентов: по ним чат показывает, кто сейчас работает.
        // Строка живёт, пока прогон идёт; рантайм при старте чистит чужие.
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS agent_runs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                chat_id INTEGER NOT NULL,
                user_id INTEGER NOT NULL,
                started_at DATETIME DEFAULT CURRENT_TIMESTAMP
            )
            "#,
        )
        .execute(&pool)
        .await?;

        migrate_task_usage_columns(&pool).await?;
        // Миграция старых БД: human-запрос живёт в чате — привязка к сообщению
        // вопроса (ответ — «ответ на это сообщение») и имени агента.
        migrate_human_request_chat_columns(&pool).await?;

        // WAL режим для лучшей производительности
        sqlx::query("PRAGMA journal_mode=WAL")
            .execute(&pool)
            .await?;

        Ok(Self { pool })
    }

    /// Полностью очистить таблицы хранилища и сбросить автоинкрементные
    /// счётчики БД (детерминированные ID после пересоздания). Используется
    /// тестовым набором (`aga seed`).
    pub(crate) async fn clear_all(&self) -> Result<(), sqlx::Error> {
        // Дети раньше родителей (внешние ключи без каскада в части таблиц).
        for table in ["agent_runs", "trace_entries", "human_requests", "tasks"] {
            sqlx::query(&format!("DELETE FROM {table}"))
                .execute(&self.pool)
                .await?;
        }
        sqlx::query("DELETE FROM sqlite_sequence")
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
