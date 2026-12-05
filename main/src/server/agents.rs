//! Агенты: привязка к пользователю, настройки, выключатель.
//!
//! Привязать агента к пользователю (и настроить его) может только глобальный
//! админ: агент отвечает от имени пользователя, и иначе любой участник мог бы
//! писать за другого. Включать и выключать агента может ещё и пользователь,
//! к которому он привязан (агент вместо человека, пока тот недоступен).

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};

use super::{current_user, require_admin, AppError, AppState};
use crate::trace::{AgentDef, AgentError, AgentSpec};

/// Агент в API: настройки плюс имя пользователя, за которого он отвечает.
#[derive(Serialize)]
pub struct AgentView {
    #[serde(flatten)]
    pub agent: AgentDef,
    pub user_name: String,
}

async fn view(state: &AppState, agent: AgentDef) -> AgentView {
    let user_name = state
        .chat_store
        .get_user(agent.user_id)
        .await
        .ok()
        .flatten()
        .map(|u| u.name)
        .unwrap_or_else(|| format!("#{}", agent.user_id));
    AgentView { agent, user_name }
}

/// Пользователь агента должен существовать — иначе 400.
async fn check_user(state: &AppState, user_id: i64) -> Result<(), AppError> {
    if state.chat_store.get_user(user_id).await?.is_none() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    Ok(())
}

fn agent_error(e: AgentError) -> AppError {
    match e {
        AgentError::UserTaken => StatusCode::CONFLICT.into(),
        AgentError::Db(e) => AppError::internal(e),
    }
}

pub(super) async fn list_agents(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<AgentView>>, AppError> {
    current_user(&state, &headers).await?;
    let mut result = Vec::new();
    for agent in state.trace_store.list_agents().await? {
        result.push(view(&state, agent).await);
    }
    Ok(Json(result))
}

pub(super) async fn get_agent(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AgentView>, AppError> {
    current_user(&state, &headers).await?;
    let agent = state
        .trace_store
        .get_agent(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(view(&state, agent).await))
}

/// Привязать агента к пользователю: только глобальный админ. У пользователя
/// уже есть агент — 409.
pub(super) async fn create_agent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(spec): Json<AgentSpec>,
) -> Result<Json<AgentView>, AppError> {
    require_admin(&state, &headers).await?;
    check_user(&state, spec.user_id).await?;
    let id = state
        .trace_store
        .create_agent(&spec)
        .await
        .map_err(agent_error)?;
    let agent = state
        .trace_store
        .get_agent(id)
        .await?
        .ok_or_else(|| AppError::internal(format!("created agent {id} not found")))?;
    Ok(Json(view(&state, agent).await))
}

/// Заменить настройки агента целиком: только глобальный админ.
pub(super) async fn update_agent(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(spec): Json<AgentSpec>,
) -> Result<Json<AgentView>, AppError> {
    require_admin(&state, &headers).await?;
    check_user(&state, spec.user_id).await?;
    if !state
        .trace_store
        .update_agent(id, &spec)
        .await
        .map_err(agent_error)?
    {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let agent = state
        .trace_store
        .get_agent(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(view(&state, agent).await))
}

pub(super) async fn delete_agent(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, AppError> {
    require_admin(&state, &headers).await?;
    if state.trace_store.delete_agent(id).await? {
        Ok(StatusCode::OK)
    } else {
        Err(StatusCode::NOT_FOUND.into())
    }
}

#[derive(Deserialize)]
pub struct SetEnabledRequest {
    pub enabled: bool,
}

/// Включить или выключить агента: пользователь, к которому он привязан, или
/// глобальный админ. Чужого агента — 403.
pub(super) async fn set_agent_enabled(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SetEnabledRequest>,
) -> Result<Json<AgentView>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let agent = state
        .trace_store
        .get_agent(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    if agent.user_id != user_id && !state.chat_store.is_super_user(user_id).await? {
        return Err(StatusCode::FORBIDDEN.into());
    }
    state
        .trace_store
        .set_agent_enabled(id, payload.enabled)
        .await?;
    let agent = state
        .trace_store
        .get_agent(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(view(&state, agent).await))
}
