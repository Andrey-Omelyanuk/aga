//! Станции (воркстейшны): список с описаниями, просмотр содержимого и
//! изменений проекта на станции (только чтение) и трасса задач агента.
//! Держателя и гостей нет; бот-админ работает на станциях команд проекта, в чате
//! которого его позвали, обычный — в выданных папках. Человек-админ станциями сам не управляет.
//!
//! # Станциями из интерфейса не управляют
//!
//! У `/workstations` — только `GET` (список: id, имя, состояние, описание, команда);
//! `POST`/`DELETE`/`/release`/`/down` — 405/404. Участники видят список (`GET
//! /workstations`) и читают содержимое/изменения любой станции; человек-админ
//! станциями сам не управляет — просит бота-админа.

use axum::{
    extract::{Path, Query, State},
    http::header::CONTENT_TYPE,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};

use super::chat::visible_chat;
use super::{AppError, AppState, Found, User};
use crate::chat::Workstation;
use crate::trace::TaskTrace;

/// Трасса задачи агента — тому, кто видит чат, где она шла: в трассе закрытого
/// чата — переписка админов целиком.
pub(super) async fn get_trace(
    User(user_id): User,
    Path(task_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<TaskTrace>, AppError> {
    if let Some(chat) = state.trace_store.task_chat(&task_id).await? {
        visible_chat(&state, chat, user_id).await?;
    }
    Ok(Json(state.trace_store.get_trace(&task_id).await.found()?))
}

/// Станция в списке: чья она, видно всем.
#[derive(Serialize)]
pub struct StationView {
    #[serde(flatten)]
    pub station: Workstation,
    /// Команда станции; None — ничья.
    pub team_name: Option<String>,
}

pub(super) async fn list_workstations(
    _: User,
    State(state): State<AppState>,
) -> Result<Json<Vec<StationView>>, AppError> {
    let teams = state.platform.list_teams().await?;
    let stations = state.chat_store.list_workstations().await?;
    let view = |station: Workstation| StationView {
        team_name: teams
            .iter()
            .find(|t| Some(t.id) == station.team_id)
            .map(|t| t.name.clone()),
        station,
    };
    Ok(Json(stations.into_iter().map(view).collect()))
}

// === Просмотр содержимого проекта в воркстейшне ===

/// Исполнитель команд станции; нет её — 404.
async fn station(state: &AppState, id: i64) -> Result<crate::agent::Executor, AppError> {
    let ws = state.chat_store.get_workstation(id).await.found()?;
    Ok(crate::workstation::executor_for_pod(
        &ws.pod,
        &state.cluster,
    ))
}

/// Относительный путь внутри проекта; пустой — корень.
#[derive(Deserialize)]
pub struct ProjectFilePathQuery {
    #[serde(default)]
    pub path: String,
}

/// Дерево папок и файлов станции от корня `/` (не только проект).
/// Читается напрямую из пода/контейнера (exec find) и доступно любому
/// вошедшему участнику — персональной видимости нет.
/// Ошибки чтения — по `From<FileError> for AppError`: путь 400, нет пути 404,
/// сбой exec 500.
pub(super) async fn workstation_tree(
    _: User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Query(params): Query<ProjectFilePathQuery>,
) -> Result<Json<crate::project_files::Tree>, AppError> {
    let executor = station(&state, id).await?;
    let tree =
        crate::project_files::tree(&executor, crate::project_files::STATION_ROOT, &params.path)
            .await?;
    Ok(Json(tree))
}

/// Содержимое файла станции (от корня `/`): текст (text/plain, подсветка на
/// фронте) или байты с MIME (картинки/видео/аудио). Только чтение.
pub(super) async fn workstation_file(
    _: User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Query(params): Query<ProjectFilePathQuery>,
) -> Result<Response, AppError> {
    let executor = station(&state, id).await?;
    let content =
        crate::project_files::read(&executor, crate::project_files::STATION_ROOT, &params.path)
            .await?;
    Ok(file_response(content))
}

/// Изменения проекта воркстейшна от начала ветки (страница Changes). Дифф
/// берётся из git внутри воркстейшна; доступен любому вошедшему участнику,
/// как и просмотр содержимого. Только чтение: коммиты и push не выполняются.
pub(super) async fn workstation_changes(
    _: User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<crate::git_changes::ChangesSummary>, AppError> {
    let executor = station(&state, id).await?;
    let summary =
        crate::git_changes::changes(&executor, crate::project_files::PROJECT_ROOT).await?;
    Ok(Json(summary))
}

fn file_response(content: crate::project_files::FileContent) -> Response {
    let mime = if content.mime.starts_with("text/") {
        "text/plain; charset=utf-8".into()
    } else {
        content.mime
    };
    ([(CONTENT_TYPE, mime)], content.bytes).into_response()
}
