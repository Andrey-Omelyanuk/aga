//! Команды: состав с ролями, права на правку состава.

use super::*;

async fn add_member(
    state: &AppState,
    headers: &HeaderMap,
    team: i64,
    user: i64,
    role: &str,
) -> StatusCode {
    post_json(
        &format!("/teams/{team}/members"),
        headers,
        state.clone(),
        serde_json::json!({"user_id": user, "role": role}),
    )
    .await
    .0
}

async fn remove_member(state: &AppState, headers: &HeaderMap, team: i64, user: i64) -> StatusCode {
    delete_json(
        &format!("/teams/{team}/members/{user}"),
        headers,
        state.clone(),
    )
    .await
    .0
}

#[tokio::test]
async fn global_admin_changes_any_team() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let admin = auth_headers("root", &["admin"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let team = create_team(&alice, &state).await;
    // Глобальный админ не в команде, но правит её состав.
    assert_eq!(
        add_member(&state, &admin, team, bob_id, "member").await,
        StatusCode::OK
    );
    assert_eq!(
        remove_member(&state, &admin, team, bob_id).await,
        StatusCode::OK
    );
    cleanup(&file).await;
}

/// Данные страницы команд: команды с составом (имена и роли) и проектами.
#[tokio::test]
async fn teams_list_shows_members_roles_and_projects() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let team = create_team(&alice, &state).await;
    add_member(&state, &alice, team, bob_id, "member").await;
    let (status, _) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({"git_url": "https://example.com/t.git", "team_id": team}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = get("/teams", &bob, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let teams: serde_json::Value = serde_json::from_str(&body).unwrap();
    let t = &teams[0];
    assert_eq!(t["id"], team);
    let members: Vec<(String, String)> = t["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["name"].as_str().unwrap().to_string(),
                m["role"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        members,
        vec![
            ("alice".to_string(), "admin".to_string()),
            ("bob".to_string(), "member".to_string())
        ]
    );
    assert_eq!(t["projects"][0]["git_url"], "https://example.com/t.git");
    cleanup(&file).await;
}
