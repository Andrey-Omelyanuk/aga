//! Открытие БД ядра: файл один, схема одна (`schema.sql`), у каждого хранилища
//! свой пул.

use std::str::FromStr;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;

/// Id закрытых чатов — чатов проекта кластера — вместе с нитями. Чат без сессии
/// остался от прежней версии: пока сервер не перенёс его в проект
/// (`cluster_project.rs`), он тоже закрыт.
pub const PRIVATE_CHATS: &str = "SELECT c.id FROM chats c \
     LEFT JOIN sessions s ON s.chat_id = c.root_id \
     WHERE s.project_id IS NULL \
     OR s.project_id IN (SELECT project_id FROM cluster_project)";

/// Пул к файлу БД со всеми таблицами; нет файла — создаётся
/// (`SqlitePool::connect` не создаёт).
pub async fn open(db_path: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(db_path)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal);
    let pool = SqlitePoolOptions::new().connect_with(options).await?;
    sqlx::raw_sql(include_str!("schema.sql"))
        .execute(&pool)
        .await?;
    Ok(pool)
}

/// Стереть все данные и счётчики id: после пересоздания id те же
/// (`aga seed`). Настройки входа остаются — иначе всех бы разлогинило.
pub async fn clear(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name != 'auth_settings'",
    )
    .fetch_all(pool)
    .await?;
    let mut tx = pool.begin().await?;
    // Внешние ключи — при фиксации: порядок таблиц не важен.
    sqlx::query("PRAGMA defer_foreign_keys = ON")
        .execute(&mut *tx)
        .await?;
    for table in tables.iter().map(String::as_str).chain(["sqlite_sequence"]) {
        sqlx::query(&format!("DELETE FROM {table}"))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}
