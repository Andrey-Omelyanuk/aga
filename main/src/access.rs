//! Права пользователя: кто пишет в чат и в проект. Общие для
//! HTTP-сервера (хендлеры) и агент-рантайма: агент наследует права своего
//! пользователя — отвечает только туда, куда тот может писать.
//!
//! Видимость открытая — читать любой чат может любой участник; права
//! ограничивают только запись и правку.
//!
//! # Видимость открытая, запись — по правам
//!
//! Все участники видят все проекты и сессии. Писать (сообщение, нить,
//! отправка в родителя): деактивированный пользователь — никуда (и
//! суперпользователь тоже); закрытый чат и чат замороженного проекта — никто;
//! остальные чаты — суперпользователь и член любой из команд проекта, участники
//! чата не важны.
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

/// Может ли пользователь писать в чат: чат открыт, его проект не заморожен, а
/// сам он может писать в проект. Закрытый и замороженный только читают — даже
/// суперпользователь; участники чата не важны.
pub async fn can_write(
    chat: &ChatStore,
    platform: &PlatformStore,
    chat_id: i64,
    user_id: i64,
) -> bool {
    let Ok(Some(target)) = chat.get_chat(chat_id).await else {
        return false;
    };
    let frozen = platform.project_frozen(target.project_id).await;
    target.state == "OPEN"
        && !frozen.unwrap_or(true)
        && can_write_project(chat, platform, target.project_id, user_id).await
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
