//! Запись ответа дежурного для тех, кто спросил его из режима «Общение»
//! (`chat/talk.rs`).
//!
//! `GET /messages/:id/voice` — MP3. Озвучивается ответ при первом запросе, а не
//! вместе с ним: текст в чате записи не ждёт, и не прозвучавшее никому не стоит
//! денег. Готовая запись лежит в хранилище, дальше отдаётся она, даже если голос
//! сменили. Не слушателю — 404, как будто записи нет.

use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use bytes::Bytes;

use super::chat::visible_chat;
use super::files::put_blob;
use super::{AppError, AppState, Found, User};
use crate::narration::{readable, Narrator};
use crate::speech::SpeechError;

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
    Ok(([(header::CONTENT_TYPE, "audio/mpeg")], sound).into_response())
}

async fn narrate(state: &AppState, answer: &str) -> Result<Bytes, AppError> {
    let text = readable(answer);
    if text.is_empty() {
        let reason = "вслух читать нечего: в ответе только код или ссылка";
        return Err(AppError::Text(
            StatusCode::UNPROCESSABLE_ENTITY,
            reason.into(),
        ));
    }
    let chosen = state.platform.narrator_llm().await?.map(Narrator::from);
    let is_local = chosen.is_none();
    let narrator = chosen.or_else(|| state.local_narrator.clone());
    let narrator = narrator.ok_or_else(|| {
        let reason = "озвучка не настроена: админ выбирает её на странице «LLM»";
        AppError::Text(StatusCode::CONFLICT, reason.into())
    })?;
    let sound = narrator.narrate(&text).await;
    sound.map_err(|e| failure(&narrator, is_local, e))
}

/// Причина отказа. Ответ сервиса — только в лог: в нём бывает часть ключа.
fn failure(narrator: &Narrator, is_local: bool, e: SpeechError) -> AppError {
    tracing::error!("озвучка ({}): {e}", narrator.service.url);
    let (code, reason) = match e {
        // 404 — сервис есть, а голоса на его томе нет: он появился позже распознавания.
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
