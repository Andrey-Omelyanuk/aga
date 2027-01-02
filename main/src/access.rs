//! Права пользователя: кто видит чат, кто пишет в чат и в проект. Общие для
//! HTTP-сервера (хендлеры) и агент-рантайма: агент наследует права своего
//! пользователя — отвечает только туда, куда тот может писать.
//!
//! # Список, чтение и запись — три разных права
//!
//! В списке у каждого — только его чаты: свои и те, куда его позвали
//! (`chat/members.rs`). Читать по прямой ссылке можно и чужой чат: на него ведут
//! пункты планов. Исключение одно — закрытые чаты.
//!
//! Писать (сообщение, нить, отправка в родителя) может участник чата, пока он
//! член любой из команд проекта, и админ — без приглашения и команды. Никто, даже
//! админ, не пишет в чат из архива, в замороженный (`Chat::frozen`: его автора в
//! командах проекта больше нет) и в чат замороженного проекта; деактивированный —
//! никуда: он не заводит и чатов и не распоряжается ими (`ActiveUser`, 403).
//! Почему писать нельзя, человеку говорит страница чата (`read_only`).
//!
//! # Закрытый чат
//!
//! Чат проекта настроек (`Chat::is_private`) — разговор суперпользователя с
//! ботом-админом о самой aga. Видят его активные суперпользователи (`can_read`),
//! пишут они же и сам бот-админ; для остальных его нет — 404, а не 403. Правило
//! одно на список, страницу, сообщения, файлы и трассу; события идут в отдельный
//! канал (`centrifuge.rs`). Отвечает в нём только бот-админ и только
//! человеку-суперпользователю. Сам проект настроек виден тем же людям
//! (`can_read_project`), а git у него закрыт для станций: он остался от прежнего
//! проекта кластера.
//!
//! # Кому отвечают боты
//!
//! У проекта может быть несколько команд, и чужих ботов в его чате можно
//! позвать по имени. Бот (`kind='bot'`) отвечает, только если состоит с автором
//! сообщения в одной команде (`agent_answers`) — ни для админа, ни для ботов других
//! команд, ни для ответа на вопрос бота исключений нет. Агента человека
//! это не касается: он отвечает всем, кто пишет в чат. Правило действует и на
//! дежурного (`duty_agent`) — бота, который берёт сообщения без обращения; его
//! одного в чат не зовут.
//!
//! # Бот-админ
//!
//! Команд у него нет: его зовут в чат любого проекта, и отвечает он там каждому, кто
//! пишет. Что ему можно, зависит от чата: в чате проекта он ведёт станции команд
//! этого проекта, его файлы и переменные (`can_write_from_station`) — но не
//! другого проекта и не саму aga; aga он настраивает в закрытом чате. Пушить в git он не
//! может и в том проекте (`server/git.rs`): код пишут боты команды. Без обращения он
//! отвечает только в закрытом чате.

use serde::Serialize;

use crate::chat::{Chat, ChatStore, ScheduledTask, USER_BOT, USER_HUMAN};
use crate::platform::{AgentDef, PlatformStore, Project};

/// Видит ли пользователь чат: чат проекта — любой, закрытый — только активный
/// суперпользователь.
pub async fn can_read(chat: &ChatStore, target: &Chat, user_id: i64) -> bool {
    !target.is_private || is_active_super_user(chat, user_id).await
}

/// Видит ли человек проект: обычный — любой участник, проект настроек — только
/// активный суперпользователь.
pub async fn can_read_project(chat: &ChatStore, project: &Project, user_id: i64) -> bool {
    !project.is_settings || is_active_super_user(chat, user_id).await
}

async fn is_active_super_user(chat: &ChatStore, user_id: i64) -> bool {
    chat.is_active(user_id).await.unwrap_or(false)
        && chat.is_super_user(user_id).await.unwrap_or(false)
}

