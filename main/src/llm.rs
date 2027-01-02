//! # LLM-клиент
//!
//! Один `LlmClient` на все роли; url, ключ, модель, `max_tokens` и температура
//! — из подключения агента или дефолтной LLM. Не задан `max_tokens` — он не
//! отправляется, и длину ответа ограничивает сама модель; температура тогда 0.7.
//! Ответ читается потоком (`stream`): env `AGA_LLM_TIMEOUT_SECS` (300) — сколько
//! LLM может молчать, а не сколько отвечать, иначе длинный ответ не успел бы
//! дойти. Сервер без потока присылает ответ целиком — он читается тоже.
//! Соединения ждём 10 с; 429/500/502/503/504 и сбой соединения повторяются (3
//! попытки, пауза по `Retry-After` или 2/4 с, не больше 30 с), молчание и обрыв
//! посреди ответа — нет. `usage` ответа
//! копится в задаче (`tasks.prompt_tokens`/`completion_tokens`, отдаётся в `GET
//! /trace/:id`) и пишется в трассу записью `llm_usage`. Клиент представляется
//! `User-Agent: aga/<версия>`; на `opencode.ai` уходит ещё `x-opencode-session`
//! (`aga-<чат>-<пользователь агента>`) — без него OpenCode Go отвечает 400.
//! `reasoning_content` ответа возвращается модели в следующих запросах прогона,
//! в чат и трассу не пишется; моделям `deepseek*` сообщения ассистента без него
//! уходят с пустой строкой (иначе 400).

use crate::config::LlmConfig;
use reqwest::Client;
use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use std::time::Duration;
use tokio::time::{timeout, timeout_at, Instant};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Попыток запроса: повторяются 429/5xx и ошибки соединения.
const ATTEMPTS: u32 = 3;
/// Потолок паузы перед повтором (в т.ч. по `Retry-After`).
const MAX_RETRY_WAIT: Duration = Duration::from_secs(30);

/// Как ядро представляется провайдеру LLM. OpenCode Go просит у клиентов свой
/// User-Agent, а не имя HTTP-библиотеки.
const USER_AGENT: &str = concat!("aga/", env!("CARGO_PKG_VERSION"));
/// Заголовок с id разговора: без него OpenCode Go отвечает 400
/// (`MissingSessionID`), по нему же держит кэш промпта.
const OPENCODE_SESSION_HEADER: &str = "x-opencode-session";

/// Адрес OpenCode (Go/Zen)? Только туда уходит `OPENCODE_SESSION_HEADER`.
fn is_opencode(api_url: &str) -> bool {
    reqwest::Url::parse(api_url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h == "opencode.ai"))
        .unwrap_or(false)
}

/// DeepSeek отвечает 400, если в запросе с инструментами у сообщения ассистента
/// нет `reasoning_content`. У сообщений, собранных из чата, рассуждений нет —
/// им достаётся пустая строка (так же делает opencode).
fn with_required_reasoning<'a>(model: &str, messages: &'a [Message]) -> Cow<'a, [Message]> {
    if !model.to_lowercase().contains("deepseek") {
        return Cow::Borrowed(messages);
    }
    let mut messages = messages.to_vec();
    for m in messages.iter_mut().filter(|m| m.role == "assistant") {
        m.reasoning_content.get_or_insert_with(String::new);
    }
    Cow::Owned(messages)
}

/// Сколько LLM может молчать: env `AGA_LLM_TIMEOUT_SECS` (300 по умолчанию).
/// Без предела зависший сервер держал бы прогон агента (и очередь этого агента)
/// бесконечно.
fn max_silence() -> Duration {
    let secs = std::env::var("AGA_LLM_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(300);
    Duration::from_secs(secs)
}

/// Повторяемые ответы: лимиты (429) и временные сбои сервера.
fn retryable(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504)
}

/// Пауза перед попыткой `attempt + 1`: `Retry-After` (сек) или экспонента от
/// `base`, не больше `MAX_RETRY_WAIT`.
fn retry_wait(base: Duration, attempt: u32, retry_after: Option<u64>) -> Duration {
    retry_after
        .map(Duration::from_secs)
        .unwrap_or_else(|| base * 2u32.pow(attempt - 1))
        .min(MAX_RETRY_WAIT)
}

