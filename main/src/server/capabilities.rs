//! Каталог способностей: скиллы и сокращения (`capabilities` с `kind`), у
//! записи одно текущее содержимое и история изменений (кто, когда и что сделал).
//! Ручки у видов одни (`routes`), вид — `Extension` роутера. Отличие сокращений —
//! имя без пробелов: вызываются они словом `/имя`.

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
    Extension, Json, Router,
};
use serde::Deserialize;

use super::{AppError, AppState, Author, User};
use crate::platform::{CapabilityHistoryEntry, CapabilityItem, CapabilityKind};

type Kind = Extension<CapabilityKind>;

#[derive(Deserialize)]
struct CreateRequest {
    name: String,
    content: String,
}

#[derive(Deserialize)]
struct UpdateRequest {
    name: Option<String>,
    content: Option<String>,
}

/// Фильтр «Удалённые»: `?deleted=1` — только удалённые записи каталога.
#[derive(Deserialize)]
struct DeletedFilter {
    deleted: Option<i64>,
}

/// Ручки каталога вида `kind`.
pub(super) fn routes(kind: CapabilityKind) -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/:id", get(view).patch(update).delete(delete))
        .route("/:id/history", get(history))
        .layer(Extension(kind))
}

/// Запись каталога этого вида; нет — 404.
async fn find(state: &AppState, kind: CapabilityKind, id: i64) -> Result<CapabilityItem, AppError> {
    let item = state.platform.get_capability(id).await?;
    Ok(item
        .filter(|c| c.kind == kind)
        .ok_or(StatusCode::NOT_FOUND)?)
}

/// Имя без пробелов по краям: не годится — 400, занято в пределах вида другой
/// записью (в том числе удалённой) — 409.
async fn check_name(
    state: &AppState,
    kind: CapabilityKind,
    name: &str,
    id: i64,
) -> Result<(), AppError> {
    let spaced = kind == CapabilityKind::Shortcut && name.contains(char::is_whitespace);
    if name.is_empty() || spaced {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    if state.platform.capability_name_taken(kind, name, id).await? {
        return Err(StatusCode::CONFLICT.into());
    }
    Ok(())
}

async fn list(
    _: User,
    Extension(kind): Kind,
    State(state): State<AppState>,
    Query(filter): Query<DeletedFilter>,
) -> Result<Json<Vec<CapabilityItem>>, AppError> {
    let deleted = filter.deleted == Some(1);
    Ok(Json(state.platform.list_capabilities(kind, deleted).await?))
}

async fn create(
    Author(actor, actor_name): Author,
    Extension(kind): Kind,
    State(state): State<AppState>,
    Json(payload): Json<CreateRequest>,
) -> Result<Json<CapabilityItem>, AppError> {
    let name = payload.name.trim();
    check_name(&state, kind, name, 0).await?;
    let id = state
        .platform
        .create_capability(kind, name, &payload.content, actor, &actor_name)
        .await?;
    Ok(Json(find(&state, kind, id).await?))
}

async fn view(
    _: User,
    Extension(kind): Kind,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<CapabilityItem>, AppError> {
    Ok(Json(find(&state, kind, id).await?))
}

/// Правка записи: имя и/или содержимое; каждое изменение пишет запись истории.
/// Меняется только то, что отличается: веб-клиент шлёт форму целиком, и история
/// заполнялась бы пустыми правками. Пустое имя — оставить прежнее.
async fn update(
    Author(actor, actor_name): Author,
    Extension(kind): Kind,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateRequest>,
) -> Result<Json<CapabilityItem>, AppError> {
    let current = find(&state, kind, id).await?;
    let name = payload.name.unwrap_or_default();
    let name = name.trim();
    if !name.is_empty() && name != current.name {
        check_name(&state, kind, name, id).await?;
        state
            .platform
            .rename_capability(id, name, actor, &actor_name)
            .await?;
    }
    if let Some(content) = payload.content.filter(|c| *c != current.content) {
        state
            .platform
            .update_capability_content(id, &content, actor, &actor_name)
            .await?;
    }
    Ok(Json(find(&state, kind, id).await?))
}

/// Мягкое удаление; уже удалённая запись — 404.
async fn delete(
    Author(actor, actor_name): Author,
    Extension(kind): Kind,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    find(&state, kind, id).await?;
    let deleted = state
        .platform
        .delete_capability(id, actor, &actor_name)
        .await?;
    Ok(if deleted {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    })
}

/// История изменений записи: кто, когда и что сделал, по порядку.
async fn history(
    _: User,
    Extension(kind): Kind,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<Vec<CapabilityHistoryEntry>>, AppError> {
    find(&state, kind, id).await?;
    Ok(Json(state.platform.capability_history(id).await?))
}
