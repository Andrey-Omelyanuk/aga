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
    let mut state = test_state(false).await;
    enable_local(&mut state);
    let alice = state
        .chat_store
        .insert_local_user("alice", false, &auth::hash_password("alice-pass"))
        .await
        .unwrap();

    // Режимы входа видны странице входа.
    let (status, cfg) = get("/auth/config", &HeaderMap::new(), &state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(cfg.contains("\"local_enabled\":true"), "{cfg}");
    assert!(cfg.contains("\"sso_enabled\":false"), "{cfg}");

    let (status, _) = post_json(
        "/auth/login",
        &HeaderMap::new(),
        &state,
        json!({"username": "alice", "password": "wrong"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = post_json(
        "/auth/login",
        &HeaderMap::new(),
        &state,
        json!({"username": "alice", "password": "alice-pass"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let json = parse(&body);
    let access = json["access_token"].as_str().unwrap().to_string();
    let refresh = json["refresh_token"].as_str().unwrap().to_string();

    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::AUTHORIZATION,
        format!("Bearer {access}").parse().unwrap(),
    );
    let (status, me) = get("/users/me", &headers, &state).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(parse(&me)["id"], alice);
    assert_eq!(parse(&me)["name"], "alice");

    // Refresh-токен даёт новую пару и тоже работает.
    let (status, body) = post_json(
        "/auth/refresh",
        &HeaderMap::new(),
        &state,
        json!({"refresh_token": refresh}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fresh = parse(&body);
    let token = fresh["access_token"].as_str().unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    let (status, _) = get("/users/me", &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn admin_creates_local_user_with_password() {
    let mut state = test_state(true).await;
    enable_local(&mut state);
    let admin = admin();
    let alice = alice();
    let body = json!({"name": "carol", "password": "carol-pass"});
    let (status, _) = post_json("/users/local", &alice, &state, body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, created) = post_json("/users/local", &admin, &state, body).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(parse(&created)["kind"], "human");
    // Имя занято — 409; пустой пароль — 400.
    let (status, _) = post_json(
        "/users/local",
        &admin,
        &state,
        json!({"name": "carol", "password": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = post_json(
        "/users/local",
        &admin,
        &state,
        json!({"name": "dave", "password": ""}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Новый пользователь может войти локально.
    let (status, login) = post_json(
        "/auth/login",
        &HeaderMap::new(),
        &state,
        json!({"username": "carol", "password": "carol-pass"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{login}");
}

/// Создать первого админа: логин и пароль — без входа.
async fn first_admin(state: &AppState, name: &str, password: &str) -> (StatusCode, String) {
    post_json(
        "/auth/first-admin",
        &HeaderMap::new(),
        state,
        json!({"username": name, "password": password}),
    )
    .await
}

/// Предлагает ли страница входа создать первого админа.
async fn needs_admin(state: &AppState) -> Value {
    let (status, body) = get("/auth/config", &HeaderMap::new(), state).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["needs_admin"].clone()
}

#[tokio::test]
async fn aga_without_accounts_offers_creating_first_admin_instead_of_sign_in() {
    let mut state = test_state(false).await;
    enable_local(&mut state);
    assert_eq!(needs_admin(&state).await, true);
    // Бот не входит — войти по-прежнему не под кем.
    state
        .chat_store
        .insert_user("helper", "bot", false, None, None)
        .await
        .unwrap();
    assert_eq!(needs_admin(&state).await, true);
    // Логин — по правилам остальных учёток, занятое имя не отбирается.
    for (name, password, expected) in [
        ("", "pass", StatusCode::BAD_REQUEST),
        ("two words", "pass", StatusCode::BAD_REQUEST),
        ("root", "", StatusCode::BAD_REQUEST),
        ("helper", "pass", StatusCode::CONFLICT),
    ] {
        let (status, _) = first_admin(&state, name, password).await;
        assert_eq!(status, expected, "{name:?}/{password:?}");
    }
    assert_eq!(needs_admin(&state).await, true);
}

#[tokio::test]
async fn created_first_admin_is_inside_right_away() {
    let mut state = test_state(false).await;
    enable_local(&mut state);
    let (status, body) = first_admin(&state, " root ", "root-pass").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(parse(&body)["refresh_token"].is_string());
    let access = parse(&body)["access_token"].clone();
    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::AUTHORIZATION,
        format!("Bearer {}", access.as_str().unwrap())
            .parse()
            .unwrap(),
    );
    let (status, me) = get("/users/me", &headers, &state).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(parse(&me)["name"], "root");
    // Права админа — сразу: заводит остальных.
    let (status, body) = post_json("/users", &headers, &state, json!({"name": "helper"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn first_admin_cannot_be_created_when_sign_in_account_exists() {
    let mut state = test_state(false).await;
    enable_local(&mut state);
    // Двое открыли форму одновременно — админом стал один.
    let (a, b) = tokio::join!(
        first_admin(&state, "root", "root-pass"),
        first_admin(&state, "mallory", "mallory-pass"),
    );
    let mut statuses = [a.0, b.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
    assert_eq!(needs_admin(&state).await, false);
    let (status, _) = first_admin(&state, "late", "late-pass").await;
    assert_eq!(status, StatusCode::CONFLICT);
    let users = state.chat_store.list_users().await.unwrap();
    assert_eq!(users.iter().filter(|u| u.kind == "human").count(), 1);
}

#[tokio::test]
async fn with_keycloak_enabled_first_admin_is_not_offered() {
    let mut state = test_state(true).await;
    enable_local(&mut state);
    state.config.sso = Some(crate::config::SsoConfig {
        enabled: true,
        jwks_url: None,
        authorize_url: None,
        token_url: None,
        end_session_url: None,
        client_id: None,
        client_secret: None,
        users_url: None,
    });
    assert_eq!(needs_admin(&state).await, false);
    let (status, _) = first_admin(&state, "root", "root-pass").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
