//! Миграции старых БД: столбцы, которых `CREATE TABLE IF NOT EXISTS` у
//! существующих таблиц не добавляет. Вызываются из `TraceStore::new`.

use sqlx::{Row, SqlitePool};

/// Токены LLM за задачу (`tasks.prompt_tokens`/`completion_tokens`) —
/// добавляются в старые БД.
pub(super) async fn migrate_task_usage_columns(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(tasks)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    for col in ["prompt_tokens", "completion_tokens"] {
        if !cols.iter().any(|c| c == col) {
            sqlx::query(&format!(
                "ALTER TABLE tasks ADD COLUMN {col} INTEGER NOT NULL DEFAULT 0"
            ))
            .execute(pool)
            .await?;
        }
    }
    Ok(())
}

/// Миграция старых БД: у human_requests появились привязка к чату —
/// сообщение вопроса (`chat_id`, `question_message_id`) и имя агента,
/// задавшего вопрос (ответ ищется по «ответу на сообщение вопроса»).
pub(super) async fn migrate_human_request_chat_columns(
    pool: &SqlitePool,
) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(human_requests)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    if !cols.iter().any(|c| c == "chat_id") {
        sqlx::query("ALTER TABLE human_requests ADD COLUMN chat_id INTEGER")
            .execute(pool)
            .await?;
    }
    if !cols.iter().any(|c| c == "question_message_id") {
        sqlx::query("ALTER TABLE human_requests ADD COLUMN question_message_id INTEGER")
            .execute(pool)
            .await?;
    }
    if !cols.iter().any(|c| c == "agent_name") {
        sqlx::query("ALTER TABLE human_requests ADD COLUMN agent_name TEXT NOT NULL DEFAULT ''")
            .execute(pool)
            .await?;
    }
    Ok(())
}
