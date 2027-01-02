//! Каталог MCP-серверов: http (Streamable HTTP по url) или stdio (команда в
//! воркстейшне агента); проверка инструментов http-сервера из UI.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::Serialize;

use super::{merge_secret, new_secret, Admin, AppError, AppState, Found, IsAdmin, User};
use crate::platform::{key_tail, McpServer};

/// MCP-сервер наружу: ключ Bearer не отдаётся (только `has_api_key`), админу — его
/// последние символы (`api_key_tail`).
#[derive(Serialize)]
pub struct McpServerView {
    pub id: i64,
    pub name: String,
    pub transport: String,
    pub url: String,
    pub command: String,
    pub has_api_key: bool,
    pub api_key_tail: Option<String>,
}

impl McpServerView {
    fn new(s: McpServer, IsAdmin(admin): &IsAdmin) -> Self {
        Self {
            id: s.id,
            name: s.name,
            transport: s.transport,
            url: s.url,
            command: s.command,
            has_api_key: s.api_key.as_deref().is_some_and(|k| !k.is_empty()),
            api_key_tail: key_tail(s.api_key.as_deref()).filter(|_| *admin),
        }
    }
}

async fn view(state: &AppState, id: i64, who: &IsAdmin) -> Result<Json<McpServerView>, AppError> {
    let server = state.platform.get_mcp_server(id).await.found()?;
    Ok(Json(McpServerView::new(server, who)))
}

// === API каталога MCP-серверов ===

pub(super) async fn list_mcp_servers(
    who: IsAdmin,
    State(state): State<AppState>,
) -> Result<Json<Vec<McpServerView>>, AppError> {
    let list = state.platform.list_mcp_servers().await?;
    Ok(Json(
        list.into_iter()
            .map(|s| McpServerView::new(s, &who))
            .collect(),
    ))
}

pub(super) async fn get_mcp_server(
    who: IsAdmin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<McpServerView>, AppError> {
    view(&state, id, &who).await
}

/// Проверка спека: заполнение (400) и уникальность имени (409).
async fn check_mcp_spec(
    state: &AppState,
    spec: &crate::platform::McpServerSpec,
    exclude_id: i64,
) -> Result<(), AppError> {
    spec.validate()
        .map_err(|reason| AppError::refuse(StatusCode::BAD_REQUEST, reason))?;
    if state
        .platform
        .mcp_server_name_taken(spec.name.trim(), exclude_id)
        .await?
    {
        let reason = format!("имя «{}» уже занято другим MCP-сервером", spec.name.trim());
        return Err(AppError::refuse(StatusCode::CONFLICT, reason));
    }
    Ok(())
}

pub(super) async fn create_mcp_server(
    _: Admin,
    State(state): State<AppState>,
    Json(mut spec): Json<crate::platform::McpServerSpec>,
) -> Result<Json<McpServerView>, AppError> {
    check_mcp_spec(&state, &spec, 0).await?;
    spec.api_key = new_secret(spec.api_key);
    let id = state.platform.create_mcp_server(&spec).await?;
    view(&state, id, &IsAdmin(true)).await
}

pub(super) async fn update_mcp_server(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(mut spec): Json<crate::platform::McpServerSpec>,
) -> Result<Json<McpServerView>, AppError> {
    check_mcp_spec(&state, &spec, id).await?;
    let old = state.platform.get_mcp_server(id).await.found()?;
    spec.api_key = merge_secret(spec.api_key, old.api_key);
    state.platform.update_mcp_server(id, &spec).await?;
    view(&state, id, &IsAdmin(true)).await
}

pub(super) async fn delete_mcp_server(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    state.platform.delete_mcp_server(id).await.found()?;
    Ok(StatusCode::OK)
}

/// Проверка http-сервера: подключиться и вернуть его инструменты. Сбой
/// подключения — 502 с текстом ошибки. stdio-сервер запускается только в
/// воркстейшне агента — отсюда не проверяется (400).
pub(super) async fn mcp_server_tools(
    _: User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::mcp::McpTool>>, AppError> {
    let server = state.platform.get_mcp_server(id).await.found()?;
    if server.transport != "http" {
        let reason = "stdio-сервер запускается в воркстейшне агента и отсюда не проверяется";
        return Err(AppError::Text(StatusCode::BAD_REQUEST, reason.into()));
    }
    let failed = |e| AppError::Text(StatusCode::BAD_GATEWAY, e);
    let client = crate::mcp::McpClient::connect(&server, None).await;
    let tools = client.map_err(failed)?.list_tools().await;
    Ok(Json(tools.map_err(failed)?))
}
