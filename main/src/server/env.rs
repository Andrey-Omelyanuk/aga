//! Переменные окружения и секреты проекта.
//!
//! Переменные задают члены команды проекта (и их агенты — со станции CLI
//! `aga env set`), видят все. Секреты задаёт только админ в интерфейсе;
//! значение секрета видит админ, остальным — только имя; модели агента-админа
//! значение секрета не показывается. На станции переменные и секреты передаёт
//! агент-админ по просьбе (инструментом); при их изменении он получает
//! уведомление и перезапускает станции с новыми значениями.

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;

use super::{current_user, AppError, AppState};
use crate::trace::{EnvError, ProjectVar};

#[derive(Deserialize)]
pub struct ValueRequest {
    pub value: String,
}

fn env_error(e: EnvError) -> AppError {
    match e {
        EnvError::BadName(_) => AppError::Text(StatusCode::BAD_REQUEST, e.to_string()),
        EnvError::IsSecret(_) | EnvError::IsVariable(_) => {
            AppError::Text(StatusCode::CONFLICT, e.to_string())
        }
        EnvError::Db(e) => AppError::internal(e),
    }
}

/// Пишет ли пользователь переменные проекта: активный член команды проекта
/// (или глобальный админ).
async fn can_set_variable(state: &AppState, project_id: i64, user_id: i64) -> bool {
    if !state.chat_store.is_active(user_id).await.unwrap_or(false) {
        return false;
    }
    if state
        .chat_store
        .is_super_user(user_id)
        .await
        .unwrap_or(false)
    {
        return true;
    }
    crate::access::in_project_team(&state.trace_store, project_id, user_id).await
}

/// Агентам-админам — сообщение в чате проекта об изменении переменных или
/// секретов: новые значения они передают на станции и перезапускают их.
/// Значения секретов в сообщение не попадают.
pub(super) async fn notify_admin_agents(
    state: &AppState,
    project_id: i64,
    actor: i64,
    what: &str,
    origin: &str,
) {
    let Ok(agents) = state.trace_store.list_admin_agents().await else {
        return;
    };
    if agents.is_empty() {
        return;
    }
    let Ok(Some(chat)) = state.chat_store.first_project_chat(project_id).await else {
        return;
    };
    let project = state
        .trace_store
        .get_project(project_id)
        .await
        .ok()
        .flatten()
        .map(|p| p.name)
        .unwrap_or_default();
    for agent in agents {
        let name = state
            .chat_store
            .get_user(agent.user_id)
            .await
            .ok()
            .flatten()
            .map(|u| u.name)
            .unwrap_or_else(|| format!("#{}", agent.user_id));
        let body = format!(
            "@{name} {what} проекта «{project}» изменились — передай новые значения на станции \
             и перезапусти их (restart_station)."
        );
        match state
            .chat_store
            .send_message_with_origin(chat, actor, &body, "", None, None, origin)
            .await
        {
            Ok(Some(msg)) => state.centrifuge.publish_message(chat, msg.id, actor).await,
            Ok(None) => {}
            Err(e) => tracing::warn!("оповещение агента-админа {name}: {e}"),
        }
    }
}

/// Переменные и секреты проекта: любому участнику; значения секретов видит
/// только админ.
pub(super) async fn list_env(
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
    headers: HeaderMap,
) -> Result<Json<Vec<ProjectVar>>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    state
        .trace_store
        .get_project(project_id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    let is_admin = state.chat_store.is_super_user(user_id).await?;
    Ok(Json(
        state
            .trace_store
            .project_vars_for(project_id, is_admin)
            .await?,
    ))
}

