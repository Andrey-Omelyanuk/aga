use super::*;

/// Чат с проектом: проект знает только сессия корневого чата. Закрыты чаты проекта
/// настроек; чат без сессии остался от прежней версии, и пока сервер не перенёс его
/// туда (`settings_project.rs`), он тоже закрыт. Заморожен — пока его автора нет ни в
/// одной команде проекта: вернули — разморозился сам, хранить нечего. У проекта
/// настроек команд нет, а админу они не нужны: их чаты не замораживаются.
const SELECT_CHAT: &str = "SELECT c.*, s.project_id, \
     (s.project_id IS NULL OR s.project_id IN (SELECT project_id FROM cluster_project)) \
     AS is_private, \
     (EXISTS (SELECT 1 FROM project_teams t WHERE t.project_id = s.project_id) \
      AND NOT EXISTS (SELECT 1 FROM project_teams t \
                      JOIN team_members m ON m.team_id = t.team_id \
                      WHERE t.project_id = s.project_id AND m.user_id = s.owner_id) \
      AND NOT EXISTS (SELECT 1 FROM chat_users u \
                      WHERE u.id = s.owner_id AND u.is_super_user)) \
     AS frozen \
     FROM chats c LEFT JOIN sessions s ON s.chat_id = c.root_id";

impl ChatStore {
    pub async fn get_chat(&self, id: i64) -> Result<Option<Chat>, sqlx::Error> {
        sqlx::query_as(&format!("{SELECT_CHAT} WHERE c.id = ?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Корневые чаты пользователя: свои и те, куда его позвали. Нити (дочерние
    /// чаты) живут внутри родителя, свёрнутые у сообщения.
    pub async fn list_chats(&self, user_id: i64) -> Result<Vec<Chat>, sqlx::Error> {
        sqlx::query_as(&format!(
            "{SELECT_CHAT} WHERE c.id IN (SELECT chat_id FROM chat_members WHERE user_id = ?) \
             ORDER BY c.updated_at DESC"
        ))
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
    }

    /// Корневые чаты проекта, и архивные тоже: свежие — первыми.
    pub async fn project_chats(&self, project_id: i64) -> Result<Vec<Chat>, sqlx::Error> {
        sqlx::query_as(&format!(
            "{SELECT_CHAT} WHERE s.project_id = ? AND c.parent_id IS NULL \
             ORDER BY c.updated_at DESC"
        ))
        .bind(project_id)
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
}
