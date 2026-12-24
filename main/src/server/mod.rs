//! HTTP API ядра (Axum). Хендлеры разбиты по доменам:
//! - `projects` — проекты и их команда;
//! - `teams` — команды: члены, история состава;
//! - `agents` — агенты пользователей: привязка, настройки, выключатель;
//! - `llm` — подключения к LLM и дефолтная LLM;
//! - `mcp` — каталог MCP-серверов и проверка их инструментов;
//! - `capabilities` — каталог способностей: скиллы, сокращения, история;
//! - `sso` — вход веб-клиента через Keycloak (`/auth/*`);
//! - `chat` — пользователи, чаты, сообщения, нити, шаринг, артефакты;
//! - `workstations` — станции, содержимое и изменения проекта, трасса;
//! - `git` — git проектов по smart HTTP для станций (доступ команды агента);
//! - `files` — файлы проекта, чата и личные: по правам, по адресу с секретом,
//!   со станции;
//! - `apps` — опубликованные приложения: прокси по хосту запроса, список;
//! - `env` — переменные окружения и секреты проекта, оповещение
//!   агентов-админов;
//! - `error` — `AppError`: ошибка хендлеров (причина 500 — в лог, не клиенту).
//!
//! Здесь — состояние (`AppState`), вся таблица маршрутов (`create_router`),
//! гейт токена и общие помощники хендлеров.
//!
//! # Аутентификация — гейт роутера, роли — в хендлерах
//!
//! Хосты зоны публикаций роутер не обслуживает — они уходят в приложения
//! станций (`apps`). Все роуты, кроме `/auth/*` и `/healthz`, закрыты middleware `require_token`
//! (при включённом входе без действительного токена — 401 ещё до хендлера;
//! неизвестный путь — 404); хендлеры сами берут пользователя (`current_user`).
//! Настройки платформы — только админ (`require_admin`: суперпользователь из БД
//! / realm-роль `admin` при SSO / аноним-супер, если вход выключен, иначе 403):
//! создание/правка/удаление `/llms` и `/mcp-servers`, `POST
//! /settings/llm-default`, заморозка проекта. Участник читает эти списки, но
//! ключи `api_key` LLM и MCP наружу не отдаются — только признак `has_api_key`
//! (`LlmConnectionView`/`McpServerView`); в PATCH поле `api_key` без значения
//! (`null`/нет поля) оставляет ключ, `""` — удаляет.

use axum::{
    extract::State,
    http::{
        header::{AUTHORIZATION, CONTENT_TYPE},
        HeaderMap, HeaderValue, Method, StatusCode,
    },
    response::Response,
    routing::{get, post},
    Router,
};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::auth;
use crate::centrifuge::CentrifugeClient;
use crate::chat::ChatStore;
use crate::cluster::Cluster;
use crate::config::Config;
use crate::platform::PlatformStore;
use crate::trace::TraceStore;

mod agents;
mod apps;
mod capabilities;
mod chat;
mod env;
mod error;
mod files;
mod git;
mod llm;
mod mcp;
mod projects;
mod sso;
mod teams;
mod workstations;

#[cfg(test)]
mod tests;

