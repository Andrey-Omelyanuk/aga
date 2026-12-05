//! Агенты: привязка к пользователю (только глобальный админ), один агент на
//! пользователя, выключатель у пользователя агента.

use super::*;

async fn bind(
    state: &AppState,
    headers: &HeaderMap,
    body: serde_json::Value,
) -> (StatusCode, String) {
    post_json("/agents", headers, state.clone(), body).await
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

#[tokio::test]
async fn global_admin_binds_agent_to_user() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let coder = auth_headers("coder", &["participant"]);
    let coder_id = user_id(&state, &coder).await;
    let (status, body) = bind(&state, &admin, agent_json(coder_id)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["user_id"]).unwrap(), coder_id);
    assert_eq!(json_get(&body, &["user_name"]).unwrap(), "coder");
    assert_eq!(json_get(&body, &["enabled"]).unwrap(), true);
    // Неизвестный пользователь — 400.
    let (status, _) = bind(&state, &admin, agent_json(999)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_cannot_bind_agent_to_user() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    // Ни к другому (писал бы от его имени), ни к себе.
    for user in [bob_id, alice_id] {
        let (status, _) = bind(&state, &alice, agent_json(user)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    // Чужого агента участник и не перенастраивает, и не удаляет.
    let admin = auth_headers("root", &["admin"]);
    let (_, body) = bind(&state, &admin, agent_json(bob_id)).await;
    let agent = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, _) = patch_json(
        &format!("/agents/{agent}"),
        &alice,
        state.clone(),
        agent_json(alice_id),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = delete_json(&format!("/agents/{agent}"), &alice, state.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get("/agents", &alice, state.clone()).await;
    let agents: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(agents.as_array().unwrap().len(), 1);
    assert_eq!(agents[0]["user_id"], bob_id);
    cleanup(&file).await;
}

#[tokio::test]
async fn user_with_agent_cannot_get_second_agent() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let coder = auth_headers("coder", &["participant"]);
    let coder_id = user_id(&state, &coder).await;
    let reviewer = auth_headers("reviewer", &["participant"]);
    let reviewer_id = user_id(&state, &reviewer).await;
    let (status, _) = bind(&state, &admin, agent_json(coder_id)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = bind(&state, &admin, agent_json(coder_id)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Перепривязать другого агента к занятому пользователю — тоже 409.
    let (_, body) = bind(&state, &admin, agent_json(reviewer_id)).await;
    let second = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, _) = patch_json(
        &format!("/agents/{second}"),
        &admin,
        state.clone(),
        agent_json(coder_id),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    cleanup(&file).await;
}

#[tokio::test]
async fn user_turns_off_agent_bound_to_them() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let (_, body) = bind(&state, &admin, agent_json(alice_id)).await;
    let agent = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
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
    let admin = auth_headers("root", &["admin"]);
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let bob = auth_headers("bob", &["participant"]);
    let (_, body) = bind(&state, &admin, agent_json(alice_id)).await;
    let agent = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, _) = toggle(&state, &bob, agent, false).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get(&format!("/agents/{agent}"), &bob, state.clone()).await;
    assert_eq!(json_get(&body, &["enabled"]).unwrap(), true);
    // Глобальный админ — может.
    let (status, _) = toggle(&state, &admin, agent, false).await;
    assert_eq!(status, StatusCode::OK);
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
    let coder = auth_headers("coder", &["participant"]);
    let coder_id = user_id(&state, &coder).await;
    let mut agent = agent_json(coder_id);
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
    assert_eq!(a["description"], format!("Правила {coder_id}"));
    assert_eq!(a["tools"], serde_json::json!(["git", "make"]));
    assert_eq!(a["skills"], serde_json::json!(["review"]));
    assert_eq!(a["max_iterations"], 3);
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
