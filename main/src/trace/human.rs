//! # Human-in-the-loop — через чат
//!
//! Вызов `ask_human` (или `[ASK_HUMAN]` в текстовом режиме) → `human_requests`
//! (pending) + задача `waiting_human`, а текст вопроса публикуется в чат
//! сообщением с `origin='agent'` (к запросу привязаны `chat_id`,
//! `question_message_id`, `agent_name`). Ответ — обычное сообщение с
//! `parent_id` на сообщение-вопрос от любого участника: рантайм в `route`
//! находит pending-запрос по `question_message_id` (тот же чат), закрывает его
//! (`answered`, задача `answered`) и запускает продолжение того же агента новой
//! задачей (без восстановления истории; контекст — чат). Ход работы: после
//! каждой команды в чат публикуется сообщение — команда в `body`, обрезанный
//! вывод (`truncate_output`) в `hidden` (в LLM не входит), `origin='agent'`;
//! текст модели между вызовами (пояснение) — отдельным сообщением. Отдельных
//! HTTP-роутов для human-запросов нет.
//!
//! Удаление данных (`confirmations`) ждёт согласия тем же вопросом, но
//! выполняет его рантайм по точному «да», а не модель (`runtime/settings_chat.rs`).
//!
//! # Ключи и пароли — через защищённое поле
//!
//! Вызову нужен ключ или пароль — вопрос тот же, но ждёт он значения
//! (`secret_requests`): под ним страница показывает защищённое поле, и `POST
//! /messages/:id/secret {value}` кладёт значение сюда, а в чат ответом пишет `***`.
//! Рантайм забирает значение вместе с этим ответом (`take_secret`) и выполняет вызов
//! сам: ни в сообщения, ни в трассу, ни к модели оно не попадает. Любой другой ответ
//! — поле закрыли без значения, и вызов не выполняется.

use super::*;
use serde_json::Value;
use uuid::Uuid;

impl TraceStore {
    pub async fn create_human_request(
        &self,
        task_id: &str,
        question: &str,
    ) -> Result<String, sqlx::Error> {
        let id = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO human_requests (id, task_id, question, status) VALUES (?, ?, ?, 'pending')")
            .bind(&id)
            .bind(task_id)
            .bind(question)
            .execute(&self.pool)
            .await?;
        Ok(id)
    }

    /// Привязать запрос к сообщению вопроса в чате: ответом считается
    /// «ответ на это сообщение» (`parent_id`), продолжение выполняет агент
    /// `agent_name`.
    pub async fn link_human_request_chat(
        &self,
        id: &str,
        chat_id: i64,
        question_message_id: i64,
        agent_name: &str,
    ) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            "UPDATE human_requests SET chat_id = ?, question_message_id = ?, agent_name = ? WHERE id = ?",
        )
        .bind(chat_id)
        .bind(question_message_id)
        .bind(agent_name)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Запомнить вызов инструмента, который ждёт согласия по этому запросу.
    pub async fn await_confirmation(&self, id: &str, call: &Value) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO confirmations (request_id, tool_call) VALUES (?, ?)")
            .bind(id)
            .bind(call.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Вызову по этому запросу нужно не «да», а значение из защищённого поля.
    pub async fn await_secret(&self, id: &str) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO secret_requests (request_id) VALUES (?)")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Сообщения-вопросы, под которыми открыто защищённое поле.
    pub async fn questions_for_secret(&self) -> Result<Vec<i64>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT h.question_message_id FROM human_requests h \
             JOIN secret_requests s ON s.request_id = h.id \
             WHERE h.status = 'pending' AND s.value IS NULL AND h.question_message_id IS NOT NULL",
        )
        .fetch_all(&self.pool)
        .await
    }

    /// Положить значение под вопрос `question_message_id`. Вопрос закрыт, значение
    /// уже дано или его не просили — false.
    pub async fn give_secret(
        &self,
        question_message_id: i64,
        value: &str,
    ) -> Result<bool, sqlx::Error> {
        let given = sqlx::query(
            "UPDATE secret_requests SET value = ? WHERE value IS NULL AND request_id IN ( \
                 SELECT id FROM human_requests \
                 WHERE question_message_id = ? AND status = 'pending')",
        )
        .bind(value)
        .bind(question_message_id)
        .execute(&self.pool)
        .await?;
        Ok(given.rows_affected() > 0)
    }

    /// Забрать значение: в БД его больше нет. Внешний None — значения вызов не ждал,
    /// внутренний — поле закрыли без него.
    pub async fn take_secret(&self, id: &str) -> Result<Option<Option<String>>, sqlx::Error> {
        sqlx::query_scalar("DELETE FROM secret_requests WHERE request_id = ? RETURNING value")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Вызов, который ждёт согласия по запросу; None — обычный вопрос.
    pub async fn confirmation(&self, id: &str) -> Result<Option<Value>, sqlx::Error> {
        let call: Option<String> =
            sqlx::query_scalar("SELECT tool_call FROM confirmations WHERE request_id = ?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        call.map(|call| serde_json::from_str(&call))
            .transpose()
            .map_err(|e| sqlx::Error::Decode(e.into()))
    }

    /// Pending-запрос, привязанный к сообщению-вопросу: по нему чат находит,
    /// что ответное сообщение — ответ агенту, а не новое задание.
    pub async fn pending_for_question_message(
        &self,
        question_message_id: i64,
    ) -> Result<Option<HumanRequest>, sqlx::Error> {
        sqlx::query_as(
            "SELECT id, task_id, question, agent_name, chat_id FROM human_requests \
             WHERE question_message_id = ? AND status = 'pending' AND chat_id IS NOT NULL",
        )
        .bind(question_message_id)
        .fetch_optional(&self.pool)
        .await
    }

    /// Открытые вопросы агентов: (чат, сообщение-вопрос).
    pub async fn pending_questions(&self) -> Result<Vec<(i64, i64)>, sqlx::Error> {
        sqlx::query_as(
            "SELECT chat_id, question_message_id FROM human_requests \
             WHERE status = 'pending' AND chat_id IS NOT NULL AND question_message_id IS NOT NULL",
        )
        .fetch_all(&self.pool)
        .await
    }

    pub async fn answer_human_request(&self, id: &str, answer: &str) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("UPDATE human_requests SET answer = ?, status = 'answered', answered_at = CURRENT_TIMESTAMP WHERE id = ? AND status = 'pending'")
            .bind(answer)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
