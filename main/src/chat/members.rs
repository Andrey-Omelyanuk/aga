//! # Участники чата — кому он виден в списке
//!
//! Участники есть у корневого чата (`chat_members`), нити делят их с ним: автор,
//! позванные и те, кто в нём писал. Список чатов у каждого — только его чаты;
//! читать чужой по ссылке это не мешает (`access::can_read`), а писать без
//! приглашения может только админ (`access::read_only`).
//!
//! Зовут кнопкой (`invite`) или `@именем` в сообщении — в обоих случаях только
//! тех, кто в команде проекта, и бота-админа, а в чат проекта настроек — админов
//! (`callable`). `@имя` остальных остаётся обычным текстом: сначала человека
//! добавляют в команду. `@team` человека зовёт всех людей из `callable`, но не
//! ботов (`commands.rs`). Зовёт сама запись сообщения (`join_by_message`), а не
//! хендлер: пишут и сервер, и рантайм, а агент отвечает, только если его
//! пользователь уже в чате.
//!
//! Вышедший и убранный перестаёт быть участником, пока его не позовут снова;
//! вместе с этим пропадает и закрепление: оно личное и хранится в той же строке.

use std::collections::HashSet;

use sqlx::SqliteConnection;

use super::*;

impl ChatStore {
    /// Чаты прежней версии: участники — автор и все, кто в чате писал. У нового
    /// чата автор — участник с создания, поэтому пустых среди новых нет.
    pub(super) async fn adopt_members(&self) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO chat_members (chat_id, user_id) \
             SELECT id, created_by_id FROM chats \
             WHERE id = root_id AND id NOT IN (SELECT chat_id FROM chat_members) \
             UNION \
             SELECT c.root_id, m.author_id FROM messages m \
             JOIN chats c ON c.id = m.chat_id \
             JOIN chat_users u ON u.id = m.author_id \
             WHERE c.root_id NOT IN (SELECT chat_id FROM chat_members)",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn is_member(&self, chat_id: i64, user_id: i64) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM chat_members m JOIN chats c ON c.root_id = m.chat_id \
             WHERE c.id = ? AND m.user_id = ?)",
        )
        .bind(chat_id)
        .bind(user_id)
        .fetch_one(&self.pool)
        .await
    }

    pub async fn list_members(&self, root_id: i64) -> Result<Vec<ChatUser>, sqlx::Error> {
        sqlx::query_as(
            "SELECT u.* FROM chat_members m JOIN chat_users u ON u.id = m.user_id \
             WHERE m.chat_id = ? ORDER BY u.id",
        )
        .bind(root_id)
        .fetch_all(&self.pool)
        .await
    }

    /// Добавить участника чата (или чата, которому принадлежит нить), если его ещё
    /// нет, — без приглашения: за дежурного и бота-админа их никто не зовёт.
    pub async fn ensure_member(&self, chat_id: i64, user_id: i64) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT OR IGNORE INTO chat_members (chat_id, user_id) \
             SELECT root_id, ? FROM chats WHERE id = ?",
        )
        .bind(user_id)
        .bind(chat_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Кого ещё можно позвать в чат: в нём их пока нет.
    pub async fn invitable(&self, chat: &Chat) -> Result<Vec<ChatUser>, sqlx::Error> {
        // Второе соединение берём, отпустив первое: иначе страницы, перечитанные
        // разом по событию, заняли бы весь пул и ждали бы друг друга.
        let members = self.list_members(chat.root_id).await?;
        let mut people = callable(&mut *self.pool.acquire().await?, chat).await?;
        people.retain(|p| members.iter().all(|m| m.id != p.id));
        Ok(people)
    }

    /// Позвать в чат; false — позвать его нельзя.
    pub async fn invite(&self, chat: &Chat, user_id: i64) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let people = callable(&mut tx, chat).await?;
        if people.iter().all(|p| p.id != user_id) {
            return Ok(false);
        }
        add_invited(&mut tx, chat.root_id, user_id).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Вывести из чата: сам вышел или его убрали.
    pub async fn remove_member(&self, root_id: i64, user_id: i64) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM chat_members WHERE chat_id = ? AND user_id = ?")
            .bind(root_id)
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Закрепить чат у себя или открепить; false — его в списке пользователя нет.
    pub async fn set_pinned(
        &self,
        root_id: i64,
        user_id: i64,
        pinned: bool,
    ) -> Result<bool, sqlx::Error> {
        let set =
            sqlx::query("UPDATE chat_members SET pinned = ? WHERE chat_id = ? AND user_id = ?")
                .bind(pinned)
                .bind(root_id)
                .bind(user_id)
                .execute(&self.pool)
                .await?;
        Ok(set.rows_affected() > 0)
    }

    /// Чаты, которые пользователь закрепил.
    pub async fn pinned_chats(&self, user_id: i64) -> Result<HashSet<i64>, sqlx::Error> {
        let pinned: Vec<i64> =
            sqlx::query_scalar("SELECT chat_id FROM chat_members WHERE user_id = ? AND pinned")
                .bind(user_id)
                .fetch_all(&self.pool)
                .await?;
        Ok(pinned.into_iter().collect())
    }
}

