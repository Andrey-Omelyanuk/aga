//! HTTP API ядра (Axum). Хендлеры разбиты по доменам:
//! - `projects` — проекты и их команда;
//! - `teams` — команды: члены, история состава;
//! - `agents` — агенты пользователей: привязка, настройки, выключатель;
//! - `llm` — подключения к LLM: дефолтное, для расшифровки голоса и для озвучки;
//! - `mcp` — каталог MCP-серверов и проверка их инструментов;
//! - `capabilities` — каталог способностей: скиллы, сокращения, история;
//! - `sso` — вход веб-клиента через Keycloak (`/auth/*`);
//! - `chat` — пользователи, чаты, сообщения, нити;
//! - `workstations` — станции, содержимое и изменения проекта, трасса;
//! - `git` — git проектов по smart HTTP для станций (доступ команды агента);
//! - `files` — файлы проекта, чата и личные: по правам, по адресу с секретом,
//!   со станции;
//! - `narration` — запись ответа дежурного в режиме «Общение»;
//! - `apps` — опубликованные приложения: прокси по хосту запроса, список;
//! - `plans` — планы проектов: список, история, отмена;
//! - `schedule` — задачи чата по расписанию: список в детали чата, отмена;
//! - `env` — переменные окружения и секреты проекта, оповещение бота-админа;
//! - `user` — кто пришёл с запросом и что ему можно: параметры хендлеров;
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
//! неизвестный путь — 404); пользователя и его права хендлер
//! берёт параметром (`user`: `User`, `ActiveUser`, `Admin`).
//! Настройки платформы — только админ (`Admin`: суперпользователь из БД
//! / realm-роль `admin` при SSO / аноним-супер, если вход выключен, иначе 403):
//! создание/правка/удаление `/llms` и `/mcp-servers`, `POST
//! /settings/llm-default`, `/settings/llm-speech` и `/settings/llm-narrator`,
//! голоса и их пробы (`/settings/narrator-*`), заморозка проекта. Участник читает эти списки, но
//! ключи `api_key` LLM и MCP наружу не отдаются — только признак `has_api_key`, а
//! админу и края ключа (`api_key_hint`, `platform::key_hint`;
//! `LlmConnectionView`/`McpServerView`); в PATCH поле `api_key` без значения
//! (`null`/нет поля) оставляет ключ, `""` — удаляет.

