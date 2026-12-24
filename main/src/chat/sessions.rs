//! # Сессия (Session) — чат проекта (`sessions`)
//!
//! Связывает корневой чат (`chat_id`, 1:1), проект (`project_id`) и владельца
//! (`owner_id`); здесь же `closed_at`. Станции у сессии нет: `POST
//! /sessions` с `project_id` (член команды проекта или суперпользователь, иначе
//! 403) создаёт чат и ничего не занимает и не разворачивает — станцию под
//! работу выбирает агент. Закрытие (`close_session`, только владелец или
//! суперпользователь локального режима) закрывает чат.
//! Проект чата — `project_id_for_chat` (корень → `sessions.project_id`).

use super::chats::add_participant;
use super::*;

impl ChatStore {
    /// Открыть сессию проекта: корневой чат + запись сессии с проектом и
    /// владельцем. Станцию сессия не выбирает и не занимает, проект ни на
    /// какую станцию не ставит: станцию под работу берёт агент и сам ставит
    /// на неё проект.
    pub async fn open_session(
        &self,
        project_id: i64,
        title: Option<&str>,
        created_by_id: i64,
    ) -> Result<Chat, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query(
            "INSERT INTO chats (root_id, parent_id, level, title, created_by_id) VALUES (0, NULL, 0, ?, ?)",
        )
        .bind(title)
        .bind(created_by_id)
        .execute(&mut *tx)
        .await?;
        let chat_id = result.last_insert_rowid();
        sqlx::query("UPDATE chats SET root_id = ? WHERE id = ?")
            .bind(chat_id)
            .bind(chat_id)
            .execute(&mut *tx)
            .await?;
        add_participant(&mut *tx, chat_id, created_by_id).await?;
        sqlx::query("INSERT INTO sessions (chat_id, project_id, owner_id) VALUES (?, ?, ?)")
            .bind(chat_id)
            .bind(project_id)
            .bind(created_by_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.get_chat(chat_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    /// Закрыть сессию. Только владелец сессии (или суперпользователь
    /// локального режима).
    pub async fn close_session(&self, chat_id: i64, by_user_id: i64) -> Result<(), SessionError> {
        self.get_chat(chat_id)
            .await?
            .ok_or(SessionError::NotFound)?;
        let is_super = self.is_super_user(by_user_id).await?;
        let is_owner = self.is_owner(chat_id, by_user_id).await?;
        if !is_super && !is_owner {
            return Err(SessionError::Forbidden);
        }
        self.close_chat(chat_id).await?;
        Ok(())
    }

    /// Проект чата (у нити — проект корневого чата).
    pub async fn project_id_for_chat(&self, chat_id: i64) -> Result<Option<i64>, sqlx::Error> {
        Ok(self.get_chat(chat_id).await?.map(|chat| chat.project_id))
    }

    /// Чат проекта для уведомлений: первый открытый по id. В закрытом никто
    /// не ответит — ни человек, ни агент.
    pub async fn first_project_chat(&self, project_id: i64) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT s.chat_id FROM sessions s JOIN chats c ON c.id = s.chat_id \
             WHERE s.project_id = ? AND c.state = 'OPEN' ORDER BY s.chat_id LIMIT 1",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
    }
}
