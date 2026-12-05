//! Пользователи aga из Keycloak: список realm подтягивается без входа.

use super::*;

/// Мок Keycloak: token-эндпоинт (client credentials) и список пользователей
/// realm, который отдаётся только с выданным токеном.
async fn mock_keycloak() -> (String, String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = axum::Router::new()
        .route(
            "/token",
            axum::routing::post(|body: String| async move {
                assert!(body.contains("grant_type=client_credentials"), "{body}");
                axum::Json(serde_json::json!({ "access_token": "svc-token" }))
            }),
        )
        .route(
            "/users",
            axum::routing::get(|headers: axum::http::HeaderMap| async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default();
                if auth != "Bearer svc-token" {
                    return Err(StatusCode::UNAUTHORIZED);
                }
                Ok(axum::Json(serde_json::json!([
                    {"id": "kc-alice", "username": "alice"},
                    {"id": "kc-coder", "username": "coder"}
                ])))
            }),
        );
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        format!("http://{addr}/token"),
        format!("http://{addr}/users"),
        handle,
    )
}

#[tokio::test]
async fn keycloak_user_is_visible_even_if_never_logged_in() {
    let (mut state, file) = test_state(true).await;
    let (token_url, users_url, _kc) = mock_keycloak().await;
    state.config.sso = Some(crate::config::SsoConfig {
        enabled: true,
        jwks_url: Some("http://unused/certs".into()),
        authorize_url: None,
        token_url: Some(token_url),
        end_session_url: None,
        client_id: Some("aga".into()),
        client_secret: Some("aga-secret".into()),
        users_url: Some(users_url),
    });
    // Вошла только alice (sub совпадает с id в Keycloak); coder — учётка
    // агента без пароля, не входил ни разу.
    let alice = auth_headers("kc-alice", &["participant"]);
    let (status, body) = get("/users", &alice, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let users: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    let coder = users
        .iter()
        .find(|u| u["name"] == "coder")
        .expect("coder виден без входа");
    assert_eq!(coder["sso_subject"], "kc-coder");
    // alice не задвоилась: известный пользователь узнан по sso_subject.
    assert_eq!(
        users
            .iter()
            .filter(|u| u["sso_subject"] == "kc-alice")
            .count(),
        1
    );
    // Повторный запрос пользователей не множит.
    let (_, body) = get("/users", &alice, state.clone()).await;
    let again: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(again.len(), users.len());
    cleanup(&file).await;
}
