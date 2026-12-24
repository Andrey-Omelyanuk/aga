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
mod capabilities;
mod chat;
mod env;
mod error;
mod files;
mod fixtures;
mod freeze;
mod git;
mod llm;
mod local_auth;
mod mcp;
mod projects;
mod router;
mod sso;
mod teams;
mod users;
mod workstations;

use fixtures::*;

async fn test_state(sso: bool) -> AppState {
    let path = crate::testing::temp_db();
    let platform = crate::platform::PlatformStore::new(&path).await.unwrap();
    let trace_store = crate::trace::TraceStore::new(&path).await.unwrap();
    let chat_store = crate::chat::ChatStore::new(&path).await.unwrap();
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
    let sso_verifier = Arc::new(RwLock::new(if sso {
        Some(auth::JwtVerifier::from_jwks_json(auth::TEST_JWKS).unwrap())
    } else {
        None
    }));
    AppState {
        config,
        platform,
        trace_store,
        chat_store,
        cluster,
        centrifuge,
        sso_verifier,
        local_auth: None,
        front_url: "http://dev.localhost".into(),
        git: crate::git_host::GitHost::new(crate::testing::temp_path("git")),
        files: crate::blobs::Blobs::Fs(crate::testing::temp_path("files")),
        apps_zone: crate::apps::Zone::parse("http://app.localhost").unwrap(),
        // Приложения «станции» в тестах слушают на этой машине.
        station_host: |_, _| "127.0.0.1".to_string(),
    }
}

fn auth_headers(sub: &str, roles: &[&str]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::AUTHORIZATION,
        format!("Bearer {}", auth::test_sign_token(sub, roles))
            .parse()
            .unwrap(),
    );
    headers
}

/// Запрос с токеном из `headers` и телом JSON; возвращает код и тело ответа.
async fn send(
    method: &str,
    uri: &str,
    headers: &HeaderMap,
    state: &AppState,
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(auth) = headers.get("authorization") {
        request = request.header("authorization", auth);
    }
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let body = body.map_or(Body::empty(), |b| Body::from(b.to_string()));
    ask(state, request.body(body).unwrap()).await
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

async fn get(uri: &str, headers: &HeaderMap, state: &AppState) -> (StatusCode, String) {
    send("GET", uri, headers, state, None).await
}

async fn delete_json(uri: &str, headers: &HeaderMap, state: &AppState) -> (StatusCode, String) {
    send("DELETE", uri, headers, state, None).await
}

async fn post_json(
    uri: &str,
    headers: &HeaderMap,
    state: &AppState,
    body: Value,
) -> (StatusCode, String) {
    send("POST", uri, headers, state, Some(body)).await
}

/// POST, который создаёт запись; возвращает её id.
async fn create(uri: &str, headers: &HeaderMap, state: &AppState, body: Value) -> i64 {
    let (status, body) = post_json(uri, headers, state, body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["id"].as_i64().unwrap()
}

/// PUT файла: байты как есть.
async fn put_bytes(
    uri: &str,
    headers: &HeaderMap,
    state: &AppState,
    bytes: &[u8],
) -> (StatusCode, String) {
    let mut request = Request::builder().method("PUT").uri(uri);
    request.headers_mut().unwrap().extend(headers.clone());
    ask(state, request.body(Body::from(bytes.to_vec())).unwrap()).await
}

async fn patch_json(
    uri: &str,
    headers: &HeaderMap,
    state: &AppState,
    body: Value,
) -> (StatusCode, String) {
    send("PATCH", uri, headers, state, Some(body)).await
}

async fn put_json(
    uri: &str,
    headers: &HeaderMap,
    state: &AppState,
    body: Value,
) -> (StatusCode, String) {
    send("PUT", uri, headers, state, Some(body)).await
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

/// Команда, в которой состоит пользователь `headers`: создаёт её глобальный
/// админ (`root`, он становится её членом) и добавляет пользователя. Имя
/// уникально. Возвращает id команды.
async fn create_team(headers: &HeaderMap, state: &AppState) -> i64 {
    let admin = admin();
    let team = create(
        "/teams",
        &admin,
        state,
        json!({"name": format!("team-{}", uuid::Uuid::new_v4())}),
    )
    .await;
    let user = user_id(state, headers).await;
    if user != user_id(state, &admin).await {
        join_team(state, team, user).await;
    }
    team
}

/// Глобальный админ добавляет пользователя в команду.
async fn join_team(state: &AppState, team: i64, user: i64) {
    let (status, body) = post_json(
        &format!("/teams/{team}/members"),
        &admin(),
        state,
        json!({ "user_id": user }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Глобальный админ заводит бота с именем `name`; возвращает его id.
async fn create_bot(state: &AppState, name: &str) -> i64 {
    create("/users", &admin(), state, json!({ "name": name })).await
}

/// id пользователя по логину (пользователь заводится первым запросом с его
/// токеном — см. `auth_headers`).
async fn user_id(state: &AppState, headers: &HeaderMap) -> i64 {
    let (_, body) = get("/users/me", headers, state).await;
    parse(&body)["id"].as_i64().unwrap()
}

/// Тело ответа как JSON.
fn parse(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("не JSON ({e}): {body}"))
}

/// Чат пользователя `headers` в его собственном новом проекте; возвращает id.
async fn create_chat(headers: &HeaderMap, state: &AppState) -> i64 {
    let team = create_team(headers, state).await;
    create_team_chat(headers, state, team).await
}

/// Чат в новом проекте команды `team` (пользователь `headers` — её член).
async fn create_team_chat(headers: &HeaderMap, state: &AppState, team: i64) -> i64 {
    let (status, body) = post_json(
        "/projects",
        headers,
        state,
        json!({"name": format!("p-{}", uuid::Uuid::new_v4()), "team_id": team}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let project = parse(&body)["id"].clone();
    let (status, body) = post_json(
        "/sessions",
        headers,
        state,
        json!({"project_id": project, "title": "s"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["id"].as_i64().unwrap()
}

/// Отправить сообщение в чат и вернуть тело ответа.
async fn send_chat_message(
    chat_id: i64,
    body: &str,
    headers: &HeaderMap,
    state: &AppState,
) -> (StatusCode, String) {
    post_json(
        &format!("/chats/{chat_id}/messages"),
        headers,
        state,
        json!({"body": body}),
    )
    .await
}
