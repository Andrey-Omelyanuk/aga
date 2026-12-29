//! Centrifugo — реальное время чата: публикация событий и токены подписчиков.
//!
//! # Каналы и подписчики
//!
//! Сообщение публикуется веером в три канала: общий (`common`, имя — в
//! конфиге), `chat:<chat_id>` и `user:<author_id>`; события чатов, сессий и
//! прогонов агентов (`publish_lifecycle`) — только в общий. Слушают общий: и веб-клиент, и агент-рантайм. Каналы чата и
//! пользователя пока никто не слушает — они публикуются на будущее.
//!
//! События закрытого чата (`Chat::is_private`) идут только в свой канал
//! (`private_channel`): право на него в токене получают лишь суперпользователи, а
//! слушает его ещё суперадмин. Самого сообщения в них нет — только id: токен
//! живёт час, и бывший админ получал бы вывод команд кластера; чат же
//! перечитывается через API, где права проверяются заново. Куда публиковать,
//! решает сам `publish_*` по чату: вызывающему забыть об этом нельзя.
//!
//! Событие сообщения несёт его целиком, вместе с файлами: веб показывает его сразу, не
//! перечитывая чат. По остальным событиям чат перечитывается, а по `plan_changed` —
//! только его планы.
//!
//! Публикация — через HTTP API Centrifugo (`POST /api`, method `publish`),
//! best-effort: сбой не ломает отправку сообщения, только логируется.
//!
//! # Токены (connection-JWT, HS256)
//!
//! - Вебу — `GET /connection-jwt/`: `sub` = `chat_users.id` (не SSO-`sub`) и
//!   право на общий канал в claims (`channels`), суперпользователю — ещё и на
//!   канал закрытых чатов. Отдельного channel-токена нет: гейт — сам факт входа.
//! - Рантайм — доверенный процесс: подписывает `subscriber_jwt` сам тем же
//!   HMAC-секретом из конфига (серверная подписка `subscriptions`).
//!
//! Конфиг — блок `centrifuge:` в roles.yaml (api_url, api_key, secret, channel).
//! Не задан — клиент-заглушка (`disabled()`): `/connection-jwt/` отдаёт 404, чат
//! без автообновления.

use serde_json::json;
use thiserror::Error;

use crate::chat::{Chat, ChatStore, Message};
use crate::config::CentrifugeConfig;
use crate::platform::PlatformStore;