use agents::{
    create_agent, get_agent, list_agents, set_agent_admin, set_agent_enabled, update_agent,
};
use capabilities::{
    capability_history, create_shortcut, create_skill, delete_shortcut, delete_skill, get_shortcut,
    get_skill, list_shortcuts, list_skills, update_shortcut, update_skill,
};
use chat::{
    add_participant, close_chat, connection_jwt, create_bot, create_chat, create_local_user,
    get_chat, get_user, list_chat_messages, list_chats, list_users, mark_chat_read, me,
    message_artifacts, open_session, post_message_to_parent, remove_participant, send_message,
    set_user_active, set_user_password, share_message, start_message_thread,
};
use error::AppError;
use llm::{
    create_llm_connection, delete_llm_connection, get_llm_connection, list_llm_connections,
    set_llm_default, update_llm_connection,
};
use mcp::{
    create_mcp_server, delete_mcp_server, get_mcp_server, list_mcp_servers, mcp_server_tools,
    update_mcp_server,
};
use projects::{
    create_project, create_project_git, get_project, list_projects, project_branches,
    project_history, pull_project_external, push_project_external, rename_project,
    set_project_external, set_project_frozen, set_project_team,
};
use sso::{auth_callback, auth_config, auth_local_login, auth_login, auth_logout, auth_refresh};
use teams::{
    add_team_member, create_team, get_team, list_teams, remove_team_member, rename_team,
    team_history,
};
use workstations::{
    get_trace, list_workstations, workstation_changes, workstation_file, workstation_tree,
};

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub platform: PlatformStore,
    pub trace_store: TraceStore,
    pub chat_store: ChatStore,
    pub cluster: Cluster,
    /// Клиент Centrifugo (реальное время для чата). Не настроен — `disabled()`.
    pub centrifuge: CentrifugeClient,
    /// Верификатор JWT против JWKS; обновляется фоновой задачей (Keycloak
    /// пересоздаёт ключ подписи при переимпорте realm). None — SSO выключен.
    pub sso_verifier: Arc<RwLock<Option<auth::JwtVerifier>>>,
    /// Локальный вход (логин/пароль из БД): подпись и проверка HMAC-токенов.
    /// None — локальный вход выключен (`auth.local: false`).
    pub local_auth: Option<auth::LocalAuth>,
    /// Origin веб-клиента (front/): CORS-источник и адрес возврата токена после SSO.
    pub front_url: String,
    /// Git-репозитории проектов в ядре.
    pub git: crate::git_host::GitHost,
    /// Байты файлов ядра (S3 или папка).
    pub files: crate::blobs::Blobs,
    /// Зона публикаций: хосты, по которым открываются приложения станций.
    pub apps_zone: crate::apps::Zone,
    /// Сетевой адрес станции (`Cluster::pod_host`); тесты подставляют свой.
    pub station_host: fn(&Cluster, i64) -> String,
}

/// Текущий пользователь: без SSO — аноним-суперпользователь; с SSO —
/// участник из токена. Недействительный токен — 401.
async fn current_user(state: &AppState, headers: &HeaderMap) -> Result<i64, StatusCode> {
    let verifier = state.sso_verifier.read().await;
    auth::resolve_user(
        headers,
        &state.chat_store,
        verifier.as_ref(),
        state.local_auth.as_ref(),
    )
    .await
}

/// Текущий пользователь с именем для истории изменений каталога: имя
/// фиксируется в момент правки, чтобы историю не исказили переименования.
/// Деактивированный каталог не правит — 403.
async fn current_actor(state: &AppState, headers: &HeaderMap) -> Result<(i64, String), AppError> {
    let id = current_user(state, headers).await?;
    require_active(state, id).await?;
    let name = state
        .chat_store
        .get_user(id)
        .await?
        .map(|u| u.name)
        .unwrap_or_else(|| format!("#{id}"));
    Ok((id, name))
}

/// Текущий пользователь-админ: realm-роль `admin` (суперпользователь чата);
/// без SSO — аноним-суперпользователь. Не админ или деактивирован — 403.
/// Настройки платформы
/// (подключения к LLM, каталог MCP, удаление проектов) меняет только админ:
/// подменой url LLM участник мог бы уводить контекст всех агентов.
async fn require_admin(state: &AppState, headers: &HeaderMap) -> Result<i64, AppError> {
    let id = current_user(state, headers).await?;
    if !state.chat_store.is_super_user(id).await? {
        return Err(StatusCode::FORBIDDEN.into());
    }
    require_active(state, id).await?;
    Ok(id)
}

/// Деактивированный пользователь никуда не пишет — 403.
async fn require_active(state: &AppState, user_id: i64) -> Result<(), AppError> {
    if state.chat_store.is_active(user_id).await? {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN.into())
    }
}

