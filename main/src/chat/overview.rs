//! Сводка для списка чатов: последняя реплика, непрочитанное, название по
//! первому сообщению. Нити своих строк в списке не имеют — всё считается по
//! корневому чату вместе с его нитями; шаги работы агентов не считаются.
//!
//! # Деталь чата несёт артефакты
//!
//! `GET /chats/:id` вкладывает в каждое сообщение (и в нитях) `artifacts` —
//! одним запросом на чат (`ChatStore::list_chat_artifacts`); у сообщения без
//! артефактов поля нет. `GET /messages/:id/artifacts` остаётся для
//! API-клиентов.
//!
//! # Состояние чата для списка и страницы
//!
//! Строка `GET /chats` несёт `last_message` (последняя реплика; шаги агента не
//! в счёт), `unread`, `pending_question` и `working` (имена пользователей, чьи
//! агенты работают) — всё вместе с нитями корня; деталь — `can_write`,
//! `working` чата и каждой нити и `pending_question` у сообщения с вопросом без
//! ответа.
//!
//! - `POST /chats/:id/read {message_id}` — прочитано до сообщения
//!   включительно (отметка на пользователя и корневой чат, назад не
//!   двигается). Считаются только чаты, где пользователь участвует или
//!   которые открывал; своё сообщение прочитано сразу, а написанное его
//!   агентом — нет, шаги не считаются. При первом запуске на старой БД вся
//!   прежняя переписка считается прочитанной.
//! - Чат без названия получает его из первого сообщения. Время активности
//!   (`updated_at`) двигает и сообщение в нити.
//! - Прогон агента отмечен в `agent_runs` от начала до конца (и при панике);
//!   рантайм публикует `agent_started`/`agent_finished` в общий канал, а при
//!   старте убирает отметки прошлого процесса.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::rows::*;
use super::*;

/// Предел длины названия чата, взятого из первого сообщения.
const TITLE_CHARS: usize = 60;
/// Предел длины последней реплики в списке чатов.
const PREVIEW_CHARS: i64 = 200;

#[derive(Debug, Clone, Serialize)]
pub struct LastMessage {
    pub id: i64,
    pub author: String,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

/// Название чата по тексту сообщения: первая непустая строка без обращений и
/// сокращений в начале (`@reviewer /review почини тесты` → «почини тесты»).
/// Команды чата (`#invite` и т.п.) названия не дают.
pub fn title_from_body(body: &str) -> Option<String> {
    if parse_command(body).is_some() {
        return None;
    }
    let line = body.lines().map(str::trim).find(|l| !l.is_empty())?;
    let words: Vec<&str> = line
        .trim_start_matches(['#', '*', '>', '-', ' '])
        .split_whitespace()
        .collect();
    let start = words
        .iter()
        .position(|w| !w.starts_with('@') && !w.starts_with('/'))
        .unwrap_or(0);
    let text = words[start..].join(" ");
    if text.is_empty() {
        return None;
    }
    if text.chars().count() <= TITLE_CHARS {
        return Some(text);
    }
    let cut: String = text.chars().take(TITLE_CHARS).collect();
    // По границе слова, если оно не одно на весь предел.
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    Some(format!("{cut}…"))
}

impl ChatStore {
    pub(super) async fn table_exists(pool: &SqlitePool, name: &str) -> Result<bool, sqlx::Error> {
        Ok(
            sqlx::query("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?")
                .bind(name)
                .fetch_optional(pool)
                .await?
                .is_some(),
        )
    }

