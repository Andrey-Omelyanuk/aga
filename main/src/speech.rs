//! Распознавание речи: сервис с OpenAI-совместимым `/audio/transcriptions`.
//!
//! Сервисов два: подключение, которое админ выбрал на странице «LLM»
//! (`platform/llm.rs`, `speech_llm`), и локальный — Whisper кластера
//! (`make speech-up`), адрес и модель в env `AGA_SPEECH_URL` и
//! `AGA_SPEECH_MODEL`. Выбранное подключение важнее; локальный работает, пока
//! оно не выбрано. Отказ подключения на локальный не переключает: админ
//! выбрал сервис сам и должен увидеть, что тот не работает.
//!
//! Обратное — текст в голос — делает такой же сервис (`narration.rs`).

use crate::platform::LlmConnection;
use reqwest::{multipart, Client, Method, RequestBuilder};
use serde::Deserialize;
use std::time::Duration;

/// Сколько ждать сервис: длинная запись на CPU считается минутами. Столько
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
    #[error("в ответе нет времени слов и фраз")]
    Untimed,
    #[error("в ответе нет звука")]
    Silent,
}

#[derive(Deserialize)]
struct Transcription {
    text: String,
}

/// Слово (у сервиса без времени слов — фраза) и его секунды от начала записи.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Spoken {
    pub start: f64,
    pub end: f64,
    #[serde(alias = "word")]
    pub text: String,
}

/// Ответ `verbose_json`: чего сервис не умеет, того поля нет или там `null`.
#[derive(Deserialize)]
struct TimedTranscription {
    #[serde(default)]
    text: String,
    words: Option<Vec<Spoken>>,
    segments: Option<Vec<Spoken>>,
}

impl TimedTranscription {
    fn spoken(self) -> Result<Vec<Spoken>, SpeechError> {
        let words = join_word_parts(self.words.unwrap_or_default());
        let spoken = match words.is_empty() {
            true => self.segments.unwrap_or_default(),
            false => words,
        };
        if spoken.is_empty() && !self.text.trim().is_empty() {
            return Err(SpeechError::Untimed);
        }
        let trimmed = spoken.into_iter().map(|s| Spoken {
            // Слово на строку: перевода строки внутри быть не должно.
            text: s.text.split_whitespace().collect::<Vec<_>>().join(" "),
            ..s
        });
        Ok(trimmed.filter(|s| !s.text.is_empty()).collect())
    }
}

/// Whisper отдаёт «кофе-тренер» частями: « кофе», «-тренер» — новое слово
/// начинается с пробела. OpenAI пробелов не ставит вовсе: там часть — уже слово.
fn join_word_parts(parts: Vec<Spoken>) -> Vec<Spoken> {
    let spaced = parts.iter().any(|p| p.text.starts_with(' '));
    let mut words: Vec<Spoken> = Vec::new();
    for part in parts {
        match words.last_mut() {
            Some(word) if spaced && !part.text.starts_with(' ') => {
                word.text += &part.text;
                word.end = part.end;
            }
            _ => words.push(part),
        }
    }
    words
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

/// Непустая переменная окружения.
pub(crate) fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

impl SpeechService {
    /// Локальный сервис. Не заданы адрес или модель — его нет (`make run`).
    pub fn local_from_env() -> Option<Self> {
        Self::from_env("AGA_SPEECH_URL", "AGA_SPEECH_MODEL")
    }

    pub(crate) fn from_env(url: &str, model: &str) -> Option<Self> {
        Some(Self {
            url: env(url)?.trim_end_matches('/').to_string(),
            key: None,
            model: env(model)?,
        })
    }

    /// Расшифровать запись голоса `name`; тишина — пустая строка. `hint` — слова,
    /// которые в ней могли сказать (`spoken::hint`). Сбой не повторяется: человек
    /// ждёт у поля ввода и повторит сам.
    pub async fn transcribe(
        &self,
        name: &str,
        audio: Vec<u8>,
        hint: &str,
    ) -> Result<String, SpeechError> {
        let form = multipart::Form::new().text("prompt", hint.to_string());
        let answer = self.ask(name, audio, form).await?;
        let transcription: Transcription = answer.json().await?;
        Ok(transcription.text.trim().to_string())
    }

    /// Расшифровать запись `name` со временем каждого слова; сервис его не
    /// отдаёт — со временем фраз. Тишина — пустой список.
    pub async fn transcribe_timed(
        &self,
        name: &str,
        audio: Vec<u8>,
    ) -> Result<Vec<Spoken>, SpeechError> {
        let form = multipart::Form::new()
            .text("response_format", "verbose_json")
            .text("timestamp_granularities[]", "word")
            .text("timestamp_granularities[]", "segment");
        let answer = self.ask(name, audio, form).await?;
        answer.json::<TimedTranscription>().await?.spoken()
    }

    async fn ask(
        &self,
        name: &str,
        audio: Vec<u8>,
        form: multipart::Form,
    ) -> Result<reqwest::Response, SpeechError> {
        // Формат сервис узнаёт по расширению, и `.weba` среди известных нет.
        let name = match name.strip_suffix(".weba") {
            Some(stem) => format!("{stem}.webm"),
            None => name.to_string(),
        };
        let form = form
            .text("model", self.model.clone())
            .part("file", multipart::Part::bytes(audio).file_name(name));
        self.call(Method::POST, "audio/transcriptions", |req| {
            req.multipart(form)
        })
        .await
    }

    /// Вызвать `path` сервиса; отказ — ошибка с телом ответа.
    pub(crate) async fn call(
        &self,
        method: Method,
        path: &str,
        fill: impl FnOnce(RequestBuilder) -> RequestBuilder,
    ) -> Result<reqwest::Response, SpeechError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(TIMEOUT)
            .build()?;
        let mut req = fill(client.request(method, format!("{}/{path}", self.url)));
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
        Ok(response)
    }
}