/// Ключ из запроса правки: не задан (`null`/нет поля) — оставить прежний,
/// пустая строка — удалить, иначе — новый. Ключи наружу не отдаются, поэтому
/// форма правки их не знает и не должна затирать.
fn merge_secret(new: Option<String>, old: Option<String>) -> Option<String> {
    match new {
        None => old,
        Some(k) if k.trim().is_empty() => None,
        Some(k) => Some(k),
    }
}

/// Ключ из запроса создания: пустая строка — ключа нет.
fn new_secret(key: Option<String>) -> Option<String> {
    key.filter(|k| !k.trim().is_empty())
}

/// Предел размера файла, загружаемого в ядро (проект, чат, личные).
const FILE_MAX_BYTES: usize = 200 * 1024 * 1024;

pub fn create_router(state: AppState) -> Router {
    // SPA (front/) живёт на другом origin — CORS пропускает только его: у
    // каждого стенда свой адрес, SPA соседнего стенда сюда не ходит.
    let origin = state
        .front_url
        .parse::<HeaderValue>()
        .unwrap_or_else(|_| HeaderValue::from_static("http://dev.localhost"));
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::exact(origin))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([CONTENT_TYPE, AUTHORIZATION]);
    // Публичные роуты: вход через SSO и проба живости. Всё остальное — за
    // гейтом `require_token` (route_layer: неизвестный путь — 404, не 401).
    // Git станций — тоже мимо гейта SSO: вход по доступу команды агента,
    // его проверяет сам хендлер; размер пуша не ограничен лимитом тела.
    let public = Router::new()
        .route("/healthz", get(healthz))
        .route(
            "/git/:repo/*rest",
            get(git::git_http)
                .post(git::git_http)
                .layer(axum::extract::DefaultBodyLimit::disable()),
        )
        // Файлы по адресу с секретной частью — без входа: адрес и есть доступ.
        .route("/f/*path", get(files::by_address))
        // Файлы со станции — по доступу команды агента (проверяет хендлер).
        .route(
            "/station/files/:area",
            get(files::station_get)
                .put(files::station_put)
                .layer(axum::extract::DefaultBodyLimit::max(FILE_MAX_BYTES)),
        )
        .route("/station/env", get(env::station_list))
        .route(
            "/station/env/:name",
            axum::routing::put(env::station_set).delete(env::station_delete),
        )
        .route(
            "/station/attach",
            post(files::station_attach).layer(axum::extract::DefaultBodyLimit::max(FILE_MAX_BYTES)),
        )
        // === Вход веб-клиента: локальный (логин/пароль) и опциональный SSO ===
        .route("/auth/config", get(auth_config))
        .route("/auth/login", get(auth_login).post(auth_local_login))
        .route("/auth/callback", get(auth_callback))
        .route("/auth/refresh", post(auth_refresh))
        .route("/auth/logout", get(auth_logout));
    let protected = Router::new()
        .route("/trace/:task_id", get(get_trace))
        .route("/projects", get(list_projects).post(create_project))
        // Удаления проекта нет — админ его замораживает.
        .route("/projects/:id", get(get_project).patch(rename_project))
        .route("/projects/:id/history", get(project_history))
        .route("/projects/:id/frozen", post(set_project_frozen))
        .route("/projects/:id/team", post(set_project_team))
        // Git проекта в ядре (заводит админ) и внешний репозиторий (ведёт админ).
        .route(
            "/projects/:id/git",
            get(project_branches).post(create_project_git),
        )
        .route(
            "/projects/:id/external",
            axum::routing::patch(set_project_external),
        )
        .route("/projects/:id/external/push", post(push_project_external))
        .route("/projects/:id/external/pull", post(pull_project_external))
        // Переменные проекта (член команды) и секреты (админ).
        .route("/projects/:id/env", get(env::list_env))
        // Какие значения сейчас на станциях (без самих значений).
        .route("/projects/:id/env-stations", get(env::env_on_stations))
        .route(
            "/projects/:id/env/:name",
            axum::routing::put(env::set_variable).delete(env::delete_variable),
        )
        .route(
            "/projects/:id/secrets/:name",
            axum::routing::put(env::set_secret).delete(env::delete_secret),
        )
        // Опубликованные приложения проекта; публикует и снимает агент-админ.
        .route("/projects/:id/apps", get(apps::project_apps))
        // Файлы ядра: проекта, чата и личные (по правам).
        .route(
            "/files/:area/:owner",
            get(files::list_files)
                .put(files::put_file)
                .layer(axum::extract::DefaultBodyLimit::max(FILE_MAX_BYTES)),
        )
        .route(
            "/messages/:id/files",
            axum::routing::put(files::attach_file)
                .layer(axum::extract::DefaultBodyLimit::max(FILE_MAX_BYTES)),
        )
        // === Команды: члены без ролей, история состава (правит админ) ===
        .route("/teams", get(list_teams).post(create_team))
        .route("/teams/:id", get(get_team).patch(rename_team))
        .route("/teams/:id/history", get(team_history))
        .route("/teams/:id/members", post(add_team_member))
        .route(
            "/teams/:id/members/:user_id",
            axum::routing::delete(remove_team_member),
        )
        // === Агенты: привязаны к пользователю, отвечают за него ===
        .route("/agents", get(list_agents).post(create_agent))
        // Удаления агента нет — его выключают.
        .route("/agents/:id", get(get_agent).patch(update_agent))
        .route("/agents/:id/enabled", post(set_agent_enabled))
        .route("/agents/:id/admin", post(set_agent_admin))
        // === Подключения к LLM ===
        // Имя, url API, ключ и модель. Агент ссылается на подключение;
        // без него агент ходит к дефолтной LLM (одно из подключений отмечается
        // на странице «LLM»; env-дефолта больше нет).
        .route(
            "/llms",
            get(list_llm_connections).post(create_llm_connection),
        )
        .route(
            "/llms/:id",
            get(get_llm_connection)
                .delete(delete_llm_connection)
                .patch(update_llm_connection),
        )
        .route("/settings/llm-default", post(set_llm_default))
        // === Каталог MCP-серверов ===
        // http (Streamable HTTP по url) или stdio (команда в воркстейшне
        // агента). Агент набора получает инструменты серверов по имени.
        .route(
            "/mcp-servers",
            get(list_mcp_servers).post(create_mcp_server),
        )
        .route(
            "/mcp-servers/:id",
            get(get_mcp_server)
                .patch(update_mcp_server)
                .delete(delete_mcp_server),
        )
        .route("/mcp-servers/:id/tools", get(mcp_server_tools))
        // === Каталог способностей (скиллы и сокращения) ===
        // У записи одно текущее содержимое и история изменений (кто, когда и
        // что сделал). ?deleted=1 — список «Удалённые» (история переживает
        // удаление). Фиксации версий нет: агент всегда берёт последнее.
        .route("/skills", get(list_skills).post(create_skill))
        .route(
            "/skills/:id",
            get(get_skill).patch(update_skill).delete(delete_skill),
        )
        .route("/skills/:id/history", get(capability_history))
        // === Сокращения (shortcuts) ===
        // Глобальный перечень: при отправке сообщения слово `/имя` добавляет
        // привязанный текст в скрытую часть сообщения. Живёт в том же каталоге,
        // что скиллы и сокращения (kind='shortcut'), с той же историей изменений;
        // агентам не даётся. Имя — без пробелов, уникально.
        .route("/shortcuts", get(list_shortcuts).post(create_shortcut))
        .route(
            "/shortcuts/:id",
            get(get_shortcut)
                .patch(update_shortcut)
                .delete(delete_shortcut),
        )
        .route("/shortcuts/:id/history", get(capability_history))
        // === Модель чата ===
        .route("/users", get(list_users).post(create_bot))
        .route("/users/local", post(create_local_user))
        .route("/users/me", get(me))
        .route("/users/:id", get(get_user))
        .route("/users/:id/active", post(set_user_active))
        .route("/users/:id/password", post(set_user_password))
        .route("/connection-jwt/", get(connection_jwt))
        .route("/chats", get(list_chats).post(create_chat))
        .route("/chats/:id", get(get_chat))
        .route("/chats/:id/close", post(close_chat))
        .route("/chats/:id/read", post(mark_chat_read))
        // Сессия — чат проекта; станцию под работу занимает агент.
        .route("/sessions", post(open_session))
        .route(
            "/chats/:id/messages",
            get(list_chat_messages).post(send_message),
        )
        .route("/chats/:id/participants", post(add_participant))
        .route(
            "/chats/:id/participants/:uid",
            axum::routing::delete(remove_participant),
        )
        .route("/messages/:id/share", post(share_message))
        .route("/messages/:id/thread", post(start_message_thread))
        .route("/messages/:id/to-parent", post(post_message_to_parent))
        .route("/messages/:id/artifacts", get(message_artifacts))
        .route("/workstations", get(list_workstations))
        // === Просмотр содержимого проекта в воркстейшне ===
        .route("/workstations/:id/tree", get(workstation_tree))
        .route("/workstations/:id/file", get(workstation_file))
        .route("/workstations/:id/changes", get(workstation_changes))
        // === Настройки: публичный SSH-ключ aga ===
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_token,
        ));
    // Публикации — снаружи всего, в том числе CORS: их хосты — не API.
    let by_host = axum::middleware::from_fn_with_state(state.clone(), apps::by_host);
    public
        .merge(protected)
        .layer(cors)
        .layer(by_host)
        .with_state(state)
}