/// Почему пользователь не пишет в чат. По нему страница чата говорит, что делать.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadOnly {
    /// Чат в архиве.
    Archived,
    /// Проект заморожен.
    ProjectFrozen,
    /// Автора чата нет в командах проекта.
    ChatFrozen,
    /// Пользователь деактивирован.
    Deactivated,
    /// Он не в командах проекта: сначала его добавляют туда.
    NotInTeam,
    /// В чат его не звали.
    NotInvited,
}

/// Почему пользователь не может писать в чат; None — может.
pub async fn read_only(
    chat: &ChatStore,
    platform: &PlatformStore,
    target: &Chat,
    user_id: i64,
) -> Result<Option<ReadOnly>, sqlx::Error> {
    if target.state != "OPEN" {
        return Ok(Some(ReadOnly::Archived));
    }
    let project = target.project_id.filter(|_| !target.is_private);
    if let Some(project) = project {
        if platform.project_frozen(project).await? {
            return Ok(Some(ReadOnly::ProjectFrozen));
        }
    }
    if target.frozen {
        return Ok(Some(ReadOnly::ChatFrozen));
    }
    if !chat.is_active(user_id).await? {
        return Ok(Some(ReadOnly::Deactivated));
    }
    if chat.is_super_user(user_id).await? {
        return Ok(None);
    }
    let admin_bot = is_admin_bot(platform, user_id).await;
    let Some(project) = project else {
        return Ok((!admin_bot).then_some(ReadOnly::NotInTeam));
    };
    if !admin_bot && !in_project_team(platform, project, user_id).await {
        return Ok(Some(ReadOnly::NotInTeam));
    }
    let member = chat.is_member(target.id, user_id).await?;
    Ok((!member).then_some(ReadOnly::NotInvited))
}

/// Может ли пользователь писать в чат (`read_only`); чата нет — нет.
pub async fn can_write(
    chat: &ChatStore,
    platform: &PlatformStore,
    chat_id: i64,
    user_id: i64,
) -> bool {
    let Ok(Some(target)) = chat.get_chat(chat_id).await else {
        return false;
    };
    matches!(read_only(chat, platform, &target, user_id).await, Ok(None))
}

