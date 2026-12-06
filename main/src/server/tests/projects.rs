//! Проекты и их команда.

use super::*;

#[tokio::test]
async fn participant_sees_all_projects_via_api() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    let team = create_team(&headers, &state).await;
    let (_, _) = post_json(
        "/projects",
        &headers,
        state.clone(),
        serde_json::json!({"name": "a", "team_id": team}),
    )
    .await;
    let (status, _) = get("/projects", &headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_creates_project_visible_to_others() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    let (status, _) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({"name": "a", "team_id": team}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Проект виден другому участнику.
    let bob = auth_headers("bob", &["participant"]);
    let (status, body) = get("/projects", &bob, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"name\":\"a\""), "{body}");
    cleanup(&file).await;
}

/// Создать проект с командой от имени `headers`: (статус, тело).
async fn post_project(
    state: &AppState,
    headers: &HeaderMap,
    name: &str,
    team: Option<i64>,
) -> (StatusCode, String) {
    post_json(
        "/projects",
        headers,
        state.clone(),
        serde_json::json!({ "name": name, "team_id": team }),
    )
    .await
}

/// Проект alice в её команде, bob — участник этой команды. (команда, проект)
async fn team_project(state: &AppState, alice: &HeaderMap, bob_id: Option<i64>) -> (i64, i64) {
    let team = create_team(alice, state).await;
    if let Some(bob_id) = bob_id {
        join_team(state, team, bob_id).await;
    }
    let (status, body) = post_project(state, alice, "p", Some(team)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (team, json_get(&body, &["id"]).unwrap().as_i64().unwrap())
}

async fn open_session(state: &AppState, headers: &HeaderMap, project: i64) -> (StatusCode, String) {
    post_json(
        "/sessions",
        headers,
        state.clone(),
        serde_json::json!({ "project_id": project }),
    )
    .await
}

#[tokio::test]
async fn project_is_created_with_team() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    // Без команды или с неизвестной — 400.
    let (status, _) = post_project(&state, &alice, "a", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = post_project(&state, &alice, "a", Some(999)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = post_project(&state, &alice, "a", Some(team)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_get(&body, &["team_id"]).unwrap(), team);
    let id = json_get(&body, &["id"]).unwrap();
    let (_, body) = get(&format!("/projects/{id}"), &alice, state.clone()).await;
    assert_eq!(json_get(&body, &["team_id"]).unwrap(), team);
    cleanup(&file).await;
}

#[tokio::test]
async fn project_is_created_only_with_team_its_author_belongs_to() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let team = create_team(&alice, &state).await;
    let (status, _) = post_project(&state, &bob, "b", Some(team)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Глобальному админу — любая команда.
    let admin = auth_headers("root", &["admin"]);
    let (status, _) = post_project(&state, &admin, "b", Some(team)).await;
    assert_eq!(status, StatusCode::OK);
    cleanup(&file).await;
}

#[tokio::test]
async fn one_team_runs_several_projects() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    for name in ["one", "two"] {
        let (status, _) = post_project(&state, &alice, name, Some(team)).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (_, body) = get(&format!("/teams/{team}"), &alice, state.clone()).await;
    let projects = json_get(&body, &["projects"]).unwrap();
    assert_eq!(projects.as_array().unwrap().len(), 2);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_cannot_change_project_team() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let (team, project) = team_project(&state, &alice, None).await;
    let other = create_team(&alice, &state).await;
    // Член команды проекта (и член новой команды) — всё равно нет.
    let (status, _) = post_json(
        &format!("/projects/{project}/team"),
        &alice,
        state.clone(),
        serde_json::json!({ "team_id": other }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get(&format!("/projects/{project}"), &alice, state.clone()).await;
    assert_eq!(json_get(&body, &["team_id"]).unwrap(), team);
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_changes_project_team() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let admin = auth_headers("root", &["admin"]);
    let (_, project) = team_project(&state, &alice, None).await;
    let bob = auth_headers("bob", &["participant"]);
    let other = create_team(&bob, &state).await;
    // Неизвестная команда — 400, неизвестный проект — 404.
    let (status, _) = post_json(
        &format!("/projects/{project}/team"),
        &admin,
        state.clone(),
        serde_json::json!({ "team_id": 999 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = post_json(
        "/projects/999/team",
        &admin,
        state.clone(),
        serde_json::json!({ "team_id": other }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = post_json(
        &format!("/projects/{project}/team"),
        &admin,
        state.clone(),
        serde_json::json!({ "team_id": other }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_get(&body, &["team_id"]).unwrap(), other);
    cleanup(&file).await;
}

#[tokio::test]
async fn project_team_member_opens_session() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let (_, project) = team_project(&state, &alice, Some(bob_id)).await;
    let (status, body) = open_session(&state, &bob, project).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_get(&body, &["project_id"]).unwrap(), project);
    cleanup(&file).await;
}

#[tokio::test]
async fn user_outside_project_team_cannot_open_session() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let (_, project) = team_project(&state, &alice, None).await;
    let (status, _) = open_session(&state, &bob, project).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    cleanup(&file).await;
}

#[tokio::test]
async fn user_outside_project_team_cannot_write_in_project_chats() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let carol = auth_headers("carol", &["participant"]);
    let (_, project) = team_project(&state, &alice, Some(bob_id)).await;
    let (_, body) = open_session(&state, &alice, project).await;
    let session = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, body) = send_chat_message(session, "начало", &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
    let first = json_get(&body, &["message", "id"])
        .unwrap()
        .as_i64()
        .unwrap();
    // Член команды пишет и в чужую сессию проекта (участником чата не был).
    let (status, _) = send_chat_message(session, "я из команды", &bob, &state).await;
    assert_eq!(status, StatusCode::OK);
    // Вне команды — ни сообщения, ни нити от сообщения.
    let (status, _) = send_chat_message(session, "я со стороны", &carol, &state).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = post_json(
        &format!("/messages/{first}/thread"),
        &carol,
        state.clone(),
        serde_json::json!({"title": "нить", "body": "текст"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Читать — может: видимость открытая.
    let (status, _) = get(&format!("/chats/{session}"), &carol, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    cleanup(&file).await;
}

#[tokio::test]
async fn project_is_created_with_name_and_without_git_repo() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    let (status, body) = post_project(&state, &alice, " app ", Some(team)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["name"]).unwrap(), "app");
    assert_eq!(json_get(&body, &["has_git"]).unwrap(), false);
    assert_eq!(
        json_get(&body, &["git_path"]).unwrap(),
        serde_json::Value::Null
    );
    let id = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    assert!(!state.git.repo_path(id).exists());
    // Без имени проекта нет.
    let (status, _) = post_project(&state, &alice, "  ", Some(team)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    cleanup(&file).await;
}

#[tokio::test]
async fn project_with_taken_name_is_not_created() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    let (status, _) = post_project(&state, &alice, "app", Some(team)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post_project(&state, &alice, "app", Some(team)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, body) = get("/projects", &alice, state.clone()).await;
    assert_eq!(body.matches("\"name\":\"app\"").count(), 1, "{body}");
    cleanup(&file).await;
}

#[tokio::test]
async fn sessions_open_and_messages_are_written_in_project_without_git_repo() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let (_, project) = team_project(&state, &alice, None).await;
    let (status, body) = open_session(&state, &alice, project).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let chat = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, body) = post_json(
        &format!("/chats/{chat}/messages"),
        &alice,
        state.clone(),
        serde_json::json!({"body": "проект без git"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    cleanup(&file).await;
}
