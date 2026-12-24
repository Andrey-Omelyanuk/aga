//! Агенты: человек настраивает агента на себе, ботов — глобальный админ;
//! один агент на пользователя; выключатель; удаления нет.

use super::*;

async fn bind(state: &AppState, headers: &HeaderMap, body: Value) -> (StatusCode, String) {
    post_json("/agents", headers, state, body).await
}

async fn bind_ok(state: &AppState, headers: &HeaderMap, user: i64) -> i64 {
    let (status, body) = bind(state, headers, agent_json(user)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["id"].as_i64().unwrap()
}

async fn edit(
    state: &AppState,
    headers: &HeaderMap,
    agent: i64,
    body: Value,
) -> (StatusCode, String) {
    patch_json(&format!("/agents/{agent}"), headers, state, body).await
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
        state,
        json!({ "enabled": enabled }),
    )
    .await
}

/// Настройки агента из `GET /agents/:id`.
async fn agent_body(state: &AppState, agent: i64) -> String {
    let (status, body) = get(&format!("/agents/{agent}"), &admin(), state).await;
    assert_eq!(status, StatusCode::OK);
    body
}

#[tokio::test]
async fn user_binds_agent_to_themselves() {
    let state = test_state(true).await;
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    let (status, body) = bind(&state, &alice, agent_json(alice_id)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["user_id"], alice_id);
    assert_eq!(parse(&body)["user_name"], "alice");
    assert_eq!(parse(&body)["enabled"], true);
    // Админ — тоже человек: агента на себе он привязывает так же.
    let admin = admin();
    let admin_id = user_id(&state, &admin).await;
    bind_ok(&state, &admin, admin_id).await;
}

