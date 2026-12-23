//! Открытие БД ядра: файл один, у каждого хранилища свой пул.

use std::str::FromStr;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

/// Пул к файлу БД; нет файла — создаётся (`SqlitePool::connect` не создаёт).
pub async fn open(db_path: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(db_path)?.create_if_missing(true);
    SqlitePoolOptions::new().connect_with(options).await
}

/// Есть ли колонка в таблице (PRAGMA table_info).
pub async fn table_has_column(
    pool: &SqlitePool,
    table: &str,
    column: &str,
) -> Result<bool, sqlx::Error> {
    let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().any(|r| r.get::<String, _>("name") == column))
}
