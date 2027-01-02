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
    let (status, cfg) = anonymous(&state).get("/auth/config").await;
    assert_eq!(status, StatusCode::OK);
    assert!(cfg.contains("\"local_enabled\":true"), "{cfg}");
    assert!(cfg.contains("\"sso_enabled\":false"), "{cfg}");

    let (status, _) = anonymous(&state)
        .post(
            "/auth/login",
            json!({"username": "alice", "password": "wrong"}),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = anonymous(&state)
        .post(
            "/auth/login",
            json!({"username": "alice", "password": "alice-pass"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let json = parse(&body);
    let access = json["access_token"].as_str().unwrap().to_string();
    let refresh = json["refresh_token"].as_str().unwrap().to_string();

    let client = bearer(&state, &access);
    let (status, me) = client.get("/users/me").await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(parse(&me)["id"], alice);
    assert_eq!(parse(&me)["name"], "alice");

    // Refresh-токен даёт новую пару и тоже работает.
    let (status, body) = anonymous(&state)
        .post("/auth/refresh", json!({"refresh_token": refresh}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fresh = parse(&body);
    let token = fresh["access_token"].as_str().unwrap();
    let client = bearer(&state, token);
    let (status, _) = client.get("/users/me").await;
    assert_eq!(status, StatusCode::OK);
}

/// Попытка входа: код и тело ответа.
async fn login(state: &AppState, name: &str, password: &str) -> (StatusCode, String) {
    let body = json!({"username": name, "password": password});
    anonymous(state).post("/auth/login", body).await
}

/// Все неверные пароли подряд, кроме последнего. Сами пароли не сверяются: это
/// намеренно долго.
async fn almost_banned(state: &AppState, name: &str) {
    for _ in 1..crate::chat::MAX_FAILED_LOGINS {
        state.chat_store.start_login(name).await.unwrap();
    }
}

/// Учётка `carol` с паролем `carol-pass`, которую забанили за неверные.
async fn banned_carol(state: &AppState) -> i64 {
    let hash = auth::hash_password("carol-pass");
    let carol = state.chat_store.insert_local_user("carol", false, &hash);
    let carol = carol.await.unwrap();
    almost_banned(state, "carol").await;
    let (status, reason) = login(state, "carol", "wrong").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(reason.contains("вход закрыт"), "{reason}");
    carol
}

#[tokio::test]
async fn fifth_wrong_password_bans_even_with_right_one_until_admin_unbans() {
    let mut state = test_state(true).await;
    let local = enable_local(&mut state);
    let carol = banned_carol(&state).await;
    let (status, _) = login(&state, "carol", "carol-pass").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Открытая раньше сессия живёт: подбирали пароль, а не её.
    let open = bearer(&state, &local.access_token(carol));
    let (status, _) = open.get("/users/me").await;
    assert_eq!(status, StatusCode::OK);

    let (admin, alice) = (admin(&state), alice(&state));
    let (_, seen) = admin.get(&format!("/users/{carol}")).await;
    assert_eq!(parse(&seen)["banned"], true);
    let unban = format!("/users/{carol}/unban");
    let (status, _) = alice.post(&unban, json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, seen) = admin.post(&unban, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(parse(&seen)["banned"], false);
    let (status, _) = login(&state, "carol", "carol-pass").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = admin.post("/users/999/unban", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn new_password_lifts_ban() {
    let mut state = test_state(true).await;
    enable_local(&mut state);
    let carol = banned_carol(&state).await;
    let body = json!({"password": "new-pass"});
    let admin = admin(&state);
    let (_, seen) = admin.post(&format!("/users/{carol}/password"), body).await;
    assert_eq!(parse(&seen)["banned"], false);
    let (status, _) = login(&state, "carol", "new-pass").await;
    assert_eq!(status, StatusCode::OK);
}

/// Считаются ошибки подряд: верный пароль счёт обнуляет, чужие ошибки — не твои.
#[tokio::test]
async fn right_password_starts_count_over() {
    let mut state = test_state(true).await;
    enable_local(&mut state);
    let hash = auth::hash_password("right");
    for name in ["carol", "dave"] {
        let user = state.chat_store.insert_local_user(name, false, &hash);
        user.await.unwrap();
    }
    for _ in 0..2 {
        almost_banned(&state, "carol").await;
        let (status, _) = login(&state, "carol", "right").await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, _) = login(&state, "dave", "right").await;
    assert_eq!(status, StatusCode::OK);
}

/// Запросы, пришедшие разом, не проверяют больше паролей, чем можно.
#[tokio::test]
async fn passwords_tried_at_once_are_all_counted() {
    let mut state = test_state(true).await;
    enable_local(&mut state);
    let hash = auth::hash_password("right");
    let user = state.chat_store.insert_local_user("carol", false, &hash);
    user.await.unwrap();
    for _ in 2..crate::chat::MAX_FAILED_LOGINS {
        state.chat_store.start_login("carol").await.unwrap();
    }
    // Осталось две попытки: первая ошибка — 401, вторая — уже бан.
    let tries = (0..12).map(|_| login(&state, "carol", "wrong"));
    let answers = futures_util::future::join_all(tries).await;
    let wrong = answers
        .iter()
        .filter(|(status, _)| *status == StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.count(), 1);
}

#[tokio::test]
async fn admin_creates_local_user_with_password() {
    let mut state = test_state(true).await;
    enable_local(&mut state);
    let admin = admin(&state);
    let alice = alice(&state);
    let body = json!({"name": "carol", "password": "carol-pass"});
    let (status, _) = alice.post("/users/local", body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, created) = admin.post("/users/local", body).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(parse(&created)["kind"], "human");
    // Имя занято — 409; пустой пароль — 400.
    let (status, _) = admin
        .post("/users/local", json!({"name": "carol", "password": "x"}))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = admin
        .post("/users/local", json!({"name": "dave", "password": ""}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Новый пользователь может войти локально.
    let (status, login) = anonymous(&state)
        .post(
            "/auth/login",
            json!({"username": "carol", "password": "carol-pass"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{login}");
}

/// Создать первого админа: логин и пароль — без входа.
async fn first_admin(state: &AppState, name: &str, password: &str) -> (StatusCode, String) {
    anonymous(state)
        .post(
            "/auth/first-admin",
            json!({"username": name, "password": password}),
        )
        .await
}

/// Предлагает ли страница входа создать первого админа.
async fn needs_admin(state: &AppState) -> Value {
    let (status, body) = anonymous(state).get("/auth/config").await;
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
        .insert_user("helper", "bot", false, None)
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
    let client = bearer(&state, access.as_str().unwrap());
    let (status, me) = client.get("/users/me").await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(parse(&me)["name"], "root");
    // Права админа — сразу: заводит остальных.
    let (status, body) = client.post("/users", json!({"name": "helper"})).await;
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
        ..Default::default()
    });
    assert_eq!(needs_admin(&state).await, false);
    let (status, _) = first_admin(&state, "root", "root-pass").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
