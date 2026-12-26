use super::*;
use uuid::Uuid;

impl TraceStore {
    pub async fn create_task(&self, task_id: &str, role: &str) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO tasks (id, role, status) VALUES (?, ?, 'running')")
            .bind(task_id)
            .bind(role)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn add_entry(
        &self,
        task_id: &str,
        step: i32,
        entry_type: &str,
        content: &str,
        metadata: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO trace_entries (id, task_id, step, entry_type, content, metadata) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(task_id)
        .bind(step)
        .bind(entry_type)
        .bind(content)
        .bind(metadata)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Прибавить токены ответа LLM к задаче.
    pub async fn add_task_usage(
        &self,
        task_id: &str,
        prompt_tokens: i64,
        completion_tokens: i64,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE tasks SET prompt_tokens = prompt_tokens + ?, completion_tokens = completion_tokens + ? WHERE id = ?",
        )
        .bind(prompt_tokens)
        .bind(completion_tokens)
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Записать, в каком чате идёт задача, — до её начала: трасса появляется
    /// с первым шагом, и чужой закрытый чат выдала бы она.
    pub async fn link_task_chat(&self, task_id: &str, chat_id: i64) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO task_chats (task_id, chat_id) VALUES (?, ?)")
            .bind(task_id)
            .bind(chat_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Чат задачи; None — задача старше записи о чатах.
    pub async fn task_chat(&self, task_id: &str) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar("SELECT chat_id FROM task_chats WHERE task_id = ?")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Задачи, оставшиеся `running` после падения/рестарта рантайма, —
    /// `interrupted`. Рантаймов два: задачи закрытых чатов (`private`) исполняет
    /// суперадмин, остальные — `aga agent`; каждый прерывает только свои.
    /// Возвращает число таких задач. Ждущие ответа человека не трогаются.
    pub async fn interrupt_running_tasks(&self, private: bool) -> Result<u64, sqlx::Error> {
        let result = sqlx::query(&format!(
            "UPDATE tasks SET status = 'interrupted', completed_at = CURRENT_TIMESTAMP \
             WHERE status = 'running' AND (id IN ( \
                 SELECT task_id FROM task_chats WHERE chat_id IN ({PRIVATE_CHATS}))) = ?"
        ))
        .bind(private)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }

    /// Статусы всех задач по порядку создания (тесты).
    #[cfg(test)]
    pub async fn task_statuses(&self) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar("SELECT status FROM tasks ORDER BY rowid")
            .fetch_all(&self.pool)
            .await
    }

    pub async fn complete_task(&self, task_id: &str, status: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE tasks SET status = ?, completed_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(status)
            .bind(task_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Задача остановлена на вопросе человеку: ждёт ответ в чате (не «running»,
    /// иначе досрочный выход из цикла оставлял бы её запущенной навсегда).
    pub async fn wait_human_task(&self, task_id: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE tasks SET status = 'waiting_human' WHERE id = ?")
            .bind(task_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn get_trace(&self, task_id: &str) -> Result<Option<TaskTrace>, sqlx::Error> {
        let task: Option<TaskTrace> = sqlx::query_as(
            "SELECT id AS task_id, role, status, prompt_tokens, completion_tokens \
             FROM tasks WHERE id = ?",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(mut task) = task else {
            return Ok(None);
        };
        task.entries = sqlx::query_as(
            "SELECT id, task_id, step, entry_type, content, metadata, created_at \
             FROM trace_entries WHERE task_id = ? ORDER BY step",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(Some(task))
    }
}
