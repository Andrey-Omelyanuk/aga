//! Команды: члены (без ролей), история состава и проекты команды.
//!
//! Создаёт команду и ведёт её состав только глобальный админ: ролей внутри
//! команды нет, есть только членство. Создатель становится членом команды.
//! Каждое добавление и удаление члена пишется в историю команды.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};

use super::{current_user, require_admin, AppError, AppState};
use crate::trace::{Actor, Team, TeamError, TeamHistoryEntry};

#[derive(Serialize)]
pub struct MemberView {
    pub user_id: i64,
    pub name: String,
    /// Вид пользователя (`human`/`bot`): по нему интерфейс помечает ботов.
    pub kind: String,
}

#[derive(Serialize)]
pub struct TeamProjectView {
    pub id: i64,
    pub name: String,
}

/// Команда в API: члены с именами, проекты команды.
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
        let user = state.chat_store.get_user(m.user_id).await?;
        members.push(MemberView {
            user_id: m.user_id,
            name: user
                .as_ref()
                .map(|u| u.name.clone())
                .unwrap_or_else(|| format!("#{}", m.user_id)),
            kind: user.map(|u| u.kind).unwrap_or_else(|| "human".into()),
        });
    }
    let projects = state
        .trace_store
        .team_projects(team.id)
        .await?
        .into_iter()
        .map(|p| TeamProjectView {
            id: p.id,
            name: p.name,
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

/// Имя пользователя для истории (снимок на момент правки).
async fn user_name(state: &AppState, user_id: i64) -> Result<String, AppError> {
    Ok(state
        .chat_store
        .get_user(user_id)
        .await?
        .map(|u| u.name)
        .unwrap_or_else(|| format!("#{user_id}")))
}

fn team_error(e: TeamError) -> AppError {
    match e {
        TeamError::NotFound => StatusCode::NOT_FOUND.into(),
        TeamError::AlreadyMember => StatusCode::CONFLICT.into(),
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

/// Создать команду: только глобальный админ (участник — 403), он становится
/// её членом. Пустое имя — 400, занятое — 409.
pub(super) async fn create_team(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateTeamRequest>,
) -> Result<Json<TeamView>, AppError> {
    let admin = require_admin(&state, &headers).await?;
    let name = payload.name.trim();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    if state.trace_store.team_name_taken(name).await? {
        return Err(StatusCode::CONFLICT.into());
    }
    let admin_name = user_name(&state, admin).await?;
    let id = state
        .trace_store
        .create_team(
            name,
            Actor {
                id: admin,
                name: &admin_name,
            },
        )
        .await?;
    Ok(Json(team_view(&state, id).await?))
}

#[derive(Deserialize)]
pub struct RenameTeamRequest {
    pub name: String,
}

/// Переименовать команду: только глобальный админ (участник — 403). Команды
/// нет — 404, пустое имя — 400, занятое другой командой — 409.
pub(super) async fn rename_team(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<RenameTeamRequest>,
) -> Result<Json<TeamView>, AppError> {
    require_admin(&state, &headers).await?;
    let Some(team) = state.trace_store.get_team(id).await? else {
        return Err(StatusCode::NOT_FOUND.into());
    };
    let name = payload.name.trim();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    if name != team.name && state.trace_store.team_name_taken(name).await? {
        return Err(StatusCode::CONFLICT.into());
    }
    if !state.trace_store.rename_team(id, name).await? {
        return Err(StatusCode::NOT_FOUND.into());
    }
    Ok(Json(team_view(&state, id).await?))
}

#[derive(Deserialize)]
pub struct AddMemberRequest {
    pub user_id: i64,
}

/// Добавить пользователя в команду: только глобальный админ (иначе 403).
/// Неизвестный пользователь — 400, уже в команде — 409.
pub(super) async fn add_team_member(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AddMemberRequest>,
) -> Result<Json<TeamView>, AppError> {
    let admin = require_admin(&state, &headers).await?;
    let Some(user) = state.chat_store.get_user(payload.user_id).await? else {
        return Err(StatusCode::BAD_REQUEST.into());
    };
    let admin_name = user_name(&state, admin).await?;
    state
        .trace_store
        .add_team_member(
            id,
            user.id,
            &user.name,
            Actor {
                id: admin,
                name: &admin_name,
            },
        )
        .await
        .map_err(team_error)?;
    Ok(Json(team_view(&state, id).await?))
}

/// Убрать пользователя из команды: только глобальный админ (иначе 403). Не
/// член — 404.
pub(super) async fn remove_team_member(
    Path((id, user_id)): Path<(i64, i64)>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<TeamView>, AppError> {
    let admin = require_admin(&state, &headers).await?;
    let admin_name = user_name(&state, admin).await?;
    let removed_name = user_name(&state, user_id).await?;
    state
        .trace_store
        .remove_team_member(
            id,
            user_id,
            &removed_name,
            Actor {
                id: admin,
                name: &admin_name,
            },
        )
        .await
        .map_err(team_error)?;
    Ok(Json(team_view(&state, id).await?))
}

/// История состава команды: кто, когда и кого добавил или убрал. Видна
/// любому участнику (как и сама команда). Команды нет — 404.
pub(super) async fn team_history(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<TeamHistoryEntry>>, AppError> {
    current_user(&state, &headers).await?;
    if state.trace_store.get_team(id).await?.is_none() {
        return Err(StatusCode::NOT_FOUND.into());
    }
    Ok(Json(state.trace_store.team_history(id).await?))
}
