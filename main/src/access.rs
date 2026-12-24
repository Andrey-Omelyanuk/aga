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
//! никто; чат проекта (сессия и её нити) — член команды проекта, участники чата
//! там не важны; проект без команды (старая БД) — только суперпользователь.
//! Чатов без проекта нет. Деактивированный не заводит и чатов, сессий, не
//! закрывает их (`require_active`, 403). Тем же `access::can_write` рантайм
//! решает, отвечать ли агенту за пользователя.

use crate::chat::ChatStore;
use crate::platform::{AgentDef, PlatformStore};

/// Может ли пользователь писать в чат.
/// - Деактивированный — никуда (и его агент молчит: наследует права).
/// - Чат замороженного проекта — никто, даже суперпользователь.
/// - Суперпользователь (глобальный админ, аноним без SSO) — в любой чат.
/// - Закрытый чат — никто, кроме суперпользователя.
/// - Чат проекта (сессия и её нити) — член команды проекта;
///   участники чата здесь не важны: команда решает, кто в проекте работает.
///   Проект без команды (старая БД) — только суперпользователь.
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

/// Ответит ли агент в чате, если его пользователя там спросят: он включён и
/// наследует право пользователя писать в чат.
pub async fn agent_answers(
    chat: &ChatStore,
    platform: &PlatformStore,
    chat_id: i64,
    agent: &AgentDef,
) -> bool {
    agent.enabled && can_write(chat, platform, chat_id, agent.user_id).await
}

/// Пишет ли пользователь в сам проект — файлы, git, переменные: активен и член
/// команды проекта (или суперпользователь). Заморозку здесь не проверяем:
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

/// Член ли пользователь команды проекта.
pub async fn in_project_team(platform: &PlatformStore, project_id: i64, user_id: i64) -> bool {
    let Ok(Some(project)) = platform.get_project(project_id).await else {
        return false;
    };
    let Some(team_id) = project.team_id else {
        return false;
    };
    platform
        .is_team_member(team_id, user_id)
        .await
        .unwrap_or(false)
}
