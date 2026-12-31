//! Запись ответа дежурного для тех, кто спросил его из режима «Общение»
//! (`chat/talk.rs`).
//!
//! `GET /messages/:id/voice` — MP3. Озвучивается ответ при первом запросе, а не
//! вместе с ним: текст в чате записи не ждёт, и не прозвучавшее никому не стоит
//! денег. Готовая запись лежит в хранилище, дальше отдаётся она, даже если голос
//! сменили. Не слушателю — 404, как будто записи нет.
//!
//! Голос выбирают на слух (страница «LLM», только админ): `GET
//! /settings/narrator-voices?llm_id=` — голоса подключения или, без `llm_id`,
//! локальные; `POST /settings/narrator-preview` — прочитать текст пробы любым из них.
//! Проба нигде не хранится. Выбор — `POST /settings/llm-narrator` (`llm.rs`).

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};

use super::chat::visible_chat;
use super::files::put_blob;
use super::llm::ChooseLlmRequest;
use super::{Admin, AppError, AppState, Found, User};
use crate::narration::{openai_voices, readable, voices, Narrator, Voice};
use crate::speech::SpeechError;

/// Длина текста пробы, букв: это пара фраз, а у платного сервиса каждая стоит денег.
const PREVIEW_CHARS: usize = 500;

pub(super) async fn message_voice(
    User(user_id): User,
    Path(message_id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Response, AppError> {
    let message = state.chat_store.get_message(message_id).await.found()?;
    visible_chat(&state, message.chat_id, user_id).await?;
    if !message.heard_by.contains(&user_id) {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let key = state.chat_store.voice_key(&message).await.found()?;
    let ready = state.files.get(&key, None).await;
    let ready = ready.map_err(|e| AppError::internal(format!("хранилище файлов: {e}")))?;
    let sound = match ready {
        Some(bytes) => Body::from_stream(bytes),
        None => {
            let sound = narrate(&state, &message.body).await?;
            put_blob(&state, &key, sound.clone()).await?;
            Body::from(sound)
        }
    };
    Ok(mp3(sound))
}

fn mp3(sound: impl IntoResponse) -> Response {
    ([(header::CONTENT_TYPE, "audio/mpeg")], sound).into_response()
}

/// Озвучить ответ тем, что выбрал админ, а пока не выбрал — локальным голосом.
async fn narrate(state: &AppState, answer: &str) -> Result<Bytes, AppError> {
    match state.platform.narrator_llm().await? {
        Some(chosen) => read_aloud(&chosen.into(), false, answer).await,
        None => read_aloud(&local(state).await?, true, answer).await,
    }
}

/// Локальный голос: выбранный админом или голос стенда.
async fn local(state: &AppState) -> Result<Narrator, AppError> {
    let mut narrator = state.local_narrator.clone().ok_or_else(|| {
        let reason = "озвучка не настроена: админ выбирает её на странице «LLM»";
        AppError::Text(StatusCode::CONFLICT, reason.into())
    })?;
    if let Some(voice) = state.platform.local_narrator().await? {
        narrator.voice = voice;
    }
    Ok(narrator)
}

async fn read_aloud(narrator: &Narrator, is_local: bool, text: &str) -> Result<Bytes, AppError> {
    let text = readable(text);
    if text.is_empty() {
        let reason = "вслух читать нечего: в тексте только код или ссылка";
        return Err(AppError::Text(
            StatusCode::UNPROCESSABLE_ENTITY,
            reason.into(),
        ));
    }
    let sound = narrator.narrate(&text).await;
    sound.map_err(|e| failure(narrator, is_local, e))
}

#[derive(Serialize)]
pub struct NarratorVoices {
    voices: Vec<Voice>,
    /// Голос, который озвучивает ответы сейчас, если он этого сервиса.
    chosen: Option<String>,
}

pub(super) async fn narrator_voices(
    _: Admin,
    Query(of): Query<ChooseLlmRequest>,
    State(state): State<AppState>,
) -> Result<Json<NarratorVoices>, AppError> {
    let answer = match of.llm_id {
        Some(id) => {
            let llm = state.platform.get_llm_connection(id).await.found()?;
            let chosen = llm.narrator_voice.clone();
            let named = voices(&llm.into()).await.unwrap_or_else(|e| {
                tracing::info!("подключение {id} не назвало голоса: {e}");
                openai_voices()
            });
            NarratorVoices {
                voices: named,
                chosen,
            }
        }
        None => {
            let narrator = local(&state).await?;
            let named = voices(&narrator.service).await;
            let is_used = state.platform.narrator_llm().await?.is_none();
            NarratorVoices {
                voices: named.map_err(|e| failure(&narrator, true, e))?,
                chosen: is_used.then_some(narrator.voice),
            }
        }
    };
    Ok(Json(answer))
}

/// Проба голоса: без подключения — локального.
#[derive(Deserialize)]
pub struct PreviewRequest {
    pub llm_id: Option<i64>,
    pub voice: String,
    pub text: String,
}

pub(super) async fn narrator_preview(
    _: Admin,
    State(state): State<AppState>,
    Json(asked): Json<PreviewRequest>,
) -> Result<Response, AppError> {
    if asked.text.chars().count() > PREVIEW_CHARS {
        let reason = format!("текст пробы — до {PREVIEW_CHARS} букв");
        return Err(AppError::Text(StatusCode::BAD_REQUEST, reason));
    }
    let service = match asked.llm_id {
        Some(id) => state.platform.get_llm_connection(id).await.found()?.into(),
        None => local(&state).await?.service,
    };
    let voice = asked.voice.trim().to_string();
    let narrator = Narrator { service, voice };
    let sound = read_aloud(&narrator, asked.llm_id.is_none(), &asked.text).await?;
    Ok(mp3(sound))
}

/// Причина отказа. Ответ сервиса — только в лог: в нём бывает часть ключа.
fn failure(narrator: &Narrator, is_local: bool, e: SpeechError) -> AppError {
    tracing::error!("озвучка ({}): {e}", narrator.service.url);
    let (code, reason) = match e {
        // 404 — служба есть, а такого голоса в ней нет: она старше ядра.
        SpeechError::Unreachable(_) | SpeechError::Refused(reqwest::StatusCode::NOT_FOUND, _)
            if is_local =>
        {
            (
                StatusCode::CONFLICT,
                "локальный голос не запущен: админ запускает его (`make speech-up`) или \
             выбирает сервис на странице «LLM»",
            )
        }
        _ => (
            StatusCode::BAD_GATEWAY,
            "сервис озвучки не ответил или отказал: причину админ видит в логе ядра",
        ),
    };
    AppError::Text(code, reason.into())
}
