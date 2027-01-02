//! Подключения к LLM (страница «LLM»), выбор дефолтной LLM, той, что
//! расшифровывает голос, и той, что озвучивает ответы.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use super::{merge_secret, new_secret, Admin, AppError, AppState, Found, IsAdmin};
use crate::platform::{key_tail, LlmConnection, LlmConnectionSpec};

/// Подключение к LLM наружу: ключ доступа не отдаётся (только признак
/// `has_api_key`) — список подключений видят все участники. Админу — ещё и
/// последние символы ключа (`api_key_tail`).
#[derive(Serialize)]
pub struct LlmConnectionView {
    pub id: i64,
    pub name: String,
    pub api_url: String,
    pub has_api_key: bool,
    pub api_key_tail: Option<String>,
    pub model_name: String,
    pub is_default: bool,
    pub is_speech: bool,
    pub narrator_voice: Option<String>,
    pub native_tools: bool,
    pub max_tokens: Option<i64>,
    pub temperature: Option<f64>,
}

impl LlmConnectionView {
    fn new(c: LlmConnection, IsAdmin(admin): &IsAdmin) -> Self {
        Self {
            id: c.id,
            name: c.name,
            api_url: c.api_url,
            has_api_key: c.api_key.as_deref().is_some_and(|k| !k.is_empty()),
            api_key_tail: key_tail(c.api_key.as_deref()).filter(|_| *admin),
            model_name: c.model_name,
            is_default: c.is_default,
            is_speech: c.is_speech,
            narrator_voice: c.narrator_voice,
            native_tools: c.native_tools,
            max_tokens: c.max_tokens,
            temperature: c.temperature,
        }
    }
}

/// Параметры генерации в допустимых пределах: ответ до 1 000 000 токенов,
/// температура 0..=2 — иначе 400. Имя занято другим подключением (не `id`) — 409:
/// по имени их выбирают и бот-админ, и человек в списке.
async fn check(state: &AppState, spec: &LlmConnectionSpec, id: i64) -> Result<(), AppError> {
    let filled = spec.validate();
    filled.map_err(|reason| AppError::refuse(StatusCode::BAD_REQUEST, reason))?;
    let all = state.platform.list_llm_connections().await?;
    if all.iter().any(|c| c.name == spec.name && c.id != id) {
        let reason = format!("имя «{}» уже занято другим подключением", spec.name);
        return Err(AppError::refuse(StatusCode::CONFLICT, reason));
    }
    Ok(())
}

/// Выбор подключения на странице «LLM» — дефолтного или для голоса: id или null
/// (снять выбор).
#[derive(Deserialize)]
pub struct ChooseLlmRequest {
    pub llm_id: Option<i64>,
}

async fn view(state: &AppState, id: i64, who: &IsAdmin) -> Result<LlmConnectionView, AppError> {
    let llm = state.platform.get_llm_connection(id).await.found()?;
    Ok(LlmConnectionView::new(llm, who))
}

// === API для управления подключениями к LLM ===

pub(super) async fn list_llm_connections(
    who: IsAdmin,
    State(state): State<AppState>,
) -> Result<Json<Vec<LlmConnectionView>>, AppError> {
    let list = state.platform.list_llm_connections().await?;
    Ok(Json(
        list.into_iter()
            .map(|c| LlmConnectionView::new(c, &who))
            .collect(),
    ))
}

pub(super) async fn create_llm_connection(
    _: Admin,
    State(state): State<AppState>,
    Json(mut spec): Json<LlmConnectionSpec>,
) -> Result<Json<LlmConnectionView>, AppError> {
    check(&state, &spec, 0).await?;
    spec.api_key = new_secret(spec.api_key);
    let id = state.platform.create_llm_connection(&spec).await?;
    Ok(Json(view(&state, id, &IsAdmin(true)).await?))
}

pub(super) async fn get_llm_connection(
    who: IsAdmin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<LlmConnectionView>, AppError> {
    Ok(Json(view(&state, id, &who).await?))
}

pub(super) async fn delete_llm_connection(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    state.platform.delete_llm_connection(id).await.found()?;
    Ok(StatusCode::OK)
}

/// Изменить подключение (название, url API, ключ, модель). Возвращает
/// обновлённое подключение; используется агентами набора сразу после правки.
pub(super) async fn update_llm_connection(
    _: Admin,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(mut spec): Json<LlmConnectionSpec>,
) -> Result<Json<LlmConnectionView>, AppError> {
    check(&state, &spec, id).await?;
    let old = state.platform.get_llm_connection(id).await.found()?;
    spec.api_key = merge_secret(spec.api_key, old.api_key);
    state.platform.update_llm_connection(id, &spec).await?;
    Ok(Json(view(&state, id, &IsAdmin(true)).await?))
}

/// Выбрать дефолтную LLM: `llm_id` — одно из подключений (дефолт снимается с
/// остальных — одна дефолтная LLM), `null` — снять выбор. Возвращает дефолтное
/// подключение или null.
pub(super) async fn set_llm_default(
    _: Admin,
    State(state): State<AppState>,
    Json(payload): Json<ChooseLlmRequest>,
) -> Result<Json<Option<LlmConnectionView>>, AppError> {
    let Some(id) = payload.llm_id else {
        state.platform.clear_default_llm().await?;
        return Ok(Json(None));
    };
    state.platform.set_default_llm(id).await.found()?;
    Ok(Json(Some(view(&state, id, &IsAdmin(true)).await?)))
}

/// Выбрать подключение, которое расшифровывает голос; `null` — снять выбор.
pub(super) async fn set_speech_llm(
    _: Admin,
    State(state): State<AppState>,
    Json(payload): Json<ChooseLlmRequest>,
) -> Result<StatusCode, AppError> {
    state
        .platform
        .set_speech_llm(payload.llm_id)
        .await
        .found()?;
    Ok(StatusCode::OK)
}

/// Чем озвучивать ответы: подключение и имя голоса; без подключения — локальный
/// голос, а без обоих — локальный, выбранный раньше.
#[derive(Deserialize)]
pub struct ChooseNarratorRequest {
    pub llm_id: Option<i64>,
    #[serde(default)]
    pub voice: String,
}

/// Выбрать голос для озвучки ответов — подключения или локальный.
pub(super) async fn set_narrator_llm(
    _: Admin,
    State(state): State<AppState>,
    Json(payload): Json<ChooseNarratorRequest>,
) -> Result<StatusCode, AppError> {
    let voice = payload.voice.trim();
    if payload.llm_id.is_some() && voice.is_empty() {
        let reason = "назовите голос: без него сервис не озвучивает";
        return Err(AppError::Text(StatusCode::BAD_REQUEST, reason.into()));
    }
    if payload.llm_id.is_none() && !voice.is_empty() {
        state.platform.set_local_narrator(voice).await?;
        return Ok(StatusCode::OK);
    }
    let choice = payload.llm_id.map(|id| (id, voice));
    state.platform.set_narrator_llm(choice).await.found()?;
    Ok(StatusCode::OK)
}
