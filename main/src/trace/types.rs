//! Типы трассировки: задачи, записи трассы, human-запросы.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct TraceEntry {
    pub id: String,
    pub task_id: String,
    pub step: i32,
    pub entry_type: String,
    pub content: String,
    pub metadata: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize, FromRow)]
pub struct TaskTrace {
    pub task_id: String,
    pub role: String,
    pub status: String,
    /// Токены LLM за задачу (сумма `usage` ответов; 0 — сервер их не отдал).
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    #[sqlx(skip)]
    pub entries: Vec<TraceEntry>,
}

/// Pending-запрос человека, привязанный к сообщению-вопросу в чате: ответ —
/// «ответ на это сообщение», продолжение выполняет агент `agent_name` от
/// своего имени в чате `chat_id`.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct HumanRequest {
    pub id: String,
    pub task_id: String,
    pub question: String,
    pub agent_name: String,
    pub chat_id: i64,
}
