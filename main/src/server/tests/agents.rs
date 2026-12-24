//! Агенты: человек настраивает агента на себе, ботов — глобальный админ;
//! один агент на пользователя; выключатель; удаления нет.

use super::*;

async fn bind(
    state: &AppState,
    headers: &HeaderMap,
    body: serde_json::Value,
) -> (StatusCode, String) {
    post_json("/agents", headers, state.clone(), body).await
}

async fn bind_ok(state: &AppState, headers: &HeaderMap, user: i64) -> i64 {
    let (status, body) = bind(state, headers, agent_json(user)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    json_get(&body, &["id"]).unwrap().as_i64().unwrap()
}

async fn edit(
    state: &AppState,
    headers: &HeaderMap,
    agent: i64,
    body: serde_json::Value,
) -> (StatusCode, String) {
    patch_json(&format!("/agents/{agent}"), headers, state.clone(), body).await
}

async fn toggle(
    state: &AppState,
    headers: &HeaderMap,
    agent: i64,
    enabled: bool,
) -> (StatusCode, String) {
    post_json(
        &format!("/agents/{agent}/enabled"),
        headers,
        state.clone(),
        serde_json::json!({ "enabled": enabled }),
    )
    .await
}

/// Настройки агента из `GET /agents/:id`.
async fn agent_body(state: &AppState, agent: i64) -> String {
    let (status, body) = get(
        &format!("/agents/{agent}"),
        &auth_headers("root", &["admin"]),
        state.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body
}

#[tokio::test]
async fn user_binds_agent_to_themselves() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let (status, body) = bind(&state, &alice, agent_json(alice_id)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["user_id"]).unwrap(), alice_id);
    assert_eq!(json_get(&body, &["user_name"]).unwrap(), "alice");
    assert_eq!(json_get(&body, &["enabled"]).unwrap(), true);
    // Админ — тоже человек: агента на себе он привязывает так же.
    let admin = auth_headers("root", &["admin"]);
    let admin_id = user_id(&state, &admin).await;
    bind_ok(&state, &admin, admin_id).await;
    cleanup(&file).await;
}

