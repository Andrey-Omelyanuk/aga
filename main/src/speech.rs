//! Распознавание речи: сервис с OpenAI-совместимым `/audio/transcriptions`.
//!
//! Сервисов два: подключение, которое админ выбрал на странице «LLM»
//! (`platform/llm.rs`, `speech_llm`), и локальный — Whisper кластера
//! (`make speech-up`), адрес и модель в env `AGA_SPEECH_URL` и
//! `AGA_SPEECH_MODEL`. Выбранное подключение важнее; локальный работает, пока
//! оно не выбрано. Отказ подключения на локальный не переключает: админ
//! выбрал сервис сам и должен увидеть, что тот не работает.

use crate::platform::LlmConnection;
use reqwest::{multipart, Client};
use serde::Deserialize;
use std::time::Duration;

/// Сколько ждать расшифровку: длинная запись на CPU считается минутами. Столько
/// же ждёт ingress стенда (`70-ingress.yaml`).
const TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq)]
pub struct SpeechService {
    /// База API вместе с `/v1`.
    pub url: String,
    pub key: Option<String>,
    pub model: String,
}

#[derive(Debug, thiserror::Error)]
pub enum SpeechError {
    #[error("сервис недоступен: {0}")]
    Unreachable(reqwest::Error),
    #[error("{0}")]
    Failed(#[from] reqwest::Error),
    #[error("{0}: {1}")]
    Refused(reqwest::StatusCode, String),
}

#[derive(Deserialize)]
struct Transcription {
    text: String,
}

impl From<LlmConnection> for SpeechService {
    fn from(llm: LlmConnection) -> Self {
        Self {
            url: llm.api_url,
            key: llm.api_key,
            model: llm.model_name,
        }
    }
}

impl SpeechService {
    /// Локальный сервис. Не заданы адрес или модель — его нет (`make run`).
    pub fn local_from_env() -> Option<Self> {
        let env = |name| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        Some(Self {
            url: env("AGA_SPEECH_URL")?.trim_end_matches('/').to_string(),
            key: None,
            model: env("AGA_SPEECH_MODEL")?,
        })
    }

    /// Расшифровать запись голоса `name`; тишина — пустая строка. Сбой не
    /// повторяется: человек ждёт у поля ввода и повторит сам.
    pub async fn transcribe(&self, name: &str, audio: Vec<u8>) -> Result<String, SpeechError> {
        // Формат сервис узнаёт по расширению, и `.weba` среди известных нет.
        let name = match name.strip_suffix(".weba") {
            Some(stem) => format!("{stem}.webm"),
            None => name.to_string(),
        };
        let form = multipart::Form::new()
            .text("model", self.model.clone())
            .part("file", multipart::Part::bytes(audio).file_name(name));
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(TIMEOUT)
            .build()?;
        let mut req = client
            .post(format!("{}/audio/transcriptions", self.url))
            .multipart(form);
        if let Some(key) = &self.key {
            req = req.bearer_auth(key);
        }
        let response = req.send().await.map_err(|e| match e.is_connect() {
            true => SpeechError::Unreachable(e),
            false => SpeechError::Failed(e),
        })?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(SpeechError::Refused(status, body));
        }
        let transcription: Transcription = response.json().await?;
        Ok(transcription.text.trim().to_string())
    }
}
