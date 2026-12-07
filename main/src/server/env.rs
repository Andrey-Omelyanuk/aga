//! Переменные окружения и секреты проекта.
//!
//! Переменные задают члены команды проекта (и их агенты — со станции CLI
//! `aga env set`), видят все. Секреты задаёт только админ в интерфейсе;
//! значение секрета не видит никто — только имя. На станции переменные и
//! секреты — в окружении команд её проекта, но появляются только после
//! перезапуска станции: после изменения держатель каждой станции проекта
//! получает сообщение с упоминанием в чате, где станцию занял, — от имени
//! того, кто изменил, — и сам выбирает время перезапуска.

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

/// Держателю каждой занятой станции проекта — сообщение с упоминанием в
/// чате, где станцию заняли, от имени того, кто изменил окружение: новые
/// значения будут на станции только после перезапуска.
pub(super) async fn notify_holders(
    state: &AppState,
    project_id: i64,
    actor: i64,
    what: &str,
    origin: &str,
) {
    let Ok(stations) = state.chat_store.project_stations(project_id).await else {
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
    for ws in stations {
        let (Some(holder), Some(chat)) = (ws.holder_name.as_ref(), ws.taken_chat_id) else {
            continue;
        };
        let body = format!(
            "@{holder} {what} проекта «{project}» изменились — на станции ws-{} новые значения \
             будут после перезапуска (restart_station). Перед перезапуском предупреди гостей.",
            ws.id
        );
        match state
            .chat_store
            .send_message_with_origin(chat, actor, &body, "", None, None, origin)
            .await
        {
            Ok(Some(msg)) => state.centrifuge.publish_message(chat, msg.id, actor).await,
            Ok(None) => {}
            Err(e) => tracing::warn!("оповещение держателя ws-{}: {e}", ws.id),
        }
    }
}

/// Переменные и секреты проекта: любому участнику; у секрета — только имя.
pub(super) async fn list_env(
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
    headers: HeaderMap,
) -> Result<Json<Vec<ProjectVar>>, AppError> {
    current_user(&state, &headers).await?;
    state
        .trace_store
        .get_project(project_id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(state.trace_store.project_vars(project_id).await?))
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
    notify_holders(&state, project_id, user_id, "переменные", "user").await;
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
    notify_holders(&state, project_id, user_id, "секреты", "user").await;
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
            notify_holders(&state, project, user_id, "переменные", "agent").await;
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
