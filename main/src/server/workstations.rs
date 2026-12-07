//! Станции (воркстейшны): список с держателями, гостями и описаниями,
//! подъём и освобождение админом, просмотр содержимого и изменений проекта на
//! станции (только чтение) и трасса задач агента.

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header::CONTENT_TYPE, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;

use super::{current_user, AppError, AppState};
use crate::chat::StationError;
use crate::cluster::Cluster;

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
    let mut list = state.chat_store.list_workstations().await?;
    // Проект станции — по имени: под него станцию заняли.
    for ws in &mut list {
        if let Some(project) = ws.project_id {
            ws.project_name = state
                .trace_store
                .get_project(project)
                .await?
                .map(|p| p.name);
        }
    }
    Ok(Json(list))
}

#[derive(Deserialize)]
pub struct CreateWorkstationRequest {
    #[serde(default)]
    pub name: Option<String>,
    /// Имя k8s-Secret из кластера, монтируемого в под при подъёме.
    #[serde(default)]
    pub secret: Option<String>,
}

/// Создание станции — только для суперпользователя (станции поднимает
/// человек, интерфейс их не создаёт и не удаляет). Участники получают 403.
/// Станция поднимается свободной и пустой: её займёт агент и сам поставит
/// на неё проект.
pub(super) async fn create_workstation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateWorkstationRequest>,
) -> Result<Json<crate::chat::Workstation>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    if !state
        .chat_store
        .is_super_user(user_id)
        .await
        .unwrap_or(false)
    {
        return Err(StatusCode::FORBIDDEN.into());
    }

    let name = payload.name.unwrap_or_else(|| "ws".to_string());

    // SSH-ключа aga на станциях нет: в git станции ходят в ядро с доступом
    // команды агента. Секрет — только явный, из запроса (k8s-Secret).
    let effective_secret = payload.secret.clone();

    // Воркстейшн — под в Kubernetes: сначала запись, потом сам под.
    let ws = state
        .chat_store
        .create_workstation(&name, effective_secret.as_deref())
        .await?;

    // Станция пустая: GIT_URL не задан — entrypoint инициализирует пустое
    // git-репо в /work/project, код проекта ставит агент, занявший станцию.
    let pod_name = Cluster::pod_name(ws.id);
    let branch = Cluster::branch_name(ws.id);

    if let Err(e) = state
        .cluster
        .create_pod(&pod_name, "", &branch, ws.secret.as_deref())
        .await
    {
        let _ = state
            .chat_store
            .set_workstation_state(ws.id, "failed")
            .await;
        return Err(AppError::internal(format!(
            "failed to create workstation pod {pod_name}: {e}"
        )));
    }

    // Под уже создан; готовность (Running + пустое git-репо) подтягиваем
    // ожиданием — под тянет образ, это занимает время.
    if state.cluster.wait_ready(&pod_name).await.unwrap_or(false) {
        let _ = state.chat_store.set_workstation_state(ws.id, "ready").await;
    }

    let created = state
        .chat_store
        .get_workstation(ws.id)
        .await?
        .ok_or_else(|| AppError::internal(format!("created workstation {} not found", ws.id)))?;
    Ok(Json(created))
}

pub(super) async fn delete_workstation(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, AppError> {
    let user_id = current_user(&state, &headers).await?;
    if !state
        .chat_store
        .is_super_user(user_id)
        .await
        .unwrap_or(false)
    {
        return Err(StatusCode::FORBIDDEN.into());
    }
    // Сначала под, потом запись: если кластер не отдал под — состояние не
    // трогаем, пользователь повторит.
    if let Err(e) = state.cluster.delete_pod(&Cluster::pod_name(id)).await {
        return Err(AppError::internal(format!(
            "failed to delete workstation pod ws-{id}: {e}"
        )));
    }
    if state.chat_store.delete_workstation(id).await? {
        Ok(StatusCode::OK)
    } else {
        Err(StatusCode::NOT_FOUND.into())
    }
}

/// Освободить станцию — только админ: агент застрял и не отпускает. Как и
/// отпускание держателем, снимает держателя и гостей; файлы и описание
/// остаются.
pub(super) async fn release_workstation(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<crate::chat::Workstation>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    if !state
        .chat_store
        .is_super_user(user_id)
        .await
        .unwrap_or(false)
    {
        return Err(StatusCode::FORBIDDEN.into());
    }
    match state.chat_store.free_workstation(id).await {
        Ok(ws) => Ok(Json(ws)),
        Err(StationError::NotFound) => Err(StatusCode::NOT_FOUND.into()),
        Err(e) => Err(AppError::internal(e)),
    }
}

/// Отметить упавшую станцию недоступной: занять её нельзя.
pub(super) async fn mark_workstation_down(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, AppError> {
    let user_id = current_user(&state, &headers).await?;
    if !state
        .chat_store
        .is_super_user(user_id)
        .await
        .unwrap_or(false)
    {
        return Err(StatusCode::FORBIDDEN.into());
    }
    if state.chat_store.get_workstation(id).await?.is_none() {
        return Err(StatusCode::NOT_FOUND.into());
    }
    state.chat_store.mark_workstation_down(id).await?;
    Ok(StatusCode::OK)
}

// === Просмотр содержимого проекта в воркстейшне ===

/// Относительный путь внутри проекта; пустой — корень.
#[derive(Deserialize)]
pub struct ProjectFilePathQuery {
    #[serde(default)]
    pub path: String,
}

/// Дерево папок и файлов проекта воркстейшна. Читается напрямую из
/// под/контейнера (exec find) и доступно любому вошедшему участнику —
/// персональной видимости нет (см. `can_read`). Ошибки чтения — по
/// `From<FileError> for AppError`: путь 400, нет пути 404, сбой exec 500.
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
        crate::project_files::tree(&executor, crate::project_files::PROJECT_ROOT, &params.path)
            .await?;
    Ok(Json(tree))
}

/// Содержимое файла: текст (text/plain, подсветка на фронте) или байты
/// с MIME (картинки/видео/аудио). Только чтение — записывать нельзя.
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
        crate::project_files::read(&executor, crate::project_files::PROJECT_ROOT, &params.path)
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
