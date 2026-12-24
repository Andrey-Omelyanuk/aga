//! Проекты и их команды.

use super::*;

#[tokio::test]
async fn participant_sees_all_projects_via_api() {
    let state = test_state(true).await;
    let headers = alice();
    let team = create_team(&headers, &state).await;
    let (_, _) = post_json(
        "/projects",
        &headers,
        &state,
        json!({"name": "a", "team_id": team}),
    )
    .await;
    let (status, _) = get("/projects", &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn participant_creates_project_visible_to_others() {
    let state = test_state(true).await;
    let alice = alice();
    let team = create_team(&alice, &state).await;
    let (status, _) = post_json(
        "/projects",
        &alice,
        &state,
        json!({"name": "a", "team_id": team}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Проект виден другому участнику.
    let bob = participant("bob");
    let (status, body) = get("/projects", &bob, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"name\":\"a\""), "{body}");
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
        state,
        json!({ "name": name, "team_id": team }),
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
    (team, parse(&body)["id"].as_i64().unwrap())
}

async fn open_session(state: &AppState, headers: &HeaderMap, project: i64) -> (StatusCode, String) {
    post_json(
        "/sessions",
        headers,
        state,
        json!({ "project_id": project }),
    )
    .await
}

#[tokio::test]
async fn project_is_created_with_team() {
    let state = test_state(true).await;
    let alice = alice();
    let team = create_team(&alice, &state).await;
    // Без команды или с неизвестной — 400.
    let (status, _) = post_project(&state, &alice, "a", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = post_project(&state, &alice, "a", Some(999)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = post_project(&state, &alice, "a", Some(team)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["team_ids"], json!([team]));
    let id = parse(&body)["id"].clone();
    let (_, body) = get(&format!("/projects/{id}"), &alice, &state).await;
    assert_eq!(parse(&body)["team_ids"], json!([team]));
}

#[tokio::test]
async fn project_is_created_only_with_team_its_author_belongs_to() {
    let state = test_state(true).await;
    let alice = alice();
    let bob = participant("bob");
    let team = create_team(&alice, &state).await;
    let (status, _) = post_project(&state, &bob, "b", Some(team)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Глобальному админу — любая команда.
    let admin = admin();
    let (status, _) = post_project(&state, &admin, "b", Some(team)).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn one_team_runs_several_projects() {
    let state = test_state(true).await;
    let alice = alice();
    let team = create_team(&alice, &state).await;
    for name in ["one", "two"] {
        let (status, _) = post_project(&state, &alice, name, Some(team)).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (_, body) = get(&format!("/teams/{team}"), &alice, &state).await;
    let projects = parse(&body)["projects"].clone();
    assert_eq!(projects.as_array().unwrap().len(), 2);
}

/// Добавить проекту команду от имени `headers`: (статус, тело).
async fn add_team(
    state: &AppState,
    headers: &HeaderMap,
    project: i64,
    team: i64,
) -> (StatusCode, String) {
    post_json(
        &format!("/projects/{project}/teams"),
        headers,
        state,
        json!({ "team_id": team }),
    )
    .await
}

/// Убрать команду у проекта от имени `headers`: (статус, тело).
async fn remove_team(
    state: &AppState,
    headers: &HeaderMap,
    project: i64,
    team: i64,
) -> (StatusCode, String) {
    delete_json(&format!("/projects/{project}/teams/{team}"), headers, state).await
}

#[tokio::test]
async fn participant_cannot_change_project_teams() {
    let state = test_state(true).await;
    let alice = alice();
    let (team, project) = team_project(&state, &alice, None).await;
    let other = create_team(&alice, &state).await;
    // Член команды проекта (и член новой команды) — всё равно нет.
    let (status, _) = add_team(&state, &alice, project, other).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = remove_team(&state, &alice, project, team).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get(&format!("/projects/{project}"), &alice, &state).await;
    assert_eq!(parse(&body)["team_ids"], json!([team]));
}

#[tokio::test]
async fn admin_adds_and_removes_project_teams() {
    let state = test_state(true).await;
    let alice = alice();
    let admin = admin();
    let (team, project) = team_project(&state, &alice, None).await;
    let bob = participant("bob");
    let other = create_team(&bob, &state).await;
    // Неизвестная команда — 400, неизвестный проект — 404.
    let (status, _) = add_team(&state, &admin, project, 999).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = add_team(&state, &admin, 999, other).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Не команда проекта — 404, последняя — 409 с причиной.
    let (status, _) = remove_team(&state, &admin, project, other).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = remove_team(&state, &admin, project, team).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("последняя команда"), "{body}");

    let (status, body) = add_team(&state, &admin, project, other).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["team_ids"], json!([team, other]));
    // Проект виден у обеих команд, а в списке — обе команды.
    for id in [team, other] {
        let (_, body) = get(&format!("/teams/{id}"), &alice, &state).await;
        assert_eq!(parse(&body)["projects"][0]["id"], project);
    }
    let (_, body) = get("/projects", &alice, &state).await;
    assert_eq!(parse(&body)[0]["team_ids"], json!([team, other]));

    let (status, body) = remove_team(&state, &admin, project, team).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["team_ids"], json!([other]));
}

#[tokio::test]
async fn members_of_every_project_team_work_in_project() {
    let state = test_state(true).await;
    let alice = alice();
    let bob = participant("bob");
    let (team, project) = team_project(&state, &alice, None).await;
    let other = create_team(&bob, &state).await;
    let (status, _) = open_session(&state, &bob, project).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    add_team(&state, &admin(), project, other).await;
    for headers in [&alice, &bob] {
        let (status, body) = open_session(&state, headers, project).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    // Команду убрали — её члены в проекте больше не работают.
    remove_team(&state, &admin(), project, team).await;
    let (status, _) = open_session(&state, &alice, project).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn project_team_member_opens_session() {
    let state = test_state(true).await;
    let alice = alice();
    let bob = participant("bob");
    let bob_id = user_id(&state, &bob).await;
    let (_, project) = team_project(&state, &alice, Some(bob_id)).await;
    let (status, body) = open_session(&state, &bob, project).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["project_id"], project);
}

#[tokio::test]
async fn user_outside_project_team_cannot_open_session() {
    let state = test_state(true).await;
    let alice = alice();
    let bob = participant("bob");
    let (_, project) = team_project(&state, &alice, None).await;
    let (status, _) = open_session(&state, &bob, project).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn user_outside_project_team_cannot_write_in_project_chats() {
    let state = test_state(true).await;
    let alice = alice();
    let bob = participant("bob");
    let bob_id = user_id(&state, &bob).await;
    let carol = participant("carol");
    let (_, project) = team_project(&state, &alice, Some(bob_id)).await;
    let (_, body) = open_session(&state, &alice, project).await;
    let session = parse(&body)["id"].as_i64().unwrap();
    let (status, body) = send_chat_message(session, "начало", &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
    let first = parse(&body)["message"]["id"].as_i64().unwrap();
    // Член команды пишет и в чужую сессию проекта (участником чата не был).
    let (status, _) = send_chat_message(session, "я из команды", &bob, &state).await;
    assert_eq!(status, StatusCode::OK);
    // Вне команды — ни сообщения, ни нити от сообщения.
    let (status, _) = send_chat_message(session, "я со стороны", &carol, &state).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = post_json(
        &format!("/messages/{first}/thread"),
        &carol,
        &state,
        json!({"title": "нить", "body": "текст"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Читать — может: видимость открытая.
    let (status, _) = get(&format!("/chats/{session}"), &carol, &state).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn project_is_created_with_name_and_without_git_repo() {
    let state = test_state(true).await;
    let alice = alice();
    let team = create_team(&alice, &state).await;
    let (status, body) = post_project(&state, &alice, " app ", Some(team)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["name"], "app");
    assert_eq!(parse(&body)["has_git"], false);
    assert_eq!(parse(&body)["git_path"], Value::Null);
    let id = parse(&body)["id"].as_i64().unwrap();
    assert!(!state.git.repo_path(id).exists());
    // Без имени проекта нет.
    let (status, _) = post_project(&state, &alice, "  ", Some(team)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn project_with_taken_name_is_not_created() {
    let state = test_state(true).await;
    let alice = alice();
    let team = create_team(&alice, &state).await;
    let (status, _) = post_project(&state, &alice, "app", Some(team)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post_project(&state, &alice, "app", Some(team)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, body) = get("/projects", &alice, &state).await;
    assert_eq!(body.matches("\"name\":\"app\"").count(), 1, "{body}");
}

#[tokio::test]
async fn sessions_open_and_messages_are_written_in_project_without_git_repo() {
    let state = test_state(true).await;
    let alice = alice();
    let (_, project) = team_project(&state, &alice, None).await;
    let (status, body) = open_session(&state, &alice, project).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let chat = parse(&body)["id"].as_i64().unwrap();
    let (status, body) = post_json(
        &format!("/chats/{chat}/messages"),
        &alice,
        &state,
        json!({"body": "проект без git"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

// === Переименование, история, деактивированные ===

async fn rename(
    state: &AppState,
    headers: &HeaderMap,
    project: i64,
    name: &str,
) -> (StatusCode, String) {
    patch_json(
        &format!("/projects/{project}"),
        headers,
        state,
        json!({ "name": name }),
    )
    .await
}

#[tokio::test]
async fn only_admin_renames_project() {
    let state = test_state(true).await;
    let alice = alice();
    let admin = admin();
    let (team, project) = team_project(&state, &alice, None).await;
    post_project(&state, &alice, "taken", Some(team)).await;
    let (status, _) = rename(&state, &alice, project, "new").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = rename(&state, &admin, project, "  ").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = rename(&state, &admin, project, "taken").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("уже занято"), "{body}");
    // Своё же имя — не занято.
    let (status, _) = rename(&state, &admin, project, "p").await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = rename(&state, &admin, project, " new ").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["name"], "new");
}

#[tokio::test]
async fn project_history_tells_who_changed_what_without_values() {
    let state = test_state(true).await;
    let alice = alice();
    let admin = admin();
    let (team, project) = team_project(&state, &alice, None).await;
    rename(&state, &admin, project, "new").await;
    let base = format!("/projects/{project}");
    // Та же команда — не правка.
    post_json(
        &format!("{base}/teams"),
        &admin,
        &state,
        json!({ "team_id": team }),
    )
    .await;
    // Вторую команду добавили и убрали.
    let second = create("/teams", &admin, &state, json!({"name": "second"})).await;
    add_team(&state, &admin, project, second).await;
    remove_team(&state, &admin, project, second).await;
    put_json(
        &format!("{base}/secrets/TOKEN"),
        &admin,
        &state,
        json!({"value": "s3cr3t-value"}),
    )
    .await;
    delete_json(&format!("{base}/secrets/TOKEN"), &admin, &state).await;
    for frozen in [true, false] {
        post_json(
            &format!("{base}/frozen"),
            &admin,
            &state,
            json!({ "frozen": frozen }),
        )
        .await;
    }
    let carol = participant("carol");
    let (status, body) = get(&format!("{base}/history"), &carol, &state).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.contains("s3cr3t-value"), "{body}");
    let rows: Vec<Value> = serde_json::from_str(&body).unwrap();
    let brief: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r["actor_name"].as_str().unwrap(),
                r["action"].as_str().unwrap(),
                r["detail"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        brief,
        [
            ("root", "unfrozen", ""),
            ("root", "frozen", ""),
            ("root", "secret_deleted", "TOKEN"),
            ("root", "secret_set", "TOKEN"),
            ("root", "team_removed", "second"),
            ("root", "team_added", "second"),
            ("root", "renamed", "p → new"),
            ("alice", "created", "p"),
        ]
    );
}

#[tokio::test]
async fn deactivated_user_does_not_create_project_and_admin_loses_admin_rights() {
    let state = test_state(true).await;
    let alice = alice();
    let admin = admin();
    let (team, project) = team_project(&state, &alice, None).await;
    let alice_id = user_id(&state, &alice).await;
    state
        .chat_store
        .set_user_active(alice_id, false)
        .await
        .unwrap();
    let (status, _) = post_project(&state, &alice, "b", Some(team)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let other = auth_headers("boss", &["admin"]);
    let other_id = user_id(&state, &other).await;
    // Себя админ не деактивирует — иначе вернуть его было бы некому.
    let deactivate = json!({ "active": false });
    let uri = format!("/users/{other_id}/active");
    let (status, _) = post_json(&uri, &other, &state, deactivate.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = post_json(&uri, &admin, &state, deactivate).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = rename(&state, &other, project, "new").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = get("/projects", &other, &state).await;
    assert_eq!(status, StatusCode::OK);
}
