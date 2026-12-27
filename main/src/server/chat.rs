//! Модель чата: пользователи (`/users`, `/users/me`), connection-JWT
//! Centrifugo, чаты, сообщения и команды, нити.
//!
//! Чат в хендлер попадает через `visible_chat`: закрытого чата для участника нет
//! (404) — ни страницы, ни сообщений, ни отметки о прочтении.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

use super::projects::refuse_frozen;
use super::{can_write, can_write_project, ActiveUser, Admin, AppError, AppState, Found, User};
use crate::access::can_read;
use crate::auth::hash_password;
use crate::chat::{
    parse_command, Chat, ChatCommand, ChatUser, LastMessage, Message, NewMessage, SessionError,
    USER_HUMAN,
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
        return Err(StatusCode::BAD_REQUEST.into());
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
        return Err(StatusCode::BAD_REQUEST.into());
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

/// Сменить пароль локальной учётки: только глобальный админ. Пароль у ботов
/// не задаётся — 400; нет пользователя — 404.
pub(super) async fn set_user_password(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetPasswordRequest>,
) -> Result<Json<ChatUser>, AppError> {
    let user = state.chat_store.get_user(id).await.found()?;
    if user.kind != USER_HUMAN || payload.password.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    let hash = hash_password(&payload.password);
    state.chat_store.set_user_password(id, &hash).await?;
    Ok(Json(user))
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
    Admin(me): Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetActiveRequest>,
) -> Result<Json<ChatUser>, AppError> {
    if me == id && !payload.active {
        return Err(AppError::Text(
            StatusCode::CONFLICT,
            "себя деактивировать нельзя: это делает другой админ".into(),
        ));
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

/// Текущий пользователь (по токену/куке). Веб-клиент берёт его из `/users/me`
/// для отображения в шапке; он же — проба доступа (401 = нужен вход).
pub(super) async fn me(
    User(user_id): User,
    State(state): State<AppState>,
) -> Result<Json<ChatUser>, AppError> {
    user(&state, user_id).await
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
}

pub(super) async fn list_chats(
    User(user_id): User,
    State(state): State<AppState>,
) -> Result<Json<Vec<ChatListItem>>, AppError> {
    let mut chats = Vec::new();
    for chat in state.chat_store.list_chats().await? {
        if can_read(&state.chat_store, &chat, user_id).await {
            chats.push(chat);
        }
    }
    let mut last = state.chat_store.last_messages().await?;
    let unread = state.chat_store.unread_counts(user_id).await?;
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
                chat,
            })
            .collect(),
    ))
}

/// Что сейчас происходит в чатах: открытые вопросы агентов (чат, сообщение) и
/// идущие прогоны (чат, пользователь агента).
struct Activity {
    pending: Vec<(i64, i64)>,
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
    participants: Vec<ChatUser>,
    threads: Vec<ChatDetail>,
    /// Пользователи, чьи агенты сейчас работают в чате.
    working: Vec<ChatUser>,
    /// Может ли смотрящий писать в чат — только у самого чата, не у нитей.
    #[serde(skip_serializing_if = "Option::is_none")]
    can_write: Option<bool>,
    /// Имя дежурного, который ответит смотрящему без обращения, — у самого чата.
    #[serde(skip_serializing_if = "Option::is_none")]
    duty: Option<String>,
}

#[derive(Serialize)]
struct MessageView {
    #[serde(flatten)]
    message: Message,
    /// Вопрос агента, который ещё ждёт ответа.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pending_question: bool,
}

