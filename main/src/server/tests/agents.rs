//! Агенты: человек настраивает агента на себе, ботов — глобальный админ;
//! один агент на пользователя; выключатель; удаления нет.

use super::*;

async fn bind(client: &Client, body: Value) -> (StatusCode, String) {
    client.post("/agents", body).await
}

async fn bind_ok(client: &Client, user: i64) -> i64 {
    let (status, body) = bind(client, agent_json(user)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["id"].as_i64().unwrap()
}

async fn edit(client: &Client, agent: i64, body: Value) -> (StatusCode, String) {
    client.patch(format!("/agents/{agent}"), body).await
}

async fn toggle(client: &Client, agent: i64, enabled: bool) -> (StatusCode, String) {
    client
        .post(
            format!("/agents/{agent}/enabled"),
            json!({ "enabled": enabled }),
        )
        .await
}

/// Настройки агента из `GET /agents/:id`.
async fn agent_body(state: &AppState, agent: i64) -> String {
    let (status, body) = admin(state).get(format!("/agents/{agent}")).await;
    assert_eq!(status, StatusCode::OK);
    body
}

#[tokio::test]
async fn user_binds_agent_to_themselves() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let (status, body) = bind(&alice, agent_json(alice_id)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["user_id"], alice_id);
    assert_eq!(parse(&body)["user_name"], "alice");
    assert_eq!(parse(&body)["enabled"], true);
    // Админ — тоже человек: агента на себе он привязывает так же.
    let admin = admin(&state);
    let admin_id = admin.id().await;
    bind_ok(&admin, admin_id).await;
}

#[tokio::test]
async fn user_cannot_bind_agent_to_another_user() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob_id = participant(&state, "bob").id().await;
    let bot = create_bot(&state, "helper").await;
    // Ни к человеку (писал бы от его имени), ни к боту.
    for user in [bob_id, bot] {
        let (status, _) = bind(&alice, agent_json(user)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    // Неизвестный пользователь — 400.
    let (status, _) = bind(&alice, agent_json(999)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, body) = alice.get("/agents").await;
    assert_eq!(body, "[]");
}

#[tokio::test]
async fn user_changes_settings_of_own_agent() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let agent = bind_ok(&alice, alice_id).await;
    let mut spec = agent_json(alice_id);
    spec["description"] = json!("Новые правила");
    spec["max_iterations"] = json!(7);
    let (status, body) = edit(&alice, agent, spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["description"], "Новые правила");
    assert_eq!(parse(&body)["max_iterations"], 7);
    // Перепривязать агента к другому пользователю нельзя — 400.
    let bob_id = participant(&state, "bob").id().await;
    let (status, _) = edit(&alice, agent, agent_json(bob_id)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn user_cannot_change_settings_of_someone_elses_agent() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = participant(&state, "bob");
    let bob_id = bob.id().await;
    let agent = bind_ok(&bob, bob_id).await;
    let mut spec = agent_json(bob_id);
    spec["description"] = json!("чужие правила");
    let (status, _) = edit(&alice, agent, spec.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Агента бота участник тоже не настраивает.
    let bot = create_bot(&state, "helper").await;
    let bot_agent = bind_ok(&admin(&state), bot).await;
    let (status, _) = edit(&alice, bot_agent, agent_json(bot)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["description"], format!("Правила {bob_id}"));
}

#[tokio::test]
async fn admin_cannot_bind_agent_to_human() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let alice_id = alice(&state).id().await;
    let (status, _) = bind(&admin, agent_json(alice_id)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn admin_cannot_change_settings_of_human_agent() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let agent = bind_ok(&alice, alice_id).await;
    let mut spec = agent_json(alice_id);
    spec["description"] = json!("правила админа");
    let (status, _) = edit(&admin, agent, spec).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["description"], format!("Правила {alice_id}"));
}

#[tokio::test]
async fn admin_turns_off_agent_of_any_user() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let human_agent = bind_ok(&alice, alice_id).await;
    let bot = create_bot(&state, "helper").await;
    let bot_agent = bind_ok(&admin, bot).await;
    for agent in [human_agent, bot_agent] {
        let (status, body) = toggle(&admin, agent, false).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(parse(&body)["enabled"], false);
    }
    // Включить агента бота админ может, а агента человека — только сам
    // человек: агент пишет от его имени.
    let (status, _) = toggle(&admin, bot_agent, true).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = toggle(&admin, human_agent, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body = agent_body(&state, human_agent).await;
    assert_eq!(parse(&body)["enabled"], false);
}

#[tokio::test]
async fn neither_admin_nor_user_can_delete_agent() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let agent = bind_ok(&alice, alice_id).await;
    for who in [&alice, &admin] {
        let (status, _) = who.delete(format!("/agents/{agent}")).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }
    agent_body(&state, agent).await;
}

