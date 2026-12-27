//! Права пользователя: кто видит чат, кто пишет в чат и в проект. Общие для
//! HTTP-сервера (хендлеры) и агент-рантайма: агент наследует права своего
//! пользователя — отвечает только туда, куда тот может писать.
//!
//! Видимость открытая — читать любой чат проекта может любой участник; права
//! ограничивают только запись и правку. Исключение одно — закрытые чаты.
//!
//! # Закрытый чат
//!
//! Чат проекта кластера (`Chat::is_private`) — разговор суперпользователя с
//! суперадмином: в нём вывод команд кластера. Видят его активные
//! суперпользователи (`can_read`), пишут они же и сам суперадмин; для остальных
//! его нет — 404, а не 403. Правило одно на список, страницу, сообщения, файлы и
//! трассу; события идут в отдельный канал (`centrifuge.rs`). Отвечает в нём
//! только суперадмин и только человеку-суперпользователю, а в чатах проектов
//! суперадмин не отвечает никому: иначе просьбу ему передал бы любой участник.
//! Сам проект кластера виден тем же людям (`can_read_project`), а его git —
//! только командам суперадмина (`can_open_git`); почему — `cluster_project.rs`.
//!
//! # Видимость открытая, запись — по правам
//!
//! Все участники видят все проекты, кроме проекта кластера, и их сессии. Писать (сообщение, нить,
//! отправка в родителя): деактивированный пользователь — никуда (и
//! суперпользователь тоже); закрытый чат и чат замороженного проекта — никто;
//! остальные чаты — суперпользователь и член любой из команд проекта, участники
//! чата не важны.
//! Деактивированный не заводит и чатов, сессий, не
//! закрывает их (`ActiveUser`, 403). Тем же `access::can_write` рантайм
//! решает, отвечать ли агенту за пользователя.
//!
//! # Бот отвечает только членам своих команд
//!
//! У проекта может быть несколько команд, и чужих ботов в его чате можно
//! позвать по имени. Бот (`kind='bot'`) отвечает, только если состоит с автором
//! сообщения в одной команде (`agent_answers`) — исключений нет ни для админа,
//! ни для ботов других команд, ни для ответа на вопрос бота. Агента человека
//! это не касается: он отвечает всем, кто пишет в чат. Правило действует и на
//! дежурного (`duty_agent`) — бота, который берёт сообщения без обращения.

use crate::chat::{Chat, ChatStore, USER_BOT, USER_HUMAN};
use crate::platform::{AgentDef, PlatformStore, Project};

/// Видит ли пользователь чат: чат проекта — любой, закрытый — только активный
/// суперпользователь.
pub async fn can_read(chat: &ChatStore, target: &Chat, user_id: i64) -> bool {
    !target.is_private || is_active_super_user(chat, user_id).await
}

/// Видит ли человек проект: обычный — любой участник, проект кластера — только
/// активный суперпользователь.
pub async fn can_read_project(chat: &ChatStore, project: &Project, user_id: i64) -> bool {
    !project.is_cluster || is_active_super_user(chat, user_id).await
}

/// Открыт ли git проекта командам агента пользователя: репозиторий кластера —
/// только суперадмину. Прав суперпользователя мало: его собственный агент —
/// обычный.
pub async fn can_open_git(platform: &PlatformStore, project: &Project, user_id: i64) -> bool {
    !project.is_cluster || is_superadmin(platform, user_id).await
}

async fn is_active_super_user(chat: &ChatStore, user_id: i64) -> bool {
    chat.is_active(user_id).await.unwrap_or(false)
        && chat.is_super_user(user_id).await.unwrap_or(false)
}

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
    if target.state != "OPEN" {
        return false;
    }
    let project = match target.project_id {
        Some(project) if !target.is_private => project,
        _ => {
            return is_active_super_user(chat, user_id).await
                || (is_superadmin(platform, user_id).await
                    && chat.is_active(user_id).await.unwrap_or(false));
        }
    };
    let frozen = platform.project_frozen(project).await;
    !frozen.unwrap_or(true) && can_write_project(chat, platform, project, user_id).await
}

/// Отвечает ли за пользователя суперадмин кластера.
async fn is_superadmin(platform: &PlatformStore, user_id: i64) -> bool {
    let superadmin = platform.superadmin().await;
    superadmin.is_ok_and(|agent| agent.is_some_and(|a| a.user_id == user_id))
}

/// Ответит ли агент в чате, если его пользователя там спросит `asker`: он
/// включён, наследует право пользователя писать в чат, а бот — ещё и состоит с
/// `asker` в одной команде. В закрытом чате отвечает только суперадмин и только
/// человеку-суперпользователю, в чатах проектов суперадмин молчит.
pub async fn agent_answers(
    chat: &ChatStore,
    platform: &PlatformStore,
    chat_id: i64,
    agent: &AgentDef,
    asker: i64,
) -> bool {
    let private = chat.is_private(chat_id).await;
    if private != agent.is_superadmin {
        return false;
    }
    let served = if private {
        let person = chat.get_user(asker).await;
        person.is_ok_and(|u| u.is_some_and(|u| u.kind == USER_HUMAN))
            && is_active_super_user(chat, asker).await
    } else {
        serves(chat, platform, agent.user_id, asker).await
    };
    agent.enabled && served && can_write(chat, platform, chat_id, agent.user_id).await
}

/// Дежурный, который ответит `asker` в чате на сообщение без обращения. Подходят
/// несколько — отвечает заведённый раньше; в нити и закрытом чате дежурных нет.
pub async fn duty_agent(
    chat: &ChatStore,
    platform: &PlatformStore,
    target: &Chat,
    asker: i64,
) -> Option<AgentDef> {
    if target.start_message_id.is_some() {
        return None;
    }
    for agent in platform.list_duty_agents().await.ok()? {
        if agent_answers(chat, platform, target.id, &agent, asker).await {
            return Some(agent);
        }
    }
    None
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
/// одной из команд проекта (или суперпользователь); в проект кластера — ещё и
/// суперадмин. Заморозку здесь не проверяем:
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
    let cluster_project = platform.cluster_project().await.unwrap_or(None);
    chat.is_super_user(user_id).await.unwrap_or(false)
        || in_project_team(platform, project_id, user_id).await
        || (cluster_project == Some(project_id) && is_superadmin(platform, user_id).await)
}

/// Член ли пользователь хотя бы одной команды проекта.
pub async fn in_project_team(platform: &PlatformStore, project_id: i64, user_id: i64) -> bool {
    platform
        .in_project_team(project_id, user_id)
        .await
        .unwrap_or(false)
}