#[derive(Debug, Serialize)]
struct LlmRequest<'a> {
    model: String,
    messages: &'a [Message],
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<i64>,
    stream: bool,
    /// Без `include_usage` поток не сообщает расход токенов.
    stream_options: serde_json::Value,
    /// Описания инструментов (нативный function calling); пусто — поле не
    /// отправляется (текстовый режим).
    #[serde(skip_serializing_if = "<[serde_json::Value]>::is_empty")]
    tools: &'a [serde_json::Value],
}

/// Сообщение диалога в формате OpenAI-compatible API: system/user/assistant
/// (у ассистента — вызовы инструментов) и tool (результат вызова).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    /// Текст сообщения. В ответе ассистента с вызовами инструментов бывает null.
    #[serde(default, deserialize_with = "null_as_empty")]
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// Рассуждения думающей модели (GLM, DeepSeek, Kimi). В чат не идут, но
    /// возвращаются модели вместе с результатами её вызовов: без них часть
    /// провайдеров отвечает 400 или теряет ход мысли. Нет в ответе — нет и в
    /// следующем запросе.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    /// Ответ на вызов инструмента (role = tool): id вызова.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl Message {
    fn with(role: &str, content: &str) -> Self {
        Self {
            role: role.to_string(),
            content: content.to_string(),
            ..Self::default()
        }
    }

    pub fn system(content: &str) -> Self {
        Self::with("system", content)
    }

    pub fn user(content: &str) -> Self {
        Self::with("user", content)
    }

    pub fn assistant(content: &str) -> Self {
        Self::with("assistant", content)
    }

    /// Результат вызова инструмента `call_id`.
    pub fn tool(call_id: &str, content: &str) -> Self {
        Self {
            tool_call_id: Some(call_id.to_string()),
            ..Self::with("tool", content)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default = "function_kind")]
    pub kind: String,
    pub function: FunctionCall,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    /// Аргументы JSON-строкой (как в OpenAI). Часть серверов (Ollama) отдаёт
    /// объект — он приводится к строке.
    #[serde(default, deserialize_with = "arguments_as_string")]
    pub arguments: String,
}

fn function_kind() -> String {
    "function".to_string()
}

fn null_as_empty<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

fn arguments_as_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => s,
        serde_json::Value::Null => "{}".to_string(),
        other => other.to_string(),
    })
}

#[derive(Debug, Deserialize)]
struct LlmResponse {
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Option<Usage>,
}

/// Токены запроса (`usage` ответа OpenAI-compatible API; часть серверов его
/// не отдаёт).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub prompt_tokens: i64,
    #[serde(default)]
    pub completion_tokens: i64,
    #[serde(default)]
    pub total_tokens: i64,
}

/// Ответ модели: сообщение ассистента и расход токенов.
#[derive(Debug, Clone)]
pub struct ChatReply {
    pub message: Message,
    pub usage: Option<Usage>,
    /// Ответ оборван на пределе длины: текст и вызовы в нём могут быть неполными.
    pub cut: bool,
}

/// `finish_reason` ответа, оборванного на пределе длины.
const CUT: &str = "length";

#[derive(Debug, Deserialize)]
struct Choice {
    message: Message,
    #[serde(default)]
    finish_reason: Option<String>,
}

