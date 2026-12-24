//! Подключения к LLM (страница «LLM») и выбор дефолтной LLM.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use super::{merge_secret, new_secret, Admin, AppError, AppState, User};
use crate::platform::LlmConnectionSpec;

/// Подключение к LLM наружу: ключ доступа не отдаётся (только признак
/// `has_api_key`) — список подключений видят все участники.
#[derive(Serialize)]
pub struct LlmConnectionView {
    pub id: i64,
    pub name: String,
    pub api_url: String,
    pub has_api_key: bool,
    pub model_name: String,
    pub is_default: bool,
    pub native_tools: bool,
    pub max_tokens: Option<i64>,
    pub temperature: Option<f64>,
}

impl From<crate::platform::LlmConnection> for LlmConnectionView {
    fn from(c: crate::platform::LlmConnection) -> Self {
        Self {
            id: c.id,
            name: c.name,
            api_url: c.api_url,
            has_api_key: c.api_key.as_deref().is_some_and(|k| !k.is_empty()),
            model_name: c.model_name,
            is_default: c.is_default,
            native_tools: c.native_tools,
            max_tokens: c.max_tokens,
            temperature: c.temperature,
        }
    }
}

#[derive(Deserialize)]
pub struct LlmConnectionRequest {
    pub name: String,
    pub api_url: String,
    pub api_key: Option<String>,
    pub model_name: String,
    /// Нативный function calling; не задан — true (текстовый режим — запасной).
    #[serde(default = "crate::platform::default_native_tools")]
    pub native_tools: bool,
    /// Предел токенов ответа (1..=1 000 000); не задан — дефолт клиента.
    #[serde(default)]
    pub max_tokens: Option<i64>,
    /// Температура (0..=2); не задана — дефолт клиента (0.7).
    #[serde(default)]
    pub temperature: Option<f64>,
}

impl LlmConnectionRequest {
    /// Параметры генерации в допустимых пределах — иначе 400. Ключ — как в
    /// запросе: пустой и незаданный значат разное при создании и правке.
    fn into_spec(self) -> Result<LlmConnectionSpec, StatusCode> {
        let tokens_ok = self.max_tokens.is_none_or(|t| (1..=1_000_000).contains(&t));
        let temp_ok = self
            .temperature
            .is_none_or(|t| t.is_finite() && (0.0..=2.0).contains(&t));
        if !tokens_ok || !temp_ok {
            return Err(StatusCode::BAD_REQUEST);
        }
        Ok(LlmConnectionSpec {
            name: self.name,
            api_url: self.api_url,
            api_key: self.api_key,
            model_name: self.model_name,
            native_tools: self.native_tools,
            max_tokens: self.max_tokens,
            temperature: self.temperature,
        })
    }
}

/// Выбор дефолтной LLM на странице «LLM»: id подключения или null (снять выбор).
#[derive(Deserialize)]
pub struct SetLlmDefaultRequest {
    pub llm_id: Option<i64>,
}

async fn view(state: &AppState, id: i64) -> Result<LlmConnectionView, AppError> {
    let connection = state.platform.get_llm_connection(id).await?;
    Ok(connection.ok_or(StatusCode::NOT_FOUND)?.into())
}

// === API для управления подключениями к LLM ===

pub(super) async fn list_llm_connections(
    _: User,
    State(state): State<AppState>,
) -> Result<Json<Vec<LlmConnectionView>>, AppError> {
    let list = state.platform.list_llm_connections().await?;
    Ok(Json(
        list.into_iter().map(LlmConnectionView::from).collect(),
    ))
}

pub(super) async fn create_llm_connection(
    _: Admin,
    State(state): State<AppState>,
    Json(payload): Json<LlmConnectionRequest>,
) -> Result<Json<LlmConnectionView>, AppError> {
    let mut spec = payload.into_spec()?;
    spec.api_key = new_secret(spec.api_key);
    let id = state.platform.create_llm_connection(&spec).await?;
    Ok(Json(view(&state, id).await?))
}

pub(super) async fn get_llm_connection(
    _: User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<LlmConnectionView>, AppError> {
    Ok(Json(view(&state, id).await?))
}

pub(super) async fn delete_llm_connection(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    if state.platform.delete_llm_connection(id).await? {
        Ok(StatusCode::OK)
    } else {
        Err(StatusCode::NOT_FOUND.into())
    }
}

/// Изменить подключение (название, url API, ключ, модель). Возвращает
/// обновлённое подключение; используется агентами набора сразу после правки.
pub(super) async fn update_llm_connection(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<LlmConnectionRequest>,
) -> Result<Json<LlmConnectionView>, AppError> {
    let mut spec = payload.into_spec()?;
    let old = state
        .platform
        .get_llm_connection(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    spec.api_key = merge_secret(spec.api_key, old.api_key);
    if !state.platform.update_llm_connection(id, &spec).await? {
        return Err(StatusCode::NOT_FOUND.into());
    }
    Ok(Json(view(&state, id).await?))
}

/// Выбрать дефолтную LLM: `llm_id` — одно из подключений (дефолт снимается с
/// остальных — одна дефолтная LLM), `null` — снять выбор. Возвращает дефолтное
/// подключение или null.
pub(super) async fn set_llm_default(
    _: Admin,
    State(state): State<AppState>,
    Json(payload): Json<SetLlmDefaultRequest>,
) -> Result<Json<Option<LlmConnectionView>>, AppError> {
    match payload.llm_id {
        Some(id) => {
            if !state.platform.set_default_llm(id).await? {
                return Err(StatusCode::NOT_FOUND.into());
            }
            Ok(Json(Some(view(&state, id).await?)))
        }
        None => {
            state.platform.clear_default_llm().await?;
            Ok(Json(None))
        }
    }
}
