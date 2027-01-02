//! Пользователи aga: люди из Keycloak (список realm подтягивается без
//! входа), боты, заведённые админом, деактивация.

use super::*;

/// Мок Keycloak: token-эндпоинт (client credentials) и список пользователей
/// realm, который отдаётся только с выданным токеном.
async fn mock_keycloak() -> (String, String) {
    let app = axum::Router::new()
        .route(
            "/token",
            axum::routing::post(|body: String| async move {
                assert!(body.contains("grant_type=client_credentials"), "{body}");
                axum::Json(json!({ "access_token": "svc-token" }))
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
                Ok(axum::Json(json!([
                    {"id": "kc-alice", "username": "alice"},
                    {"id": "kc-coder", "username": "coder"}
                ])))
            }),
        );
    let url = crate::testing::serve(app).await;
    (format!("{url}/token"), format!("{url}/users"))
}

#[tokio::test]
async fn keycloak_user_is_visible_even_if_never_logged_in() {
    let mut state = test_state(true).await;
    let (token_url, users_url) = mock_keycloak().await;
    state.config.sso = Some(crate::config::SsoConfig {
        enabled: true,
        jwks_url: Some("http://unused/certs".into()),
        token_url: Some(token_url),
        client_id: Some("aga".into()),
        client_secret: Some("aga-secret".into()),
        users_url: Some(users_url),
        ..Default::default()
    });
    // Вошла только alice (sub совпадает с id в Keycloak); coder не входил
    // ни разу.
    let alice = participant(&state, "kc-alice");
    let (status, body) = alice.get("/users").await;
    assert_eq!(status, StatusCode::OK);
    let users: Vec<Value> = serde_json::from_str(&body).unwrap();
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
    let (_, body) = alice.get("/users").await;
    let again: Vec<Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(again.len(), users.len());
}

/// Вход учёткой Keycloak `sub` с логином `username`.
fn login_as(state: &AppState, sub: &str, username: &str, roles: &[&str]) -> Client {
    bearer(state, &auth::test_sign_token_as(sub, Some(username), roles))
}

