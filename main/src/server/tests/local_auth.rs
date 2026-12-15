//! Локальный вход веб-клиента: логин/пароль из БД, токены и refresh,
//! заведение локальных учёток админом.

use super::*;

fn enable_local(state: &mut AppState) -> auth::LocalAuth {
    state.config.auth.local = true;
    let local = auth::LocalAuth::new(vec![9u8; 32]);
    state.local_auth = Some(local.clone());
    local
}

#[tokio::test]
async fn local_login_issues_tokens_and_rejects_bad_password() {
    let (mut state, file) = test_state(false).await;
    enable_local(&mut state);
    let alice = state
        .chat_store
        .insert_local_user("alice", false, &auth::hash_password("alice-pass"))
        .await
        .unwrap();

    // Режимы входа видны странице входа.
    let (status, cfg) = get("/auth/config", &HeaderMap::new(), state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(cfg.contains("\"local_enabled\":true"), "{cfg}");
    assert!(cfg.contains("\"sso_enabled\":false"), "{cfg}");

    let (status, _) = post_json(
        "/auth/login",
        &HeaderMap::new(),
        state.clone(),
        serde_json::json!({"username": "alice", "password": "wrong"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = post_json(
        "/auth/login",
        &HeaderMap::new(),
        state.clone(),
        serde_json::json!({"username": "alice", "password": "alice-pass"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    let access = json["access_token"].as_str().unwrap().to_string();
    let refresh = json["refresh_token"].as_str().unwrap().to_string();

    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::AUTHORIZATION,
        format!("Bearer {access}").parse().unwrap(),
    );
    let (status, me) = get("/users/me", &headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(json_get(&me, &["id"]).unwrap(), alice);
    assert_eq!(json_get(&me, &["name"]).unwrap(), "alice");

    // Refresh-токен даёт новую пару и тоже работает.
    let (status, body) = post_json(
        "/auth/refresh",
        &HeaderMap::new(),
        state.clone(),
        serde_json::json!({"refresh_token": refresh}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fresh: serde_json::Value = serde_json::from_str(&body).unwrap();
    let token = fresh["access_token"].as_str().unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    let (status, _) = get("/users/me", &headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_creates_local_user_with_password() {
    let (mut state, file) = test_state(true).await;
    enable_local(&mut state);
    let admin = auth_headers("root", &["admin"]);
    let alice = auth_headers("alice", &["participant"]);
    let body = serde_json::json!({"name": "carol", "password": "carol-pass"});
    let (status, _) = post_json("/users/local", &alice, state.clone(), body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, created) = post_json("/users/local", &admin, state.clone(), body).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(json_get(&created, &["kind"]).unwrap(), "human");
    // Имя занято — 409; пустой пароль — 400.
    let (status, _) = post_json(
        "/users/local",
        &admin,
        state.clone(),
        serde_json::json!({"name": "carol", "password": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = post_json(
        "/users/local",
        &admin,
        state.clone(),
        serde_json::json!({"name": "dave", "password": ""}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Новый пользователь может войти локально.
    let (status, login) = post_json(
        "/auth/login",
        &HeaderMap::new(),
        state.clone(),
        serde_json::json!({"username": "carol", "password": "carol-pass"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{login}");
    cleanup(&file).await;
}