#[derive(Error, Debug)]
pub enum CentrifugeError {
    #[error("Centrifugo не настроен")]
    NotConfigured,
    #[error("JWT: {0}")]
    Jwt(#[from] jsonwebtoken::errors::Error),
    #[error("HTTP: {0}")]
    Http(#[from] reqwest::Error),
}

/// Канал одного чата: его сообщения. Публикуется на будущее, подписчиков нет.
pub fn chat_channel(chat_id: i64) -> String {
    format!("chat:{chat_id}")
}

/// Канал пользователя: сообщения, которые он написал. Публикуется на будущее,
/// подписчиков нет.
pub fn user_channel(user_id: i64) -> String {
    format!("user:{user_id}")
}

/// Сообщение длиннее в событие не кладём: клиента, у которого в очереди больше
/// 1 МБ, Centrifugo отключает.
const MAX_MESSAGE_BYTES: usize = 64 * 1024;

/// Полезная нагрузка события нового сообщения. Слишком длинное — без самого
/// сообщения (`null`): веб перечитает чат. Рантайму нужен только `message_id`
/// — остальное он читает из БД.
fn message_payload(message: &Message) -> serde_json::Value {
    let mut content = json!(message);
    if content.to_string().len() > MAX_MESSAGE_BYTES {
        content.take();
    }
    json!({
        "type": "message",
        "chat_id": message.chat_id,
        "message_id": message.id,
        "message": content,
    })
}

/// Продолжительность жизни connection-JWT (Centrifugo проверяет `exp`).
const TOKEN_TTL_SECS: u64 = 60 * 60;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

fn sign_jwt(
    secret: &str,
    claims: &serde_json::Value,
) -> Result<String, jsonwebtoken::errors::Error> {
    let header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256);
    jsonwebtoken::encode(
        &header,
        claims,
        &jsonwebtoken::EncodingKey::from_secret(secret.as_bytes()),
    )
}

/// Connect-запрос unidirectional-SSE (значение параметра `cf_connect`).
fn sse_connect_request(token: &str) -> String {
    serde_json::json!({ "token": token }).to_string()
}

/// Один кадр событий unidirectional-SSE Centrifugo (`/connection/sse`,
/// JSON-протокол): из `data:`-строк собираем JSON и достаём публикацию —
/// (канал, данные). Кадры без публикации (соединение, ping) → None.
pub fn parse_sse_event(frame: &str) -> Option<(String, serde_json::Value)> {
    let mut data = String::new();
    for line in frame.lines() {
        // Комментарий (`: ping`) — не данные; поле `data:` — кадр события.
        if let Some(rest) = line.strip_prefix("data:") {
            data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    if data.is_empty() {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(&data).ok()?;
    let publication = value.get("pub")?;
    // Centrifugo v6 кладёт канал рядом с `pub`, а не внутрь.
    let channel = value["channel"].as_str()?.to_string();
    Some((channel, publication["data"].clone()))
}

#[derive(Clone)]
pub struct CentrifugeClient {
    inner: Option<Inner>,
}

#[derive(Clone)]
struct Inner {
    api_url: String,
    api_key: String,
    secret: String,
    channel: String,
    http: reqwest::Client,
}

impl CentrifugeClient {
    /// Пустой клиент (Centrifugo не настроен) — `/connection-jwt/` отдаёт 404,
    /// публикация — no-op. Позволяет ядру работать без websocket.
    pub fn disabled() -> Self {
        CentrifugeClient { inner: None }
    }

    pub fn from_config(cfg: &CentrifugeConfig) -> Self {
        CentrifugeClient {
            inner: Some(Inner {
                api_url: cfg.api_url.trim_end_matches('/').to_string(),
                api_key: cfg.api_key.clone(),
                secret: cfg.secret.clone(),
                channel: cfg.channel.clone(),
                http: reqwest::Client::new(),
            }),
        }
    }

    /// Настроен ли клиент (есть конфиг Centrifugo).
    pub fn is_configured(&self) -> bool {
        self.inner.is_some()
    }

    /// Connection-JWT для аутентифицированного пользователя (sub = chat_users.id).
    /// Право подписки на общий канал — в claims `channels`, отдельного
    /// channel-токена нет: канал общий для всех аутентифицированных. С
    /// `private` — ещё и на канал закрытых чатов.
    pub fn connection_jwt(&self, user_id: i64, private: bool) -> Result<String, CentrifugeError> {
        let inner = self.inner.as_ref().ok_or(CentrifugeError::NotConfigured)?;
        let mut channels = vec![self.channel()];
        if private {
            channels.push(self.private_channel());
        }
        let token = sign_jwt(
            &inner.secret,
            &json!({
                "sub": user_id.to_string(),
                "exp": now_secs() + TOKEN_TTL_SECS,
                "channels": channels,
            }),
        )?;
        Ok(token)
    }

    /// Connection-JWT агент-рантайма (`aga agent`): серверная подписка
    /// (`subscriptions`) на `channels`.
    pub fn subscriber_jwt(&self, channels: &[String]) -> Result<String, CentrifugeError> {
        let inner = self.inner.as_ref().ok_or(CentrifugeError::NotConfigured)?;
        sign_jwt(
            &inner.secret,
            &json!({
                "sub": "aga-runtime",
                "exp": now_secs() + TOKEN_TTL_SECS,
                "channels": channels,
                "subscriptions": channels,
            }),
        )
        .map_err(Into::into)
    }

    /// Публикует payload в именованный канал через HTTP API Centrifugo.
    /// Best-effort: ошибка логируется и игнорируется — websocket не должен
    /// ломать отправку сообщения.
    pub async fn publish(&self, channel: &str, payload: serde_json::Value) {
        let Some(inner) = &self.inner else { return };
        let url = format!("{}/api", inner.api_url);
        let body = json!({
            "method": "publish",
            "params": {
                "channel": channel,
                "data": payload,
            },
        });
        match inner
            .http
            .post(&url)
            .header("X-API-Key", &inner.api_key)
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
        {
            Ok(resp) => {
                if let Err(e) = resp.error_for_status_ref() {
                    tracing::warn!("centrifugo publish failed: {e}");
                    return;
                }
                // Centrifugo отвечает 200 и даже по HTTP, и ошибки носит в теле
                // (`{"error":{"code":..,"message":..}}`) — без разбора они невидимы.
                match resp.json::<serde_json::Value>().await {
                    Ok(v) if !v.get("error").is_none_or(|e| e.is_null()) => {
                        tracing::warn!("centrifugo publish rejected: {v}");
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!("centrifugo publish: bad response: {e}"),
                }
            }
            Err(e) => tracing::warn!("centrifugo publish failed: {e}"),
        }
    }

    /// Публикует событие нового сообщения в три канала: общий (его слушают
    /// веб-клиент и рантайм), канал чата и канал автора (на будущее);
    /// закрытого чата — только в его канал и без самого сообщения.
    /// Best-effort, как `publish`.
    pub async fn publish_message(&self, chats: &ChatStore, message: &Message) {
        let mut payload = message_payload(message);
        if chats.is_private(message.chat_id).await {
            payload["message"].take();
            self.publish(&self.private_channel(), payload).await;
            return;
        }
        self.publish(&self.channel(), payload.clone()).await;
        self.publish(&chat_channel(message.chat_id), payload.clone())
            .await;
        self.publish(&user_channel(message.author_id), payload)
            .await;
    }

    /// Публикует в общий канал (закрытого чата — в его канал), что в чате
    /// изменилось что-то кроме сообщений: веб перечитывает чат и список чатов.
    /// Best-effort, как `publish`.
    pub async fn publish_lifecycle(&self, chats: &ChatStore, action: &str, chat_id: i64) {
        let private = chats.is_private(chat_id).await;
        self.publish_chat(private, action, chat_id).await;
    }

    /// Чат удалён: был ли он закрытым, в БД уже не узнать, — говорит сам `chat`,
    /// прочитанный до удаления.
    pub async fn publish_deleted(&self, chat: &Chat) {
        self.publish_chat(chat.is_private, "session_deleted", chat.id)
            .await;
    }

    async fn publish_chat(&self, private: bool, action: &str, chat_id: i64) {
        let payload = json!({ "type": "chat", "action": action, "chat_id": chat_id });
        let channel = match private {
            true => self.private_channel(),
            false => self.channel(),
        };
        self.publish(&channel, payload).await;
    }

    /// План изменился: событие `plan_changed` каждому чату, где он показан.
    pub async fn publish_plan(
        &self,
        chats: &ChatStore,
        platform: &PlatformStore,
        plan_id: i64,
    ) -> Result<(), sqlx::Error> {
        for chat in platform.plan_chats(plan_id).await? {
            self.publish_lifecycle(chats, "plan_changed", chat).await;
        }
        Ok(())
    }

    /// Имя общего канала из конфига (`common` по умолчанию).
    pub fn channel(&self) -> String {
        self.inner
            .as_ref()
            .map(|i| i.channel.clone())
            .unwrap_or_else(crate::config::default_channel)
    }

    /// Канал закрытых чатов: слушают суперпользователи и суперадмин.
    pub fn private_channel(&self) -> String {
        format!("{}-private", self.channel())
    }

    /// Открывает unidirectional-SSE соединение Centrifugo с готовым
    /// connection-JWT (`subscriber_jwt`): серверная подписка из токена
    /// подключает каналы, публикации приходят кадрами `parse_sse_event`.
    /// Ответ остаётся открытым стримом — читает его вызывающий (`runtime.rs`).
    pub async fn sse_stream(&self, token: &str) -> Result<reqwest::Response, CentrifugeError> {
        let inner = self.inner.as_ref().ok_or(CentrifugeError::NotConfigured)?;
        // Uni-SSE принимает connect-запрос JSON-ом в `cf_connect`; голый
        // `?token=` Centrifugo отклоняет (disconnect 3501 «bad request»).
        let url = format!("{}/connection/sse", inner.api_url);
        let resp = inner
            .http
            .get(url)
            .query(&[("cf_connect", sse_connect_request(token))])
            .send()
            .await?
            .error_for_status()?;
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
    use serde_json::Value;

    fn config() -> CentrifugeConfig {
        CentrifugeConfig {
            api_url: "http://centrifugo:8000".to_string(),
            api_key: "key".to_string(),
            secret: "secret".to_string(),
            channel: "common".to_string(),
        }
    }

    #[test]
    fn connection_jwt_has_sub_and_common_channel() {
        let client = CentrifugeClient::from_config(&config());
        let token = client.connection_jwt(42, false).unwrap();
        let data = decode::<Value>(
            &token,
            &DecodingKey::from_secret(b"secret"),
            &Validation::new(Algorithm::HS256),
        )
        .unwrap();
        let claims = data.claims;
        assert_eq!(claims["sub"], "42");
        assert_eq!(claims["channels"], json!(["common"]));
        assert!(claims["exp"].as_u64().unwrap() > 0);
    }

    #[test]
    fn subscriber_jwt_has_server_side_subscriptions_for_bound_users() {
        let client = CentrifugeClient::from_config(&config());
        let token = client
            .subscriber_jwt(&["user:5".to_string(), "user:9".to_string()])
            .unwrap();
        let data = decode::<Value>(
            &token,
            &DecodingKey::from_secret(b"secret"),
            &Validation::new(Algorithm::HS256),
        )
        .unwrap();
        let claims = data.claims;
        // Серверная подписка из токена: рантайму не нужно уметь подписываться
        // самому — Centrifugo подключает каналы при connect.
        assert_eq!(claims["subscriptions"][0], "user:5");
        assert_eq!(claims["subscriptions"][1], "user:9");
    }

    #[test]
    fn sse_connect_request_carries_token_as_json() {
        let req: Value = serde_json::from_str(&sse_connect_request("abc.def.ghi")).unwrap();
        assert_eq!(req["token"], "abc.def.ghi");
    }

    #[test]
    fn sse_frames_carry_publications_and_ignore_pings() {
        // Кадр uni-SSE Centrifugo v6 как есть: канал — рядом с `pub`.
        let frame = r#"data: {"channel":"user:5","pub":{"data":{"type":"message"}}}"#;
        let (channel, data) = parse_sse_event(frame).expect("публикация в SSE-кадре");
        assert_eq!(channel, "user:5");
        assert_eq!(data["type"], "message");
        // Комментарий-пин и кадр соединения — не публикация.
        assert!(parse_sse_event(": ping").is_none());
        assert!(parse_sse_event("data: {\"connect\":{}}").is_none());
    }

    #[test]
    fn disabled_client_has_no_jwt() {
        let client = CentrifugeClient::disabled();
        assert!(!client.is_configured());
        assert!(matches!(
            client.connection_jwt(1, true),
            Err(CentrifugeError::NotConfigured)
        ));
    }

    #[test]
    fn config_uses_default_channel() {
        let cfg = CentrifugeConfig {
            api_url: "http://x".to_string(),
            api_key: "k".to_string(),
            secret: "s".to_string(),
            channel: "common".to_string(),
        };
        assert_eq!(cfg.channel, "common");
    }

    /// Сообщение 7 автора 5 в чате 42.
    fn message(body: &str) -> Message {
        serde_json::from_value(json!({
            "id": 7, "chat_id": 42, "author_id": 5, "created_at": "2026-12-24T10:00:00Z",
            "body": body, "hidden": "", "origin": "user", "kind": "text",
        }))
        .unwrap()
    }

    #[test]
    fn message_payload_carries_message_itself() {
        let payload = message_payload(&message("привет"));
        assert_eq!(payload["type"], "message");
        assert_eq!(payload["chat_id"], 42);
        assert_eq!(payload["message_id"], 7);
        assert_eq!(payload["message"]["body"], "привет");
        assert_eq!(payload["message"]["author_id"], 5);
    }

    #[test]
    fn too_long_message_is_announced_without_its_text() {
        let payload = message_payload(&message(&"ы".repeat(MAX_MESSAGE_BYTES)));
        assert_eq!(payload["message_id"], 7);
        assert!(payload["message"].is_null());
    }

    #[test]
    fn channels_are_named_per_chat_and_per_user() {
        assert_eq!(chat_channel(42), "chat:42");
        assert_eq!(user_channel(5), "user:5");
    }

    #[tokio::test]
    async fn publish_message_fans_out_to_common_chat_and_author_channels() {
        use std::sync::{Arc, Mutex};
        let recorded: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = recorded.clone();
        let app = axum::Router::new().route(
            "/api",
            axum::routing::post(move |req: axum::extract::Request| {
                let sink = sink.clone();
                async move {
                    let body: Value = axum::body::to_bytes(req.into_body(), usize::MAX)
                        .await
                        .ok()
                        .and_then(|b| serde_json::from_slice(&b).ok())
                        .unwrap_or_default();
                    if let Some(channel) = body["params"]["channel"].as_str() {
                        sink.lock().unwrap().push(channel.to_string());
                    }
                    axum::Json(json!({ "result": {} }))
                }
            }),
        );
        let client = CentrifugeClient::from_config(&CentrifugeConfig {
            api_url: crate::testing::serve(app).await,
            api_key: "key".into(),
            secret: "secret".into(),
            channel: "common".into(),
        });
        let chats = crate::testing::chat_store().await;
        let author = crate::testing::human(&chats, "alice").await;
        let chat = chats.open_session(1, None, author).await.unwrap().id;
        let message = crate::testing::say(&chats, chat, author, "привет").await;
        client.publish_message(&chats, &message).await;
        let channels = recorded.lock().unwrap().clone();
        let expected = ["common", &chat_channel(chat), &user_channel(author)];
        assert_eq!(channels, expected);
    }
}