use axum::{
    extract::{DefaultBodyLimit, State},
    http::{
        header::{AUTHORIZATION, CONTENT_TYPE},
        HeaderValue, Method, StatusCode,
    },
    response::Response,
    routing::{delete, get, patch, post, put},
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
use crate::platform::{CapabilityKind, PlatformStore};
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
mod narration;
mod plans;
mod projects;
mod schedule;
mod sso;
mod teams;
mod user;
mod workstations;

#[cfg(test)]
pub(crate) mod tests;

use error::{AppError, Found};
use user::{ActiveUser, Admin, Author, IsAdmin, Station, User};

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
    /// Локальное распознавание речи (Whisper кластера). None — его нет.
    pub local_speech: Option<crate::speech::SpeechService>,
    /// Локальный голос для озвучки ответов — пока админ не выбрал подключение.
    pub local_narrator: Option<crate::narration::Narrator>,
    /// Зона публикаций: хосты, по которым открываются приложения станций.
    pub apps_zone: crate::apps::Zone,
    /// Сетевой адрес станции (`Cluster::pod_host`); тесты подставляют свой.
    pub station_host: fn(&Cluster, &str) -> String,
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
                .layer(DefaultBodyLimit::disable()),
        )
        // Файлы по адресу с секретной частью — без входа: адрес и есть доступ.
        .route("/f/*path", get(files::by_address))
        // Файлы со станции — по доступу команды агента (проверяет хендлер).
        .route(
            "/station/files/:area",
            get(files::station_get)
                .put(files::station_put)
                .layer(DefaultBodyLimit::max(FILE_MAX_BYTES)),
        )
        .route("/station/env", get(env::station_list))
        .route(
            "/station/env/:name",
            put(env::station_set).delete(env::station_delete),
        )
        .route(
            "/station/attach",
            post(files::station_attach).layer(DefaultBodyLimit::max(FILE_MAX_BYTES)),
        )
        .route(
            "/station/transcribe",
            post(files::station_transcribe).layer(DefaultBodyLimit::max(FILE_MAX_BYTES)),
        )
        // === Вход веб-клиента: локальный (логин/пароль) и опциональный SSO ===
        .route("/auth/config", get(sso::auth_config))
        .route("/auth/first-admin", post(sso::create_first_admin))
        .route(
            "/auth/login",
            get(sso::auth_login).post(sso::auth_local_login),
        )
        .route("/auth/callback", get(sso::auth_callback))
        .route("/auth/refresh", post(sso::auth_refresh))
        .route("/auth/logout", get(sso::auth_logout));
    let protected = Router::new()
        .route("/trace/:task_id", get(workstations::get_trace))
        .route(
            "/projects",
            get(projects::list_projects).post(projects::create_project),
        )
        // Удаления проекта нет — админ его замораживает.
        .route(
            "/projects/:id",
            get(projects::get_project).patch(projects::rename_project),
        )
        .route("/projects/:id/history", get(projects::project_history))
        .route("/projects/:id/frozen", post(projects::set_project_frozen))
        .route("/projects/:id/teams", post(projects::add_project_team))
        .route(
            "/projects/:id/teams/:team_id",
            delete(projects::remove_project_team),
        )
        // Git проекта в ядре (заводит админ) и внешний репозиторий (ведёт админ).
        .route(
            "/projects/:id/git",
            get(projects::project_branches).post(projects::create_project_git),
        )
        .route(
            "/projects/:id/external",
            patch(projects::set_project_external),
        )
        .route(
            "/projects/:id/external/push",
            post(projects::push_project_external),
        )
        .route(
            "/projects/:id/external/pull",
            post(projects::pull_project_external),
        )
        // Переменные проекта (член команды) и секреты (админ).
        .route("/projects/:id/env", get(env::list_env))
        // Какие значения сейчас на станциях (без самих значений).
        .route("/projects/:id/env-stations", get(env::env_on_stations))
        .route(
            "/projects/:id/env/:name",
            put(env::set_variable).delete(env::delete_variable),
        )
        .route(
            "/projects/:id/secrets/:name",
            put(env::set_secret).delete(env::delete_secret),
        )
        // Опубликованные приложения проекта; публикует и снимает бот-админ.
        .route("/projects/:id/apps", get(apps::project_apps))
        // Планы: ведут их агенты, человек может только отменить.
        .route("/plans", get(plans::list_plans))
        .route("/plans/:id/history", get(plans::plan_history))
        .route("/plans/:id/cancel", post(plans::cancel_plan))
        .route(
            "/scheduled-tasks/:id/cancel",
            post(schedule::cancel_scheduled_task),
        )
        // Файлы ядра: проекта, чата и личные (по правам).
        .route(
            "/files/:area/:owner",
            get(files::list_files)
                .put(files::put_file)
                .layer(DefaultBodyLimit::max(FILE_MAX_BYTES)),
        )
        .route(
            "/chats/:id/files",
            put(files::upload_to_chat).layer(DefaultBodyLimit::max(FILE_MAX_BYTES)),
        )
        .route(
            "/chats/:id/files/:upload_id/transcript",
            post(files::transcribe_upload),
        )
        // === Команды: члены без ролей, история состава (правит админ) ===
        .route("/teams", get(teams::list_teams).post(teams::create_team))
        .route("/teams/:id", get(teams::get_team).patch(teams::rename_team))
        .route("/teams/:id/history", get(teams::team_history))
        .route("/teams/:id/members", post(teams::add_team_member))
        .route(
            "/teams/:id/members/:user_id",
            delete(teams::remove_team_member),
        )
        // === Агенты: привязаны к пользователю, отвечают за него ===
        .route(
            "/agents",
            get(agents::list_agents).post(agents::create_agent),
        )
        // Удаления агента нет — его выключают.
        .route(
            "/agents/:id",
            get(agents::get_agent).patch(agents::update_agent),
        )
        .route("/agents/:id/enabled", post(agents::set_agent_enabled))
        .route("/agents/:id/admin", post(agents::set_admin_bot))
        .route("/agents/:id/duty", post(agents::set_agent_duty))
        // === Подключения к LLM ===
        // Имя, url API, ключ и модель. Агент ссылается на подключение;
        // без него агент ходит к дефолтной LLM (одно из подключений отмечается
        // на странице «LLM»; env-дефолта больше нет).
        .route(
            "/llms",
            get(llm::list_llm_connections).post(llm::create_llm_connection),
        )
        .route(
            "/llms/:id",
            get(llm::get_llm_connection)
                .delete(llm::delete_llm_connection)
                .patch(llm::update_llm_connection),
        )
        .route("/settings/llm-default", post(llm::set_llm_default))
        .route("/settings/llm-speech", post(llm::set_speech_llm))
        .route("/settings/llm-narrator", post(llm::set_narrator_llm))
        .route("/settings/narrator-voices", get(narration::narrator_voices))
        .route(
            "/settings/narrator-preview",
            post(narration::narrator_preview),
        )
        // === Каталог MCP-серверов ===
        // http (Streamable HTTP по url) или stdio (команда в воркстейшне
        // агента). Агент набора получает инструменты серверов по имени.
        .route(
            "/mcp-servers",
            get(mcp::list_mcp_servers).post(mcp::create_mcp_server),
        )
        .route(
            "/mcp-servers/:id",
            get(mcp::get_mcp_server)
                .patch(mcp::update_mcp_server)
                .delete(mcp::delete_mcp_server),
        )
        .route("/mcp-servers/:id/tools", get(mcp::mcp_server_tools))
        // === Каталог: скиллы агентов и сокращения для сообщений ===
        .nest("/skills", capabilities::routes(CapabilityKind::Skill))
        .nest("/shortcuts", capabilities::routes(CapabilityKind::Shortcut))
        // === Модель чата ===
        .route("/users", get(chat::list_users).post(chat::create_bot))
        .route("/users/local", post(chat::create_local_user))
        .route("/users/me", get(chat::me))
        .route("/users/me/preferences/:name", put(chat::set_preference))
        .route("/users/:id", get(chat::get_user))
        .route("/users/:id/active", post(chat::set_user_active))
        .route("/users/:id/password", post(chat::set_user_password))
        .route("/users/:id/unban", post(chat::unban_user))
        .route("/connection-jwt/", get(chat::connection_jwt))
        .route("/chats", get(chat::list_chats))
        .route("/chats/:id", get(chat::get_chat).delete(chat::delete_chat))
        .route("/chats/:id/archive", post(chat::archive_chat))
        .route("/chats/:id/restore", post(chat::restore_chat))
        .route("/chats/:id/pin", post(chat::pin_chat))
        .route("/chats/:id/members", post(chat::invite_member))
        .route("/chats/:id/members/:user_id", delete(chat::remove_member))
        .route("/chats/:id/read", post(chat::mark_chat_read))
        // Сессия — чат проекта; станцию под работу занимает агент. В проекте
        // настроек — закрытый чат суперпользователя с ботом-админом.
        .route("/sessions", post(chat::open_session))
        .route(
            "/chats/:id/messages",
            get(chat::list_chat_messages).post(chat::send_message),
        )
        .route("/messages/:id/thread", post(chat::start_message_thread))
        .route("/messages/:id/voice", get(narration::message_voice))
        // Ключ или пароль, который спросил бот-админ, — мимо текста чата.
        .route("/messages/:id/secret", post(chat::answer_with_secret))
        .route(
            "/messages/:id/to-parent",
            post(chat::post_message_to_parent),
        )
        .route("/workstations", get(workstations::list_workstations))
        // === Просмотр содержимого проекта в воркстейшне ===
        .route(
            "/workstations/:id/tree",
            get(workstations::workstation_tree),
        )
        .route(
            "/workstations/:id/file",
            get(workstations::workstation_file),
        )
        .route(
            "/workstations/:id/changes",
            get(workstations::workstation_changes),
        )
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
/// берут пользователя и его права параметром (`user`);
/// гейт лишь не даёт новому роуту остаться открытым по забывчивости. Пропуск
/// бота-админа (`user`) — тоже действительный токен, но выданный в чате проекта
/// годится только для переменных и секретов этого проекта: проверка стоит здесь,
/// чтобы ни одна ручка, и новая тоже, не открылась просьбе из чата проекта.
async fn require_token(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<Response, AppError> {
    match user::pass(request.headers(), &state).await? {
        Some(pass) if !pass.opens(request.uri().path()) => {
            let reason = "из чата проекта меняются только переменные и секреты этого проекта: \
                          саму aga настраивают в чате настроек";
            return Err(AppError::refuse(StatusCode::FORBIDDEN, reason));
        }
        Some(_) => {}
        None => {
            let verifier = state.sso_verifier.read().await;
            auth::check_token(
                request.headers(),
                verifier.as_ref(),
                state.local_auth.as_ref(),
            )?;
        }
    }
    Ok(next.run(request).await)
}

/// Проба живости HTTP-сервера (k8s readiness/liveness): без авторизации и БД.
async fn healthz() -> &'static str {
    "ok"
}

// === Permission helpers ===

/// Писать в чат — см. `access`. Тем же правилом рантайм решает, отвечать ли
/// агенту за пользователя.
async fn can_write(state: &AppState, chat_id: i64, user_id: i64) -> bool {
    crate::access::can_write(&state.chat_store, &state.platform, chat_id, user_id).await
}

/// Писать в сам проект (файлы, git, переменные) — см. `access`.
async fn can_write_project(state: &AppState, project_id: i64, user_id: i64) -> bool {
    crate::access::can_write_project(&state.chat_store, &state.platform, project_id, user_id).await
}

/// То же для команды агента на станции — см. `access`.
async fn can_write_from_station(state: &AppState, project_id: i64, station: &Station) -> bool {
    let (chats, platform) = (&state.chat_store, &state.platform);
    let (user_id, chat_id) = (station.user_id, station.chat_id);
    crate::access::can_write_from_station(chats, platform, project_id, user_id, chat_id).await
}
