use super::*;

/// Идущие прогоны агентов (`agent_runs`): отметку ставит и снимает рантайм,
/// веб по ней показывает, кто сейчас работает в чате.
impl TraceStore {
    pub async fn start_agent_run(&self, chat_id: i64, user_id: i64) -> Result<i64, sqlx::Error> {
        let result = sqlx::query("INSERT INTO agent_runs (chat_id, user_id) VALUES (?, ?)")
            .bind(chat_id)
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(result.last_insert_rowid())
    }

    pub async fn finish_agent_run(&self, id: i64) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM agent_runs WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Снять отметки прошлого процесса: на старте прогонов ещё нет. Рантаймов
    /// два, каждый снимает свои: суперадмин — в закрытых чатах (`private`).
    pub async fn clear_agent_runs(&self, private: bool) -> Result<(), sqlx::Error> {
        sqlx::query(&format!(
            "DELETE FROM agent_runs WHERE (chat_id IN ({PRIVATE_CHATS})) = ?"
        ))
        .bind(private)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Идущие прогоны: (чат, пользователь агента), по порядку начала.
    pub async fn active_agent_runs(&self) -> Result<Vec<(i64, i64)>, sqlx::Error> {
        sqlx::query_as("SELECT chat_id, user_id FROM agent_runs ORDER BY id")
            .fetch_all(&self.pool)
            .await
    }
}
