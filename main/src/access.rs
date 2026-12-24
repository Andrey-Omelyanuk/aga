//! Права пользователя: кто пишет в чат и в проект. Общие для
//! HTTP-сервера (хендлеры) и агент-рантайма: агент наследует права своего
//! пользователя — отвечает только туда, куда тот может писать.
//!
//! Видимость открытая — читать любой чат может любой участник; права
//! ограничивают только запись и правку.
//!
//! # Видимость открытая, запись — по правам
//!
//! «все участники видят все проекты и сессии» — `list_chats_for_user` не
//! фильтрует по участнику, `can_read` всегда true. Писать (сообщение, нить,
//! отправка в родителя, шаринг): деактивированный пользователь —
//! никуда (и суперпользователь тоже); суперпользователь — всюду; закрытый чат —
//! никто; чат проекта (сессия и её нити) — член любой из команд проекта, участники
//! чата там не важны.
//! Чатов без проекта нет. Деактивированный не заводит и чатов, сессий, не
//! закрывает их (`ActiveUser`, 403). Тем же `access::can_write` рантайм
//! решает, отвечать ли агенту за пользователя.
//!
//! # Бот отвечает только членам своих команд
//!
//! У проекта может быть несколько команд, и чужих ботов в его чате можно
//! позвать по имени. Бот (`kind='bot'`) отвечает, только если состоит с автором
//! сообщения в одной команде (`agent_answers`) — исключений нет ни для админа,
//! ни для ботов других команд, ни для ответа на вопрос бота. Агента человека
//! это не касается: он отвечает всем, кто пишет в чат.

use crate::chat::{ChatStore, USER_BOT};
use crate::platform::{AgentDef, PlatformStore};

/// Может ли пользователь писать в чат.
/// - Деактивированный — никуда (и его агент молчит: наследует права).
/// - Чат замороженного проекта — никто, даже суперпользователь.
/// - Суперпользователь (глобальный админ, аноним без SSO) — в любой чат.
/// - Закрытый чат — никто, кроме суперпользователя.
/// - Чат проекта (сессия и её нити) — член любой из команд проекта;
///   участники чата здесь не важны: команды решают, кто в проекте работает.
pub async fn can_write(
    chat: &ChatStore,
    platform: &PlatformStore,
    chat_id: i64,
    user_id: i64,
) -> bool {
    if !chat.is_active(user_id).await.unwrap_or(false) {
        return false;
    }
    // Чаты замороженного проекта только читают — даже глобальный админ.
    if let Ok(Some(project_id)) = chat.project_id_for_chat(chat_id).await {
        if platform.project_frozen(project_id).await.unwrap_or(false) {
            return false;
        }
    }
    if chat.is_super_user(user_id).await.unwrap_or(false) {
        return true;
    }
    let is_open = chat
        .get_chat(chat_id)
        .await
        .ok()
        .flatten()
        .map(|c| c.state == "OPEN")
        .unwrap_or(false);
    if !is_open {
        return false;
    }
    match chat.project_id_for_chat(chat_id).await {
        Ok(Some(project_id)) => in_project_team(platform, project_id, user_id).await,
        _ => false,
    }
}

/// Ответит ли агент в чате, если его пользователя там спросит `asker`: он
/// включён, наследует право пользователя писать в чат, а бот — ещё и состоит с
/// `asker` в одной команде.
pub async fn agent_answers(
    chat: &ChatStore,
    platform: &PlatformStore,
    chat_id: i64,
    agent: &AgentDef,
    asker: i64,
) -> bool {
    agent.enabled
        && can_write(chat, platform, chat_id, agent.user_id).await
        && serves(chat, platform, agent.user_id, asker).await
}

/// Отвечает ли агент пользователя `user_id` автору `asker`: бот — только членам
/// своих команд, агент человека — всем.
async fn serves(chat: &ChatStore, platform: &PlatformStore, user_id: i64, asker: i64) -> bool {
    match chat.get_user(user_id).await {
        Ok(Some(user)) if user.kind == USER_BOT => {
            platform.share_team(user_id, asker).await.unwrap_or(false)
        }
        Ok(Some(_)) => true,
        _ => false,
    }
}

/// Пишет ли пользователь в сам проект — файлы, git, переменные: активен и член
/// одной из команд проекта (или суперпользователь). Заморозку здесь не проверяем:
/// хендлеры отвечают на неё отдельно, с причиной.
pub async fn can_write_project(
    chat: &ChatStore,
    platform: &PlatformStore,
    project_id: i64,
    user_id: i64,
) -> bool {
    if !chat.is_active(user_id).await.unwrap_or(false) {
        return false;
    }
    chat.is_super_user(user_id).await.unwrap_or(false)
        || in_project_team(platform, project_id, user_id).await
}

/// Член ли пользователь хотя бы одной команды проекта.
pub async fn in_project_team(platform: &PlatformStore, project_id: i64, user_id: i64) -> bool {
    platform
        .in_project_team(project_id, user_id)
        .await
        .unwrap_or(false)
}