#[tokio::test]
async fn user_cannot_bind_agent_to_another_user() {
    let state = test_state(true).await;
    let alice = alice();
    let bob_id = user_id(&state, &participant("bob")).await;
    let bot = create_bot(&state, "helper").await;
    // Ни к человеку (писал бы от его имени), ни к боту.
    for user in [bob_id, bot] {
        let (status, _) = bind(&state, &alice, agent_json(user)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    // Неизвестный пользователь — 400.
    let (status, _) = bind(&state, &alice, agent_json(999)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, body) = get("/agents", &alice, &state).await;
    assert_eq!(body, "[]");
}

#[tokio::test]
async fn user_changes_settings_of_own_agent() {
    let state = test_state(true).await;
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    let mut spec = agent_json(alice_id);
    spec["description"] = json!("Новые правила");
    spec["max_iterations"] = json!(7);
    let (status, body) = edit(&state, &alice, agent, spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["description"], "Новые правила");
    assert_eq!(parse(&body)["max_iterations"], 7);
    // Перепривязать агента к другому пользователю нельзя — 400.
    let bob_id = user_id(&state, &participant("bob")).await;
    let (status, _) = edit(&state, &alice, agent, agent_json(bob_id)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn user_cannot_change_settings_of_someone_elses_agent() {
    let state = test_state(true).await;
    let alice = alice();
    let bob = participant("bob");
    let bob_id = user_id(&state, &bob).await;
    let agent = bind_ok(&state, &bob, bob_id).await;
    let mut spec = agent_json(bob_id);
    spec["description"] = json!("чужие правила");
    let (status, _) = edit(&state, &alice, agent, spec.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Агента бота участник тоже не настраивает.
    let bot = create_bot(&state, "helper").await;
    let bot_agent = bind_ok(&state, &admin(), bot).await;
    let (status, _) = edit(&state, &alice, bot_agent, agent_json(bot)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["description"], format!("Правила {bob_id}"));
}

#[tokio::test]
async fn admin_cannot_bind_agent_to_human() {
    let state = test_state(true).await;
    let admin = admin();
    let alice_id = user_id(&state, &alice()).await;
    let (status, _) = bind(&state, &admin, agent_json(alice_id)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn admin_cannot_change_settings_of_human_agent() {
    let state = test_state(true).await;
    let admin = admin();
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    let mut spec = agent_json(alice_id);
    spec["description"] = json!("правила админа");
    let (status, _) = edit(&state, &admin, agent, spec).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["description"], format!("Правила {alice_id}"));
}

#[tokio::test]
async fn admin_turns_off_agent_of_any_user() {
    let state = test_state(true).await;
    let admin = admin();
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    let human_agent = bind_ok(&state, &alice, alice_id).await;
    let bot = create_bot(&state, "helper").await;
    let bot_agent = bind_ok(&state, &admin, bot).await;
    for agent in [human_agent, bot_agent] {
        let (status, body) = toggle(&state, &admin, agent, false).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(parse(&body)["enabled"], false);
    }
    // Включить агента бота админ может, а агента человека — только сам
    // человек: агент пишет от его имени.
    let (status, _) = toggle(&state, &admin, bot_agent, true).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = toggle(&state, &admin, human_agent, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body = agent_body(&state, human_agent).await;
    assert_eq!(parse(&body)["enabled"], false);
}

#[tokio::test]
async fn neither_admin_nor_user_can_delete_agent() {
    let state = test_state(true).await;
    let admin = admin();
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    for who in [&alice, &admin] {
        let (status, _) = delete_json(&format!("/agents/{agent}"), who, &state).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }
    agent_body(&state, agent).await;
}

#[tokio::test]
async fn admin_binds_agent_to_bot() {
    let state = test_state(true).await;
    let admin = admin();
    let bot = create_bot(&state, "helper").await;
    let (status, body) = bind(&state, &admin, agent_json(bot)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["user_id"], bot);
    assert_eq!(parse(&body)["user_name"], "helper");
}

#[tokio::test]
async fn admin_changes_settings_of_bot_agent() {
    let state = test_state(true).await;
    let admin = admin();
    let bot = create_bot(&state, "helper").await;
    let agent = bind_ok(&state, &admin, bot).await;
    let mut spec = agent_json(bot);
    spec["description"] = json!("Правила бота");
    spec["max_iterations"] = json!(7);
    let (status, body) = edit(&state, &admin, agent, spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["description"], "Правила бота");
    assert_eq!(parse(&body)["max_iterations"], 7);
}

#[tokio::test]
async fn user_with_agent_cannot_get_second_agent() {
    let state = test_state(true).await;
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    bind_ok(&state, &alice, alice_id).await;
    let (status, _) = bind(&state, &alice, agent_json(alice_id)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let admin = admin();
    let bot = create_bot(&state, "helper").await;
    bind_ok(&state, &admin, bot).await;
    let (status, _) = bind(&state, &admin, agent_json(bot)).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn user_turns_off_agent_bound_to_them() {
    let state = test_state(true).await;
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    let (status, body) = toggle(&state, &alice, agent, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["enabled"], false);
    let (_, body) = get(&format!("/agents/{agent}"), &alice, &state).await;
    assert_eq!(parse(&body)["enabled"], false);
    // И включает обратно.
    let (status, body) = toggle(&state, &alice, agent, true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["enabled"], true);
}

#[tokio::test]
async fn user_cannot_toggle_someone_elses_agent() {
    let state = test_state(true).await;
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    let bob = participant("bob");
    let agent = bind_ok(&state, &alice, alice_id).await;
    let (status, _) = toggle(&state, &bob, agent, false).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get(&format!("/agents/{agent}"), &bob, &state).await;
    assert_eq!(parse(&body)["enabled"], true);
}

/// Данные страницы агентов: пользователь агента, включён ли он и настройки.
#[tokio::test]
async fn agents_list_shows_user_state_and_settings() {
    let state = test_state(true).await;
    let admin = admin();
    let skill = post_json(
        "/skills",
        &admin,
        &state,
        json!({"name": "review", "content": "чеклист"}),
    )
    .await;
    assert_eq!(skill.0, StatusCode::OK, "{}", skill.1);
    let coder = create_bot(&state, "coder").await;
    let mut agent = agent_json(coder);
    agent["skills"] = json!(["review"]);
    agent["enabled"] = json!(false);
    let (status, _) = bind(&state, &admin, agent).await;
    assert_eq!(status, StatusCode::OK);
    let alice = alice();
    let (status, body) = get("/agents", &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
    let agents = parse(&body);
    let a = &agents[0];
    assert_eq!(a["user_name"], "coder");
    assert_eq!(a["enabled"], false);
    assert_eq!(a["description"], format!("Правила {coder}"));
    assert_eq!(a["skills"], json!(["review"]));
    assert_eq!(a["max_iterations"], 3);
}

/// Список в запросе старого клиента не мешает сохранить агента.
#[tokio::test]
async fn agent_has_no_tool_list_in_api() {
    let state = test_state(true).await;
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    let mut spec = agent_json(alice_id);
    spec["tools"] = json!(["git"]);
    let (status, body) = bind(&state, &alice, spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = get("/agents", &alice, &state).await;
    let agents = parse(&list);
    assert_eq!(agents[0]["user_id"], alice_id);
    assert!(agents[0].get("tools").is_none(), "{list}");
}

#[tokio::test]
async fn agent_sets_are_gone_from_api() {
    let state = test_state(true).await;
    let admin = admin();
    for uri in ["/agent-sets", "/agent-sets/1", "/projects/1/agent-set"] {
        let (status, _) = get(uri, &admin, &state).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (status, _) = post_json(
        "/agent-sets",
        &admin,
        &state,
        json!({"name": "ops", "agents": []}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn human_admin_assigns_agent_as_admin() {
    let state = test_state(true).await;
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    let agent = bind_ok(&state, &alice, alice_id).await;
    // Участник назначить агента-админом не может.
    let (status, _) = post_json(
        &format!("/agents/{agent}/admin"),
        &alice,
        &state,
        json!({"admin": true}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Человек-админ назначает.
    let admin = admin();
    let (status, body) = post_json(
        &format!("/agents/{agent}/admin"),
        &admin,
        &state,
        json!({"admin": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["is_admin"], true);
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["is_admin"], true);
}

#[tokio::test]
async fn admin_agent_can_be_bound_to_non_admin_user() {
    let state = test_state(true).await;
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    // Пользователь alice — обычный участник, не админ.
    assert!(!state.chat_store.is_super_user(alice_id).await.unwrap());
    let agent = bind_ok(&state, &alice, alice_id).await;
    let admin = admin();
    let (status, body) = post_json(
        &format!("/agents/{agent}/admin"),
        &admin,
        &state,
        json!({"admin": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["user_name"], "alice");
    assert_eq!(parse(&body)["is_admin"], true);
}