/// Кого вообще зовут в чат: активных членов команд его проекта, людей и ботов, и
/// бота-админа — он в командах не состоит; в закрытый — активных суперпользователей.
async fn callable(db: &mut SqliteConnection, chat: &Chat) -> Result<Vec<ChatUser>, sqlx::Error> {
    if chat.is_private {
        return sqlx::query_as(
            "SELECT * FROM chat_users WHERE is_super_user AND active AND kind = ? ORDER BY id",
        )
        .bind(USER_HUMAN)
        .fetch_all(db)
        .await;
    }
    sqlx::query_as(
        "SELECT * FROM chat_users WHERE active AND id IN ( \
             SELECT m.user_id FROM project_teams t JOIN team_members m ON m.team_id = t.team_id \
             WHERE t.project_id = ? \
             UNION SELECT a.user_id FROM superadmin s JOIN agents a ON a.id = s.agent_id) \
         ORDER BY id",
    )
    .bind(chat.project_id)
    .fetch_all(db)
    .await
}

/// Сообщение записано: его автор-человек — участник (админ пишет и без
/// приглашения), а `@имена` в нём зовут. Агента сюда не добавляем: убранного из
/// чата вернул бы следующий же шаг его работы.
pub(super) async fn join_by_message(
    db: &mut SqliteConnection,
    chat: &Chat,
    author_id: i64,
    message: &NewMessage<'_>,
) -> Result<(), sqlx::Error> {
    if message.tool_call.is_some() {
        return Ok(());
    }
    // Копию из нити в родителя отправляет не её автор.
    if !message.by_agent && message.thread_of_id.is_none() {
        add_member(db, chat.root_id, author_id).await?;
    }
    let names = mentioned_names(&addressed_text(message.title, message.body));
    if names.is_empty() {
        return Ok(());
    }
    let people = callable(db, chat).await?;
    for name in names {
        if is_common_address(&name) {
            if is_team(&name) && !message.by_agent {
                for person in people.iter().filter(|p| p.kind != USER_BOT) {
                    add_invited(db, chat.root_id, person.id).await?;
                }
            }
            continue;
        }
        if let Some(user) = crate::names::pick(people.iter().collect(), &name, |u| &u.name) {
            add_invited(db, chat.root_id, user.id).await?;
        }
    }
    Ok(())
}

/// Добавить участника; true — его не было.
pub(super) async fn add_member(
    db: &mut SqliteConnection,
    root_id: i64,
    user_id: i64,
) -> Result<bool, sqlx::Error> {
    let added = sqlx::query("INSERT OR IGNORE INTO chat_members (chat_id, user_id) VALUES (?, ?)")
        .bind(root_id)
        .bind(user_id)
        .execute(db)
        .await?;
    Ok(added.rows_affected() > 0)
}

/// Добавить позванного: чат для него непрочитан, даже если он открывал его раньше
/// по ссылке, — иначе приглашения он бы не заметил.
async fn add_invited(
    db: &mut SqliteConnection,
    root_id: i64,
    user_id: i64,
) -> Result<(), sqlx::Error> {
    if add_member(db, root_id, user_id).await? {
        sqlx::query("DELETE FROM chat_reads WHERE chat_id = ? AND user_id = ?")
            .bind(root_id)
            .bind(user_id)
            .execute(db)
            .await?;
    }
    Ok(())
}
