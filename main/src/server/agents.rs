//! Агенты: привязка к пользователю, настройки, выключатель. Удаления нет —
//! агента выключают.
//!
//! Агент пишет от имени своего пользователя, поэтому настраивает его тот, за
//! кого он пишет: человек — агента на себе (привязка и настройки), а ботов
//! (входа у них нет) — глобальный админ. Агента человека админ не привязывает
//! и не перенастраивает — иначе писал бы от чужого имени; он может только
//! выключить любого агента. Включает агента его пользователь, а агента бота —
//! ещё и админ. Деактивированный пользователь агентов не меняет.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};

use super::{current_user, require_active, AppError, AppState};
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

/// Может ли `me` настраивать агента пользователя `owner`: свой агент — да;
/// агент бота — глобальный админ. Неизвестный пользователь — 400.
async fn can_configure(state: &AppState, me: i64, owner: i64) -> Result<bool, AppError> {
    let Some(user) = state.chat_store.get_user(owner).await? else {
        return Err(StatusCode::BAD_REQUEST.into());
    };
    if owner == me {
        return Ok(true);
    }
    Ok(user.kind == crate::chat::USER_BOT && state.chat_store.is_super_user(me).await?)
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

/// Привязать агента: пользователь — к себе, глобальный админ — к боту; иначе
/// 403. У пользователя уже есть агент — 409.
pub(super) async fn create_agent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(spec): Json<AgentSpec>,
) -> Result<Json<AgentView>, AppError> {
    let me = current_user(&state, &headers).await?;
    require_active(&state, me).await?;
    if !can_configure(&state, me, spec.user_id).await? {
        return Err(StatusCode::FORBIDDEN.into());
    }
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

/// Заменить настройки агента целиком: его пользователь или (для бота)
/// глобальный админ, иначе 403. Перепривязать агента к другому пользователю
/// нельзя — 400.
pub(super) async fn update_agent(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(spec): Json<AgentSpec>,
) -> Result<Json<AgentView>, AppError> {
    let me = current_user(&state, &headers).await?;
    require_active(&state, me).await?;
    let agent = state
        .trace_store
        .get_agent(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    if !can_configure(&state, me, agent.user_id).await? {
        return Err(StatusCode::FORBIDDEN.into());
    }
    if spec.user_id != agent.user_id {
        return Err(StatusCode::BAD_REQUEST.into());
    }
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

#[derive(Deserialize)]
pub struct SetEnabledRequest {
    pub enabled: bool,
}

/// Включить или выключить агента: его пользователь; глобальный админ
/// выключает любого агента, а включает только агента бота (агент человека
/// пишет от его имени — включает его сам человек). Иначе 403.
pub(super) async fn set_agent_enabled(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SetEnabledRequest>,
) -> Result<Json<AgentView>, AppError> {
    let me = current_user(&state, &headers).await?;
    require_active(&state, me).await?;
    let agent = state
        .trace_store
        .get_agent(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    let allowed = agent.user_id == me
        || (state.chat_store.is_super_user(me).await?
            && (!payload.enabled || can_configure(&state, me, agent.user_id).await?));
    if !allowed {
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

#[derive(Deserialize)]
pub struct SetAgentAdminRequest {
    pub admin: bool,
}

/// Назначить или снять с агента флаг админа: только глобальный админ
/// (человек-админ). Агент-админ может быть привязан к любому пользователю.
pub(super) async fn set_agent_admin(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SetAgentAdminRequest>,
) -> Result<Json<AgentView>, AppError> {
    super::require_admin(&state, &headers).await?;
    if !state.trace_store.set_agent_admin(id, payload.admin).await? {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let agent = state
        .trace_store
        .get_agent(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(view(&state, agent).await))
}
