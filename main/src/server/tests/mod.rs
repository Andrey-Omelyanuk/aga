//! Тесты HTTP API: запросы через роутер (`tower::ServiceExt::oneshot`) на
//! временной БД. Разбиты по тем же доменам, что и хендлеры; здесь — общие
//! помощники (состояние, токены SSO, запросы, чат и сообщения).

use super::*;
use axum::body::Body;
use http::{HeaderMap, Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

mod agents;
mod apps;
mod archive;
mod attachments;
mod capabilities;
mod chat;
mod duty;
mod env;
mod error;
mod files;
mod fixtures;
mod freeze;
mod git;
mod llm;
mod local_auth;
mod mcp;
mod narration;
mod plans;
mod private_chat;
mod projects;
mod router;
mod schedule;
mod settings_project;
mod shared_chats;
mod sso;
mod teams;
mod users;
mod voice;
mod workstations;

use fixtures::*;

async fn test_state(sso: bool) -> AppState {
    let path = crate::testing::temp_db();
    let mut state = state_on(crate::runtime::Stores {
        platform: crate::platform::PlatformStore::new(&path).await.unwrap(),
        trace: crate::trace::TraceStore::new(&path).await.unwrap(),
        chat: crate::chat::ChatStore::new(&path).await.unwrap(),
        git: crate::git_host::GitHost::new(crate::testing::temp_path("git")),
    });
    if sso {
        let verifier = auth::JwtVerifier::from_jwks_json(auth::TEST_JWKS).unwrap();
        state.sso_verifier = Arc::new(RwLock::new(Some(verifier)));
    }
    state
}

/// Ядро на этих хранилищах, без входа. Его же поднимают тесты рантайма.
pub(crate) fn state_on(stores: crate::runtime::Stores) -> AppState {
    let config = Config {
        auth: crate::config::AuthConfig { local: false },
        sso: None,
        centrifuge: None,
    };
    let cluster = Cluster {
        kubectl: "kubectl".into(),
        namespace: "default".into(),
    };
    let centrifuge = CentrifugeClient::from_config(&crate::config::CentrifugeConfig {
        api_url: "http://centrifugo:8000".into(),
        api_key: "key".into(),
        secret: "secret".into(),
        channel: "common".into(),
    });
    AppState {
        config,
        platform: stores.platform,
        trace_store: stores.trace,
        chat_store: stores.chat,
        cluster,
        centrifuge,
        sso_verifier: Arc::default(),
        local_auth: None,
        front_url: "http://dev.localhost".into(),
        git: stores.git,
        files: crate::blobs::Blobs::Fs(crate::testing::temp_path("files")),
        local_speech: None,
        local_narrator: None,
        apps_zone: crate::apps::Zone::parse("http://app.localhost").unwrap(),
        // Приложения «станции» в тестах слушают на этой машине.
        station_host: |_, _| "127.0.0.1".to_string(),
    }
}

/// Кто ходит в API: состояние ядра и заголовки запроса с токеном.
#[derive(Clone)]
struct Client {
    state: AppState,
    headers: HeaderMap,
}

/// Без токена.
fn anonymous(state: &AppState) -> Client {
    Client {
        state: state.clone(),
        headers: HeaderMap::new(),
    }
}

/// С токеном `token`.
fn bearer(state: &AppState, token: &str) -> Client {
    let mut client = anonymous(state);
    let value = format!("Bearer {token}").parse().unwrap();
    client.headers.insert(http::header::AUTHORIZATION, value);
    client
}

/// Пользователь SSO `sub` с ролями realm.
fn signed_in(state: &AppState, sub: &str, roles: &[&str]) -> Client {
    bearer(state, &auth::test_sign_token(sub, roles))
}

impl Client {
    /// Ответ роутера: код и тело.
    async fn send(&self, method: &str, uri: impl AsRef<str>, body: Body) -> (StatusCode, String) {
        let mut request = Request::builder().method(method).uri(uri.as_ref());
        request.headers_mut().unwrap().extend(self.headers.clone());
        ask(&self.state, request.body(body).unwrap()).await
    }

    async fn send_json(
        &self,
        method: &str,
        uri: impl AsRef<str>,
        body: Value,
    ) -> (StatusCode, String) {
        let mut client = self.clone();
        let json = "application/json".parse().unwrap();
        client.headers.insert(http::header::CONTENT_TYPE, json);
        client.send(method, uri, Body::from(body.to_string())).await
    }

    async fn get(&self, uri: impl AsRef<str>) -> (StatusCode, String) {
        self.send("GET", uri, Body::empty()).await
    }

    async fn delete(&self, uri: impl AsRef<str>) -> (StatusCode, String) {
        self.send("DELETE", uri, Body::empty()).await
    }

    async fn post(&self, uri: impl AsRef<str>, body: Value) -> (StatusCode, String) {
        self.send_json("POST", uri, body).await
    }

    async fn patch(&self, uri: impl AsRef<str>, body: Value) -> (StatusCode, String) {
        self.send_json("PATCH", uri, body).await
    }

    async fn put(&self, uri: impl AsRef<str>, body: Value) -> (StatusCode, String) {
        self.send_json("PUT", uri, body).await
    }

    /// PUT файла: байты как есть.
    async fn put_bytes(&self, uri: impl AsRef<str>, bytes: &[u8]) -> (StatusCode, String) {
        self.send("PUT", uri, Body::from(bytes.to_vec())).await
    }

    /// POST, который создаёт запись; возвращает её id.
    async fn create(&self, uri: impl AsRef<str>, body: Value) -> i64 {
        let (status, body) = self.post(uri, body).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        parse(&body)["id"].as_i64().unwrap()
    }

    /// id пользователя (он заводится первым запросом с его токеном).
    async fn id(&self) -> i64 {
        let (_, body) = self.get("/users/me").await;
        parse(&body)["id"].as_i64().unwrap()
    }

    /// Новая команда, в которой состоит пользователь: создаёт её глобальный
    /// админ (`root`, он становится её членом) и добавляет пользователя.
    async fn team(&self) -> i64 {
        let admin = admin(&self.state);
        let name = format!("team-{}", uuid::Uuid::new_v4());
        let team = admin.create("/teams", json!({ "name": name })).await;
        let user = self.id().await;
        if user != admin.id().await {
            join_team(&self.state, team, user).await;
        }
        team
    }

    /// Проект `name` своей команды `team`.
    async fn project(&self, name: &str, team: i64) -> i64 {
        let project = json!({ "name": name, "team_id": team });
        self.create("/projects", project).await
    }

    /// Сессия по проекту; возвращает её чат.
    async fn session(&self, project: i64) -> i64 {
        let session = json!({ "project_id": project, "title": "s" });
        self.create("/sessions", session).await
    }

    /// Чат в новом проекте команды `team` (пользователь — её член).
    async fn chat_in(&self, team: i64) -> i64 {
        let name = format!("p-{}", uuid::Uuid::new_v4());
        self.session(self.project(&name, team).await).await
    }

    /// Чат в собственном новом проекте.
    async fn chat(&self) -> i64 {
        self.chat_in(self.team().await).await
    }

    /// Отправить сообщение в чат.
    async fn say(&self, chat: i64, body: &str) -> (StatusCode, String) {
        let message = json!({ "body": body });
        self.post(format!("/chats/{chat}/messages"), message).await
    }
}

/// Ответ роутера на готовый запрос: код и тело.
async fn ask(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let resp = create_router(state.clone()).oneshot(request).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

/// Агент пользователя `user_id` в теле запроса `/agents`.
fn agent_json(user_id: i64) -> Value {
    json!({
        "user_id": user_id,
        "description": format!("Правила {user_id}"),
        "max_iterations": 3,
        "llm_id": null,
        "skills": [],
        "mcp": []
    })
}

/// Глобальный админ добавляет пользователя в команду.
async fn join_team(state: &AppState, team: i64, user: i64) {
    let member = json!({ "user_id": user });
    let (status, body) = admin(state)
        .post(format!("/teams/{team}/members"), member)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Глобальный админ заводит бота с именем `name`; возвращает его id.
async fn create_bot(state: &AppState, name: &str) -> i64 {
    admin(state).create("/users", json!({ "name": name })).await
}

/// Тело ответа как JSON.
fn parse(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("не JSON ({e}): {body}"))
}