/// Пользователь из `GET /users/:id`.
async fn user(state: &AppState, id: i64) -> Value {
    let (status, body) = admin(state).get(format!("/users/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_str(&body).unwrap()
}

async fn set_active(client: &Client, id: i64, active: bool) -> (StatusCode, String) {
    client
        .post(format!("/users/{id}/active"), json!({ "active": active }))
        .await
}

#[tokio::test]
async fn admin_creates_bot() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let (status, body) = admin.post("/users", json!({"name": "helper"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bot = parse(&body);
    assert_eq!(bot["name"], "helper");
    assert_eq!(bot["kind"], "bot");
    assert_eq!(bot["active"], true);
    // Своей учётки в Keycloak у бота нет.
    assert!(bot["sso_subject"].is_null());
    let (_, list) = admin.get("/users").await;
    assert!(list.contains("\"helper\""));
    // Имя пустое или с пробелом (`@имя` не набрать) — 400.
    for name in ["", "  ", "two words"] {
        let (status, _) = admin.post("/users", json!({ "name": name })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name:?}");
    }
}

#[tokio::test]
async fn participant_cannot_create_bot() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, _) = alice.post("/users", json!({"name": "helper"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, list) = alice.get("/users").await;
    assert!(!list.contains("\"helper\""));
}

#[tokio::test]
async fn bot_with_name_taken_by_another_user_is_not_created() {
    let mut state = test_state(true).await;
    let (token_url, users_url) = mock_keycloak().await;
    state.config.sso = Some(crate::config::SsoConfig {
        enabled: true,
        jwks_url: Some("http://unused/certs".into()),
        token_url: Some(token_url),
        client_id: Some("aga".into()),
        client_secret: Some("aga-secret".into()),
        users_url: Some(users_url),
        ..Default::default()
    });
    let admin = admin(&state);
    create_bot(&state, "helper").await;
    // Вошедший человек, ещё не входивший пользователь realm (coder) и
    // другой бот — имя занято.
    for name in ["root", "coder", "helper"] {
        let (status, _) = admin.post("/users", json!({ "name": name })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{name}");
    }
    let (_, body) = admin.get("/users").await;
    let users: Vec<Value> = serde_json::from_str(&body).unwrap();
    for name in ["root", "coder", "helper"] {
        assert_eq!(users.iter().filter(|u| u["name"] == name).count(), 1);
    }
}

#[tokio::test]
async fn user_with_name_differing_only_in_case_is_not_created() {
    let state = test_state(true).await;
    let admin = admin(&state);
    create_bot(&state, "Маша").await;
    for name in ["маша", "МАША"] {
        let (status, _) = admin.post("/users", json!({ "name": name })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{name}");
        let person = json!({"name": name, "password": "pass"});
        let (status, _) = admin.post("/users/local", person).await;
        assert_eq!(status, StatusCode::CONFLICT, "{name}");
    }
}

#[tokio::test]
async fn user_named_team_or_here_is_not_created() {
    let state = test_state(true).await;
    let admin = admin(&state);
    for name in ["team", "Here"] {
        let (status, _) = admin.post("/users", json!({ "name": name })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{name}");
        let person = json!({"name": name, "password": "pass"});
        let (status, _) = admin.post("/users/local", person).await;
        assert_eq!(status, StatusCode::CONFLICT, "{name}");
        // И учётка Keycloak с таким логином под этим именем не входит.
        let person = login_as(&state, "kc-common", name, &["participant"]);
        assert_eq!(person.get("/users/me").await.0, StatusCode::CONFLICT);
    }
    let (_, list) = admin.get("/users").await;
    let users: Vec<Value> = serde_json::from_str(&list).unwrap();
    assert!(users
        .iter()
        .all(|u| u["name"] != "team" && u["name"] != "Here"));
}

#[tokio::test]
async fn keycloak_person_signs_in_as_bot_whose_name_differs_only_in_case() {
    let state = test_state(true).await;
    let bot = create_bot(&state, "Ops").await;
    // Keycloak хранит логины строчными.
    let person = login_as(&state, "kc-ops", "ops", &["participant"]);
    // И первый вход, и следующий; имя бота от входа не меняется.
    for _ in 0..2 {
        let (status, body) = person.get("/users/me").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(parse(&body)["id"], bot);
        assert_eq!(parse(&body)["name"], "Ops");
    }
}

#[tokio::test]
async fn keycloak_person_with_bot_login_signs_in_as_that_bot() {
    let state = test_state(true).await;
    let bot = create_bot(&state, "helper").await;
    // Человек с логином helper (своя учётка Keycloak, sub — её id) входит
    // под ботом — второго пользователя с тем же именем нет.
    let person = login_as(&state, "kc-helper", "helper", &["participant"]);
    let (status, body) = person.get("/users/me").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["id"], bot);
    // По виду пользователя интерфейс предупреждает: это пользователь бота.
    assert_eq!(parse(&body)["kind"], "bot");
    // Следующий вход той же учёткой — тот же бот.
    let (_, again) = person.get("/users/me").await;
    assert_eq!(parse(&again)["id"], bot);
    let (_, list) = person.get("/users").await;
    let users: Vec<Value> = serde_json::from_str(&list).unwrap();
    assert_eq!(users.iter().filter(|u| u["name"] == "helper").count(), 1);
}

#[tokio::test]
async fn admin_deactivates_user() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let alice = alice(&state).id().await;
    let bot = create_bot(&state, "helper").await;
    for id in [alice, bot] {
        let (status, body) = set_active(&admin, id, false).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(user(&state, id).await["active"], false);
        // И активирует снова.
        set_active(&admin, id, true).await;
        assert_eq!(user(&state, id).await["active"], true);
    }
    let (status, _) = set_active(&admin, 999, false).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn participant_cannot_deactivate_user() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = participant(&state, "bob").id().await;
    let bot = create_bot(&state, "helper").await;
    for id in [bob, bot] {
        let (status, _) = set_active(&alice, id, false).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(user(&state, id).await["active"], true);
    }
}

/// Чат проекта, где alice и bob — в команде; bob деактивирован. (id чата, первое сообщение)
async fn chat_with_deactivated_bob(state: &AppState) -> (i64, i64) {
    let alice = alice(state);
    let bob = participant(state, "bob");
    let bob_id = bob.id().await;
    let team = alice.team().await;
    join_team(state, team, bob_id).await;
    let chat = alice.chat_in(team).await;
    let (_, body) = alice.say(chat, "привет").await;
    let first = parse(&body)["message"]["id"].as_i64().unwrap();
    let (status, _) = set_active(&admin(state), bob_id, false).await;
    assert_eq!(status, StatusCode::OK);
    (chat, first)
}

#[tokio::test]
async fn deactivated_user_signs_in_and_reads_chats() {
    let state = test_state(true).await;
    let (chat, _) = chat_with_deactivated_bob(&state).await;
    let bob = participant(&state, "bob");
    let (status, body) = bob.get("/users/me").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["active"], false);
    let (status, body) = bob.get(format!("/chats/{chat}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("привет"));
    let (status, _) = bob.get("/chats").await;
    assert_eq!(status, StatusCode::OK);
}

/// Настройки веб-клиента помнит пользователь, а не браузер: другой его вход видит
/// те же, другой человек — свои.
#[tokio::test]
async fn preferences_are_remembered_for_the_user() {
    let state = test_state(true).await;
    let of = |who: Client| async move {
        let (_, body) = who.get("/users/me").await;
        parse(&body)["preferences"].clone()
    };
    let alice = participant(&state, "alice");
    assert_eq!(of(alice.clone()).await, json!({}));
    let set = |name: &str, value: Value| {
        let uri = format!("/users/me/preferences/{name}");
        let alice = alice.clone();
        async move { alice.put(uri, json!({ "value": value })).await.0 }
    };
    for (name, value) in [
        ("fold-archive", json!(true)),
        ("lang", json!("en")),
        ("project", json!(7)),
        ("fold-archive", json!(false)),
    ] {
        assert_eq!(set(name, value).await, StatusCode::OK);
    }
    let other_device = participant(&state, "alice");
    let expected = json!({ "fold-archive": false, "lang": "en", "project": 7 });
    assert_eq!(of(other_device).await, expected);
    assert_eq!(of(participant(&state, "bob")).await, json!({}));

    let long = "x".repeat(65);
    assert_eq!(set(&long, json!(1)).await, StatusCode::BAD_REQUEST);
    assert_eq!(set("lang", json!(long)).await, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn deactivated_user_cannot_write_in_chats() {
    let state = test_state(true).await;
    let (chat, first) = chat_with_deactivated_bob(&state).await;
    let bob = participant(&state, "bob");
    let (status, _) = bob.say(chat, "я тут").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = bob
        .post(
            format!("/messages/{first}/thread"),
            json!({"title": "нить", "body": "текст"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // И новой сессии не заводит.
    let team = bob.team().await;
    let (status, body) = admin(&state)
        .post("/projects", json!({"name": "d", "team_id": team}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let project = parse(&body)["id"].clone();
    let (status, _) = bob
        .post("/sessions", json!({ "project_id": project }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Глобальный админ, деактивированный, тоже никуда не пишет.
    let admin = admin(&state);
    let admin_id = admin.id().await;
    let other_admin = signed_in(&state, "boss", &["admin"]);
    set_active(&other_admin, admin_id, false).await;
    let (status, _) = admin.say(chat, "сверху").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn deactivated_user_cannot_change_catalog_or_own_agent() {
    let state = test_state(true).await;
    let bob = participant(&state, "bob");
    let bob_id = bob.id().await;
    let item = json!({"name": "review", "content": "v1"});
    let skill = bob.create("/skills", item.clone()).await;
    let shortcut = bob.create("/shortcuts", item).await;
    let agent = bob.create("/agents", agent_json(bob_id)).await;
    let admin = admin(&state);
    let (status, _) = set_active(&admin, bob_id, false).await;
    assert_eq!(status, StatusCode::OK);

    let new = json!({"name": "new", "content": "x"});
    let edit = json!({"content": "v2"});
    for (what, (status, _)) in [
        ("новый скилл", bob.post("/skills", new.clone()).await),
        ("новое сокращение", bob.post("/shortcuts", new).await),
        (
            "правка скилла",
            bob.patch(format!("/skills/{skill}"), edit.clone()).await,
        ),
        (
            "правка сокращения",
            bob.patch(format!("/shortcuts/{shortcut}"), edit).await,
        ),
        (
            "удаление скилла",
            bob.delete(format!("/skills/{skill}")).await,
        ),
        (
            "удаление сокращения",
            bob.delete(format!("/shortcuts/{shortcut}")).await,
        ),
        (
            "настройка агента",
            bob.patch(format!("/agents/{agent}"), agent_json(bob_id))
                .await,
        ),
        (
            "включение агента",
            bob.post(format!("/agents/{agent}/enabled"), json!({"enabled": true}))
                .await,
        ),
    ] {
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}");
    }
    // Читает по-прежнему.
    let (status, body) = bob.get(format!("/skills/{skill}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["content"], "v1");
}