/// Событие потока: очередной кусок ответа.
#[derive(Debug, Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<ChunkChoice>,
    #[serde(default)]
    usage: Option<Usage>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct ChunkChoice {
    #[serde(default)]
    delta: Delta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Delta {
    content: Option<String>,
    reasoning_content: Option<String>,
    tool_calls: Option<Vec<CallDelta>>,
}

/// Кусок вызова инструмента: id и имя приходят в первом, аргументы — частями.
#[derive(Debug, Deserialize)]
struct CallDelta {
    index: Option<i64>,
    id: Option<String>,
    #[serde(default)]
    function: FunctionDelta,
}

#[derive(Debug, Default, Deserialize)]
struct FunctionDelta {
    name: Option<String>,
    arguments: Option<serde_json::Value>,
}

/// Ответ, который собирается из событий потока.
#[derive(Debug, Default)]
struct StreamedReply {
    message: Message,
    /// `index` вызова в потоке — по нему куски находят свой вызов.
    call_indexes: Vec<Option<i64>>,
    finish_reason: Option<String>,
    usage: Option<Usage>,
    /// Пришло `[DONE]`: событий больше не будет.
    done: bool,
}

impl StreamedReply {
    /// Строка потока. true — в ней было событие, а не пустая строка или
    /// комментарий (`: keep-alive`), которыми сервер держит соединение.
    fn read(&mut self, line: &[u8]) -> Result<bool, BoxError> {
        let line = String::from_utf8_lossy(line);
        let data = line.trim().strip_prefix("data:").map_or("", str::trim);
        if data.is_empty() {
            return Ok(false);
        }
        if data == "[DONE]" {
            self.done = true;
            return Ok(true);
        }
        let chunk: Chunk = serde_json::from_str(data)
            .map_err(|e| format!("LLM прислала непонятное событие ({e}): {data}"))?;
        if let Some(error) = chunk.error {
            return Err(format!("LLM API error: {error}").into());
        }
        self.usage = chunk.usage.or(self.usage);
        if let Some(choice) = chunk.choices.into_iter().next() {
            self.finish_reason = choice.finish_reason.or(self.finish_reason.take());
            self.add(choice.delta);
        }
        Ok(true)
    }

    fn add(&mut self, delta: Delta) {
        let message = &mut self.message;
        message.content += &delta.content.unwrap_or_default();
        if let Some(reasoning) = delta.reasoning_content {
            *message.reasoning_content.get_or_insert_with(String::new) += &reasoning;
        }
        for part in delta.tool_calls.unwrap_or_default() {
            let id = part.id.unwrap_or_default();
            let calls = &mut message.tool_calls;
            // Новый id — новый вызов, даже с прежним `index`: часть серверов
            // даёт всем вызовам ответа один.
            let known = (0..calls.len()).rev().find(|&i| {
                self.call_indexes[i] == part.index && (id.is_empty() || calls[i].id == id)
            });
            let i = known.unwrap_or_else(|| {
                self.call_indexes.push(part.index);
                calls.push(ToolCall {
                    id,
                    kind: function_kind(),
                    function: FunctionCall {
                        name: String::new(),
                        arguments: String::new(),
                    },
                });
                calls.len() - 1
            });
            let call = &mut calls[i].function;
            if call.name.is_empty() {
                call.name = part.function.name.unwrap_or_default();
            }
            match part.function.arguments {
                Some(serde_json::Value::String(text)) => call.arguments += &text,
                Some(serde_json::Value::Null) | None => {}
                Some(object) => call.arguments += &object.to_string(),
            }
        }
    }

    fn finish(mut self) -> Result<ChatReply, BoxError> {
        if !self.done && self.finish_reason.is_none() {
            return Err("LLM закрыла соединение посреди ответа".into());
        }
        self.message.role = "assistant".to_string();
        Ok(ChatReply {
            message: self.message,
            usage: self.usage,
            cut: self.finish_reason.as_deref() == Some(CUT),
        })
    }
}

#[derive(Debug, Clone)]
pub struct LlmClient {
    client: Client,
    /// Сколько ждать очередного события ответа (`max_silence`).
    max_silence: Duration,
    /// База экспоненциальной паузы между повторами (тесты её укорачивают).
    retry_base: Duration,
    /// Id разговора для провайдеров, которым он нужен (OpenCode).
    session: String,
}

impl Default for LlmClient {
    fn default() -> Self {
        Self::new()
    }
}

impl LlmClient {
    pub fn new() -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .user_agent(USER_AGENT)
            .build()
            .unwrap_or_default();
        Self {
            client,
            max_silence: max_silence(),
            retry_base: Duration::from_secs(2),
            session: uuid::Uuid::new_v4().to_string(),
        }
    }

    /// Клиент для разговора `session`: id должен быть одним и тем же во всех
    /// запросах разговора. Не задан — случайный на клиента.
    pub fn for_session(mut self, session: &str) -> Self {
        self.session = session.to_string();
        self
    }

    /// Пауза между повторами короче (тесты).
    #[cfg(test)]
    pub fn with_retry_base(mut self, base: Duration) -> Self {
        self.retry_base = base;
        self
    }

    /// Другой предел молчания LLM (тесты).
    #[cfg(test)]
    pub fn with_max_silence(mut self, max_silence: Duration) -> Self {
        self.max_silence = max_silence;
        self
    }

    /// Один запрос chat/completions: диалог `messages` и описания инструментов
    /// `tools` (пусто — без function calling). Возвращает сообщение ассистента
    /// (текст и, в нативном режиме, вызовы инструментов) и расход токенов.
    /// 429/5xx и сбой соединения повторяются (до `ATTEMPTS` раз, с паузой по
    /// `Retry-After` или экспоненте); молчание LLM — нет.
    pub async fn chat(
        &self,
        config: &LlmConfig,
        messages: &[Message],
        tools: &[serde_json::Value],
    ) -> Result<ChatReply, BoxError> {
        // Адрес обязателен: дефолтной LLM из env больше нет — url, ключ и
        // модель живут в подключении (выбранном агентом или дефолтном).
        let api_url = config.api_url.as_deref().ok_or_else(|| {
            "LLM не настроена: у агента нет подключения и дефолтная LLM не выбрана".to_string()
        })?;

        let model = config.model.clone().unwrap_or_default();
        let messages = with_required_reasoning(&model, messages);
        let request = LlmRequest {
            model,
            messages: &messages,
            temperature: config.temperature,
            max_tokens: config.max_tokens,
            stream: true,
            stream_options: serde_json::json!({"include_usage": true}),
            tools,
        };

        let mut attempt = 1;
        let response = loop {
            let mut req = self
                .client
                .post(format!("{api_url}/chat/completions"))
                .json(&request)
                .header("Content-Type", "application/json");
            if let Some(key) = config.api_key.as_ref() {
                req = req.header("Authorization", format!("Bearer {key}"));
            }
            if is_opencode(api_url) {
                req = req.header(OPENCODE_SESSION_HEADER, &self.session);
            }
            let sent = timeout(self.max_silence, req.send()).await;
            match sent.map_err(|_| self.silent())? {
                Ok(resp) if resp.status().is_success() => break resp,
                Ok(resp) => {
                    let status = resp.status();
                    let retry_after = resp
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<u64>().ok());
                    let body = timeout(self.max_silence, resp.text()).await;
                    let body = body.map_err(|_| self.silent())?.unwrap_or_default();
                    if retryable(status) && attempt < ATTEMPTS {
                        tracing::warn!("LLM API {status}, попытка {attempt}/{ATTEMPTS}: {body}");
                        tokio::time::sleep(retry_wait(self.retry_base, attempt, retry_after)).await;
                        attempt += 1;
                        continue;
                    }
                    return Err(format!("LLM API error {status}: {body}").into());
                }
                Err(e) if e.is_connect() && attempt < ATTEMPTS => {
                    tracing::warn!("LLM недоступна, попытка {attempt}/{ATTEMPTS}: {e}");
                    tokio::time::sleep(retry_wait(self.retry_base, attempt, None)).await;
                    attempt += 1;
                }
                Err(e) => return Err(e.into()),
            }
        };

        self.read_reply(response).await
    }

    /// Ответ сервера: поток событий или, если сервер потока не умеет, целиком.
    async fn read_reply(&self, mut response: reqwest::Response) -> Result<ChatReply, BoxError> {
        let streamed = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
        let mut reply = StreamedReply::default();
        let mut unread: Vec<u8> = Vec::new();
        let mut deadline = Instant::now() + self.max_silence;
        while !reply.done {
            let bytes = timeout_at(deadline, response.chunk()).await;
            let Some(bytes) = bytes.map_err(|_| self.silent())?? else {
                break;
            };
            unread.extend_from_slice(&bytes);
            while let Some(end) = unread.iter().position(|b| streamed && *b == b'\n') {
                let line: Vec<u8> = unread.drain(..=end).collect();
                if reply.read(&line)? {
                    deadline = Instant::now() + self.max_silence;
                }
            }
        }
        if streamed {
            // Последняя строка бывает без перевода строки.
            reply.read(&unread)?;
            return reply.finish();
        }
        let whole: LlmResponse = serde_json::from_slice(&unread)?;
        let choice = whole.choices.into_iter().next();
        let choice = choice.ok_or("No response from LLM")?;
        Ok(ChatReply {
            message: choice.message,
            usage: whole.usage,
            cut: choice.finish_reason.as_deref() == Some(CUT),
        })
    }

    fn silent(&self) -> BoxError {
        format!("LLM молчит дольше {} с", self.max_silence.as_secs()).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn llm_config(model: &str, api_url: Option<&str>) -> LlmConfig {
        LlmConfig {
            model: Some(model.to_string()),
            temperature: 0.7,
            api_url: api_url.map(|u| u.to_string()),
            api_key: None,
            native_tools: true,
            max_tokens: None,
        }
    }

    /// Мок LLM-эндпоинта: записывает путь, Authorization и тело запроса,
    /// отвечает фиксированным сообщением `reply`.
    type RecordedCalls = std::sync::Arc<tokio::sync::Mutex<Vec<(String, Option<String>, Value)>>>;
    async fn mock_llm_server(reply: Value) -> (String, RecordedCalls) {
        use std::sync::Arc;
        use tokio::sync::Mutex;
        let recorded: RecordedCalls = Arc::new(Mutex::new(Vec::new()));
        let recorded2 = recorded.clone();
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move |req: axum::extract::Request| {
                let recorded = recorded2.clone();
                let reply = reply.clone();
                async move {
                    let auth = req
                        .headers()
                        .get("authorization")
                        .and_then(|h| h.to_str().ok())
                        .map(|s| s.to_string());
                    let uri = req.uri().path().to_string();
                    let body: Value = axum::body::to_bytes(req.into_body(), usize::MAX)
                        .await
                        .ok()
                        .and_then(|b| serde_json::from_slice(&b).ok())
                        .unwrap_or_default();
                    recorded.lock().await.push((uri, auth, body));
                    axum::Json(json!({ "choices": [{ "message": reply }] }))
                }
            }),
        );
        let url = crate::testing::serve(app).await;
        (format!("{url}/v1"), recorded)
    }

    #[tokio::test]
    async fn chat_uses_config_url_key_and_model() {
        let (api_url, recorded) =
            mock_llm_server(json!({"role": "assistant", "content": "ok"})).await;
        let client = LlmClient::new();
        let mut cfg = llm_config("qwen3:0.6b", Some(&api_url));
        cfg.api_key = Some("conn-key".to_string());
        let resp = client
            .chat(&cfg, &[Message::system("sys"), Message::user("hello")], &[])
            .await
            .unwrap()
            .message;
        assert_eq!(resp.content, "ok");
        let rec = recorded.lock().await;
        assert_eq!(rec.len(), 1);
        // Запрос ушёл на url подключения, с его ключом и его моделью.
        assert_eq!(rec[0].0, "/v1/chat/completions");
        assert_eq!(rec[0].1.as_deref(), Some("Bearer conn-key"));
        assert_eq!(rec[0].2["model"], "qwen3:0.6b");
        // Без инструментов поле tools не отправляется (текстовый режим).
        assert!(rec[0].2.get("tools").is_none());
        // Параметры генерации по умолчанию.
        // Предел не задан — длину ответа ограничивает сама модель.
        assert!(rec[0].2.get("max_tokens").is_none());
    }

    #[tokio::test]
    async fn chat_uses_connection_max_tokens_and_temperature() {
        let (api_url, recorded) =
            mock_llm_server(json!({"role": "assistant", "content": "ok"})).await;
        let mut cfg = llm_config("m", Some(&api_url));
        cfg.max_tokens = Some(8192);
        cfg.temperature = 0.2;
        LlmClient::new()
            .chat(&cfg, &[Message::user("hi")], &[])
            .await
            .unwrap();
        let rec = recorded.lock().await;
        assert_eq!(rec[0].2["max_tokens"], 8192);
        assert!((rec[0].2["temperature"].as_f64().unwrap() - 0.2).abs() < 1e-6);
    }

    /// Мок, который сначала отвечает `failures` раз кодом `status`, потом —
    /// успехом с `usage`. Возвращает адрес и счётчик запросов.
    async fn flaky_llm_server(
        status: u16,
        failures: usize,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move || {
                let counter = counter.clone();
                async move {
                    let n = counter.fetch_add(1, Ordering::SeqCst);
                    if n < failures {
                        return (
                            axum::http::StatusCode::from_u16(status).unwrap(),
                            axum::Json(json!({"error": "busy"})),
                        );
                    }
                    (
                        axum::http::StatusCode::OK,
                        axum::Json(json!({
                            "choices": [{"message": {"role": "assistant", "content": "ok"}}],
                            "usage": {"prompt_tokens": 12, "completion_tokens": 3, "total_tokens": 15}
                        })),
                    )
                }
            }),
        );
        let url = crate::testing::serve(app).await;
        (format!("{url}/v1"), calls)
    }

    #[tokio::test]
    async fn rate_limited_and_server_errors_are_retried() {
        use std::sync::atomic::Ordering;
        for status in [429, 503] {
            let (api_url, calls) = flaky_llm_server(status, 2).await;
            let reply = LlmClient::new()
                .with_retry_base(Duration::from_millis(5))
                .chat(
                    &llm_config("m", Some(&api_url)),
                    &[Message::user("hi")],
                    &[],
                )
                .await
                .unwrap();
            assert_eq!(reply.message.content, "ok");
            assert_eq!(calls.load(Ordering::SeqCst), 3);
            assert_eq!(
                reply.usage,
                Some(Usage {
                    prompt_tokens: 12,
                    completion_tokens: 3,
                    total_tokens: 15
                })
            );
        }
    }

    #[tokio::test]
    async fn retries_are_bounded_and_client_errors_are_not_retried() {
        use std::sync::atomic::Ordering;
        // 503 дольше, чем попыток: ошибка после ATTEMPTS запросов.
        let (api_url, calls) = flaky_llm_server(503, 10).await;
        let err = LlmClient::new()
            .with_retry_base(Duration::from_millis(5))
            .chat(
                &llm_config("m", Some(&api_url)),
                &[Message::user("hi")],
                &[],
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("503"), "{err}");
        assert_eq!(calls.load(Ordering::SeqCst), ATTEMPTS as usize);
        // 400 — ошибка запроса, повтор не поможет.
        let (api_url, calls) = flaky_llm_server(400, 10).await;
        assert!(LlmClient::new()
            .with_retry_base(Duration::from_millis(5))
            .chat(
                &llm_config("m", Some(&api_url)),
                &[Message::user("hi")],
                &[]
            )
            .await
            .is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    /// Мок, который отвечает потоком: куски `parts` с паузой `pause` перед
    /// каждым. Возвращает адрес.
    async fn streaming_llm_server(parts: Vec<String>, pause: Duration) -> String {
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
                let parts = parts.clone();
                async move {
                    assert_eq!(body["stream"], true);
                    assert_eq!(body["stream_options"]["include_usage"], true);
                    let parts = futures_util::stream::unfold(
                        parts.into_iter(),
                        move |mut rest| async move {
                            tokio::time::sleep(pause).await;
                            let part = rest.next()?;
                            Some((Ok::<_, std::io::Error>(part), rest))
                        },
                    );
                    (
                        [("content-type", "text/event-stream; charset=utf-8")],
                        axum::body::Body::from_stream(parts),
                    )
                }
            }),
        );
        format!("{}/v1", crate::testing::serve(app).await)
    }

    fn event(data: Value) -> String {
        format!("data: {data}\n\n")
    }

    fn delta(delta: Value) -> String {
        event(json!({"choices": [{"delta": delta, "finish_reason": null}], "usage": null}))
    }

    fn finish(reason: &str) -> String {
        event(json!({"choices": [{"delta": {}, "finish_reason": reason}]}))
    }

    async fn ask_stream(parts: Vec<String>) -> Result<ChatReply, BoxError> {
        let api_url = streaming_llm_server(parts, Duration::ZERO).await;
        let cfg = llm_config("m", Some(&api_url));
        let client = LlmClient::new();
        client.chat(&cfg, &[Message::user("hi")], &[]).await
    }

    #[tokio::test]
    async fn streamed_reply_is_assembled_from_events() {
        let call = |index: i64, id: &str, name: &str, arguments: &str| {
            json!({"tool_calls": [{"index": index, "id": id, "type": "function",
                "function": {"name": name, "arguments": arguments}}]})
        };
        let more = |index: i64, arguments: &str| json!({"tool_calls": [{"index": index, "function": {"arguments": arguments}}]});
        let whole = [
            ": keep-alive\n\n".to_string(),
            delta(json!({"role": "assistant", "content": null, "reasoning_content": "поду"})),
            delta(json!({"reasoning_content": "мал"})),
            delta(json!({"content": "Смотрю "})),
            delta(json!({"content": "файлы"})),
            delta(call(0, "c1", "shell", "")),
            delta(more(0, "{\"command\":")),
            delta(more(0, "\"ls\"}")),
            // Тот же index, но другой id — другой вызов.
            delta(call(0, "c2", "shell", "{\"command\":\"pwd\"}")),
            delta(call(1, "c3", "stations", "")),
            finish("tool_calls"),
            event(json!({"choices": [],
                "usage": {"prompt_tokens": 12, "completion_tokens": 3, "total_tokens": 15}})),
            "data: [DONE]\n\n".to_string(),
        ]
        .concat();
        // Границы кусков сети не совпадают ни с событиями, ни с буквами.
        let bytes = whole.into_bytes();
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move || {
                let parts: Vec<_> = bytes.chunks(7).map(|c| Ok(c.to_vec())).collect();
                async move {
                    let parts: Vec<Result<Vec<u8>, std::io::Error>> = parts;
                    (
                        [("content-type", "text/event-stream")],
                        axum::body::Body::from_stream(futures_util::stream::iter(parts)),
                    )
                }
            }),
        );
        let api_url = format!("{}/v1", crate::testing::serve(app).await);
        let cfg = llm_config("m", Some(&api_url));
        let reply = LlmClient::new()
            .chat(&cfg, &[Message::user("hi")], &[])
            .await
            .unwrap();
        assert!(!reply.cut);
        assert_eq!(reply.usage.unwrap().total_tokens, 15);
        let message = reply.message;
        assert_eq!(message.role, "assistant");
        assert_eq!(message.content, "Смотрю файлы");
        assert_eq!(message.reasoning_content.as_deref(), Some("подумал"));
        let calls: Vec<_> = message
            .tool_calls
            .iter()
            .map(|c| (&*c.id, &*c.function.name, &*c.function.arguments))
            .collect();
        assert_eq!(
            calls,
            [
                ("c1", "shell", r#"{"command":"ls"}"#),
                ("c2", "shell", r#"{"command":"pwd"}"#),
                ("c3", "stations", ""),
            ]
        );
    }

    #[tokio::test]
    async fn reply_cut_at_the_length_limit_is_marked() {
        let cut = ask_stream(vec![
            delta(json!({"reasoning_content": "думаю"})),
            finish("length"),
            "data: [DONE]".to_string(),
        ]);
        let cut = cut.await.unwrap();
        assert!(cut.cut);
        assert_eq!(cut.message.content, "");

        // То же от сервера, который отвечает не потоком.
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(|| async {
                axum::Json(json!({"choices": [{
                    "message": {"role": "assistant", "content": "нача"},
                    "finish_reason": "length"
                }]}))
            }),
        );
        let api_url = format!("{}/v1", crate::testing::serve(app).await);
        let cfg = llm_config("m", Some(&api_url));
        let whole = LlmClient::new()
            .chat(&cfg, &[Message::user("hi")], &[])
            .await
            .unwrap();
        assert!(whole.cut);
        assert_eq!(whole.message.content, "нача");
    }

    #[tokio::test]
    async fn broken_stream_is_an_error_not_a_short_reply() {
        let half = ask_stream(vec![delta(json!({"content": "нача"}))]).await;
        assert!(half.unwrap_err().to_string().contains("посреди ответа"));
        let failed = vec![
            delta(json!({"content": "нача"})),
            event(json!({"error": {"message": "overloaded"}})),
        ];
        let failed = ask_stream(failed).await;
        assert!(failed.unwrap_err().to_string().contains("overloaded"));
    }

    /// Предел — на молчание, а не на весь ответ: долгий ответ доходит целиком.
    #[tokio::test]
    async fn long_reply_outlives_the_silence_limit() {
        let ask = |parts: Vec<String>, silence: u64| async move {
            let api_url = streaming_llm_server(parts, Duration::from_millis(100)).await;
            let cfg = llm_config("m", Some(&api_url));
            LlmClient::new()
                .with_max_silence(Duration::from_millis(silence))
                .chat(&cfg, &[Message::user("hi")], &[])
                .await
        };
        let mut parts = vec![delta(json!({"content": "а"})); 12];
        parts.push(finish("stop"));
        assert_eq!(
            ask(parts, 1000)
                .await
                .unwrap()
                .message
                .content
                .chars()
                .count(),
            12
        );
        // Комментарии держат соединение, но ответом не считаются.
        let silent = ask(vec![": keep-alive\n\n".to_string(); 30], 500).await;
        assert!(silent.unwrap_err().to_string().contains("LLM молчит"));
    }

    #[test]
    fn retry_wait_follows_retry_after_with_cap() {
        let base = Duration::from_secs(2);
        assert_eq!(retry_wait(base, 1, None), Duration::from_secs(2));
        assert_eq!(retry_wait(base, 2, None), Duration::from_secs(4));
        assert_eq!(retry_wait(base, 1, Some(7)), Duration::from_secs(7));
        assert_eq!(retry_wait(base, 1, Some(3600)), MAX_RETRY_WAIT);
    }

    #[tokio::test]
    async fn chat_sends_tools_and_parses_tool_calls() {
        // Ollama отдаёт arguments объектом, OpenAI — строкой: оба читаются строкой.
        let (api_url, recorded) = mock_llm_server(json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [
                {"id": "c1", "type": "function",
                 "function": {"name": "shell", "arguments": "{\"command\":\"ls\"}"}},
                {"id": "c2", "type": "function",
                 "function": {"name": "shell", "arguments": {"command": "pwd"}}}
            ]
        }))
        .await;
        let client = LlmClient::new();
        let cfg = llm_config("m", Some(&api_url));
        let tools = vec![json!({"type": "function", "function": {"name": "shell"}})];
        let resp = client
            .chat(&cfg, &[Message::user("hi")], &tools)
            .await
            .unwrap()
            .message;
        assert_eq!(resp.content, "");
        assert_eq!(resp.tool_calls.len(), 2);
        assert_eq!(resp.tool_calls[0].function.arguments, r#"{"command":"ls"}"#);
        let args: Value = serde_json::from_str(&resp.tool_calls[1].function.arguments).unwrap();
        assert_eq!(args["command"], "pwd");
        let rec = recorded.lock().await;
        assert_eq!(rec[0].2["tools"][0]["function"]["name"], "shell");
    }

    #[test]
    fn tool_result_message_serializes_with_call_id() {
        let v = serde_json::to_value(Message::tool("c1", "out")).unwrap();
        assert_eq!(v["role"], "tool");
        assert_eq!(v["tool_call_id"], "c1");
        assert_eq!(v["content"], "out");
        assert!(v.get("tool_calls").is_none());
    }

    #[test]
    fn session_header_is_only_for_opencode() {
        assert!(is_opencode("https://opencode.ai/inference/go/openai/v1"));
        assert!(!is_opencode("http://ollama:11434/v1"));
        assert!(!is_opencode("https://opencode.ai.example.com/v1"));
        assert!(!is_opencode("не адрес"));
    }

    #[tokio::test]
    async fn reasoning_is_returned_to_the_model_as_received() {
        let (api_url, recorded) = mock_llm_server(json!({
            "role": "assistant",
            "content": null,
            "reasoning_content": "сначала посмотрю файлы",
            "tool_calls": [{"id": "c1", "type": "function",
                "function": {"name": "shell", "arguments": "{}"}}]
        }))
        .await;
        let client = LlmClient::new();
        let cfg = llm_config("m", Some(&api_url));
        let reply = client
            .chat(&cfg, &[Message::user("hi")], &[])
            .await
            .unwrap()
            .message;
        client
            .chat(
                &cfg,
                &[Message::user("hi"), reply, Message::tool("c1", "a.rs")],
                &[],
            )
            .await
            .unwrap();
        let rec = recorded.lock().await;
        let sent = &rec[1].2["messages"];
        assert_eq!(sent[1]["reasoning_content"], "сначала посмотрю файлы");
        // У остальных сообщений поля нет — чужие провайдеры его не видят.
        assert!(sent[0].get("reasoning_content").is_none());
        assert!(sent[2].get("reasoning_content").is_none());
    }

    #[test]
    fn deepseek_history_without_reasoning_gets_empty_one() {
        let history = [
            Message::user("hi"),
            Message::assistant("из чата"),
            Message {
                reasoning_content: Some("думал".into()),
                ..Message::assistant("из прогона")
            },
        ];
        let sent = with_required_reasoning("deepseek-v4.1-flash", &history);
        assert_eq!(sent[0].reasoning_content, None);
        assert_eq!(sent[1].reasoning_content.as_deref(), Some(""));
        assert_eq!(sent[2].reasoning_content.as_deref(), Some("думал"));
        // Остальным моделям история уходит как есть.
        assert_eq!(*with_required_reasoning("glm-5.3", &history), history);
    }

    #[tokio::test]
    async fn chat_without_configured_llm_fails() {
        let client = LlmClient::new();
        let cfg = llm_config("qwen3:0.6b", None);
        let err = client
            .chat(&cfg, &[Message::user("hello")], &[])
            .await
            .unwrap_err();
        assert!(err.to_string().contains("LLM не настроена"));
    }
}