#[tokio::test]
async fn user_cannot_bind_agent_to_another_user() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob_id = user_id(&state, &auth_headers("bob", &["participant"])).await;
    let bot = create_bot(&state, "helper").await;
    // Ни к человеку (писал бы от его имени), ни к боту.
    for user in [bob_id, bot] {
        let (status, _) = bind(&state, &alice, agent_json(user)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    // Неизвестный пользователь — 400.
    let (status, _) = bind(&state, &alice, agent_json(999)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, body) = get("/agents", &alice, state.clone()).await;
    assert_eq!(body, "[]");
    cleanup(&file).await;
}

#[tokio::test]
async fn user_changes_settings_of_own_agent() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    let mut spec = agent_json(alice_id);
    spec["description"] = serde_json::json!("Новые правила");
    spec["max_iterations"] = serde_json::json!(7);
    let (status, body) = edit(&state, &alice, agent, spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = agent_body(&state, agent).await;
    assert_eq!(json_get(&body, &["description"]).unwrap(), "Новые правила");
    assert_eq!(json_get(&body, &["max_iterations"]).unwrap(), 7);
    // Перепривязать агента к другому пользователю нельзя — 400.
    let bob_id = user_id(&state, &auth_headers("bob", &["participant"])).await;
    let (status, _) = edit(&state, &alice, agent, agent_json(bob_id)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    cleanup(&file).await;
}

#[tokio::test]
async fn user_cannot_change_settings_of_someone_elses_agent() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let agent = bind_ok(&state, &bob, bob_id).await;
    let mut spec = agent_json(bob_id);
    spec["description"] = serde_json::json!("чужие правила");
    let (status, _) = edit(&state, &alice, agent, spec.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Агента бота участник тоже не настраивает.
    let bot = create_bot(&state, "helper").await;
    let bot_agent = bind_ok(&state, &auth_headers("root", &["admin"]), bot).await;
    let (status, _) = edit(&state, &alice, bot_agent, agent_json(bot)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body = agent_body(&state, agent).await;
    assert_eq!(
        json_get(&body, &["description"]).unwrap(),
        format!("Правила {bob_id}")
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_cannot_bind_agent_to_human() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let alice_id = user_id(&state, &auth_headers("alice", &["participant"])).await;
    let (status, _) = bind(&state, &admin, agent_json(alice_id)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_cannot_change_settings_of_human_agent() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    let mut spec = agent_json(alice_id);
    spec["description"] = serde_json::json!("правила админа");
    let (status, _) = edit(&state, &admin, agent, spec).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body = agent_body(&state, agent).await;
    assert_eq!(
        json_get(&body, &["description"]).unwrap(),
        format!("Правила {alice_id}")
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_turns_off_agent_of_any_user() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let human_agent = bind_ok(&state, &alice, alice_id).await;
    let bot = create_bot(&state, "helper").await;
    let bot_agent = bind_ok(&state, &admin, bot).await;
    for agent in [human_agent, bot_agent] {
        let (status, body) = toggle(&state, &admin, agent, false).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_get(&body, &["enabled"]).unwrap(), false);
    }
    // Включить агента бота админ может, а агента человека — только сам
    // человек: агент пишет от его имени.
    let (status, _) = toggle(&state, &admin, bot_agent, true).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = toggle(&state, &admin, human_agent, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body = agent_body(&state, human_agent).await;
    assert_eq!(json_get(&body, &["enabled"]).unwrap(), false);
    cleanup(&file).await;
}

#[tokio::test]
async fn neither_admin_nor_user_can_delete_agent() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    for who in [&alice, &admin] {
        let (status, _) = delete_json(&format!("/agents/{agent}"), who, state.clone()).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }
    agent_body(&state, agent).await;
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_binds_agent_to_bot() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let bot = create_bot(&state, "helper").await;
    let (status, body) = bind(&state, &admin, agent_json(bot)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["user_id"]).unwrap(), bot);
    assert_eq!(json_get(&body, &["user_name"]).unwrap(), "helper");
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_changes_settings_of_bot_agent() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let bot = create_bot(&state, "helper").await;
    let agent = bind_ok(&state, &admin, bot).await;
    let mut spec = agent_json(bot);
    spec["description"] = serde_json::json!("Правила бота");
    spec["max_iterations"] = serde_json::json!(7);
    let (status, body) = edit(&state, &admin, agent, spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = agent_body(&state, agent).await;
    assert_eq!(json_get(&body, &["description"]).unwrap(), "Правила бота");
    assert_eq!(json_get(&body, &["max_iterations"]).unwrap(), 7);
    cleanup(&file).await;
}

#[tokio::test]
async fn user_with_agent_cannot_get_second_agent() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    bind_ok(&state, &alice, alice_id).await;
    let (status, _) = bind(&state, &alice, agent_json(alice_id)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let admin = auth_headers("root", &["admin"]);
    let bot = create_bot(&state, "helper").await;
    bind_ok(&state, &admin, bot).await;
    let (status, _) = bind(&state, &admin, agent_json(bot)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    cleanup(&file).await;
}

#[tokio::test]
async fn user_turns_off_agent_bound_to_them() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    let (status, body) = toggle(&state, &alice, agent, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_get(&body, &["enabled"]).unwrap(), false);
    let (_, body) = get(&format!("/agents/{agent}"), &alice, state.clone()).await;
    assert_eq!(json_get(&body, &["enabled"]).unwrap(), false);
    // И включает обратно.
    let (status, body) = toggle(&state, &alice, agent, true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_get(&body, &["enabled"]).unwrap(), true);
    cleanup(&file).await;
}

#[tokio::test]
async fn user_cannot_toggle_someone_elses_agent() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let bob = auth_headers("bob", &["participant"]);
    let agent = bind_ok(&state, &alice, alice_id).await;
    let (status, _) = toggle(&state, &bob, agent, false).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get(&format!("/agents/{agent}"), &bob, state.clone()).await;
    assert_eq!(json_get(&body, &["enabled"]).unwrap(), true);
    cleanup(&file).await;
}

/// Данные страницы агентов: пользователь агента, включён ли он и настройки.
#[tokio::test]
async fn agents_list_shows_user_state_and_settings() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let skill = post_json(
        "/skills",
        &admin,
        state.clone(),
        serde_json::json!({"name": "review", "content": "чеклист"}),
    )
    .await;
    assert_eq!(skill.0, StatusCode::OK, "{}", skill.1);
    let coder = create_bot(&state, "coder").await;
    let mut agent = agent_json(coder);
    agent["skills"] = serde_json::json!(["review"]);
    agent["enabled"] = serde_json::json!(false);
    let (status, _) = bind(&state, &admin, agent).await;
    assert_eq!(status, StatusCode::OK);
    let alice = auth_headers("alice", &["participant"]);
    let (status, body) = get("/agents", &alice, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let agents: serde_json::Value = serde_json::from_str(&body).unwrap();
    let a = &agents[0];
    assert_eq!(a["user_name"], "coder");
    assert_eq!(a["enabled"], false);
    assert_eq!(a["description"], format!("Правила {coder}"));
    assert_eq!(a["skills"], serde_json::json!(["review"]));
    assert_eq!(a["max_iterations"], 3);
    cleanup(&file).await;
}

/// Список в запросе старого клиента не мешает сохранить агента.
#[tokio::test]
async fn agent_has_no_tool_list_in_api() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let mut spec = agent_json(alice_id);
    spec["tools"] = serde_json::json!(["git"]);
    let (status, body) = bind(&state, &alice, spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = get("/agents", &alice, state.clone()).await;
    let agents: serde_json::Value = serde_json::from_str(&list).unwrap();
    assert_eq!(agents[0]["user_id"], alice_id);
    assert!(agents[0].get("tools").is_none(), "{list}");
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_sets_are_gone_from_api() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    for uri in ["/agent-sets", "/agent-sets/1", "/projects/1/agent-set"] {
        let (status, _) = get(uri, &admin, state.clone()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (status, _) = post_json(
        "/agent-sets",
        &admin,
        state.clone(),
        serde_json::json!({"name": "ops", "agents": []}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn human_admin_assigns_agent_as_admin() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    // Участник назначить агента-админом не может.
    let (status, _) = post_json(
        &format!("/agents/{agent}/admin"),
        &alice,
        state.clone(),
        serde_json::json!({"admin": true}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Человек-админ назначает.
    let admin = auth_headers("root", &["admin"]);
    let (status, body) = post_json(
        &format!("/agents/{agent}/admin"),
        &admin,
        state.clone(),
        serde_json::json!({"admin": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["is_admin"]).unwrap(), true);
    let body = agent_body(&state, agent).await;
    assert_eq!(json_get(&body, &["is_admin"]).unwrap(), true);
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_agent_can_be_bound_to_non_admin_user() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    // Пользователь alice — обычный участник, не админ.
    assert!(!state.chat_store.is_super_user(alice_id).await.unwrap());
    let agent = bind_ok(&state, &alice, alice_id).await;
    let admin = auth_headers("root", &["admin"]);
    let (status, body) = post_json(
        &format!("/agents/{agent}/admin"),
        &admin,
        state.clone(),
        serde_json::json!({"admin": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["user_name"]).unwrap(), "alice");
    assert_eq!(json_get(&body, &["is_admin"]).unwrap(), true);
    cleanup(&file).await;
}
