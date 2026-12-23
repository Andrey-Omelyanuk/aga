//! Модель чата: пользователи (`/users`, `/users/me`), connection-JWT
//! Centrifugo, чаты, сообщения и команды, нити, шаринг, артефакты.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

use super::{
    can_read, can_write, current_user, publish_lifecycle, require_active, require_admin, AppError,
    AppState,
};
use crate::chat::{
    parse_command, Chat, ChatCommand, ChatUser, LastMessage, Message, SessionError, UserError,
};

// === Модель чата ===

/// Пользователи aga: люди и боты, с видом (`kind`) и активностью. С SSO
/// сначала подтягиваются пользователи realm Keycloak (`sso_users`): виден и
/// тот, кто ни разу не входил. Сбой Keycloak список не ломает.
pub(super) async fn list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<crate::chat::ChatUser>>, AppError> {
    current_user(&state, &headers).await?;
    sync_sso_users(&state).await;
    Ok(Json(state.chat_store.list_users().await?))
}

/// Подтянуть пользователей realm (с SSO). Сбой Keycloak — только лог.
async fn sync_sso_users(state: &AppState) {
    if let Some(sso) = state.config.sso.as_ref().filter(|s| s.enabled) {
        if let Err(e) = crate::sso_users::sync(sso, &state.chat_store).await {
            tracing::warn!("пользователи Keycloak не подтянуты: {e}");
        }
    }
}

#[derive(Deserialize)]
pub struct CreateBotRequest {
    pub name: String,
}

/// Завести бота — пользователя без входа: только глобальный админ (иначе 403).
/// Имя — непустое, без пробелов (иначе `@имя` не набрать) — 400; занятое
/// любым пользователем, в том числе ещё не входившим пользователем realm, — 409.
pub(super) async fn create_bot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateBotRequest>,
) -> Result<Json<ChatUser>, AppError> {
    require_admin(&state, &headers).await?;
    let name = payload.name.trim();
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    // Логины realm, которые ещё не входили, тоже занимают имя.
    sync_sso_users(&state).await;
    let id = match state.chat_store.create_bot(name).await {
        Ok(id) => id,
        Err(UserError::NameTaken) => return Err(StatusCode::CONFLICT.into()),
        Err(UserError::Db(e)) => return Err(AppError::internal(e)),
    };
    let user = state
        .chat_store
        .get_user(id)
        .await?
        .ok_or_else(|| AppError::internal(format!("created bot {id} not found")))?;
    Ok(Json(user))
}

#[derive(Deserialize)]
pub struct CreateLocalUserRequest {
    pub name: String,
    pub password: String,
    #[serde(default)]
    pub is_super_user: bool,
}

/// Завести человека для локального входа (логин + пароль): только глобальный
/// админ. Имя — непустое, без пробелов; пароль — непустой; занятое имя — 409.
pub(super) async fn create_local_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateLocalUserRequest>,
) -> Result<Json<ChatUser>, AppError> {
    require_admin(&state, &headers).await?;
    let name = payload.name.trim();
    if name.is_empty() || name.chars().any(char::is_whitespace) || payload.password.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    sync_sso_users(&state).await;
    let hash = crate::auth::hash_password(&payload.password);
    let id = match state
        .chat_store
        .insert_local_user(name, payload.is_super_user, &hash)
        .await
    {
        Ok(id) => id,
        Err(UserError::NameTaken) => return Err(StatusCode::CONFLICT.into()),
        Err(UserError::Db(e)) => return Err(AppError::internal(e)),
    };
    let user = state
        .chat_store
        .get_user(id)
        .await?
        .ok_or_else(|| AppError::internal(format!("created user {id} not found")))?;
    Ok(Json(user))
}

#[derive(Deserialize)]
pub struct SetPasswordRequest {
    pub password: String,
}