    /// В чате появилось сообщение: он и его корень поднимаются в списке.
    pub(super) async fn touch(&self, chat: &Chat) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE chats SET updated_at = CURRENT_TIMESTAMP WHERE id IN (?, ?)")
            .bind(chat.id)
            .bind(chat.root_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Чат без названия называется по первому сообщению. Нити не касается:
    /// её заголовок — на первом сообщении.
    pub(super) async fn title_from_message(
        &self,
        chat: &Chat,
        body: &str,
    ) -> Result<(), sqlx::Error> {
        let untitled = chat.title.as_deref().is_none_or(|t| t.trim().is_empty());
        if chat.parent_id.is_some() || !untitled {
            return Ok(());
        }
        let Some(title) = title_from_body(body) else {
            return Ok(());
        };
        sqlx::query("UPDATE chats SET title = ? WHERE id = ? AND COALESCE(TRIM(title), '') = ''")
            .bind(title)
            .bind(chat.id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Последняя реплика каждого корневого чата, включая его нити.
    pub async fn last_messages(&self) -> Result<HashMap<i64, LastMessage>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT last.root_id, m.id, substr(m.body, 1, ?) AS body, m.created_at, \
                    COALESCE(u.name, '') AS author \
             FROM (SELECT c.root_id AS root_id, MAX(m.id) AS id \
                   FROM messages m JOIN chats c ON c.id = m.chat_id \
                   WHERE m.kind != ? GROUP BY c.root_id) last \
             JOIN messages m ON m.id = last.id \
             LEFT JOIN chat_users u ON u.id = m.author_id",
        )
        .bind(PREVIEW_CHARS)
        .bind(KIND_STEP)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let message = LastMessage {
                    id: r.get("id"),
                    author: r.get("author"),
                    body: r.get("body"),
                    created_at: parse_dt(&r.get::<String, _>("created_at")),
                };
                (r.get("root_id"), message)
            })
            .collect())
    }

    /// Сколько непрочитанных реплик у пользователя в корневых чатах. Считаются
    /// чаты, которые он открывал или в которых участвует: чужие чаты видны
    /// всем, но внимания не требуют. Свои реплики прочитаны, а написанные его
    /// агентом — нет.
    pub async fn unread_counts(&self, user_id: i64) -> Result<HashMap<i64, i64>, sqlx::Error> {
        let rows: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT c.root_id, COUNT(*) \
             FROM messages m JOIN chats c ON c.id = m.chat_id \
             LEFT JOIN chat_reads r ON r.chat_id = c.root_id AND r.user_id = ? \
             WHERE m.kind != ? AND NOT (m.author_id = ? AND m.origin = 'user') \
               AND m.id > COALESCE(r.message_id, 0) \
               AND (r.chat_id IS NOT NULL OR EXISTS ( \
                    SELECT 1 FROM chat_participants p \
                    WHERE p.chat_id = c.root_id AND p.chat_user_id = ?)) \
             GROUP BY c.root_id",
        )
        .bind(user_id)
        .bind(KIND_STEP)
        .bind(user_id)
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().collect())
    }

    /// Прочитано до сообщения включительно; назад отметка не двигается.
    pub async fn mark_read(
        &self,
        root_id: i64,
        user_id: i64,
        message_id: i64,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO chat_reads (chat_id, user_id, message_id) VALUES (?, ?, ?) \
             ON CONFLICT (chat_id, user_id) \
             DO UPDATE SET message_id = MAX(message_id, excluded.message_id)",
        )
        .bind(root_id)
        .bind(user_id)
        .bind(message_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Открытые чаты и нити: чат → его корень.
    pub async fn open_chat_roots(&self) -> Result<HashMap<i64, i64>, sqlx::Error> {
        let rows: Vec<(i64, i64)> =
            sqlx::query_as("SELECT id, root_id FROM chats WHERE state = 'OPEN'")
                .fetch_all(&self.pool)
                .await?;
        Ok(rows.into_iter().collect())
    }

    /// Миграция: вся переписка до появления отметок считается прочитанной.
    pub(super) async fn mark_history_read(&self) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT OR IGNORE INTO chat_reads (chat_id, user_id, message_id) \
             SELECT p.chat_id, p.chat_user_id, (SELECT COALESCE(MAX(id), 0) FROM messages) \
             FROM chat_participants p JOIN chats c ON c.id = p.chat_id WHERE c.root_id = c.id",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