/// Задать переменную проекта: член команды проекта (403 иначе).
pub(super) async fn set_variable(
    State(state): State<AppState>,
    Path((project_id, name)): Path<(i64, String)>,
    headers: HeaderMap,
    Json(payload): Json<ValueRequest>,
) -> Result<Json<Vec<ProjectVar>>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let project = state
        .trace_store
        .get_project(project_id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    super::projects::refuse_frozen(&project)?;
    if !can_set_variable(&state, project_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    state
        .trace_store
        .set_project_var(project_id, &name, &payload.value, false, user_id)
        .await
        .map_err(env_error)?;
    notify_admin_agents(&state, project_id, user_id, "переменные", "user").await;
    Ok(Json(state.trace_store.project_vars(project_id).await?))
}

/// Задать секрет проекта: только админ (403), даже член команды — нет.
pub(super) async fn set_secret(
    State(state): State<AppState>,
    Path((project_id, name)): Path<(i64, String)>,
    headers: HeaderMap,
    Json(payload): Json<ValueRequest>,
) -> Result<Json<Vec<ProjectVar>>, AppError> {
    let user_id = super::require_admin(&state, &headers).await?;
    let project = state
        .trace_store
        .get_project(project_id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    super::projects::refuse_frozen(&project)?;
    state
        .trace_store
        .set_project_var(project_id, &name, &payload.value, true, user_id)
        .await
        .map_err(env_error)?;
    notify_admin_agents(&state, project_id, user_id, "секреты", "user").await;
    Ok(Json(state.trace_store.project_vars(project_id).await?))
}

// === Станция: CLI `aga env` ===

fn text(code: StatusCode, body: impl Into<String>) -> Response {
    (
        code,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("{}\n", body.into()),
    )
        .into_response()
}

/// Проект чата, где работает агент (доступ команды), и пользователь агента.
async fn station_project(state: &AppState, headers: &HeaderMap) -> Result<(i64, i64), AppError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    let Ok(Some((user_id, chat_id))) = state.chat_store.station_token(token).await else {
        return Err(AppError::Text(
            StatusCode::UNAUTHORIZED,
            "нужен доступ команды агента на станции (AGA_TOKEN): он выдаётся на время команды"
                .into(),
        ));
    };
    let project = match chat_id {
        Some(chat) => state
            .chat_store
            .project_id_for_chat(chat)
            .await
            .ok()
            .flatten(),
        None => None,
    };
    match project {
        Some(project) => Ok((user_id, project)),
        None => Err(AppError::Text(
            StatusCode::NOT_FOUND,
            "у чата нет проекта — переменных проекта нет".into(),
        )),
    }
}

/// `GET /station/env`: переменные проекта строками `ИМЯ=значение`, секреты —
/// `ИМЯ=***`.
pub(super) async fn station_list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_, project) = match station_project(&state, &headers).await {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    match state.trace_store.project_vars(project).await {
        Ok(vars) => text(
            StatusCode::OK,
            vars.iter()
                .map(|v| format!("{}={}", v.name, v.value.as_deref().unwrap_or("***")))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Err(e) => AppError::internal(e).into_response(),
    }
}

/// `PUT /station/env/:name` (тело — значение): задать переменную проекта.
/// Секрет так не задать — его задаёт только админ.
pub(super) async fn station_set(
    State(state): State<AppState>,
    Path(name): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (user_id, project) = match station_project(&state, &headers).await {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    if let Ok(Some(p)) = state.trace_store.get_project(project).await {
        if let Err(e) = super::projects::refuse_frozen(&p) {
            return e.into_response();
        }
    }
    if !can_set_variable(&state, project, user_id).await {
        return text(
            StatusCode::FORBIDDEN,
            "задать переменную проекта может только член его команды",
        );
    }
    let value = String::from_utf8_lossy(&body)
        .trim_end_matches('\n')
        .to_string();
    match state
        .trace_store
        .set_project_var(project, &name, &value, false, user_id)
        .await
    {
        Ok(()) => {
            notify_admin_agents(&state, project, user_id, "переменные", "agent").await;
            text(
                StatusCode::OK,
                format!(
                    "{name} задана; на станциях проекта она будет после перезапуска (restart_station)"
                ),
            )
        }
        Err(e) => env_error(e).into_response(),
    }
}
