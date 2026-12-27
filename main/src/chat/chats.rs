use super::*;

/// Чат с проектом: проект знает только сессия корневого чата. Закрыт ли чат —
/// то же условие, что в `db::PRIVATE_CHATS`.
const SELECT_CHAT: &str = "SELECT c.*, s.project_id, \
     (s.project_id IS NULL OR s.project_id IN (SELECT project_id FROM cluster_project)) \
     AS is_private \
     FROM chats c LEFT JOIN sessions s ON s.chat_id = c.root_id";

impl ChatStore {
    pub async fn is_owner(&self, chat_id: i64, user_id: i64) -> Result<bool, sqlx::Error> {
        let owner: Option<i64> = sqlx::query_scalar("SELECT created_by_id FROM chats WHERE id = ?")
            .bind(chat_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(owner == Some(user_id))
    }

    pub async fn get_chat(&self, id: i64) -> Result<Option<Chat>, sqlx::Error> {
        sqlx::query_as(&format!("{SELECT_CHAT} WHERE c.id = ?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Все корневые чаты, вместе с закрытыми: кому какие показать, решает
    /// вызывающий (`access::can_read`). Нити (дочерние чаты) живут внутри
    /// родителя, свёрнутые у сообщения.
    pub async fn list_chats(&self) -> Result<Vec<Chat>, sqlx::Error> {
        sqlx::query_as(&format!(
            "{SELECT_CHAT} WHERE c.root_id = c.id ORDER BY c.updated_at DESC"
        ))
        .fetch_all(&self.pool)
        .await
    }

    /// Дочерние чаты-нити, начатые в этом чате (прямые наследники).
    pub async fn list_threads(&self, parent_chat_id: i64) -> Result<Vec<Chat>, sqlx::Error> {
        sqlx::query_as(&format!(
            "{SELECT_CHAT} WHERE c.parent_id = ? ORDER BY c.id"
        ))
        .bind(parent_chat_id)
        .fetch_all(&self.pool)
        .await
    }

    /// Закрыт ли чат от участников (`Chat::is_private`). Чата нет или БД не
    /// ответила — закрыт: его событие лучше потерять, чем показать всем.
    pub async fn is_private(&self, chat_id: i64) -> bool {
        match self.get_chat(chat_id).await {
            Ok(Some(chat)) => chat.is_private,
            _ => true,
        }
    }

    /// Добавить участника, если его ещё нет.
    pub async fn ensure_participant(&self, chat_id: i64, user_id: i64) -> Result<(), sqlx::Error> {
        add_participant(&self.pool, chat_id, user_id).await
    }

    pub async fn list_participants(&self, chat_id: i64) -> Result<Vec<ChatUser>, sqlx::Error> {
        sqlx::query_as(
            "SELECT u.* FROM chat_participants p JOIN chat_users u ON u.id = p.chat_user_id \
             WHERE p.chat_id = ? ORDER BY u.id",
        )
        .bind(chat_id)
        .fetch_all(&self.pool)
        .await
    }

    /// Закрыть чат: корневой — вместе с нитями и своей сессией, нить — одну.
    pub async fn close_chat(&self, chat_id: i64) -> Result<(), sqlx::Error> {
        // У корневого чата `root_id` — он сам, у нити — чужой.
        sqlx::query("UPDATE chats SET state = 'CLOSED' WHERE id = ? OR root_id = ?")
            .bind(chat_id)
            .bind(chat_id)
            .execute(&self.pool)
            .await?;
        sqlx::query(
            "UPDATE sessions SET closed_at = CURRENT_TIMESTAMP \
             WHERE chat_id = ? AND closed_at IS NULL",
        )
        .bind(chat_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

pub(super) async fn add_participant(
    db: impl sqlx::SqliteExecutor<'_>,
    chat_id: i64,
    user_id: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT OR IGNORE INTO chat_participants (chat_id, chat_user_id) VALUES (?, ?)")
        .bind(chat_id)
        .bind(user_id)
        .execute(db)
        .await?;
    Ok(())
}
