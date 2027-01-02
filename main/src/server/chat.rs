//! Модель чата: пользователи (`/users`, `/users/me`), connection-JWT
//! Centrifugo, чаты, сообщения и команды, нити.
//!
//! Настройки, общие для всех устройств пользователя (язык, последний проект, что
//! свёрнуто), помнит ядро: `PUT /users/me/preferences/:name {value}`, отдаёт
//! `/users/me` полем `preferences`.
//!
//! Чат в хендлер попадает через `visible_chat`: закрытого чата для участника нет
//! (404) — ни страницы, ни сообщений, ни отметки о прочтении. Чужой чат проекта
//! так открывается: в списке его нет, но ссылка на него работает.
//!
//! # Чат целиком: участники, закрепление, архив
//!
//! Роуты — только корневого чата, нить — 404:
//!
//! - `POST /chats/:id/members {user_id}` — позвать; может любой, кто пишет в чате,
//!   и только того, кто есть в `invitable` детали чата (иначе 409);
//! - `DELETE /chats/:id/members/:user_id` — выйти самому или убрать позванного
//!   (владелец чата); автор остаётся в своём чате (409);
//! - `POST /chats/:id/pin {pinned}` — закрепить у себя; чата нет в списке — 404;
//! - `POST /chats/:id/archive`, `POST /chats/:id/restore`, `DELETE /chats/:id` —
//!   владелец или админ; удаляется только чат из архива (`chat/archive.rs`).

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

use super::agents::OWN_ROLE;
use super::projects::{refuse_frozen, visible_project};
use super::schedule::{scheduled_tasks, TaskView};
use super::{
    can_write, can_write_project, ActiveUser, Admin, AppError, AppState, Author, Found, User,
};
use crate::access::{can_read, read_only, ReadOnly};
use crate::auth::hash_password;
use crate::chat::{
    parse_command, Chat, ChatCommand, ChatUser, LastMessage, Message, NewMessage, SessionError,
    HIDDEN_ANSWER, USER_HUMAN,
};

// === Модель чата ===

/// Пользователи aga: люди и боты, с видом (`kind`) и активностью. С SSO
/// сначала подтягиваются пользователи realm Keycloak (`sso_users`): виден и
/// тот, кто ни разу не входил. Сбой Keycloak список не ломает.
pub(super) async fn list_users(
    _: User,
    State(state): State<AppState>,
) -> Result<Json<Vec<ChatUser>>, AppError> {
    sync_sso_users(&state).await;
    Ok(Json(state.chat_store.list_users().await?))
}

/// Подтянуть пользователей realm (с SSO). Сбой Keycloak — только лог.
async fn sync_sso_users(state: &AppState) {
    if let Some(sso) = state.config.enabled_sso() {
        if let Err(e) = crate::sso_users::sync(sso, &state.chat_store).await {
            tracing::warn!("пользователи Keycloak не подтянуты: {e}");
        }
    }
}

/// Имя нового пользователя: непустое и без пробелов — иначе `@имя` не набрать
/// (400).
pub(super) fn login_name(name: &str) -> Result<&str, AppError> {
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        let reason = "имя пустое или с пробелами: `@имя` с ними не набрать";
        return Err(AppError::refuse(StatusCode::BAD_REQUEST, reason));
    }
    Ok(name)
}

#[derive(Deserialize)]
pub struct CreateBotRequest {
    pub name: String,
}

/// Завести бота — пользователя без входа: только глобальный админ (иначе 403).
/// Имя занято любым пользователем, в том числе ещё не входившим пользователем
/// realm, — 409.
pub(super) async fn create_bot(
    _: Admin,
    State(state): State<AppState>,
    Json(payload): Json<CreateBotRequest>,
) -> Result<Json<ChatUser>, AppError> {
    let name = login_name(&payload.name)?;
    sync_sso_users(&state).await;
    let id = state.chat_store.create_bot(name).await?;
    user(&state, id).await
}

#[derive(Deserialize)]
pub struct CreateLocalUserRequest {
    pub name: String,
    pub password: String,
    #[serde(default)]
    pub is_super_user: bool,
}