#[tokio::test]
async fn admin_binds_agent_to_bot() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let bot = create_bot(&state, "helper").await;
    let (status, body) = bind(&admin, agent_json(bot)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["user_id"], bot);
    assert_eq!(parse(&body)["user_name"], "helper");
}

#[tokio::test]
async fn admin_changes_settings_of_bot_agent() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let bot = create_bot(&state, "helper").await;
    let agent = bind_ok(&admin, bot).await;
    let mut spec = agent_json(bot);
    spec["description"] = json!("Правила бота");
    spec["max_iterations"] = json!(7);
    let (status, body) = edit(&admin, agent, spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["description"], "Правила бота");
    assert_eq!(parse(&body)["max_iterations"], 7);
}

#[tokio::test]
async fn user_with_agent_cannot_get_second_agent() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    bind_ok(&alice, alice_id).await;
    let (status, _) = bind(&alice, agent_json(alice_id)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let admin = admin(&state);
    let bot = create_bot(&state, "helper").await;
    bind_ok(&admin, bot).await;
    let (status, _) = bind(&admin, agent_json(bot)).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn user_turns_off_agent_bound_to_them() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let agent = bind_ok(&alice, alice_id).await;
    let (status, body) = toggle(&alice, agent, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["enabled"], false);
    let (_, body) = alice.get(format!("/agents/{agent}")).await;
    assert_eq!(parse(&body)["enabled"], false);
    // И включает обратно.
    let (status, body) = toggle(&alice, agent, true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["enabled"], true);
}

#[tokio::test]
async fn user_cannot_toggle_someone_elses_agent() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let bob = participant(&state, "bob");
    let agent = bind_ok(&alice, alice_id).await;
    let (status, _) = toggle(&bob, agent, false).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = bob.get(format!("/agents/{agent}")).await;
    assert_eq!(parse(&body)["enabled"], true);
}

/// Данные страницы агентов: пользователь агента, включён ли он и настройки.
#[tokio::test]
async fn agents_list_shows_user_state_and_settings() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let skill = admin
        .post("/skills", json!({"name": "review", "content": "чеклист"}))
        .await;
    assert_eq!(skill.0, StatusCode::OK, "{}", skill.1);
    let coder = create_bot(&state, "coder").await;
    let mut agent = agent_json(coder);
    agent["skills"] = json!(["review"]);
    agent["enabled"] = json!(false);
    let (status, _) = bind(&admin, agent).await;
    assert_eq!(status, StatusCode::OK);
    let alice = alice(&state);
    let (status, body) = alice.get("/agents").await;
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
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let mut spec = agent_json(alice_id);
    spec["tools"] = json!(["git"]);
    let (status, body) = bind(&alice, spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = alice.get("/agents").await;
    let agents = parse(&list);
    assert_eq!(agents[0]["user_id"], alice_id);
    assert!(agents[0].get("tools").is_none(), "{list}");
}

#[tokio::test]
async fn agent_sets_are_gone_from_api() {
    let state = test_state(true).await;
    let admin = admin(&state);
    for uri in ["/agent-sets", "/agent-sets/1", "/projects/1/agent-set"] {
        let (status, _) = admin.get(uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (status, _) = admin
        .post("/agent-sets", json!({"name": "ops", "agents": []}))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn human_admin_assigns_agent_as_admin_even_of_non_admin_user() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    assert!(!state.chat_store.is_super_user(alice_id).await.unwrap());
    let agent = bind_ok(&alice, alice_id).await;
    // Участник назначить агента-админом не может.
    let (status, _) = alice
        .post(format!("/agents/{agent}/admin"), json!({"admin": true}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Человек-админ назначает.
    let admin = admin(&state);
    let (status, body) = admin
        .post(format!("/agents/{agent}/admin"), json!({"admin": true}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["user_name"], "alice");
    let body = agent_body(&state, agent).await;
    assert_eq!(parse(&body)["is_admin"], true);
}
