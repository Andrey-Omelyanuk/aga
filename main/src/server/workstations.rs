//! Станции (воркстейшны): список с описаниями, просмотр содержимого и
//! изменений проекта на станции (только чтение) и трасса задач агента.
//! Держателя и гостей нет; агент-админ работает на любой станции, обычный —
//! в выданных папках. Человек-админ станциями сам не управляет.
//!
//! # Станциями из интерфейса не управляют
//!
//! У `/workstations` — только `GET` (список: id, имя, состояние, описание);
//! `POST`/`DELETE`/`/release`/`/down` — 405/404. Участники видят список (`GET
//! /workstations`) и читают содержимое/изменения любой станции; человек-админ
//! станциями сам не управляет — просит агента-админа.

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header::CONTENT_TYPE, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;

use super::{current_user, AppError, AppState};

pub(super) async fn get_trace(
    Path(task_id): Path<String>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, AppError> {
    current_user(&state, &headers).await?;
    match state.trace_store.get_trace(&task_id).await? {
        Some(trace) => Ok(Json(serde_json::to_value(trace).unwrap())),
        None => Err(StatusCode::NOT_FOUND.into()),
    }
}

pub(super) async fn list_workstations(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<crate::chat::Workstation>>, AppError> {
    current_user(&state, &headers).await?;
    Ok(Json(state.chat_store.list_workstations().await?))
}

// === Просмотр содержимого проекта в воркстейшне ===

/// Относительный путь внутри проекта; пустой — корень.
#[derive(Deserialize)]
pub struct ProjectFilePathQuery {
    #[serde(default)]
    pub path: String,
}

/// Дерево папок и файлов станции от корня `/` (не только проект).
/// Читается напрямую из пода/контейнера (exec find) и доступно любому
/// вошедшему участнику — персональной видимости нет (см. `can_read`).
/// Ошибки чтения — по `From<FileError> for AppError`: путь 400, нет пути 404,
/// сбой exec 500.
pub(super) async fn workstation_tree(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<ProjectFilePathQuery>,
) -> Result<Json<crate::project_files::Tree>, AppError> {
    current_user(&state, &headers).await?;
    if state.chat_store.get_workstation(id).await?.is_none() {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let executor = crate::workstation::executor_for_workstation(Some(id), &state.cluster);
    let tree =
        crate::project_files::tree(&executor, crate::project_files::STATION_ROOT, &params.path)
            .await?;
    Ok(Json(tree))
}

/// Содержимое файла станции (от корня `/`): текст (text/plain, подсветка на
/// фронте) или байты с MIME (картинки/видео/аудио). Только чтение.
pub(super) async fn workstation_file(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<ProjectFilePathQuery>,
) -> Result<Response, AppError> {
    current_user(&state, &headers).await?;
    if state.chat_store.get_workstation(id).await?.is_none() {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let executor = crate::workstation::executor_for_workstation(Some(id), &state.cluster);
    let content =
        crate::project_files::read(&executor, crate::project_files::STATION_ROOT, &params.path)
            .await?;
    Ok(file_response(content))
}

/// Изменения проекта воркстейшна от начала ветки (страница Changes). Дифф
/// берётся из git внутри воркстейшна; доступен любому вошедшему участнику,
/// как и просмотр содержимого. Только чтение: коммиты и push не выполняются.
pub(super) async fn workstation_changes(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<crate::git_changes::ChangesSummary>, AppError> {
    current_user(&state, &headers).await?;
    if state.chat_store.get_workstation(id).await?.is_none() {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let executor = crate::workstation::executor_for_workstation(Some(id), &state.cluster);
    let summary =
        crate::git_changes::changes(&executor, crate::project_files::PROJECT_ROOT).await?;
    Ok(Json(summary))
}

fn file_response(content: crate::project_files::FileContent) -> Response {
    if content.mime.starts_with("text/") {
        let text = String::from_utf8_lossy(&content.bytes).to_string();
        let mut resp = (StatusCode::OK, text).into_response();
        resp.headers_mut().insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        resp
    } else {
        let mut resp = Response::new(Body::from(content.bytes));
        if let Ok(hv) = HeaderValue::from_str(&content.mime) {
            resp.headers_mut().insert(CONTENT_TYPE, hv);
        }
        resp
    }
}
