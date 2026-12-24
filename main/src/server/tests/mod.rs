//! Тесты HTTP API: запросы через роутер (`tower::ServiceExt::oneshot`) на
//! временной БД. Разбиты по тем же доменам, что и хендлеры; здесь — общие
//! помощники (состояние, токены SSO, запросы, чат и сообщения).

use super::*;
use axum::body::Body;
use http::{Request, StatusCode};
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

async fn test_state(sso: bool) -> (AppState, std::path::PathBuf) {
    let path = crate::testing::temp_dir().join(format!("aga_srv_test_{}.db", uuid::Uuid::new_v4()));
    let platform = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let trace_store = crate::trace::TraceStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let chat_store = crate::chat::ChatStore::new(path.to_str().unwrap())
        .await
        .unwrap();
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
    let state = AppState {
        config,
        platform,
        trace_store,
        chat_store,
        cluster,
        centrifuge,
        sso_verifier,
        local_auth: None,
        front_url: "http://dev.localhost".into(),
        git: crate::git_host::GitHost::new(
            crate::testing::temp_dir().join(format!("aga_srv_git_{}", uuid::Uuid::new_v4())),
        ),
        files: crate::blobs::Blobs::Fs(
            crate::testing::temp_dir().join(format!("aga_srv_files_{}", uuid::Uuid::new_v4())),
        ),
        apps_zone: crate::apps::Zone::parse("http://app.localhost").unwrap(),
        // Приложения «станции» в тестах слушают на этой машине.
        station_host: |_, _| "127.0.0.1".to_string(),
    };
    (state, path)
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

async fn get(uri: &str, headers: &HeaderMap, state: AppState) -> (StatusCode, String) {
    let router = create_router(state);
    let mut builder = Request::builder().method("GET").uri(uri);
    if let Some(auth) = headers.get("authorization") {
        builder = builder.header("authorization", auth);
    }
    let resp = router
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn delete_json(uri: &str, headers: &HeaderMap, state: AppState) -> (StatusCode, String) {
    let router = create_router(state);
    let mut builder = Request::builder().method("DELETE").uri(uri);
    if let Some(auth) = headers.get("authorization") {
        builder = builder.header("authorization", auth);
    }
    let resp = router
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn post_json(
    uri: &str,
    headers: &HeaderMap,
    state: AppState,
    body: serde_json::Value,
) -> (StatusCode, String) {
    let router = create_router(state);
    let mut builder = Request::builder().method("POST").uri(uri);
    builder = builder.header("content-type", "application/json");
    if let Some(auth) = headers.get("authorization") {
        builder = builder.header("authorization", auth);
    }
    let resp = router
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn cleanup(path: &std::path::Path) {
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(path);
}

async fn patch_json(
    uri: &str,
    headers: &HeaderMap,
    state: AppState,
    body: serde_json::Value,
) -> (StatusCode, String) {
    let router = create_router(state);
    let mut builder = Request::builder().method("PATCH").uri(uri);
    builder = builder.header("content-type", "application/json");
    if let Some(auth) = headers.get("authorization") {
        builder = builder.header("authorization", auth);
    }
    let resp = router
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

/// Агент пользователя `user_id` в теле запроса `/agents`.
fn agent_json(user_id: i64) -> serde_json::Value {
    serde_json::json!({
        "user_id": user_id,
        "description": format!("Правила {user_id}"),
        "tools": ["git", "make"],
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
    let admin = auth_headers("root", &["admin"]);
    let (status, body) = post_json(
        "/teams",
        &admin,
        state.clone(),
        serde_json::json!({"name": format!("team-{}", uuid::Uuid::new_v4())}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let team = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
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
        &auth_headers("root", &["admin"]),
        state.clone(),
        serde_json::json!({ "user_id": user }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Глобальный админ заводит бота с именем `name`; возвращает его id.
async fn create_bot(state: &AppState, name: &str) -> i64 {
    let (status, body) = post_json(
        "/users",
        &auth_headers("root", &["admin"]),
        state.clone(),
        serde_json::json!({ "name": name }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    json_get(&body, &["id"]).unwrap().as_i64().unwrap()
}

/// id пользователя по логину (пользователь заводится первым запросом с его
/// токеном — см. `auth_headers`).
async fn user_id(state: &AppState, headers: &HeaderMap) -> i64 {
    let (_, body) = get("/users/me", headers, state.clone()).await;
    json_get(&body, &["id"]).unwrap().as_i64().unwrap()
}

fn json_get(body: &str, path: &[&str]) -> Option<serde_json::Value> {
    let mut v = serde_json::from_str::<serde_json::Value>(body).ok()?;
    for key in path {
        v = v.get(*key)?.clone();
    }
    Some(v)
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
        state.clone(),
        serde_json::json!({"name": format!("p-{}", uuid::Uuid::new_v4()), "team_id": team}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let project = json_get(&body, &["id"]).unwrap();
    let (status, body) = post_json(
        "/sessions",
        headers,
        state.clone(),
        serde_json::json!({"project_id": project, "title": "s"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    json_get(&body, &["id"]).unwrap().as_i64().unwrap()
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
        state.clone(),
        serde_json::json!({"body": body}),
    )
    .await
}
