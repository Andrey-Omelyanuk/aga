//! Дежурный бот: назначает его админ, чат называет того, кто ответит.

use super::*;

async fn set_duty(client: &Client, agent: i64, duty: bool) -> (StatusCode, String) {
    let body = json!({ "duty": duty });
    client.post(format!("/agents/{agent}/duty"), body).await
}

/// Бот с агентом; возвращает id бота и агента.
async fn bot_agent(state: &AppState, name: &str) -> (i64, i64) {
    let bot = create_bot(state, name).await;
    let agent = admin(state).create("/agents", agent_json(bot)).await;
    (bot, agent)
}

#[tokio::test]
async fn admin_puts_bot_on_duty() {
    let state = test_state(true).await;
    let (_, agent) = bot_agent(&state, "helper").await;
    let (status, body) = set_duty(&admin(&state), agent, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["is_duty"], true);
    // Повторное назначение ничего не меняет.
    let (status, _) = set_duty(&admin(&state), agent, true).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = set_duty(&admin(&state), 999, true).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn admin_takes_bot_off_duty() {
    let state = test_state(true).await;
    let (_, agent) = bot_agent(&state, "helper").await;
    set_duty(&admin(&state), agent, true).await;
    let (status, body) = set_duty(&admin(&state), agent, false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["is_duty"], false);
}

#[tokio::test]
async fn participant_does_not_put_bot_on_duty() {
    let state = test_state(true).await;
    let (_, agent) = bot_agent(&state, "helper").await;
    let (status, _) = set_duty(&alice(&state), agent, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn agent_of_person_cannot_be_put_on_duty() {
    let state = test_state(true).await;
    for person in [alice(&state), admin(&state)] {
        let agent = agent_json(person.id().await);
        let agent = person.create("/agents", agent).await;
        let (status, body) = set_duty(&admin(&state), agent, true).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    let on_duty = state.platform.list_duty_agents().await.unwrap();
    assert!(on_duty.is_empty());
}

#[tokio::test]
async fn superadmin_is_never_on_duty() {
    let state = test_state(true).await;
    let (_, agent) = bot_agent(&state, "root-bot").await;
    set_duty(&admin(&state), agent, true).await;
    // Назначение суперадмином снимает с дежурства, обратно не назначить.
    let uri = format!("/agents/{agent}/superadmin");
    let (_, body) = admin(&state).post(uri, json!({"superadmin": true})).await;
    assert_eq!(parse(&body)["is_duty"], false, "{body}");
    let (status, _) = set_duty(&admin(&state), agent, true).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn team_admin_can_be_on_duty() {
    let state = test_state(true).await;
    let (_, agent) = bot_agent(&state, "ops").await;
    let uri = format!("/agents/{agent}/admin");
    admin(&state).post(uri, json!({"admin": true})).await;
    let (_, body) = set_duty(&admin(&state), agent, true).await;
    let agent = parse(&body);
    assert_eq!(
        (&agent["is_admin"], &agent["is_duty"]),
        (&json!(true), &json!(true))
    );
}

#[tokio::test]
async fn chat_names_duty_bot_who_will_answer_the_viewer() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let (bot, agent) = bot_agent(&state, "helper").await;
    set_duty(&admin(&state), agent, true).await;
    let uri = format!("/chats/{chat}");
    let duty = |body: String| parse(&body)["duty"].clone();
    // Бот не в команде проекта — не ответит.
    let (_, body) = alice(&state).get(&uri).await;
    assert_eq!(duty(body), Value::Null);

    let team = state
        .platform
        .get_project(project)
        .await
        .unwrap()
        .unwrap()
        .team_ids[0];
    let member = json!({ "user_id": bot });
    let added = admin(&state)
        .post(format!("/teams/{team}/members"), member)
        .await;
    assert_eq!(added.0, StatusCode::OK, "{}", added.1);
    let (_, body) = alice(&state).get(&uri).await;
    assert_eq!(duty(body), "helper");
    // Кто в чат не пишет, тому и отвечать не на что.
    let (_, body) = participant(&state, "stranger").get(&uri).await;
    assert_eq!(duty(body), Value::Null);
}