pub(super) async fn get_chat(
    User(user_id): User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<ChatDetail>, AppError> {
    let chat = visible_chat(&state, id, user_id).await?;
    let activity = Activity::load(&state).await?;
    let mut detail = chat_detail(&state, &activity, chat).await?;
    let writes = can_write(&state, id, user_id).await;
    detail.can_write = Some(writes);
    if writes {
        let (chats, platform) = (&state.chat_store, &state.platform);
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
    chat: Chat,
) -> Result<ChatDetail, AppError> {
    let mut threads = Vec::new();
    for thread in state.chat_store.list_threads(chat.id).await? {
        threads.push(Box::pin(chat_detail(state, activity, thread)).await?);
    }
    let messages = state.chat_store.list_messages(chat.id).await?;
    let working = activity.working.iter().filter(|(id, _)| *id == chat.id);
    Ok(ChatDetail {
        messages: messages
            .into_iter()
            .map(|message| MessageView {
                pending_question: activity.pending.iter().any(|(_, q)| *q == message.id),
                message,
            })
            .collect(),
        participants: state.chat_store.list_participants(chat.id).await?,
        threads,
        working: working.map(|(_, user)| user.clone()).collect(),
        can_write: None,
        duty: None,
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
/// поставит на неё проект.
pub(super) async fn open_session(
    ActiveUser(user_id): ActiveUser,
    State(state): State<AppState>,
    Json(payload): Json<OpenSessionRequest>,
) -> Result<Json<Chat>, AppError> {
    let project = state.platform.get_project(payload.project_id).await;
    refuse_frozen(&project.found()?)?;
    if !can_write_project(&state, payload.project_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let chat = state
        .chat_store
        .open_session(payload.project_id, payload.title.as_deref(), user_id)
        .await?;
    let events = &state.centrifuge;
    events
        .publish_lifecycle(&state.chat_store, "session_opened", chat.id)
        .await;
    Ok(Json(chat))
}

#[derive(Deserialize)]
pub struct OpenPrivateChatRequest {
    #[serde(default)]
    pub title: Option<String>,
}

/// Открыть закрытый чат с суперадмином — без проекта: только суперпользователь
/// (иначе 403). Суперадмин не назначен — 409: отвечать в чате было бы некому.
pub(super) async fn open_private_chat(
    Admin(user_id): Admin,
    State(state): State<AppState>,
    Json(payload): Json<OpenPrivateChatRequest>,
) -> Result<Json<Chat>, AppError> {
    let Some(superadmin) = state.platform.superadmin().await? else {
        let reason = "суперадмин не назначен: назначь им бота на странице «Агенты»";
        return Err(AppError::Text(StatusCode::CONFLICT, reason.into()));
    };
    let chats = &state.chat_store;
    let chat = chats
        .open_private_chat(payload.title.as_deref(), user_id)
        .await?;
    chats
        .ensure_participant(chat.id, superadmin.user_id)
        .await?;
    let events = &state.centrifuge;
    events
        .publish_lifecycle(chats, "session_opened", chat.id)
        .await;
    Ok(Json(chat))
}

/// Закрыть чат: только владелец или глобальный админ (иначе 403).
pub(super) async fn close_chat(
    ActiveUser(user_id): ActiveUser,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    visible_chat(&state, id, user_id).await?;
    state.chat_store.close_session(id, user_id).await?;
    let events = &state.centrifuge;
    events
        .publish_lifecycle(&state.chat_store, "session_closed", id)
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
        hidden: &hidden_from_shortcuts(&state, &payload.body).await,
        parent_id: payload.parent_id,
        uploads: &payload.files,
        voices: &payload.voices,
        ..payload.body.as_str().into()
    };
    let sent = state.chat_store.send_message(chat_id, user_id, new).await?;
    let message = sent.ok_or(StatusCode::BAD_REQUEST)?;
    // Команда — обычное сообщение с дополнительной реакцией: чужой чат `#end`
    // не закрывает, но сообщением остаётся.
    let closed = parse_command(&payload.body) == Some(ChatCommand::End)
        && match state.chat_store.close_session(chat_id, user_id).await {
            Ok(()) => true,
            Err(SessionError::Forbidden) => false,
            Err(e) => return Err(AppError::internal(e)),
        };
    // Чат не знает про агентов: только публикует событие в каналы. Подписчик
    // (`aga agent`) сам решает, запускать ли агента по привязке к автору.
    let events = &state.centrifuge;
    events.publish_message(&state.chat_store, &message).await;
    if closed {
        events
            .publish_lifecycle(&state.chat_store, "session_closed", chat_id)
            .await;
    }
    Ok(Json(SendMessageResponse { message }))
}

#[derive(Deserialize)]
pub struct StartThreadRequest {
    pub title: String,
    pub body: String,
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
    Json(StartThreadRequest { title, body }): Json<StartThreadRequest>,
) -> Result<Json<StartThreadResponse>, AppError> {
    let origin = state.chat_store.get_message(message_id).await.found()?;
    if !can_write(&state, origin.chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let hidden = hidden_from_shortcuts(&state, &body).await;
    let started = state
        .chat_store
        .start_thread(message_id, &title, &body, &hidden, user_id)
        .await?;
    let (chat, message) = started.ok_or(StatusCode::BAD_REQUEST)?;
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

/// Скрытая часть сообщения из сокращений: каждое слово `/имя` в тексте
/// добавляет текст привязанного сокращения (одно имя — один раз). Неизвестные
/// имена и пустой текст пропускаются.
async fn hidden_from_shortcuts(state: &AppState, body: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for name in crate::chat::shortcut_names(body) {
        if let Ok(Some(content)) = state.platform.shortcut_text(&name).await {
            if !content.is_empty() {
                parts.push(content);
            }
        }
    }
    parts.join("\n")
}
