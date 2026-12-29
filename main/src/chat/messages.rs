//! # Нити — дочерние чаты от сообщения
//!
//! `start_thread` создаёт чат-нить с `start_message_id` (сообщение, от которого
//! началась нить) и первым сообщением с `title` — заголовком нити (у самого
//! чата-нити `title` не хранится). От одного сообщения можно начать сколько
//! угодно нитей. `list_chats` отдаёт только корневые чаты (нити в
//! список не попадают — они свёрнуты у сообщения в родителе); деталь `GET
//! /chats/:id` несёт `threads` рекурсивно
//! (`chat`+`messages`+`participants`+`threads`). `post_to_parent` кладёт в
//! родительский чат копию сообщения нити со ссылкой `thread_of_id` на
//! сообщение-источник; оригинал остаётся в нити. Первое сообщение нити отвечает
//! на источник (`parent_id`). Нить можно начать от любого сообщения внутри
//! другой нити; глубина — до `AGA_MAX_THREAD_DEPTH` уровней (по умолчанию 10,
//! `chat::max_chat_level`), в одной нити — не больше `AGA_MAX_THREAD_MESSAGES`
//! сообщений (по умолчанию 100, включая шаги работы; сверх — отказ, HTTP 400;
//! `chat::max_thread_messages`). Env читается один раз при старте процесса;
//! пусто/неверно/≤0 — дефолт; задаётся и ядру, и агент-рантайму (`.env`
//! → configmap `aga-env` стенда). Корневые чаты не ограничены. Это
//! предохранитель от бесконечных переписок участников (в том числе агентов).

use std::collections::HashMap;

use super::files::{attach_uploads, copy_files};
use super::members::join_by_message;
use super::*;

impl ChatStore {
    /// Отправить сообщение: обычное, ответ, шаг агента. Чат в архиве или заморожен,
    /// его нет, нить заполнена или нет загруженного файла — None. Сообщение, его
    /// файлы и те, кого оно позвало в чат, появляются вместе: по событию или
    /// догрузке рантайм запускает агента сразу, и того, что пришло позже, он уже не
    /// увидел бы.
    pub async fn send_message(
        &self,
        chat_id: i64,
        author_id: i64,
        message: impl Into<NewMessage<'_>>,
    ) -> Result<Option<Message>, sqlx::Error> {
        let message = message.into();
        let Some(chat) = self.get_chat(chat_id).await? else {
            return Ok(None);
        };
        if chat.state != "OPEN" || chat.frozen || self.thread_full(&chat).await? {
            return Ok(None);
        }
        let mut tx = self.pool.begin().await?;
        let id = insert(&mut tx, chat_id, author_id, &message).await?;
        let (uploads, voices) = (message.uploads, message.voices);
        if !attach_uploads(&mut tx, chat.root_id, id, author_id, uploads, voices).await? {
            return Ok(None);
        }
        if let Some(original) = message.files_of {
            copy_files(&mut tx, chat.root_id, original, id).await?;
        }
        join_by_message(&mut tx, &chat, author_id, &message).await?;
        tx.commit().await?;
        self.touch(&chat).await?;
        if message.tool_call.is_none() {
            self.title_from_message(&chat, message.body).await?;
        }
        self.get_message(id).await
    }

    /// Нить заполнена (`max_thread_messages()`) — новые сообщения не принимаются.
    /// Корневые чаты не ограничены.
    async fn thread_full(&self, chat: &Chat) -> Result<bool, sqlx::Error> {
        if chat.level == 0 {
            return Ok(false);
        }
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE chat_id = ?")
            .bind(chat.id)
            .fetch_one(&self.pool)
            .await?;
        Ok(count >= max_thread_messages())
    }

    pub async fn get_message(&self, id: i64) -> Result<Option<Message>, sqlx::Error> {
        let message: Option<Message> = sqlx::query_as("SELECT * FROM messages WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        let Some(mut message) = message else {
            return Ok(None);
        };
        message.files = self.message_files(id).await?;
        Ok(Some(message))
    }

