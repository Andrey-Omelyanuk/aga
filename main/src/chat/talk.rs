//! # Режим «Общение»: дежурный отвечает голосом
//!
//! Человек включает режим у поля ввода, и его сообщения приходят с признаком
//! `NewMessage::talk` (`talk_messages`) — неважно, надиктованы они или набраны.
//! Ответ дежурного на такое сообщение несёт список слушателей
//! (`narrated_replies`, `Message::heard_by`): кто спросил из режима, тому и слышна
//! запись, остальные видят только текст. Кого слушателем считать, решает рантайм
//! (`runtime/job.rs`), озвучивает HTTP-сервер по запросу слушателя
//! (`server/narration.rs`): текст появляется сразу и записи не ждёт.
//!
//! Среди файлов чата записи нет: адреса у неё нет, агент её не видит. Лежит она по
//! ключу, который складывается из id сообщения.

use std::collections::HashMap;

use super::*;

impl ChatStore {
    /// Кто из авторов сообщений `messages` писал из режима.
    pub async fn talk_askers(&self, messages: &[i64]) -> Result<Vec<i64>, sqlx::Error> {
        let mut askers = Vec::new();
        for message in messages {
            let asker: Option<i64> = sqlx::query_scalar(
                "SELECT m.author_id FROM talk_messages t JOIN messages m ON m.id = t.message_id \
                 WHERE m.id = ?",
            )
            .bind(message)
            .fetch_optional(&self.pool)
            .await?;
            askers.extend(asker.filter(|a| !askers.contains(a)));
        }
        Ok(askers)
    }

    /// Ключ записи голоса у сообщения-ответа в хранилище байтов.
    pub async fn voice_key(&self, message: &Message) -> Result<Option<String>, sqlx::Error> {
        let Some(chat) = self.get_chat(message.chat_id).await? else {
            return Ok(None);
        };
        let area = self.area_secret(FileArea::Chat(chat.root_id)).await?;
        Ok(Some(format!("{area}/voice-{}", message.id)))
    }

    pub(super) async fn message_listeners(&self, message: i64) -> Result<Vec<i64>, sqlx::Error> {
        let rows = self.listeners("message_id = ?", message).await?;
        Ok(rows.into_iter().map(|(_, user)| user).collect())
    }

    /// Слушатели ответов чата — по сообщениям.
    pub(super) async fn listeners_in_chat(
        &self,
        chat_id: i64,
    ) -> Result<HashMap<i64, Vec<i64>>, sqlx::Error> {
        let of_chat = "message_id IN (SELECT id FROM messages WHERE chat_id = ?)";
        let mut listeners: HashMap<i64, Vec<i64>> = HashMap::new();
        for (message, user) in self.listeners(of_chat, chat_id).await? {
            listeners.entry(message).or_default().push(user);
        }
        Ok(listeners)
    }

    async fn listeners(&self, filter: &str, id: i64) -> Result<Vec<(i64, i64)>, sqlx::Error> {
        sqlx::query_as(&format!(
            "SELECT message_id, user_id FROM narrated_replies WHERE {filter} ORDER BY user_id"
        ))
        .bind(id)
        .fetch_all(&self.pool)
        .await
    }
}

/// Записать признаки режима у нового сообщения `id` — вместе с ним: рантайм берётся
/// за него по событию сразу.
pub(super) async fn remember_talk(
    db: &mut sqlx::SqliteConnection,
    id: i64,
    message: &NewMessage<'_>,
) -> Result<(), sqlx::Error> {
    if message.talk {
        sqlx::query("INSERT INTO talk_messages (message_id) VALUES (?)")
            .bind(id)
            .execute(&mut *db)
            .await?;
    }
    for user in message.heard_by {
        sqlx::query("INSERT INTO narrated_replies (message_id, user_id) VALUES (?, ?)")
            .bind(id)
            .bind(user)
            .execute(&mut *db)
            .await?;
    }
    Ok(())
}
