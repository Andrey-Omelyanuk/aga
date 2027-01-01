//! Команды: члены (без ролей), история состава и проекты команды.
//!
//! Создаёт команду и ведёт её состав только глобальный админ: ролей внутри
//! команды нет, есть только членство. Создатель становится членом команды.
//! Каждое добавление и удаление члена пишется в историю команды.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use super::{Admin, AppError, AppState, Author, Found, User};
use crate::platform::{Project, Team, TeamHistoryEntry};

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
    for id in team.members {
        let user = state.chat_store.get_user(id).await.found()?;
        members.push(MemberView {
            user_id: id,
            name: user.name,
            kind: user.kind,
        });
    }
    let projects = state.platform.team_projects(team.id).await?;
    Ok(TeamView {
        id: team.id,
        name: team.name,
        members,
        projects: projects
            .into_iter()
            .map(|Project { id, name, .. }| TeamProjectView { id, name })
            .collect(),
    })
}

async fn team_view(state: &AppState, id: i64) -> Result<Json<TeamView>, AppError> {
    let team = state.platform.get_team(id).await.found()?;
    Ok(Json(view(state, team).await?))
}

pub(super) async fn list_teams(
    _: User,
    State(state): State<AppState>,
) -> Result<Json<Vec<TeamView>>, AppError> {
    let mut result = Vec::new();
    for team in state.platform.list_teams().await? {
        result.push(view(&state, team).await?);
    }
    Ok(Json(result))
}

pub(super) async fn get_team(
    _: User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<TeamView>, AppError> {
    team_view(&state, id).await
}

#[derive(Deserialize)]
pub struct CreateTeamRequest {
    pub name: String,
}

/// Имя команды из запроса: пустое — 400, занятое — 409. `current` — прежнее имя
/// этой же команды.
async fn team_name<'a>(
    state: &AppState,
    name: &'a str,
    current: Option<&str>,
) -> Result<&'a str, AppError> {
    let name = name.trim();
    if name.is_empty() {
        let reason = "имя команды пустое";
        return Err(AppError::refuse(StatusCode::BAD_REQUEST, reason));
    }
    if current != Some(name) && state.platform.team_name_taken(name).await? {
        let reason = format!("имя «{name}» уже занято другой командой");
        return Err(AppError::refuse(StatusCode::CONFLICT, reason));
    }
    Ok(name)
}

/// Создать команду: только глобальный админ (участник — 403), он становится
/// её членом. Пустое имя — 400, занятое — 409.
pub(super) async fn create_team(
    _: Admin,
    admin: Author,
    State(state): State<AppState>,
    Json(payload): Json<CreateTeamRequest>,
) -> Result<Json<TeamView>, AppError> {
    let name = team_name(&state, &payload.name, None).await?;
    let id = state.platform.create_team(name, admin.editor()).await?;
    team_view(&state, id).await
}

#[derive(Deserialize)]
pub struct RenameTeamRequest {
    pub name: String,
}

/// Переименовать команду: только глобальный админ (участник — 403). Команды
/// нет — 404, пустое имя — 400, занятое другой командой — 409.
pub(super) async fn rename_team(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<RenameTeamRequest>,
) -> Result<Json<TeamView>, AppError> {
    let team = state.platform.get_team(id).await.found()?;
    let name = team_name(&state, &payload.name, Some(&team.name)).await?;
    state.platform.rename_team(id, name).await?;
    team_view(&state, id).await
}

#[derive(Deserialize)]
pub struct AddMemberRequest {
    pub user_id: i64,
}

/// Добавить пользователя в команду: только глобальный админ (иначе 403).
/// Неизвестный пользователь — 400, уже в команде — 409.
pub(super) async fn add_team_member(
    _: Admin,
    admin: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<AddMemberRequest>,
) -> Result<Json<TeamView>, AppError> {
    let Some(user) = state.chat_store.get_user(payload.user_id).await? else {
        return Err(StatusCode::BAD_REQUEST.into());
    };
    state
        .platform
        .add_team_member(id, user.id, &user.name, admin.editor())
        .await?;
    team_view(&state, id).await
}

/// Убрать пользователя из команды: только глобальный админ (иначе 403). Не
/// член — 404.
pub(super) async fn remove_team_member(
    _: Admin,
    admin: Author,
    Path((id, user_id)): Path<(i64, i64)>,
    State(state): State<AppState>,
) -> Result<Json<TeamView>, AppError> {
    let removed_name = state.chat_store.user_name(user_id).await?;
    state
        .platform
        .remove_team_member(id, user_id, &removed_name, admin.editor())
        .await?;
    team_view(&state, id).await
}

/// История состава команды: кто, когда и кого добавил или убрал. Видна
/// любому участнику (как и сама команда). Команды нет — 404.
pub(super) async fn team_history(
    _: User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<Vec<TeamHistoryEntry>>, AppError> {
    state.platform.get_team(id).await.found()?;
    Ok(Json(state.platform.team_history(id).await?))
}
