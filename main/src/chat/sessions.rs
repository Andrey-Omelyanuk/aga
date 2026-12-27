//! # Сессия (Session) — чат проекта (`sessions`)
//!
//! Связывает корневой чат (`chat_id`, 1:1), проект (`project_id`) и владельца
//! (`owner_id`); здесь же `closed_at`. Станции у сессии нет: `POST
//! /sessions` с `project_id` (член команды проекта или суперпользователь, иначе
//! 403) создаёт чат и ничего не занимает и не разворачивает — станцию под
//! работу выбирает агент. Закрытие (`close_session`, только владелец или
//! суперпользователь локального режима) закрывает чат.
//! Проект чата, в том числе нити, — `Chat::project_id` (у корня — из сессии).
//!
//! # Закрытый чат — в проекте кластера
//!
//! Чат проекта кластера — такая же сессия, но команд у этого проекта нет: видят
//! его чаты и пишут в них суперпользователи и суперадмин (`access.rs`). Прежде
//! закрытый чат был корневым чатом без сессии; `adopt_private_chats` переносит
//! такие в проект кластера.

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
        let chat_id = insert_root_chat(&mut tx, title, created_by_id).await?;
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

    /// Перенести корневые чаты без сессии — закрытые чаты прежней версии — в
    /// проект кластера. Возвращает, сколько их было.
    pub async fn adopt_private_chats(&self, cluster_project: i64) -> Result<u64, sqlx::Error> {
        let adopted = sqlx::query(
            "INSERT INTO sessions (chat_id, project_id, owner_id, created_at, closed_at) \
             SELECT c.id, ?, c.created_by_id, c.created_at, \
                    CASE WHEN c.state = 'CLOSED' THEN c.updated_at END \
             FROM chats c WHERE c.root_id = c.id \
             AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.chat_id = c.id)",
        )
        .bind(cluster_project)
        .execute(&self.pool)
        .await?;
        Ok(adopted.rows_affected())
    }

    /// Закрытый чат прежней версии: корневой чат без сессии.
    #[cfg(test)]
    pub async fn open_chat_without_project(&self, created_by_id: i64) -> Result<i64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let chat_id = insert_root_chat(&mut tx, None, created_by_id).await?;
        tx.commit().await?;
        Ok(chat_id)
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

/// Корневой чат (`root_id` — он сам) с автором-участником.
async fn insert_root_chat(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    title: Option<&str>,
    created_by_id: i64,
) -> Result<i64, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO chats (root_id, parent_id, level, title, created_by_id) VALUES (0, NULL, 0, ?, ?)",
    )
    .bind(title)
    .bind(created_by_id)
    .execute(&mut **tx)
    .await?;
    let chat_id = result.last_insert_rowid();
    sqlx::query("UPDATE chats SET root_id = ? WHERE id = ?")
        .bind(chat_id)
        .bind(chat_id)
        .execute(&mut **tx)
        .await?;
    add_participant(&mut **tx, chat_id, created_by_id).await?;
    Ok(chat_id)
}