    /// Наибольший id сообщения во всех чатах (0 — сообщений нет). Агент-рантайм
    /// берёт его отметкой старта: всё, что новее, он ещё не обработал.
    pub async fn max_message_id(&self) -> Result<i64, sqlx::Error> {
        sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) AS id FROM messages")
            .fetch_one(&self.pool)
            .await
    }

    /// Сколько сообщений агентов (`origin='agent'`, без шагов) идут подряд в
    /// чате, заканчивая `up_to` включительно, — до первой реплики человека.
    /// Считает не больше `cap` (дальше рантайму не интересно).
    pub async fn agent_streak(
        &self,
        chat_id: i64,
        up_to: i64,
        cap: i64,
    ) -> Result<i64, sqlx::Error> {
        let origins: Vec<String> = sqlx::query_scalar(
            "SELECT origin FROM messages WHERE chat_id = ? AND id <= ? AND kind != ? ORDER BY id DESC LIMIT ?",
        )
        .bind(chat_id)
        .bind(up_to)
        .bind(KIND_STEP)
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        Ok(origins.iter().take_while(|o| *o == "agent").count() as i64)
    }

    /// Реплика чата прямо перед сообщением `before` (шаги не в счёт).
    pub async fn previous_message(
        &self,
        chat_id: i64,
        before: i64,
    ) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT id FROM messages WHERE chat_id = ? AND id < ? AND kind != ? \
             ORDER BY id DESC LIMIT 1",
        )
        .bind(chat_id)
        .bind(before)
        .bind(KIND_STEP)
        .fetch_optional(&self.pool)
        .await
    }

    /// Запомнить, по какому сообщению агент написал это: до публикации события —
    /// по нему другой агент сразу берётся за просьбу.
    pub async fn set_trigger(&self, message_id: i64, trigger_id: i64) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT OR IGNORE INTO message_triggers (message_id, trigger_id) VALUES (?, ?)",
        )
        .bind(message_id)
        .bind(trigger_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Сообщение человека, с которого началась просьба `message_id`: своё он
    /// написал сам, а от агента цепочка идёт к сообщению, на которое тот отвечал.
    /// Записи о нём нет (файл со станции) — к предыдущей реплике, из начала нити —
    /// к сообщению, от которого она начата. Человека в цепочке нет — None.
    pub async fn request_of(&self, message_id: i64) -> Result<Option<Message>, sqlx::Error> {
        let mut id = message_id;
        while let Some(message) = self.get_message(id).await? {
            let trigger: Option<i64> =
                sqlx::query_scalar("SELECT trigger_id FROM message_triggers WHERE message_id = ?")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?;
            let author = self.get_user(message.author_id).await?;
            let by_person = author.is_some_and(|u| u.kind != USER_BOT);
            if trigger.is_none() && message.origin == "user" && by_person {
                return Ok(Some(message));
            }
            let mut before = trigger;
            if before.is_none() {
                before = self.previous_message(message.chat_id, id).await?;
            }
            if before.is_none() {
                let chat = self.get_chat(message.chat_id).await?;
                before = chat.and_then(|c| c.start_message_id);
            }
            // Сообщение отвечает только на более раннее: цепочка конечна.
            match before.filter(|b| *b < id) {
                Some(before) => id = before,
                None => break,
            }
        }
        Ok(None)
    }

    /// id сообщений новее `after` по возрастанию (не больше `limit`): догрузка
    /// событий, пропущенных агент-рантаймом, пока он был отключён от Centrifugo.
    pub async fn message_ids_after(&self, after: i64, limit: i64) -> Result<Vec<i64>, sqlx::Error> {
        sqlx::query_scalar("SELECT id FROM messages WHERE id > ? ORDER BY id LIMIT ?")
            .bind(after)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
    }

    pub async fn list_messages(&self, chat_id: i64) -> Result<Vec<Message>, sqlx::Error> {
        let mut messages: Vec<Message> =
            sqlx::query_as("SELECT * FROM messages WHERE chat_id = ? ORDER BY created_at, id")
                .bind(chat_id)
                .fetch_all(&self.pool)
                .await?;
        let mut files: HashMap<i64, Vec<FileEntry>> = HashMap::new();
        for file in self.files_in_chat(chat_id).await? {
            if let Some(message) = file.message_id {
                files.entry(message).or_default().push(file);
            }
        }
        for message in &mut messages {
            message.files = files.remove(&message.id).unwrap_or_default();
        }
        Ok(messages)
    }

    /// Начать нить от сообщения: дочерний чат с привязкой к сообщению
    /// (`start_message_id`) и первым сообщением, несущим заголовок нити.
    /// Заголовок у самого чата-нити не хранится — у нити он один, на первом
    /// сообщении. От одного сообщения можно начать сколько угодно нитей.
    /// Первое сообщение нити отвечает на сообщение-источник (`parent_id`).
    pub async fn start_thread(
        &self,
        message_id: i64,
        title: &str,
        body: &str,
        hidden: &str,
        author_id: i64,
    ) -> Result<Option<(Chat, Message)>, sqlx::Error> {
        let Some(origin) = self.get_message(message_id).await? else {
            return Ok(None);
        };
        let Some(parent) = self.get_chat(origin.chat_id).await? else {
            return Ok(None);
        };
        if parent.state != "OPEN" || parent.frozen || parent.level + 1 > max_chat_level() {
            return Ok(None);
        }

        let mut tx = self.pool.begin().await?;
        let thread_id = sqlx::query(
            "INSERT INTO chats (root_id, parent_id, level, start_message_id, created_by_id) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(parent.root_id)
        .bind(parent.id)
        .bind(parent.level + 1)
        .bind(message_id)
        .bind(author_id)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
        let first = NewMessage {
            body,
            hidden,
            title: Some(title),
            parent_id: Some(message_id),
            ..Default::default()
        };
        let first_id = insert(&mut tx, thread_id, author_id, &first).await?;
        join_by_message(&mut tx, &parent, author_id, &first).await?;
        tx.commit().await?;
        self.touch(&parent).await?;
        let thread = self.get_chat(thread_id).await?;
        let first = self.get_message(first_id).await?;
        Ok(thread.zip(first))
    }

    /// Отправить сообщение нити в родительский чат: оригинал остаётся в нити,
    /// а в ленте родителя появляется копия со ссылкой (`thread_of_id`) на
    /// сообщение, от которого нить началась. Автор копии — автор оригинала.
    pub async fn post_to_parent(
        &self,
        thread_message_id: i64,
    ) -> Result<Option<Message>, sqlx::Error> {
        let Some(original) = self.get_message(thread_message_id).await? else {
            return Ok(None);
        };
        let thread = self.get_chat(original.chat_id).await?;
        let Some((parent_id, origin_id)) = thread.and_then(|t| t.parent_id.zip(t.start_message_id))
        else {
            return Ok(None);
        };
        let copy = NewMessage {
            body: &original.body,
            hidden: &original.hidden,
            by_agent: original.origin == "agent",
            title: original.title.as_deref(),
            thread_of_id: Some(origin_id),
            files_of: Some(original.id),
            ..Default::default()
        };
        self.send_message(parent_id, original.author_id, copy).await
    }
}

/// Записать сообщение; возвращает его id.
async fn insert(
    db: &mut sqlx::SqliteConnection,
    chat_id: i64,
    author_id: i64,
    message: &NewMessage<'_>,
) -> Result<i64, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO messages (chat_id, parent_id, author_id, title, thread_of_id, body, hidden, \
         origin, kind, tool_call) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(chat_id)
    .bind(message.parent_id)
    .bind(author_id)
    .bind(message.title)
    .bind(message.thread_of_id)
    .bind(message.body)
    .bind(message.hidden)
    .bind(if message.by_agent { "agent" } else { "user" })
    .bind(message.tool_call.map_or(KIND_TEXT, |_| KIND_STEP))
    .bind(message.tool_call)
    .execute(db)
    .await?;
    Ok(result.last_insert_rowid())
}
