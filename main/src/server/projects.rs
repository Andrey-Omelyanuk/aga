//! Проекты (git-URL) и их команда.
//!
//! Проект создаётся сразу с командой, в которой состоит его автор (или
//! глобальным админом — с любой). Сменить команду проекта может админ
//! текущей команды проекта или глобальный админ.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};

use super::{current_user, require_admin, AppError, AppState};

#[derive(Serialize)]
pub struct ProjectInfo {
    pub id: i64,
    pub git_url: String,
    /// Команда проекта (или null у проектов старых БД).
    pub team_id: Option<i64>,
}

impl From<crate::trace::Project> for ProjectInfo {
    fn from(p: crate::trace::Project) -> Self {
        Self {
            id: p.id,
            git_url: p.git_url,
            team_id: p.team_id,
        }
    }
}

#[derive(Deserialize)]
pub struct CreateProjectRequest {
    pub git_url: String,
    /// Команда проекта; нет или неизвестная — 400.
    #[serde(default)]
    pub team_id: Option<i64>,
}

#[derive(Deserialize)]
pub struct SetTeamRequest {
    pub team_id: i64,
}

// === API для управления проектами ===

pub(super) async fn list_projects(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<ProjectInfo>>, AppError> {
    // Любой вошедший участник видит все проекты.
    current_user(&state, &headers).await?;
    let projects = state.trace_store.get_all_projects().await?;
    Ok(Json(projects.into_iter().map(ProjectInfo::from).collect()))
}

/// Создать проект с командой. Автор должен состоять в команде (глобальному
/// админу — любая команда), иначе 403: иначе любой участник навешивал бы
/// проекты на чужие команды.
pub(super) async fn create_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateProjectRequest>,
) -> Result<Json<ProjectInfo>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    // git_url уходит в git clone на воркстейшне — мусор отсекаем на входе.
    let git_url = payload.git_url.trim().to_string();
    crate::ws_ops::validate_git_url(&git_url).map_err(|_| StatusCode::BAD_REQUEST)?;
    let team_id = payload.team_id.ok_or(StatusCode::BAD_REQUEST)?;
    if state.trace_store.get_team(team_id).await?.is_none() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    let is_super = state.chat_store.is_super_user(user_id).await?;
    if !is_super
        && state
            .trace_store
            .team_role(team_id, user_id)
            .await?
            .is_none()
    {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let project_id = state.trace_store.upsert_project(&git_url, team_id).await?;
    let project = state
        .trace_store
        .get_project(project_id)
        .await?
        .ok_or_else(|| AppError::internal(format!("created project {project_id} not found")))?;
    Ok(Json(project.into()))
}

pub(super) async fn get_project(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ProjectInfo>, AppError> {
    current_user(&state, &headers).await?;
    let project = state
        .trace_store
        .get_project(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(project.into()))
}

pub(super) async fn delete_project(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, AppError> {
    require_admin(&state, &headers).await?;
    if state.trace_store.delete_project(id).await? {
        Ok(StatusCode::OK)
    } else {
        Err(StatusCode::NOT_FOUND.into())
    }
}

// === Команда проекта ===

/// Сменить команду проекта: админ текущей команды проекта или глобальный
/// админ (403). Неизвестная команда — 400.
pub(super) async fn set_project_team(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SetTeamRequest>,
) -> Result<Json<ProjectInfo>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let project = state
        .trace_store
        .get_project(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    let allowed = match project.team_id {
        Some(team_id) => {
            crate::access::can_manage_team(&state.chat_store, &state.trace_store, team_id, user_id)
                .await
        }
        None => state.chat_store.is_super_user(user_id).await?,
    };
    if !allowed {
        return Err(StatusCode::FORBIDDEN.into());
    }
    if state.trace_store.get_team(payload.team_id).await?.is_none() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    state
        .trace_store
        .set_project_team(id, payload.team_id)
        .await?;
    let project = state
        .trace_store
        .get_project(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(project.into()))
}
