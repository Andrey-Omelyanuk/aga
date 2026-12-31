//! # Архив и удаление чата
//!
//! Закончили разговор — чат убирают в архив (`archive_chat`, команда `#end`):
//! его читают, но не пишут. Из архива чат возвращают (`restore_chat`) или удаляют
//! навсегда (`delete_chat`) — только оттуда: случайным нажатием живой разговор не
//! стереть. Распоряжается чатом владелец или админ, а замороженным
//! (`Chat::frozen`) — только админ: его автора в проекте уже нет.
//!
//! `#end` в нити убирает её одну. Своего возврата у нити нет: она открывается
//! вместе с чатом.
//!
//! Удаление стирает чат с нитями, сообщениями, файлами, задачами по расписанию и
//! трассой работы агентов.
//! Планы проекта остаются: чат в них — лишь ссылка (`platform/plans.rs`).

use super::*;

/// Чаты дерева: корень `?1` и его нити.
const TREE: &str = "SELECT id FROM chats WHERE root_id = ?1";

impl ChatStore {
    /// Убрать в архив: корневой чат — вместе с нитями, нить — одну.
    pub async fn archive_chat(&self, chat_id: i64, by_user_id: i64) -> Result<(), SessionError> {
        self.managed_chat(chat_id, by_user_id).await?;
        self.set_state(chat_id, "CLOSED").await?;
        Ok(())
    }

    /// Вернуть корневой чат с нитями из архива.
    pub async fn restore_chat(&self, chat_id: i64, by_user_id: i64) -> Result<(), SessionError> {
        self.managed_chat(chat_id, by_user_id).await?;
        self.set_state(chat_id, "OPEN").await?;
        Ok(())
    }

    /// Стереть корневой чат из архива со всем, что в нём было, — одной
    /// транзакцией. Возвращает ключи байтов его файлов: их из хранилища убирает
    /// вызывающий.
    pub async fn delete_chat(
        &self,
        chat_id: i64,
        by_user_id: i64,
    ) -> Result<Vec<String>, SessionError> {
        let chat = self.managed_chat(chat_id, by_user_id).await?;
        if chat.state == "OPEN" {
            return Err(SessionError::NotArchived);
        }
        let mut tx = self.pool.begin().await?;
        let blobs = sqlx::query_scalar(
            // Записи ответов — по ключам `ChatStore::voice_key`; не озвученных в
            // хранилище нет, и удалять там нечего.
            "SELECT a.secret || '/' || f.secret FROM file_areas a, ( \
                 SELECT secret FROM file_nodes \
                 WHERE area_kind = 'chat' AND area_id = ?1 AND NOT is_dir \
                 UNION SELECT secret FROM chat_uploads WHERE chat_id = ?1 \
                 UNION SELECT 'voice-' || n.message_id FROM narrated_replies n \
                       JOIN messages m ON m.id = n.message_id \
                       JOIN chats c ON c.id = m.chat_id WHERE c.root_id = ?1) f \
             WHERE a.kind = 'chat' AND a.owner_id = ?1",
        )
        .bind(chat.id)
        .fetch_all(&mut *tx)
        .await?;
        let tasks = format!("SELECT task_id FROM task_chats WHERE chat_id IN ({TREE})");
        let messages = format!("SELECT id FROM messages WHERE chat_id IN ({TREE})");
        // Сначала то, что ссылается: участники уходят каскадом вместе с чатом.
        for rows in [
            "voice_files WHERE secret IN ( \
                 SELECT secret FROM file_nodes WHERE area_kind = 'chat' AND area_id = ?1)",
            "file_nodes WHERE area_kind = 'chat' AND area_id = ?1",
            "file_areas WHERE kind = 'chat' AND owner_id = ?1",
            "chat_uploads WHERE chat_id = ?1",
            &format!("human_requests WHERE chat_id IN ({TREE}) OR task_id IN ({tasks})"),
            &format!("trace_entries WHERE task_id IN ({tasks})"),
            &format!("tasks WHERE id IN ({tasks})"),
            &format!("task_chats WHERE chat_id IN ({TREE})"),
            &format!("agent_runs WHERE chat_id IN ({TREE})"),
            &format!("station_tokens WHERE chat_id IN ({TREE})"),
            &format!("message_triggers WHERE message_id IN ({messages})"),
            &format!("talk_messages WHERE message_id IN ({messages})"),
            &format!("narrated_replies WHERE message_id IN ({messages})"),
            &format!(
                "scheduled_runs WHERE task_id IN ( \
                     SELECT id FROM scheduled_tasks WHERE chat_id IN ({TREE}))"
            ),
            &format!("scheduled_tasks WHERE chat_id IN ({TREE})"),
            &format!("messages WHERE chat_id IN ({TREE})"),
            "chat_reads WHERE chat_id = ?1",
            "sessions WHERE chat_id = ?1",
            "chats WHERE root_id = ?1",
        ] {
            sqlx::query(&format!("DELETE FROM {rows}"))
                .bind(chat.id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(blobs)
    }

    /// Чат, которым пользователь распоряжается.
    async fn managed_chat(&self, chat_id: i64, user_id: i64) -> Result<Chat, SessionError> {
        let chat = self
            .get_chat(chat_id)
            .await?
            .ok_or(SessionError::NotFound)?;
        let own = chat.created_by_id == user_id && !chat.frozen;
        if !own && !self.is_super_user(user_id).await? {
            return Err(SessionError::Forbidden);
        }
        Ok(chat)
    }

    async fn set_state(&self, chat_id: i64, state: &str) -> Result<(), sqlx::Error> {
        // У корневого чата `root_id` — он сам, у нити — чужой.
        sqlx::query("UPDATE chats SET state = ?1 WHERE id = ?2 OR root_id = ?2")
            .bind(state)
            .bind(chat_id)
            .execute(&self.pool)
            .await?;
        sqlx::query(
            "UPDATE sessions SET closed_at = CASE WHEN ?1 = 'OPEN' THEN NULL \
             ELSE COALESCE(closed_at, CURRENT_TIMESTAMP) END WHERE chat_id = ?2",
        )
        .bind(state)
        .bind(chat_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