/// Сменить пароль локальной учётки: только глобальный админ. Пароль у ботов
/// не задаётся — 400; нет пользователя — 404.
pub(super) async fn set_user_password(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SetPasswordRequest>,
) -> Result<Json<ChatUser>, AppError> {
    require_admin(&state, &headers).await?;
    let user = state
        .chat_store
        .get_user(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    if user.kind != crate::chat::USER_HUMAN || payload.password.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    let hash = crate::auth::hash_password(&payload.password);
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
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SetActiveRequest>,
) -> Result<Json<ChatUser>, AppError> {
    let me = require_admin(&state, &headers).await?;
    if me == id && !payload.active {
        return Err(AppError::Text(
            StatusCode::CONFLICT,
            "себя деактивировать нельзя: это делает другой админ".into(),
        ));
    }
    if !state.chat_store.set_user_active(id, payload.active).await? {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let user = state
        .chat_store
        .get_user(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(user))
}

pub(super) async fn get_user(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<crate::chat::ChatUser>, AppError> {
    current_user(&state, &headers).await?;
    let user = state
        .chat_store
        .get_user(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(user))
}

/// Текущий пользователь (по токену/куке). Веб-клиент берёт его из `/users/me`
/// для отображения в шапке; он же — проба доступа (401 = нужен вход).
pub(super) async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<crate::chat::ChatUser>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let user = state
        .chat_store
        .get_user(user_id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(user))
}

#[derive(Serialize)]
pub(super) struct ConnectionJwtResponse {
    token: String,
}

/// Connection-JWT для веб-клиента Centrifuge. Только для аутентифицированных
/// (current_user → 401 без токена); Centrifugo не настроен — 404, клиент
/// деградирует молча.
pub(super) async fn connection_jwt(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ConnectionJwtResponse>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    if !state.centrifuge.is_configured() {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let token = state.centrifuge.connection_jwt(user_id)?;
    Ok(Json(ConnectionJwtResponse { token }))
}

#[derive(Deserialize)]
pub struct CreateChatRequest {
    #[serde(default)]
    pub title: Option<String>,
}

pub(super) async fn create_chat(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateChatRequest>,
) -> Result<Json<Chat>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    require_active(&state, user_id).await?;
    let chat = state
        .chat_store
        .create_chat(None, payload.title.as_deref(), user_id)
        .await?;
    publish_lifecycle(&state, "chat_created", chat.id).await;
    Ok(Json(chat))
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
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<ChatListItem>>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let chats = state.chat_store.list_chats_for_user(user_id).await?;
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
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<MarkReadRequest>,
) -> Result<StatusCode, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let chat = state
        .chat_store
        .get_chat(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    state
        .chat_store
        .mark_read(chat.root_id, user_id, payload.message_id)
        .await?;
    Ok(StatusCode::OK)
}

pub(super) async fn get_chat(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    if !can_read(&state, id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let activity = Activity::load(&state).await?;
    match chat_detail(&state, &activity, id).await {
        Some(mut detail) => {
            // Закрытый чат не пишет никто, даже админ (см. `insert_message`).
            let open = detail["chat"]["state"] == "OPEN";
            detail["can_write"] = (open && can_write(&state, id, user_id).await).into();
            Ok(Json(detail))
        }
        None => Err(StatusCode::NOT_FOUND.into()),
    }
}

/// Деталь чата: сам чат, сообщения, участники и начатые в нём нити.
/// Нити разворачиваются рекурсивно (своими сообщениями, участниками и
/// вложенными нитями) — страница родителя рисует их свёрнутыми у сообщения.
async fn chat_detail(
    state: &AppState,
    activity: &Activity,
    chat_id: i64,
) -> Option<serde_json::Value> {
    let chat = state.chat_store.get_chat(chat_id).await.ok()?;
    let messages = state.chat_store.list_messages(chat_id).await.ok()?;
    // Артефакты — в сообщения детали (`messages[].artifacts`), одним запросом
    // на чат: веб-клиент не запрашивает их по сообщению.
    let mut artifacts: std::collections::HashMap<i64, Vec<crate::chat::Artifact>> =
        std::collections::HashMap::new();
    for art in state
        .chat_store
        .list_chat_artifacts(chat_id)
        .await
        .unwrap_or_default()
    {
        artifacts.entry(art.message_id).or_default().push(art);
    }
    // Файлы, прикреплённые к сообщениям (`messages[].files`): файлы чата
    // лежат в его корне, нити делят их с корнем.
    let mut files: std::collections::HashMap<i64, Vec<crate::chat::FileEntry>> =
        std::collections::HashMap::new();
    for file in state
        .chat_store
        .chat_files(chat.as_ref().map(|c| c.root_id).unwrap_or(chat_id))
        .await
        .unwrap_or_default()
    {
        if let Some(message_id) = file.message_id {
            files.entry(message_id).or_default().push(file);
        }
    }
    let messages: Vec<serde_json::Value> = messages
        .into_iter()
        .map(|m| {
            let mut v = serde_json::to_value(&m).unwrap_or_default();
            if let Some(list) = artifacts.remove(&m.id) {
                v["artifacts"] = serde_json::to_value(list).unwrap_or_default();
            }
            if let Some(list) = files.remove(&m.id) {
                v["files"] = serde_json::to_value(list).unwrap_or_default();
            }
            // Вопрос агента, который ещё ждёт ответа.
            if activity.pending.iter().any(|(_, q)| *q == m.id) {
                v["pending_question"] = true.into();
            }
            v
        })
        .collect();
    let participants = state
        .chat_store
        .list_participants(chat_id)
        .await
        .unwrap_or_default();
    let working: Vec<&ChatUser> = activity
        .working
        .iter()
        .filter(|(id, _)| *id == chat_id)
        .map(|(_, user)| user)
        .collect();
    let mut threads = Vec::new();
    for thread in state.chat_store.list_threads(chat_id).await.ok()? {
        if let Some(detail) = chat_detail_boxed(state, activity, thread.id).await {
            threads.push(detail);
        }
    }
    Some(serde_json::json!({
        "chat": chat,
        "messages": messages,
        "participants": participants,
        "threads": threads,
        "working": working,
    }))
}

/// Рекурсия `chat_detail` через boxed-фьючер: бесконечный размер типа
/// (рекурсивный async fn) так не собирается.
fn chat_detail_boxed<'a>(
    state: &'a AppState,
    activity: &'a Activity,
    chat_id: i64,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<serde_json::Value>> + Send + 'a>> {
    Box::pin(chat_detail(state, activity, chat_id))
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
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<OpenSessionRequest>,
) -> Result<Json<Chat>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    require_active(&state, user_id).await?;
    let project = state
        .trace_store
        .get_project(payload.project_id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    // В замороженном проекте сессий не открывают.
    super::projects::refuse_frozen(&project)?;
    if !state.chat_store.is_super_user(user_id).await?
        && !crate::access::in_project_team(&state.trace_store, payload.project_id, user_id).await
    {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let chat = state
        .chat_store
        .open_session(payload.project_id, payload.title.as_deref(), user_id)
        .await?;
    publish_lifecycle(&state, "session_opened", chat.id).await;
    Ok(Json(chat))
}

pub(super) async fn close_chat(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, AppError> {
    let user_id = current_user(&state, &headers).await?;
    require_active(&state, user_id).await?;
    match state.chat_store.close_session(id, user_id).await {
        Ok(()) => {
            publish_lifecycle(&state, "session_closed", id).await;
            Ok(StatusCode::OK)
        }
        Err(SessionError::NotFound) => Err(StatusCode::NOT_FOUND.into()),
        Err(SessionError::Forbidden) => Err(StatusCode::FORBIDDEN.into()),
        Err(e) => Err(AppError::internal(e)),
    }
}

#[derive(Deserialize)]
pub struct SendMessageRequest {
    pub body: String,
    #[serde(default)]
    pub parent_id: Option<i64>,
}

#[derive(Serialize)]
pub struct SendMessageResponse {
    pub message: Message,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub invited: Vec<String>,
}

pub(super) async fn send_message(
    Path(chat_id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SendMessageRequest>,
) -> Result<Json<SendMessageResponse>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    if !can_write(&state, chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }

    let mut invited: Vec<String> = Vec::new();

    // Команды — обычные сообщения с дополнительной реакцией.
    if let Some(cmd) = parse_command(&payload.body) {
        match cmd {
            ChatCommand::Invite(name) => {
                if let Some(user) = state.chat_store.find_user_by_name(&name).await? {
                    state.chat_store.add_participant(chat_id, user.id).await?;
                    invited.push(name);
                }
            }
            ChatCommand::Kick(name) => {
                let is_super = state
                    .chat_store
                    .is_super_user(user_id)
                    .await
                    .unwrap_or(false);
                let is_owner = state
                    .chat_store
                    .is_owner(chat_id, user_id)
                    .await
                    .unwrap_or(false);
                if is_super || is_owner {
                    if let Some(user) = state.chat_store.find_user_by_name(&name).await? {
                        state
                            .chat_store
                            .remove_participant(chat_id, user.id)
                            .await?;
                    }
                }
            }
            ChatCommand::End => {
                let is_super = state
                    .chat_store
                    .is_super_user(user_id)
                    .await
                    .unwrap_or(false);
                let is_owner = state
                    .chat_store
                    .is_owner(chat_id, user_id)
                    .await
                    .unwrap_or(false);
                if is_super || is_owner {
                    state.chat_store.close_chat(chat_id).await?;
                }
            }
        }
    }

    let hidden = hidden_from_shortcuts(&state, &payload.body).await;
    if let Some(message) = state
        .chat_store
        .send_message(
            chat_id,
            user_id,
            &payload.body,
            &hidden,
            payload.parent_id,
            None,
        )
        .await?
    {
        // Чат не знает про агентов: только публикует событие в каналы. Подписчик
        // (`aga agent`) сам решает, запускать ли агента по привязке к автору.
        state
            .centrifuge
            .publish_message(chat_id, message.id, user_id)
            .await;

        Ok(Json(SendMessageResponse { message, invited }))
    } else {
        Err(StatusCode::BAD_REQUEST.into())
    }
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
    Path(message_id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<StartThreadRequest>,
) -> Result<Json<StartThreadResponse>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let Some(origin) = state.chat_store.get_message(message_id).await? else {
        return Err(StatusCode::NOT_FOUND.into());
    };
    if !can_write(&state, origin.chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let hidden = hidden_from_shortcuts(&state, &payload.body).await;
    let Some((chat, message)) = state
        .chat_store
        .start_thread(
            origin.chat_id,
            message_id,
            &payload.title,
            &payload.body,
            &hidden,
            user_id,
        )
        .await?
    else {
        return Err(StatusCode::BAD_REQUEST.into());
    };

    // Первое сообщение нити — обычное сообщение: событие уходит в каналы,
    // агент-процесс реагирует по привязке к автору, как в любом чате.
    // Обновление и родителю (появилась свёрнутая нить), и самой нити.
    state
        .centrifuge
        .publish_message(origin.chat_id, message.id, user_id)
        .await;
    state
        .centrifuge
        .publish_message(chat.id, message.id, user_id)
        .await;
    Ok(Json(StartThreadResponse { chat, message }))
}

/// Отправить сообщение нити в родительский чат: копия остаётся в нити,
/// в ленте родителя появляется её копия со ссылкой на сообщение-источник.
pub(super) async fn post_message_to_parent(
    Path(message_id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Message>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let Some(original) = state.chat_store.get_message(message_id).await? else {
        return Err(StatusCode::NOT_FOUND.into());
    };
    let Some(thread) = state.chat_store.get_chat(original.chat_id).await? else {
        return Err(StatusCode::NOT_FOUND.into());
    };
    let Some(parent_id) = thread.parent_id else {
        return Err(StatusCode::BAD_REQUEST.into());
    };
    if !can_write(&state, parent_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let Some(message) = state.chat_store.post_to_parent(message_id).await? else {
        return Err(StatusCode::BAD_REQUEST.into());
    };
    state
        .centrifuge
        .publish_message(parent_id, message.id, message.author_id)
        .await;
    Ok(Json(message))
}

pub(super) async fn list_chat_messages(
    Path(chat_id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<Message>>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    if !can_read(&state, chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    Ok(Json(state.chat_store.list_messages(chat_id).await?))
}

#[derive(Deserialize)]
pub struct AddParticipantRequest {
    pub user_id: i64,
}

pub(super) async fn add_participant(
    Path(chat_id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AddParticipantRequest>,
) -> Result<StatusCode, AppError> {
    let user_id = current_user(&state, &headers).await?;
    if !can_write(&state, chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    state
        .chat_store
        .add_participant(chat_id, payload.user_id)
        .await?;
    Ok(StatusCode::OK)
}

pub(super) async fn remove_participant(
    Path((chat_id, uid)): Path<(i64, i64)>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, AppError> {
    let user_id = current_user(&state, &headers).await?;
    require_active(&state, user_id).await?;
    let is_super = state
        .chat_store
        .is_super_user(user_id)
        .await
        .unwrap_or(false);
    let is_owner = state
        .chat_store
        .is_owner(chat_id, user_id)
        .await
        .unwrap_or(false);
    if !(is_super || is_owner) {
        return Err(StatusCode::FORBIDDEN.into());
    }
    if state.chat_store.remove_participant(chat_id, uid).await? {
        Ok(StatusCode::OK)
    } else {
        Err(StatusCode::NOT_FOUND.into())
    }
}

#[derive(Deserialize)]
pub struct ShareRequest {
    pub target_chat_id: i64,
}

pub(super) async fn share_message(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ShareRequest>,
) -> Result<Json<Message>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    // Нужна видимость исходного сообщения.
    let Some(original) = state.chat_store.get_message(id).await? else {
        return Err(StatusCode::NOT_FOUND.into());
    };
    if !can_read(&state, original.chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    // Нужен доступ к целевому чату.
    if !can_write(&state, payload.target_chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    match state
        .chat_store
        .share_message(payload.target_chat_id, id, user_id)
        .await?
    {
        Some(msg) => {
            state
                .centrifuge
                .publish_message(msg.chat_id, msg.id, msg.author_id)
                .await;
            Ok(Json(msg))
        }
        None => Err(StatusCode::BAD_REQUEST.into()),
    }
}

pub(super) async fn message_artifacts(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<crate::chat::Artifact>>, AppError> {
    current_user(&state, &headers).await?;
    Ok(Json(state.chat_store.list_artifacts(id).await?))
}

/// Скрытая часть сообщения из сокращений: каждое слово `/имя` в тексте
/// добавляет текст привязанного сокращения (одно имя — один раз). Неизвестные
/// имена и пустой текст пропускаются. Скрытая часть — заметка: в контекст
/// агентов (`build_context`) она не входит.
async fn hidden_from_shortcuts(state: &AppState, body: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for name in crate::chat::shortcut_names(body) {
        if let Ok(Some(content)) = state
            .trace_store
            .resolve_capability(crate::trace::CapabilityKind::Shortcut, &name)
            .await
        {
            if !content.is_empty() {
                parts.push(content);
            }
        }
    }
    parts.join("\n")
}
