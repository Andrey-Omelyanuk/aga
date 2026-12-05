//! Команды: состав с ролями и проекты команды.
//!
//! Создать команду может любой участник — он становится её админом. Состав и
//! роли меняет админ команды или глобальный админ; последнего админа убрать
//! или разжаловать нельзя (409).

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};

use super::{current_user, AppError, AppState};
use crate::trace::{Team, TeamError, TeamRole};

#[derive(Serialize)]
pub struct MemberView {
    pub user_id: i64,
    pub name: String,
    pub role: TeamRole,
}

#[derive(Serialize)]
pub struct TeamProjectView {
    pub id: i64,
    pub git_url: String,
}

/// Команда в API: состав с именами и ролями, проекты команды.
#[derive(Serialize)]
pub struct TeamView {
    pub id: i64,
    pub name: String,
    pub members: Vec<MemberView>,
    pub projects: Vec<TeamProjectView>,
}

async fn view(state: &AppState, team: Team) -> Result<TeamView, AppError> {
    let mut members = Vec::new();
    for m in team.members {
        let name = state
            .chat_store
            .get_user(m.user_id)
            .await?
            .map(|u| u.name)
            .unwrap_or_else(|| format!("#{}", m.user_id));
        members.push(MemberView {
            user_id: m.user_id,
            name,
            role: m.role,
        });
    }
    let projects = state
        .trace_store
        .team_projects(team.id)
        .await?
        .into_iter()
        .map(|p| TeamProjectView {
            id: p.id,
            git_url: p.git_url,
        })
        .collect();
    Ok(TeamView {
        id: team.id,
        name: team.name,
        members,
        projects,
    })
}

async fn team_view(state: &AppState, team_id: i64) -> Result<TeamView, AppError> {
    let team = state
        .trace_store
        .get_team(team_id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    view(state, team).await
}

/// Править состав может админ команды или глобальный админ, иначе 403.
async fn require_team_admin(
    state: &AppState,
    headers: &HeaderMap,
    team_id: i64,
) -> Result<(), AppError> {
    let user_id = current_user(state, headers).await?;
    if state.trace_store.get_team(team_id).await?.is_none() {
        return Err(StatusCode::NOT_FOUND.into());
    }
    if !crate::access::can_manage_team(&state.chat_store, &state.trace_store, team_id, user_id)
        .await
    {
        return Err(StatusCode::FORBIDDEN.into());
    }
    Ok(())
}

fn team_error(e: TeamError) -> AppError {
    match e {
        TeamError::NotFound => StatusCode::NOT_FOUND.into(),
        TeamError::AlreadyMember | TeamError::LastAdmin => StatusCode::CONFLICT.into(),
        TeamError::Db(e) => AppError::internal(e),
    }
}

pub(super) async fn list_teams(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<TeamView>>, AppError> {
    current_user(&state, &headers).await?;
    let mut result = Vec::new();
    for team in state.trace_store.list_teams().await? {
        result.push(view(&state, team).await?);
    }
    Ok(Json(result))
}

pub(super) async fn get_team(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<TeamView>, AppError> {
    current_user(&state, &headers).await?;
    Ok(Json(team_view(&state, id).await?))
}

#[derive(Deserialize)]
pub struct CreateTeamRequest {
    pub name: String,
}

/// Создать команду: любой участник, создатель — её админ. Пустое имя — 400,
/// занятое — 409.
pub(super) async fn create_team(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateTeamRequest>,
) -> Result<Json<TeamView>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let name = payload.name.trim();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    if state.trace_store.team_name_taken(name).await? {
        return Err(StatusCode::CONFLICT.into());
    }
    let id = state.trace_store.create_team(name, user_id).await?;
    Ok(Json(team_view(&state, id).await?))
}

#[derive(Deserialize)]
pub struct AddMemberRequest {
    pub user_id: i64,
    pub role: String,
}

#[derive(Deserialize)]
pub struct SetRoleRequest {
    pub role: String,
}

fn parse_role(role: &str) -> Result<TeamRole, AppError> {
    TeamRole::parse(role).ok_or_else(|| StatusCode::BAD_REQUEST.into())
}

/// Добавить пользователя в команду с ролью. Неизвестный пользователь или
/// роль — 400, уже в команде — 409.
pub(super) async fn add_team_member(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AddMemberRequest>,
) -> Result<Json<TeamView>, AppError> {
    require_team_admin(&state, &headers, id).await?;
    let role = parse_role(&payload.role)?;
    if state.chat_store.get_user(payload.user_id).await?.is_none() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    state
        .trace_store
        .add_team_member(id, payload.user_id, role)
        .await
        .map_err(team_error)?;
    Ok(Json(team_view(&state, id).await?))
}

/// Сменить роль члена команды. Не член — 404, последний админ — 409.
pub(super) async fn set_team_member_role(
    Path((id, user_id)): Path<(i64, i64)>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SetRoleRequest>,
) -> Result<Json<TeamView>, AppError> {
    require_team_admin(&state, &headers, id).await?;
    let role = parse_role(&payload.role)?;
    state
        .trace_store
        .set_team_member_role(id, user_id, role)
        .await
        .map_err(team_error)?;
    Ok(Json(team_view(&state, id).await?))
}

/// Убрать пользователя из команды. Не член — 404, последний админ — 409.
pub(super) async fn remove_team_member(
    Path((id, user_id)): Path<(i64, i64)>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<TeamView>, AppError> {
    require_team_admin(&state, &headers, id).await?;
    state
        .trace_store
        .remove_team_member(id, user_id)
        .await
        .map_err(team_error)?;
    Ok(Json(team_view(&state, id).await?))
}
