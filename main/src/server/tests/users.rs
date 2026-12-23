//! Пользователи aga: люди из Keycloak (список realm подтягивается без
//! входа), боты, заведённые админом, деактивация.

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
    // Вошла только alice (sub совпадает с id в Keycloak); coder не входил
    // ни разу.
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

/// Вход учёткой Keycloak `sub` с логином `username`.
fn login_as(sub: &str, username: &str, roles: &[&str]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::AUTHORIZATION,
        format!(
            "Bearer {}",
            auth::test_sign_token_as(sub, Some(username), roles)
        )
        .parse()
        .unwrap(),
    );
    headers
}

/// Пользователь из `GET /users/:id`.
async fn user(state: &AppState, id: i64) -> serde_json::Value {
    let (status, body) = get(
        &format!("/users/{id}"),
        &auth_headers("root", &["admin"]),
        state.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_str(&body).unwrap()
}

async fn set_active(
    state: &AppState,
    headers: &HeaderMap,
    id: i64,
    active: bool,
) -> (StatusCode, String) {
    post_json(
        &format!("/users/{id}/active"),
        headers,
        state.clone(),
        serde_json::json!({ "active": active }),
    )
    .await
}

#[tokio::test]
async fn admin_creates_bot() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let (status, body) = post_json(
        "/users",
        &admin,
        state.clone(),
        serde_json::json!({"name": "helper"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bot: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(bot["name"], "helper");
    assert_eq!(bot["kind"], "bot");
    assert_eq!(bot["active"], true);
    // Своей учётки в Keycloak у бота нет.
    assert!(bot["sso_subject"].is_null());
    let (_, list) = get("/users", &admin, state.clone()).await;
    assert!(list.contains("\"helper\""));
    // Имя пустое или с пробелом (`@имя` не набрать) — 400.
    for name in ["", "  ", "two words"] {
        let (status, _) = post_json(
            "/users",
            &admin,
            state.clone(),
            serde_json::json!({ "name": name }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name:?}");
    }
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_cannot_create_bot() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let (status, _) = post_json(
        "/users",
        &alice,
        state.clone(),
        serde_json::json!({"name": "helper"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, list) = get("/users", &alice, state.clone()).await;
    assert!(!list.contains("\"helper\""));
    cleanup(&file).await;
}

#[tokio::test]
async fn bot_with_name_taken_by_another_user_is_not_created() {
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
    let admin = auth_headers("root", &["admin"]);
    create_bot(&state, "helper").await;
    // Вошедший человек, ещё не входивший пользователь realm (coder) и
    // другой бот — имя занято.
    for name in ["root", "coder", "helper"] {
        let (status, _) = post_json(
            "/users",
            &admin,
            state.clone(),
            serde_json::json!({ "name": name }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{name}");
    }
    let (_, body) = get("/users", &admin, state.clone()).await;
    let users: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    for name in ["root", "coder", "helper"] {
        assert_eq!(users.iter().filter(|u| u["name"] == name).count(), 1);
    }
    cleanup(&file).await;
}

#[tokio::test]
async fn keycloak_person_with_bot_login_signs_in_as_that_bot() {
    let (state, file) = test_state(true).await;
    let bot = create_bot(&state, "helper").await;
    // Человек с логином helper (своя учётка Keycloak, sub — её id) входит
    // под ботом — второго пользователя с тем же именем нет.
    let person = login_as("kc-helper", "helper", &["participant"]);
    let (status, body) = get("/users/me", &person, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_get(&body, &["id"]).unwrap(), bot);
    // По виду пользователя интерфейс предупреждает: это пользователь бота.
    assert_eq!(json_get(&body, &["kind"]).unwrap(), "bot");
    // Следующий вход той же учёткой — тот же бот.
    let (_, again) = get("/users/me", &person, state.clone()).await;
    assert_eq!(json_get(&again, &["id"]).unwrap(), bot);
    let (_, list) = get("/users", &person, state.clone()).await;
    let users: Vec<serde_json::Value> = serde_json::from_str(&list).unwrap();
    assert_eq!(users.iter().filter(|u| u["name"] == "helper").count(), 1);
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_deactivates_user() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let alice = user_id(&state, &auth_headers("alice", &["participant"])).await;
    let bot = create_bot(&state, "helper").await;
    for id in [alice, bot] {
        let (status, body) = set_active(&state, &admin, id, false).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(user(&state, id).await["active"], false);
        // И активирует снова.
        set_active(&state, &admin, id, true).await;
        assert_eq!(user(&state, id).await["active"], true);
    }
    let (status, _) = set_active(&state, &admin, 999, false).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_cannot_deactivate_user() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = user_id(&state, &auth_headers("bob", &["participant"])).await;
    let bot = create_bot(&state, "helper").await;
    for id in [bob, bot] {
        let (status, _) = set_active(&state, &alice, id, false).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(user(&state, id).await["active"], true);
    }
    cleanup(&file).await;
}

/// Общий чат alice с bob; bob деактивирован. (id чата, первое сообщение)
async fn chat_with_deactivated_bob(state: &AppState) -> (i64, i64) {
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(state, &bob).await;
    let chat = create_chat(&alice, state).await;
    let (status, _) = post_json(
        &format!("/chats/{chat}/participants"),
        &alice,
        state.clone(),
        serde_json::json!({ "user_id": bob_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = send_chat_message(chat, "привет", &alice, state).await;
    let first = json_get(&body, &["message", "id"])
        .unwrap()
        .as_i64()
        .unwrap();
    let (status, _) = set_active(state, &auth_headers("root", &["admin"]), bob_id, false).await;
    assert_eq!(status, StatusCode::OK);
    (chat, first)
}

#[tokio::test]
async fn deactivated_user_signs_in_and_reads_chats() {
    let (state, file) = test_state(true).await;
    let (chat, _) = chat_with_deactivated_bob(&state).await;
    let bob = auth_headers("bob", &["participant"]);
    let (status, body) = get("/users/me", &bob, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_get(&body, &["active"]).unwrap(), false);
    let (status, body) = get(&format!("/chats/{chat}"), &bob, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("привет"));
    let (status, _) = get("/chats", &bob, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    cleanup(&file).await;
}

#[tokio::test]
async fn deactivated_user_cannot_write_in_chats() {
    let (state, file) = test_state(true).await;
    let (chat, first) = chat_with_deactivated_bob(&state).await;
    let bob = auth_headers("bob", &["participant"]);
    let (status, _) = send_chat_message(chat, "я тут", &bob, &state).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = post_json(
        &format!("/messages/{first}/thread"),
        &bob,
        state.clone(),
        serde_json::json!({"title": "нить", "body": "текст"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // И нового чата или сессии не заводит.
    let (status, _) = post_json(
        "/chats",
        &bob,
        state.clone(),
        serde_json::json!({"title": "свой"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let team = create_team(&bob, &state).await;
    let (status, body) = post_json(
        "/projects",
        &auth_headers("root", &["admin"]),
        state.clone(),
        serde_json::json!({"name": "d", "team_id": team}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let project = json_get(&body, &["id"]).unwrap();
    let (status, _) = post_json(
        "/sessions",
        &bob,
        state.clone(),
        serde_json::json!({ "project_id": project }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Глобальный админ, деактивированный, тоже никуда не пишет.
    let admin = auth_headers("root", &["admin"]);
    let admin_id = user_id(&state, &admin).await;
    let other_admin = auth_headers("boss", &["admin"]);
    set_active(&state, &other_admin, admin_id, false).await;
    let (status, _) = send_chat_message(chat, "сверху", &admin, &state).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    cleanup(&file).await;
}

#[tokio::test]
async fn deactivated_user_cannot_change_catalog_own_agent_or_participants() {
    let (state, file) = test_state(true).await;
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let create = |uri: &'static str, body: serde_json::Value| {
        let (state, bob) = (state.clone(), bob.clone());
        async move {
            let (status, body) = post_json(uri, &bob, state, body).await;
            assert_eq!(status, StatusCode::OK, "{uri}: {body}");
            json_get(&body, &["id"]).unwrap().as_i64().unwrap()
        }
    };
    let item = serde_json::json!({"name": "review", "content": "v1"});
    let skill = create("/skills", item.clone()).await;
    let shortcut = create("/shortcuts", item).await;
    let agent = create("/agents", agent_json(bob_id)).await;
    // Чат bob: он владелец и мог бы исключать участников.
    let chat = create_chat(&bob, &state).await;
    let alice_id = user_id(&state, &auth_headers("alice", &["participant"])).await;
    state
        .chat_store
        .add_participant(chat, alice_id)
        .await
        .unwrap();
    let admin = auth_headers("root", &["admin"]);
    let (status, _) = set_active(&state, &admin, bob_id, false).await;
    assert_eq!(status, StatusCode::OK);

    let new = serde_json::json!({"name": "new", "content": "x"});
    let edit = serde_json::json!({"content": "v2"});
    for (what, (status, _)) in [
        (
            "новый скилл",
            post_json("/skills", &bob, state.clone(), new.clone()).await,
        ),
        (
            "новое сокращение",
            post_json("/shortcuts", &bob, state.clone(), new).await,
        ),
        (
            "правка скилла",
            patch_json(
                &format!("/skills/{skill}"),
                &bob,
                state.clone(),
                edit.clone(),
            )
            .await,
        ),
        (
            "правка сокращения",
            patch_json(&format!("/shortcuts/{shortcut}"), &bob, state.clone(), edit).await,
        ),
        (
            "удаление скилла",
            delete_json(&format!("/skills/{skill}"), &bob, state.clone()).await,
        ),
        (
            "удаление сокращения",
            delete_json(&format!("/shortcuts/{shortcut}"), &bob, state.clone()).await,
        ),
        (
            "настройка агента",
            patch_json(
                &format!("/agents/{agent}"),
                &bob,
                state.clone(),
                agent_json(bob_id),
            )
            .await,
        ),
        (
            "включение агента",
            post_json(
                &format!("/agents/{agent}/enabled"),
                &bob,
                state.clone(),
                serde_json::json!({"enabled": true}),
            )
            .await,
        ),
        (
            "исключение участника",
            delete_json(
                &format!("/chats/{chat}/participants/{alice_id}"),
                &bob,
                state.clone(),
            )
            .await,
        ),
    ] {
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}");
    }
    // Читает по-прежнему.
    let (status, body) = get(&format!("/skills/{skill}"), &bob, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_get(&body, &["content"]).unwrap(), "v1");
    cleanup(&file).await;
}