/// Гейт аутентификации всех непубличных роутов: при включённом SSO запрос
/// без действительного токена получает 401 ещё до хендлера. Хендлеры всё равно
/// берут пользователя через `current_user` (и роли — через `require_admin`);
/// гейт лишь не даёт новому роуту остаться открытым по забывчивости.
async fn require_token(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<Response, StatusCode> {
    {
        let verifier = state.sso_verifier.read().await;
        auth::check_token(
            request.headers(),
            verifier.as_ref(),
            state.local_auth.as_ref(),
        )?;
    }
    Ok(next.run(request).await)
}

/// Проба живости HTTP-сервера (k8s readiness/liveness): без авторизации и БД.
async fn healthz() -> &'static str {
    "ok"
}

// === Permission helpers ===

/// Читать чат можно всем: персональной видимости нет, участники видят
/// все сессии всех проектов.
async fn can_read(_state: &AppState, _chat_id: i64, _user_id: i64) -> bool {
    true
}

/// Писать в чат: суперпользователь — всюду; в чат проекта — член команды
/// проекта; в общий чат — участник; закрытый — никто (см. `access`). Тем же
/// правилом рантайм решает, отвечать ли агенту за пользователя.
async fn can_write(state: &AppState, chat_id: i64, user_id: i64) -> bool {
    crate::access::can_write(&state.chat_store, &state.platform, chat_id, user_id).await
}

/// Писать в сам проект (файлы, git, переменные) — см. `access`.
async fn can_write_project(state: &AppState, project_id: i64, user_id: i64) -> bool {
    crate::access::can_write_project(&state.chat_store, &state.platform, project_id, user_id).await
}

/// Событие жизненного цикла чата (создание чата, открытие/закрытие сессии) —
/// в общий канал, best-effort: подписчик (веб-клиент) по нему обновляет список.
async fn publish_lifecycle(state: &AppState, action: &str, chat_id: i64) {
    let channel = state.centrifuge.channel();
    state
        .centrifuge
        .publish(
            &channel,
            crate::centrifuge::lifecycle_payload(action, chat_id),
        )
        .await;
}