/// Завести человека для локального входа (логин + пароль): только глобальный
/// админ. Пустой пароль — 400, занятое имя — 409.
pub(super) async fn create_local_user(
    _: Admin,
    State(state): State<AppState>,
    Json(payload): Json<CreateLocalUserRequest>,
) -> Result<Json<ChatUser>, AppError> {
    let name = login_name(&payload.name)?;
    if payload.password.is_empty() {
        let reason = "пароль пустой";
        return Err(AppError::refuse(StatusCode::BAD_REQUEST, reason));
    }
    sync_sso_users(&state).await;
    let hash = hash_password(&payload.password);
    let created = state
        .chat_store
        .insert_local_user(name, payload.is_super_user, &hash);
    let id = created.await?;
    user(&state, id).await
}

#[derive(Deserialize)]
pub struct SetPasswordRequest {
    pub password: String,
}

/// Сменить пароль локальной учётки: только глобальный админ; бан при этом
/// снимается. Пароль у ботов не задаётся — 400; нет пользователя — 404.
pub(super) async fn set_user_password(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetPasswordRequest>,
) -> Result<Json<ChatUser>, AppError> {
    let user = state.chat_store.get_user(id).await.found()?;
    if user.kind != USER_HUMAN || payload.password.is_empty() {
        let reason = "пароль пустой или это не человек: у ботов входа нет";
        return Err(AppError::refuse(StatusCode::BAD_REQUEST, reason));
    }
    let hash = hash_password(&payload.password);
    state.chat_store.set_user_password(id, &hash).await?;
    self::user(&state, id).await
}

