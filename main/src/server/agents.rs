//! Агенты: привязка к пользователю, настройки, выключатель. Удаления нет —
//! агента выключают.
//!
//! Агент пишет от имени своего пользователя, поэтому настраивает его тот, за
//! кого он пишет: человек — агента на себе (привязка и настройки), а ботов
//! (входа у них нет) — глобальный админ. Агента человека админ не привязывает
//! и не перенастраивает — иначе писал бы от чужого имени; он может только
//! выключить любого агента. Включает агента его пользователь, а агента бота —
//! ещё и админ. Деактивированный пользователь агентов не меняет.
//!
//! Суперадмин кластера по просьбе админа делает то же, что он, кроме двух вещей.
//! Агента человека он не настраивает, даже если попросил сам этот человек: что и от
//! чьего имени пишет агент, человек решает на своей странице. И сам себя он не
//! назначает, не снимает и не выключает: ошибись он — вернуть его стало бы некому.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use super::{Admin, AppError, AppState, Author, Found, User};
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

/// Отказ суперадмину в правке его собственной роли.
pub(super) const OWN_ROLE: &str = "суперадмин сам себя не назначает, не снимает и не выключает: \
                                   это делает человек на странице пользователя";

/// Может ли автор правки настраивать агента пользователя `owner`: свой агент — да;
/// агент бота — глобальный админ. Неизвестный пользователь — 400.
async fn can_configure(state: &AppState, author: &Author, owner: i64) -> Result<bool, AppError> {
    let Some(user) = state.chat_store.get_user(owner).await? else {
        return Err(StatusCode::BAD_REQUEST.into());
    };
    if owner == author.id && author.superadmin().is_none() {
        return Ok(true);
    }
    Ok(user.kind == USER_BOT && state.chat_store.is_super_user(author.id).await?)
}

/// Отказ в настройке чужого агента.
fn not_yours() -> AppError {
    let reason = "агента человека настраивает и включает только он сам, агента бота — админ";
    AppError::refuse(StatusCode::FORBIDDEN, reason)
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
    author: Author,
    State(state): State<AppState>,
    Json(spec): Json<AgentSpec>,
) -> Result<Json<AgentView>, AppError> {
    if !can_configure(&state, &author, spec.user_id).await? {
        return Err(not_yours());
    }
    let id = state.platform.create_agent(&spec).await?;
    agent_view(&state, id).await
}

/// Заменить настройки агента целиком: его пользователь или (для бота)
/// глобальный админ, иначе 403. Перепривязать агента к другому пользователю
/// нельзя — 400.
pub(super) async fn update_agent(
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(spec): Json<AgentSpec>,
) -> Result<Json<AgentView>, AppError> {
    let agent = state.platform.get_agent(id).await.found()?;
    if !can_configure(&state, &author, agent.user_id).await? {
        return Err(not_yours());
    }
    refuse_own_switch_off(&author, &agent, spec.enabled)?;
    if spec.user_id != agent.user_id {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    state.platform.update_agent(id, &spec).await?;
    agent_view(&state, id).await
}

/// Отказ суперадмину, который выключает сам себя.
fn refuse_own_switch_off(author: &Author, agent: &AgentDef, on: bool) -> Result<(), AppError> {
    if !on && author.superadmin() == Some(agent.user_id) {
        return Err(AppError::refuse(StatusCode::CONFLICT, OWN_ROLE));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct SetEnabledRequest {
    pub enabled: bool,
}

/// Включить или выключить агента: его пользователь; глобальный админ
/// выключает любого агента, а включает только агента бота (агент человека
/// пишет от его имени — включает его сам человек). Иначе 403.
pub(super) async fn set_agent_enabled(
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetEnabledRequest>,
) -> Result<Json<AgentView>, AppError> {
    let agent = state.platform.get_agent(id).await.found()?;
    let allowed = can_configure(&state, &author, agent.user_id).await?
        || (!payload.enabled && state.chat_store.is_super_user(author.id).await?);
    if !allowed {
        return Err(not_yours());
    }
    refuse_own_switch_off(&author, &agent, payload.enabled)?;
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
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetSuperadminRequest>,
) -> Result<Json<AgentView>, AppError> {
    if author.superadmin().is_some() {
        return Err(AppError::refuse(StatusCode::CONFLICT, OWN_ROLE));
    }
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
