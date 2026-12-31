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
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use super::{ActiveUser, Admin, AppError, AppState, Found, User};
use crate::chat::USER_BOT;
use crate::platform::{AgentDef, AgentSpec};

/// Агент в API: настройки плюс имя пользователя, за которого он отвечает.
#[derive(Serialize)]
pub struct AgentView {
    #[serde(flatten)]
    pub agent: AgentDef,
    pub user_name: String,
}

async fn view(state: &AppState, agent: AgentDef) -> Result<AgentView, AppError> {
    let user_name = state.chat_store.user_name(agent.user_id).await?;
    Ok(AgentView { agent, user_name })
}

async fn agent_view(state: &AppState, id: i64) -> Result<Json<AgentView>, AppError> {
    let agent = state.platform.get_agent(id).await.found()?;
    Ok(Json(view(state, agent).await?))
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
    Ok(user.kind == USER_BOT && state.chat_store.is_super_user(me).await?)
}

pub(super) async fn list_agents(
    _: User,
    State(state): State<AppState>,
) -> Result<Json<Vec<AgentView>>, AppError> {
    let mut result = Vec::new();
    for agent in state.platform.list_agents().await? {
        result.push(view(&state, agent).await?);
    }
    Ok(Json(result))
}

pub(super) async fn get_agent(
    _: User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<AgentView>, AppError> {
    agent_view(&state, id).await
}

/// Привязать агента: пользователь — к себе, глобальный админ — к боту; иначе
/// 403. У пользователя уже есть агент — 409.
pub(super) async fn create_agent(
    ActiveUser(me): ActiveUser,
    State(state): State<AppState>,
    Json(spec): Json<AgentSpec>,
) -> Result<Json<AgentView>, AppError> {
    if !can_configure(&state, me, spec.user_id).await? {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let id = state.platform.create_agent(&spec).await?;
    agent_view(&state, id).await
}

/// Заменить настройки агента целиком: его пользователь или (для бота)
/// глобальный админ, иначе 403. Перепривязать агента к другому пользователю
/// нельзя — 400.
pub(super) async fn update_agent(
    ActiveUser(me): ActiveUser,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(spec): Json<AgentSpec>,
) -> Result<Json<AgentView>, AppError> {
    let agent = state.platform.get_agent(id).await.found()?;
    if !can_configure(&state, me, agent.user_id).await? {
        return Err(StatusCode::FORBIDDEN.into());
    }
    if spec.user_id != agent.user_id {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    state.platform.update_agent(id, &spec).await?;
    agent_view(&state, id).await
}

#[derive(Deserialize)]
pub struct SetEnabledRequest {
    pub enabled: bool,
}

/// Включить или выключить агента: его пользователь; глобальный админ
/// выключает любого агента, а включает только агента бота (агент человека
/// пишет от его имени — включает его сам человек). Иначе 403.
pub(super) async fn set_agent_enabled(
    ActiveUser(me): ActiveUser,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetEnabledRequest>,
) -> Result<Json<AgentView>, AppError> {
    let agent = state.platform.get_agent(id).await.found()?;
    let allowed = agent.user_id == me
        || (state.chat_store.is_super_user(me).await?
            && (!payload.enabled || can_configure(&state, me, agent.user_id).await?));
    if !allowed {
        return Err(StatusCode::FORBIDDEN.into());
    }
    state
        .platform
        .set_agent_enabled(id, payload.enabled)
        .await?;
    agent_view(&state, id).await
}

#[derive(Deserialize)]
pub struct SetAgentAdminRequest {
    pub admin: bool,
}

/// Назначить или снять с агента флаг админа: только глобальный админ
/// (человек-админ). Агент-админ может быть привязан к любому пользователю.
pub(super) async fn set_agent_admin(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetAgentAdminRequest>,
) -> Result<Json<AgentView>, AppError> {
    let agent = state.platform.get_agent(id).await.found()?;
    if payload.admin && agent.is_superadmin {
        let reason = "суперадмин не бывает админом команды: в чатах проектов он не отвечает";
        return Err(AppError::Text(StatusCode::CONFLICT, reason.into()));
    }
    let changed = state.platform.set_agent_admin(id, payload.admin);
    changed.await.found()?;
    agent_view(&state, id).await
}

#[derive(Deserialize)]
pub struct SetDutyRequest {
    pub duty: bool,
}

/// Назначить бота дежурным или снять с дежурства: только глобальный админ.
/// Агента человека назначить нельзя — 400: он писал бы от имени человека на
/// каждое сообщение. Суперадмина — 409: в чатах проектов он не отвечает.
pub(super) async fn set_agent_duty(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetDutyRequest>,
) -> Result<Json<AgentView>, AppError> {
    let agent = state.platform.get_agent(id).await.found()?;
    let user = state.chat_store.get_user(agent.user_id).await.found()?;
    if payload.duty && user.kind != USER_BOT {
        let reason = "дежурным назначают только бота: агент человека пишет от его имени";
        return Err(AppError::Text(StatusCode::BAD_REQUEST, reason.into()));
    }
    if payload.duty && agent.is_superadmin {
        let reason = "суперадмин дежурит в чатах кластера и без назначения, \
                      а в чатах проектов он не отвечает";
        return Err(AppError::Text(StatusCode::CONFLICT, reason.into()));
    }
    state.platform.set_agent_duty(id, payload.duty).await?;
    agent_view(&state, id).await
}

#[derive(Deserialize)]
pub struct SetSuperadminRequest {
    pub superadmin: bool,
}

/// Назначить бота суперадмином кластера (вместо прежнего) или снять его: только
/// суперпользователь. Агента человека назначить нельзя — 400: настраивает его сам
/// человек, и полный доступ к кластеру получил бы участник.
pub(super) async fn set_superadmin(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetSuperadminRequest>,
) -> Result<Json<AgentView>, AppError> {
    let agent = state.platform.get_agent(id).await.found()?;
    let user = state.chat_store.get_user(agent.user_id).await.found()?;
    if payload.superadmin && user.kind != USER_BOT {
        let reason = "суперадмином назначают только бота: агента человека настраивает он сам";
        return Err(AppError::Text(StatusCode::BAD_REQUEST, reason.into()));
    }
    let changed = state.platform.set_superadmin(id, payload.superadmin);
    changed.await.found()?;
    agent_view(&state, id).await
}