/// Снять бан, полученный за неверные пароли: только глобальный админ. Не забанен —
/// ничего не меняется; нет пользователя — 404.
pub(super) async fn unban_user(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<ChatUser>, AppError> {
    state.chat_store.unban(id).await.found()?;
    user(&state, id).await
}

#[derive(Deserialize)]
pub struct SetActiveRequest {
    pub active: bool,
}

/// Активировать или деактивировать пользователя (человека или бота): только
/// глобальный админ (иначе 403). Деактивированный входит и читает, но никуда
/// не пишет, и его агент молчит. Нет пользователя — 404. Себя админ не
/// деактивирует (409): вернуть обратно он бы уже не смог.
pub(super) async fn set_user_active(
    _: Admin,
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetActiveRequest>,
) -> Result<Json<ChatUser>, AppError> {
    if author.id == id && !payload.active {
        return Err(AppError::Text(
            StatusCode::CONFLICT,
            "себя деактивировать нельзя: это делает другой админ".into(),
        ));
    }
    if author.admin_bot() == Some(id) {
        return Err(AppError::refuse(StatusCode::CONFLICT, OWN_ROLE));
    }
    let changed = state.chat_store.set_user_active(id, payload.active);
    changed.await.found()?;
    user(&state, id).await
}

async fn user(state: &AppState, id: i64) -> Result<Json<ChatUser>, AppError> {
    Ok(Json(state.chat_store.get_user(id).await.found()?))
}

pub(super) async fn get_user(
    _: User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<ChatUser>, AppError> {
    user(&state, id).await
}

/// Текущий пользователь и его настройки в веб-клиенте.
#[derive(Serialize)]
pub(super) struct Me {
    #[serde(flatten)]
    user: ChatUser,
    preferences: HashMap<String, Value>,
}

/// Текущий пользователь (по токену/куке). Веб-клиент берёт его из `/users/me`
/// для отображения в шапке; он же — проба доступа (401 = нужен вход).
pub(super) async fn me(
    User(user_id): User,
    State(state): State<AppState>,
) -> Result<Json<Me>, AppError> {
    let Json(user) = user(&state, user_id).await?;
    let preferences = state.chat_store.preferences(user_id).await?;
    Ok(Json(Me { user, preferences }))
}

/// Предел длины имени и значения настройки: это флажки и номера, а не данные.
const PREFERENCE_MAX: usize = 64;

#[derive(Deserialize)]
pub struct PreferenceRequest {
    pub value: Value,
}

/// Запомнить настройку. Может и деактивированный: это вид его страницы, как и
/// отметка о прочтении.
pub(super) async fn set_preference(
    User(user_id): User,
    Path(name): Path<String>,
    State(state): State<AppState>,
    Json(PreferenceRequest { value }): Json<PreferenceRequest>,
) -> Result<StatusCode, AppError> {
    if name.len() > PREFERENCE_MAX || value.to_string().len() > PREFERENCE_MAX {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    let chats = &state.chat_store;
    chats.set_preference(user_id, &name, &value).await?;
    Ok(StatusCode::OK)
}

#[derive(Serialize)]
pub(super) struct ConnectionJwtResponse {
    token: String,
}

/// Connection-JWT для веб-клиента Centrifuge. Только для аутентифицированных
/// (`User` → 401 без токена); Centrifugo не настроен — 404, клиент
/// деградирует молча.
pub(super) async fn connection_jwt(
    User(user_id): User,
    State(state): State<AppState>,
) -> Result<Json<ConnectionJwtResponse>, AppError> {
    if !state.centrifuge.is_configured() {
        return Err(StatusCode::NOT_FOUND.into());
    }
    // Те же, кто видит закрытые чаты: суперпользователь и не деактивирован.
    let user = state.chat_store.get_user(user_id).await.found()?;
    let private = user.is_super_user && user.active;
    let token = state.centrifuge.connection_jwt(user_id, private)?;
    Ok(Json(ConnectionJwtResponse { token }))
}

/// Чат, который пользователь видит (`access::can_read`); нет его или он закрыт от
/// этого пользователя — 404: о закрытом чате участник не узнаёт и по ответу.
pub(super) async fn visible_chat(
    state: &AppState,
    id: i64,
    user_id: i64,
) -> Result<Chat, AppError> {
    let chat = state.chat_store.get_chat(id).await.found()?;
    if !can_read(&state.chat_store, &chat, user_id).await {
        return Err(StatusCode::NOT_FOUND.into());
    }
    Ok(chat)
}

/// Корневой чат, который пользователь видит: действия с чатом целиком — не для
/// нитей.
async fn root_chat(state: &AppState, id: i64, user_id: i64) -> Result<Chat, AppError> {
    let chat = visible_chat(state, id, user_id).await?;
    if chat.id != chat.root_id {
        return Err(StatusCode::NOT_FOUND.into());
    }
    Ok(chat)
}

/// Строка списка чатов: чат и то, по чему его узнают, не открывая. Нити
/// учтены в корне — своих строк у них нет.
#[derive(Serialize)]
pub struct ChatListItem {
    #[serde(flatten)]
    chat: Chat,
    last_message: Option<LastMessage>,
    unread: i64,
    /// В чате или его нитях есть вопрос агента без ответа.
    pending_question: bool,
    /// Имена тех, чьи агенты сейчас работают в чате или его нитях.
    working: Vec<String>,
    /// Закреплён у смотрящего.
    pinned: bool,
}

/// Чаты пользователя: свои и те, куда его позвали. Чужих нет даже у админа.
pub(super) async fn list_chats(
    User(user_id): User,
    State(state): State<AppState>,
) -> Result<Json<Vec<ChatListItem>>, AppError> {
    let mut chats = Vec::new();
    for chat in state.chat_store.list_chats(user_id).await? {
        if can_read(&state.chat_store, &chat, user_id).await {
            chats.push(chat);
        }
    }
    let mut last = state.chat_store.last_messages().await?;
    let unread = state.chat_store.unread_counts(user_id).await?;
    let pinned = state.chat_store.pinned_chats(user_id).await?;
    let activity = Activity::load(&state).await?;
    let roots = state.chat_store.open_chat_roots().await?;
    let pending: HashSet<i64> = activity
        .pending
        .iter()
        .filter_map(|(chat_id, _)| roots.get(chat_id).copied())
        .collect();
    let mut working: HashMap<i64, Vec<String>> = HashMap::new();
    for (chat_id, user) in &activity.working {
        if let Some(root) = roots.get(chat_id) {
            let names = working.entry(*root).or_default();
            if !names.contains(&user.name) {
                names.push(user.name.clone());
            }
        }
    }
    Ok(Json(
        chats
            .into_iter()
            .map(|chat| ChatListItem {
                last_message: last.remove(&chat.id),
                unread: unread.get(&chat.id).copied().unwrap_or(0),
                pending_question: pending.contains(&chat.id),
                working: working.remove(&chat.id).unwrap_or_default(),
                pinned: pinned.contains(&chat.id),
                chat,
            })
            .collect(),
    ))
}

/// Что сейчас происходит в чатах: открытые вопросы агентов (чат, сообщение), из них
/// — ждущие ключа или пароля, и идущие прогоны (чат, пользователь агента).
struct Activity {
    pending: Vec<(i64, i64)>,
    secrets: Vec<i64>,
    working: Vec<(i64, ChatUser)>,
}

impl Activity {
    async fn load(state: &AppState) -> Result<Self, AppError> {
        let mut working = Vec::new();
        for (chat_id, user_id) in state.trace_store.active_agent_runs().await? {
            if let Some(user) = state.chat_store.get_user(user_id).await? {
                working.push((chat_id, user));
            }
        }
        Ok(Self {
            pending: state.trace_store.pending_questions().await?,
            secrets: state.trace_store.questions_for_secret().await?,
            working,
        })
    }
}

#[derive(Deserialize)]
pub struct MarkReadRequest {
    pub message_id: i64,
}

/// Отметить чат прочитанным до сообщения включительно. Отметка — одна на
/// корневой чат вместе с нитями и назад не двигается. Ставить её может и тот,
/// кто в чат не пишет: это чтение.
pub(super) async fn mark_chat_read(
    User(user_id): User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<MarkReadRequest>,
) -> Result<StatusCode, AppError> {
    let chat = visible_chat(&state, id, user_id).await?;
    state
        .chat_store
        .mark_read(chat.root_id, user_id, payload.message_id)
        .await?;
    Ok(StatusCode::OK)
}

/// Чат для страницы: сообщения, участники и начатые в нём нити — рекурсивно,
/// страница родителя рисует их свёрнутыми у сообщения.
#[derive(Serialize)]
pub struct ChatDetail {
    chat: Chat,
    messages: Vec<MessageView>,
    /// Участники корневого чата: у нитей они те же.
    participants: Vec<ChatUser>,
    threads: Vec<ChatDetail>,
    /// Пользователи, чьи агенты сейчас работают в чате.
    working: Vec<ChatUser>,
    /// Почему смотрящий не может писать в чат; нет — может. Только у самого чата,
    /// не у нитей, как и всё ниже.
    #[serde(skip_serializing_if = "Option::is_none")]
    read_only: Option<ReadOnly>,
    /// Кого смотрящий может позвать в чат: их в нём ещё нет.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    invitable: Vec<ChatUser>,
    /// Имя дежурного, который ответит смотрящему без обращения.
    #[serde(skip_serializing_if = "Option::is_none")]
    duty: Option<String>,
    /// Задачи чата и его нитей по расписанию, ближайшие — первыми.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    scheduled: Vec<TaskView>,
}

#[derive(Serialize)]
struct MessageView {
    #[serde(flatten)]
    message: Message,
    /// Вопрос агента, который ещё ждёт ответа.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pending_question: bool,
    /// Ответ на него — ключ или пароль: его вводят в защищённое поле.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    wants_secret: bool,
}

pub(super) async fn get_chat(
    User(user_id): User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<ChatDetail>, AppError> {
    let chat = visible_chat(&state, id, user_id).await?;
    let activity = Activity::load(&state).await?;
    let (chats, platform) = (&state.chat_store, &state.platform);
    let members = chats.list_members(chat.root_id).await?;
    let mut detail = chat_detail(&state, &activity, &members, chat).await?;
    detail.read_only = read_only(chats, platform, &detail.chat, user_id).await?;
    detail.scheduled = scheduled_tasks(&state, detail.chat.id).await?;
    if detail.read_only.is_none() {
        detail.invitable = chats.invitable(&detail.chat).await?;
        let duty = crate::access::duty_agent(chats, platform, &detail.chat, user_id).await;
        if let Some(agent) = duty {
            detail.duty = Some(chats.user_name(agent.user_id).await?);
        }
    }
    Ok(Json(detail))
}

async fn chat_detail(
    state: &AppState,
    activity: &Activity,
    members: &[ChatUser],
    chat: Chat,
) -> Result<ChatDetail, AppError> {
    let mut threads = Vec::new();
    for thread in state.chat_store.list_threads(chat.id).await? {
        threads.push(Box::pin(chat_detail(state, activity, members, thread)).await?);
    }
    let messages = state.chat_store.list_messages(chat.id).await?;
    let working = activity.working.iter().filter(|(id, _)| *id == chat.id);
    Ok(ChatDetail {
        messages: messages
            .into_iter()
            .map(|message| MessageView {
                pending_question: activity.pending.iter().any(|(_, q)| *q == message.id),
                wants_secret: activity.secrets.contains(&message.id),
                message,
            })
            .collect(),
        participants: members.to_vec(),
        threads,
        working: working.map(|(_, user)| user.clone()).collect(),
        read_only: None,
        invitable: Vec::new(),
        duty: None,
        scheduled: Vec::new(),
        chat,
    })
}

#[derive(Deserialize)]
pub struct OpenSessionRequest {
    pub project_id: i64,
    #[serde(default)]
    pub title: Option<String>,
}

/// Открыть сессию проекта: член команды проекта (или глобальный админ),
/// иначе 403. Станцию не выбирает: станцию под работу займёт агент и сам
/// поставит на неё проект. В проекте настроек сессия — чат с ботом-админом; он не
/// назначен — 409: отвечать в чате было бы некому.
pub(super) async fn open_session(
    ActiveUser(user_id): ActiveUser,
    State(state): State<AppState>,
    Json(payload): Json<OpenSessionRequest>,
) -> Result<Json<Chat>, AppError> {
    let project = visible_project(&state, payload.project_id, user_id).await?;
    refuse_frozen(&project)?;
    if !can_write_project(&state, project.id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let admin_bot = match project.is_settings {
        true => Some(state.platform.admin_bot().await?.ok_or_else(|| {
            let reason = "бот-админ не назначен: назначь им бота на странице «Агенты»";
            AppError::Text(StatusCode::CONFLICT, reason.into())
        })?),
        false => None,
    };
    let chat = state
        .chat_store
        .open_session(project.id, payload.title.as_deref(), user_id)
        .await?;
    if let Some(agent) = admin_bot {
        let chats = &state.chat_store;
        chats.ensure_member(chat.id, agent.user_id).await?;
    }
    let events = &state.centrifuge;
    events
        .publish_lifecycle(&state.chat_store, "session_opened", chat.id)
        .await;
    Ok(Json(chat))
}

/// Убрать чат в архив: владелец или глобальный админ (иначе 403).
pub(super) async fn archive_chat(
    ActiveUser(user_id): ActiveUser,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    root_chat(&state, id, user_id).await?;
    state.chat_store.archive_chat(id, user_id).await?;
    changed(&state, "session_archived", id).await
}

/// Вернуть чат из архива: владелец или глобальный админ (иначе 403).
pub(super) async fn restore_chat(
    ActiveUser(user_id): ActiveUser,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    root_chat(&state, id, user_id).await?;
    state.chat_store.restore_chat(id, user_id).await?;
    changed(&state, "session_restored", id).await
}

/// Удалить чат из архива навсегда: владелец или глобальный админ (иначе 403). В
/// замороженном проекте — 409: его только читают.
pub(super) async fn delete_chat(
    ActiveUser(user_id): ActiveUser,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    let chat = root_chat(&state, id, user_id).await?;
    if let Some(project) = chat.project_id {
        refuse_frozen(&state.platform.get_project(project).await.found()?)?;
    }
    let blobs = state.chat_store.delete_chat(id, user_id).await?;
    state.centrifuge.publish_deleted(&chat).await;
    // Файлы уже не открыть: их адресов в БД нет. Сбой хранилища оставит в нём
    // только мусор, и чат из-за этого удалённым быть не перестаёт.
    for key in blobs {
        if let Err(e) = state.files.delete(&key).await {
            tracing::warn!("файлы удалённого чата {id} остались в хранилище: {e}");
            break;
        }
    }
    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
pub struct InviteRequest {
    pub user_id: i64,
}

/// Позвать в чат — тот, кто сам в нём пишет (иначе 403).
pub(super) async fn invite_member(
    User(user_id): User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<InviteRequest>,
) -> Result<StatusCode, AppError> {
    let chat = root_chat(&state, id, user_id).await?;
    if !can_write(&state, id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    if !state.chat_store.invite(&chat, payload.user_id).await? {
        let reason = match chat.is_private {
            true => "в чат настроек зовут только админов",
            false => {
                "позвать можно только члена команды проекта и бота-админа: человека \
                      сначала добавляют в команду"
            }
        };
        return Err(AppError::Text(StatusCode::CONFLICT, reason.into()));
    }
    changed(&state, "members_changed", id).await
}

/// Выйти из чата самому или, если чат свой, убрать позванного (иначе 403).
pub(super) async fn remove_member(
    ActiveUser(user_id): ActiveUser,
    Path((id, member)): Path<(i64, i64)>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    let chat = root_chat(&state, id, user_id).await?;
    let own = chat.created_by_id == user_id && !chat.frozen;
    if member != user_id && !own {
        return Err(StatusCode::FORBIDDEN.into());
    }
    if member == chat.created_by_id {
        let reason = "автор остаётся в своём чате: ненужный чат убирают в архив".to_string();
        return Err(AppError::Text(StatusCode::CONFLICT, reason));
    }
    state.chat_store.remove_member(id, member).await?;
    changed(&state, "members_changed", id).await
}

#[derive(Deserialize)]
pub struct PinRequest {
    pub pinned: bool,
}

/// Закрепить чат у себя или открепить. События нет: другим это не видно.
pub(super) async fn pin_chat(
    ActiveUser(user_id): ActiveUser,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<PinRequest>,
) -> Result<StatusCode, AppError> {
    let chats = &state.chat_store;
    chats
        .set_pinned(id, user_id, payload.pinned)
        .await
        .found()?;
    Ok(StatusCode::OK)
}

/// В чате изменилось что-то кроме сообщений: сказать об этом открытым страницам.
async fn changed(state: &AppState, action: &str, chat_id: i64) -> Result<StatusCode, AppError> {
    let events = &state.centrifuge;
    events
        .publish_lifecycle(&state.chat_store, action, chat_id)
        .await;
    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
pub struct SendMessageRequest {
    pub body: String,
    #[serde(default)]
    pub parent_id: Option<i64>,
    /// Файлы, загруженные в этот чат (`PUT /chats/:id/files`).
    #[serde(default)]
    pub files: Vec<i64>,
    /// Какие из `files` — записи голоса, чей текст уже в `body`: агент их не видит.
    #[serde(default)]
    pub voices: Vec<i64>,
    /// Отправлено из режима «Общение»: ответ дежурного автор услышит.
    #[serde(default)]
    pub talk: bool,
    /// Часовой пояс автора сейчас, минут от UTC: «в 9» в просьбе — по его часам.
    #[serde(default)]
    pub utc_offset: Option<i64>,
}

#[derive(Serialize)]
pub struct SendMessageResponse {
    pub message: Message,
}

pub(super) async fn send_message(
    User(user_id): User,
    Path(chat_id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SendMessageRequest>,
) -> Result<Json<SendMessageResponse>, AppError> {
    if !can_write(&state, chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }

    let new = NewMessage {
        hidden: &state.platform.hidden_from_shortcuts(&payload.body).await,
        parent_id: payload.parent_id,
        uploads: &payload.files,
        voices: &payload.voices,
        talk: payload.talk,
        ..payload.body.as_str().into()
    };
    let sent = state.chat_store.send_message(chat_id, user_id, new).await?;
    let message = sent.ok_or(StatusCode::BAD_REQUEST)?;
    remember_offset(&state, user_id, payload.utc_offset).await?;
    // Команда — обычное сообщение с дополнительной реакцией: чужой чат `#end`
    // в архив не убирает, но сообщением остаётся.
    let archived = parse_command(&payload.body) == Some(ChatCommand::End)
        && match state.chat_store.archive_chat(chat_id, user_id).await {
            Ok(()) => true,
            Err(SessionError::Forbidden) => false,
            Err(e) => return Err(AppError::internal(e)),
        };
    // Чат не знает про агентов: только публикует событие в каналы. Подписчик
    // (`aga agent`) сам решает, запускать ли агента по привязке к автору.
    let events = &state.centrifuge;
    events.publish_message(&state.chat_store, &message).await;
    if archived {
        events
            .publish_lifecycle(&state.chat_store, "session_archived", chat_id)
            .await;
    }
    Ok(Json(SendMessageResponse { message }))
}

#[derive(Deserialize)]
pub struct SecretRequest {
    pub value: String,
}

/// Ответить на вопрос бота-админа ключом или паролем: значение ждёт рантайм, а в
/// чате вместо него — `***` (`trace/human.rs`). Вводит его только админ, и в чате
/// проекта, где пишут участники, тоже (403). Вопрос закрыт или спрашивал не ключ — 409.
pub(super) async fn answer_with_secret(
    User(user_id): User,
    Path(question): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SecretRequest>,
) -> Result<Json<SendMessageResponse>, AppError> {
    let message = state.chat_store.get_message(question).await.found()?;
    visible_chat(&state, message.chat_id, user_id).await?;
    if !state.chat_store.is_super_user(user_id).await? {
        let reason = "ключ или пароль вводит только админ";
        return Err(AppError::refuse(StatusCode::FORBIDDEN, reason));
    }
    if !can_write(&state, message.chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    // Перевод строки в конце — след вставки, а пробел может быть частью пароля.
    let value = payload.value.trim_matches(['\r', '\n']);
    if value.trim().is_empty() {
        let reason = "значение пустое";
        return Err(AppError::refuse(StatusCode::BAD_REQUEST, reason));
    }
    if !state.trace_store.give_secret(question, value).await? {
        let reason = "этот вопрос уже закрыт";
        return Err(AppError::refuse(StatusCode::CONFLICT, reason));
    }
    let answer = NewMessage {
        parent_id: Some(question),
        ..HIDDEN_ANSWER.into()
    };
    let chats = &state.chat_store;
    let sent = chats.send_message(message.chat_id, user_id, answer).await?;
    let message = sent.ok_or(StatusCode::BAD_REQUEST)?;
    state.centrifuge.publish_message(chats, &message).await;
    Ok(Json(SendMessageResponse { message }))
}

/// Запомнить часовой пояс автора — до события о его сообщении: агент берётся за
/// просьбу сразу.
async fn remember_offset(
    state: &AppState,
    user_id: i64,
    utc_offset: Option<i64>,
) -> Result<(), AppError> {
    if let Some(minutes) = utc_offset {
        state.chat_store.set_utc_offset(user_id, minutes).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct StartThreadRequest {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub utc_offset: Option<i64>,
}

#[derive(Serialize)]
pub struct StartThreadResponse {
    pub chat: Chat,
    pub message: Message,
}

/// Начать нить от сообщения: дочерний чат с привязкой к сообщению и первым
/// сообщением, несущим заголовок нити.
pub(super) async fn start_message_thread(
    User(user_id): User,
    Path(message_id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<StartThreadRequest>,
) -> Result<Json<StartThreadResponse>, AppError> {
    let origin = state.chat_store.get_message(message_id).await.found()?;
    if !can_write(&state, origin.chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let StartThreadRequest { title, body, .. } = payload;
    let hidden = state.platform.hidden_from_shortcuts(&body).await;
    let first = NewMessage {
        title: Some(&title),
        hidden: &hidden,
        ..body.as_str().into()
    };
    let started = state
        .chat_store
        .start_thread(message_id, user_id, first)
        .await?;
    let (chat, message) = started.ok_or(StatusCode::BAD_REQUEST)?;
    remember_offset(&state, user_id, payload.utc_offset).await?;
    // Первое сообщение нити — обычное сообщение: событие уходит в каналы,
    // агент-процесс реагирует по привязке к автору, как в любом чате.
    // Родитель узнаёт, что в нём появилась свёрнутая нить.
    let events = &state.centrifuge;
    events
        .publish_lifecycle(&state.chat_store, "thread_started", origin.chat_id)
        .await;
    events.publish_message(&state.chat_store, &message).await;
    Ok(Json(StartThreadResponse { chat, message }))
}

/// Отправить сообщение нити в родительский чат: копия остаётся в нити,
/// в ленте родителя появляется её копия со ссылкой на сообщение-источник.
pub(super) async fn post_message_to_parent(
    User(user_id): User,
    Path(message_id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<Message>, AppError> {
    let original = state.chat_store.get_message(message_id).await.found()?;
    let thread = state.chat_store.get_chat(original.chat_id).await.found()?;
    let parent_id = thread.parent_id.ok_or(StatusCode::BAD_REQUEST)?;
    if !can_write(&state, parent_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let posted = state.chat_store.post_to_parent(message_id).await?;
    let message = posted.ok_or(StatusCode::BAD_REQUEST)?;
    state
        .centrifuge
        .publish_message(&state.chat_store, &message)
        .await;
    Ok(Json(message))
}

pub(super) async fn list_chat_messages(
    User(user_id): User,
    Path(chat_id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<Vec<Message>>, AppError> {
    let chat = visible_chat(&state, chat_id, user_id).await?;
    Ok(Json(state.chat_store.list_messages(chat.id).await?))
}
