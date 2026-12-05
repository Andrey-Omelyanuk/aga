//! Команды: состав с ролями, права на правку состава.

use super::*;

/// Роль пользователя в команде из тела `TeamView` (None — не член).
fn role_of(body: &str, user: i64) -> Option<String> {
    let team: serde_json::Value = serde_json::from_str(body).ok()?;
    team["members"]
        .as_array()?
        .iter()
        .find(|m| m["user_id"] == user)
        .and_then(|m| m["role"].as_str().map(str::to_string))
}

async fn team_body(state: &AppState, headers: &HeaderMap, team: i64) -> String {
    let (status, body) = get(&format!("/teams/{team}"), headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    body
}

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

async fn set_role(
    state: &AppState,
    headers: &HeaderMap,
    team: i64,
    user: i64,
    role: &str,
) -> StatusCode {
    patch_json(
        &format!("/teams/{team}/members/{user}"),
        headers,
        state.clone(),
        serde_json::json!({"role": role}),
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
async fn participant_creates_team_and_becomes_its_admin() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let team = create_team(&alice, &state).await;
    let body = team_body(&state, &alice, team).await;
    assert_eq!(role_of(&body, alice_id).as_deref(), Some("admin"));
    // Пустое имя — 400, занятое — 409.
    let (status, _) = post_json(
        "/teams",
        &alice,
        state.clone(),
        serde_json::json!({"name": " "}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let name = json_get(&body, &["name"]).unwrap();
    let (status, _) = post_json(
        "/teams",
        &alice,
        state.clone(),
        serde_json::json!({ "name": name }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    cleanup(&file).await;
}

#[tokio::test]
async fn team_admin_adds_user_to_team_with_role() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let team = create_team(&alice, &state).await;
    assert_eq!(
        add_member(&state, &alice, team, bob_id, "member").await,
        StatusCode::OK
    );
    let body = team_body(&state, &alice, team).await;
    assert_eq!(role_of(&body, bob_id).as_deref(), Some("member"));
    // Повторно — 409; неизвестная роль или пользователь — 400.
    assert_eq!(
        add_member(&state, &alice, team, bob_id, "admin").await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        add_member(&state, &alice, team, bob_id, "owner").await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        add_member(&state, &alice, team, 999, "member").await,
        StatusCode::BAD_REQUEST
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn team_admin_changes_member_role() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let team = create_team(&alice, &state).await;
    add_member(&state, &alice, team, bob_id, "member").await;
    assert_eq!(
        set_role(&state, &alice, team, bob_id, "admin").await,
        StatusCode::OK
    );
    let body = team_body(&state, &alice, team).await;
    assert_eq!(role_of(&body, bob_id).as_deref(), Some("admin"));
    // Не член команды — 404.
    assert_eq!(
        set_role(&state, &alice, team, 999, "member").await,
        StatusCode::NOT_FOUND
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn team_admin_removes_user_from_team() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let team = create_team(&alice, &state).await;
    add_member(&state, &alice, team, bob_id, "member").await;
    assert_eq!(
        remove_member(&state, &alice, team, bob_id).await,
        StatusCode::OK
    );
    let body = team_body(&state, &alice, team).await;
    assert_eq!(role_of(&body, bob_id), None);
    cleanup(&file).await;
}

#[tokio::test]
async fn team_member_without_admin_role_cannot_change_team() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let carol = auth_headers("carol", &["participant"]);
    let carol_id = user_id(&state, &carol).await;
    let team = create_team(&alice, &state).await;
    add_member(&state, &alice, team, bob_id, "member").await;
    assert_eq!(
        add_member(&state, &bob, team, carol_id, "member").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        set_role(&state, &bob, team, bob_id, "admin").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        remove_member(&state, &bob, team, alice_id).await,
        StatusCode::FORBIDDEN
    );
    // Не член команды — тоже нет.
    assert_eq!(
        add_member(&state, &carol, team, carol_id, "admin").await,
        StatusCode::FORBIDDEN
    );
    let body = team_body(&state, &alice, team).await;
    assert_eq!(role_of(&body, alice_id).as_deref(), Some("admin"));
    assert_eq!(role_of(&body, bob_id).as_deref(), Some("member"));
    assert_eq!(role_of(&body, carol_id), None);
    cleanup(&file).await;
}

#[tokio::test]
async fn last_team_admin_cannot_be_removed_or_demoted() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let team = create_team(&alice, &state).await;
    add_member(&state, &alice, team, bob_id, "member").await;
    assert_eq!(
        set_role(&state, &alice, team, alice_id, "member").await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        remove_member(&state, &alice, team, alice_id).await,
        StatusCode::CONFLICT
    );
    // Второй админ появился — первого можно и разжаловать.
    set_role(&state, &alice, team, bob_id, "admin").await;
    assert_eq!(
        set_role(&state, &alice, team, alice_id, "member").await,
        StatusCode::OK
    );
    let body = team_body(&state, &alice, team).await;
    assert_eq!(role_of(&body, alice_id).as_deref(), Some("member"));
    cleanup(&file).await;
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
        set_role(&state, &admin, team, bob_id, "admin").await,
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