/// Чат проекта, куда пользователь может написать уведомление; None — такого нет.
pub async fn notice_chat(
    chat: &ChatStore,
    platform: &PlatformStore,
    project_id: i64,
    user_id: i64,
) -> Result<Option<i64>, sqlx::Error> {
    for id in chat.open_project_chats(project_id, user_id).await? {
        if can_write(chat, platform, id, user_id).await {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// Бот-админ ли это.
pub async fn is_admin_bot(platform: &PlatformStore, user_id: i64) -> bool {
    let bot = platform.admin_bot().await;
    bot.is_ok_and(|agent| agent.is_some_and(|a| a.user_id == user_id))
}

/// Ответит ли агент в чате, если его пользователя там спросит `asker`: он
/// включён, наследует право пользователя писать в чат, а бот, кроме бота-админа, —
/// ещё и состоит с `asker` в одной команде. Приглашения не проверяем: `@имя` само
/// зовёт в чат, а дежурному оно не нужно. В закрытом чате отвечает только бот-админ
/// и только человеку-суперпользователю.
pub async fn agent_answers(
    chat: &ChatStore,
    platform: &PlatformStore,
    chat_id: i64,
    agent: &AgentDef,
    asker: i64,
) -> bool {
    let Ok(Some(target)) = chat.get_chat(chat_id).await else {
        return false;
    };
    let served = if target.is_private {
        let person = chat.get_user(asker).await;
        agent.is_admin
            && person.is_ok_and(|u| u.is_some_and(|u| u.kind == USER_HUMAN))
            && is_active_super_user(chat, asker).await
    } else {
        agent.is_admin || serves(chat, platform, agent.user_id, asker).await
    };
    agent.enabled
        && served
        && matches!(
            read_only(chat, platform, &target, agent.user_id).await,
            Ok(None | Some(ReadOnly::NotInvited))
        )
}

/// Агент пользователя `user_id`, который ответит `asker`, если его в этом чате
/// позвать: пользователь ещё в чате, и `agent_answers`. Бота-админа в закрытый чат
/// звать не нужно.
pub async fn answering_agent(
    chat: &ChatStore,
    platform: &PlatformStore,
    user_id: i64,
    chat_id: i64,
    asker: i64,
) -> Option<AgentDef> {
    let target = chat.get_chat(chat_id).await.ok()??;
    let here = target.is_private || chat.is_member(chat_id, user_id).await.unwrap_or(false);
    if !here {
        return None;
    }
    let agent = platform.agent_for_user(user_id).await.ok()??;
    agent_answers(chat, platform, chat_id, &agent, asker)
        .await
        .then_some(agent)
}

/// Почему задача по расписанию не запускается.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    Archived,
    ProjectFrozen,
    ChatFrozen,
    /// Попросивший больше не пишет в чат: деактивирован, вышел из него или из команд.
    AskerGone,
    /// Бот, который её поставил, ему больше не отвечает.
    AgentSilent,
}

/// Почему задача сейчас не запустилась бы; None — запустится. Сообщение приходит от
/// имени попросившего, поэтому и правила те же, что для написанного им самим.
pub async fn task_blocked(
    chat: &ChatStore,
    platform: &PlatformStore,
    task: &ScheduledTask,
) -> Result<Option<Blocked>, sqlx::Error> {
    let (agent, asker) = (task.agent_user_id, task.asked_by_id);
    run_blocked(chat, platform, task.chat_id, agent, asker).await
}

/// `task_blocked` для задачи, которой ещё нет: чат, пользователь агента, попросивший.
pub async fn run_blocked(
    chat: &ChatStore,
    platform: &PlatformStore,
    chat_id: i64,
    agent: i64,
    asker: i64,
) -> Result<Option<Blocked>, sqlx::Error> {
    let target = chat.get_chat(chat_id).await?;
    let target = target.ok_or(sqlx::Error::RowNotFound)?;
    Ok(match read_only(chat, platform, &target, asker).await? {
        Some(ReadOnly::Archived) => Some(Blocked::Archived),
        Some(ReadOnly::ProjectFrozen) => Some(Blocked::ProjectFrozen),
        Some(ReadOnly::ChatFrozen) => Some(Blocked::ChatFrozen),
        Some(_) => Some(Blocked::AskerGone),
        None => answering_agent(chat, platform, agent, chat_id, asker)
            .await
            .is_none()
            .then_some(Blocked::AgentSilent),
    })
}

/// Дежурный, который ответит `asker` в чате на сообщение без обращения. Подходят
/// несколько — отвечает заведённый раньше. В закрытом чате это бот-админ: он и так
/// отвечает там на всё, назначать его не нужно. В нити дежурных нет.
pub async fn duty_agent(
    chat: &ChatStore,
    platform: &PlatformStore,
    target: &Chat,
    asker: i64,
) -> Option<AgentDef> {
    if target.start_message_id.is_some() {
        return None;
    }
    let on_duty = match target.is_private {
        true => Vec::from_iter(platform.admin_bot().await.ok()?),
        false => platform.list_duty_agents().await.ok()?,
    };
    for agent in on_duty {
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

/// То же для команды агента на станции; `chat_id` — чат, где он работает. Бот-админ
/// меняет только проект этого чата, в каких бы командах он ни состоял: просьба из
/// одного проекта до другого дойти не должна.
pub async fn can_write_from_station(
    chat: &ChatStore,
    platform: &PlatformStore,
    project_id: i64,
    user_id: i64,
    chat_id: i64,
) -> bool {
    if !is_admin_bot(platform, user_id).await {
        return can_write_project(chat, platform, project_id, user_id).await;
    }
    let target = chat.get_chat(chat_id).await.unwrap_or(None);
    chat.is_active(user_id).await.unwrap_or(false)
        && target.is_some_and(|chat| chat.project_id == Some(project_id))
}

/// Член ли пользователь хотя бы одной команды проекта.
pub async fn in_project_team(platform: &PlatformStore, project_id: i64, user_id: i64) -> bool {
    platform
        .in_project_team(project_id, user_id)
        .await
        .unwrap_or(false)
}
