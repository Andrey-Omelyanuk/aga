//! Проекты и их команды.

use super::*;

#[tokio::test]
async fn participant_creates_project_visible_to_others() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let team = alice.team().await;
    let (status, _) = alice
        .post("/projects", json!({"name": "a", "team_id": team}))
        .await;
    assert_eq!(status, StatusCode::OK);
    // Проект виден другому участнику.
    let bob = participant(&state, "bob");
    let (status, body) = bob.get("/projects").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"name\":\"a\""), "{body}");
}

/// Создать проект с командой от имени `client`: (статус, тело).
async fn post_project(client: &Client, name: &str, team: Option<i64>) -> (StatusCode, String) {
    client
        .post("/projects", json!({ "name": name, "team_id": team }))
        .await
}

/// Проект alice в её команде, bob — участник этой команды. (команда, проект)
async fn team_project(alice: &Client, bob_id: Option<i64>) -> (i64, i64) {
    let team = alice.team().await;
    if let Some(bob_id) = bob_id {
        join_team(&alice.state, team, bob_id).await;
    }
    let (status, body) = post_project(alice, "p", Some(team)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (team, parse(&body)["id"].as_i64().unwrap())
}

async fn open_session(client: &Client, project: i64) -> (StatusCode, String) {
    client
        .post("/sessions", json!({ "project_id": project }))
        .await
}

#[tokio::test]
async fn project_is_created_with_team() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let team = alice.team().await;
    // Без команды или с неизвестной — 400.
    let (status, _) = post_project(&alice, "a", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = post_project(&alice, "a", Some(999)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = post_project(&alice, "a", Some(team)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["team_ids"], json!([team]));
    let id = parse(&body)["id"].clone();
    let (_, body) = alice.get(format!("/projects/{id}")).await;
    assert_eq!(parse(&body)["team_ids"], json!([team]));
}

#[tokio::test]
async fn project_is_created_only_with_team_its_author_belongs_to() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = participant(&state, "bob");
    let team = alice.team().await;
    let (status, _) = post_project(&bob, "b", Some(team)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Глобальному админу — любая команда.
    let admin = admin(&state);
    let (status, _) = post_project(&admin, "b", Some(team)).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn one_team_runs_several_projects() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let team = alice.team().await;
    for name in ["one", "two"] {
        let (status, _) = post_project(&alice, name, Some(team)).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (_, body) = alice.get(format!("/teams/{team}")).await;
    let projects = parse(&body)["projects"].clone();
    assert_eq!(projects.as_array().unwrap().len(), 2);
}

/// Добавить проекту команду от имени `client`: (статус, тело).
async fn add_team(client: &Client, project: i64, team: i64) -> (StatusCode, String) {
    client
        .post(
            format!("/projects/{project}/teams"),
            json!({ "team_id": team }),
        )
        .await
}

/// Убрать команду у проекта от имени `client`: (статус, тело).
async fn remove_team(client: &Client, project: i64, team: i64) -> (StatusCode, String) {
    client
        .delete(format!("/projects/{project}/teams/{team}"))
        .await
}

#[tokio::test]
async fn participant_cannot_change_project_teams() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (team, project) = team_project(&alice, None).await;
    let other = alice.team().await;
    // Член команды проекта (и член новой команды) — всё равно нет.
    let (status, _) = add_team(&alice, project, other).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = remove_team(&alice, project, team).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = alice.get(format!("/projects/{project}")).await;
    assert_eq!(parse(&body)["team_ids"], json!([team]));
}

#[tokio::test]
async fn admin_adds_and_removes_project_teams() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let admin = admin(&state);
    let (team, project) = team_project(&alice, None).await;
    let bob = participant(&state, "bob");
    let other = bob.team().await;
    // Неизвестная команда — 400, неизвестный проект — 404.
    let (status, _) = add_team(&admin, project, 999).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = add_team(&admin, 999, other).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Не команда проекта — 404, последняя — 409 с причиной.
    let (status, _) = remove_team(&admin, project, other).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = remove_team(&admin, project, team).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("последняя команда"), "{body}");

    let (status, body) = add_team(&admin, project, other).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["team_ids"], json!([team, other]));
    // Проект виден у обеих команд, а в списке — обе команды.
    for id in [team, other] {
        let (_, body) = alice.get(format!("/teams/{id}")).await;
        assert_eq!(parse(&body)["projects"][0]["id"], project);
    }
    let (_, body) = alice.get("/projects").await;
    assert_eq!(parse(&body)[0]["team_ids"], json!([team, other]));

    let (status, body) = remove_team(&admin, project, team).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["team_ids"], json!([other]));
}

#[tokio::test]
async fn members_of_every_project_team_work_in_project() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = participant(&state, "bob");
    let (team, project) = team_project(&alice, None).await;
    let other = bob.team().await;
    let (status, _) = open_session(&bob, project).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    add_team(&admin(&state), project, other).await;
    for client in [&alice, &bob] {
        let (status, body) = open_session(client, project).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    // Команду убрали — её члены в проекте больше не работают.
    remove_team(&admin(&state), project, team).await;
    let (status, _) = open_session(&alice, project).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn project_team_member_opens_session() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = participant(&state, "bob");
    let bob_id = bob.id().await;
    let (_, project) = team_project(&alice, Some(bob_id)).await;
    let (status, body) = open_session(&bob, project).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["project_id"], project);
}

#[tokio::test]
async fn user_outside_project_team_cannot_open_session() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = participant(&state, "bob");
    let (_, project) = team_project(&alice, None).await;
    let (status, _) = open_session(&bob, project).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn user_outside_project_team_cannot_write_in_project_chats() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = participant(&state, "bob");
    let bob_id = bob.id().await;
    let carol = participant(&state, "carol");
    let (_, project) = team_project(&alice, Some(bob_id)).await;
    let (_, body) = open_session(&alice, project).await;
    let session = parse(&body)["id"].as_i64().unwrap();
    let (status, body) = alice.say(session, "начало").await;
    assert_eq!(status, StatusCode::OK);
    let first = parse(&body)["message"]["id"].as_i64().unwrap();
    // Член команды пишет и в чужую сессию проекта (участником чата не был).
    let (status, _) = bob.say(session, "я из команды").await;
    assert_eq!(status, StatusCode::OK);
    // Вне команды — ни сообщения, ни нити от сообщения.
    let (status, _) = carol.say(session, "я со стороны").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = carol
        .post(
            format!("/messages/{first}/thread"),
            json!({"title": "нить", "body": "текст"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Читать — может: видимость открытая.
    let (status, _) = carol.get(format!("/chats/{session}")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn project_is_created_with_name_and_without_git_repo() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let team = alice.team().await;
    let (status, body) = post_project(&alice, " app ", Some(team)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["name"], "app");
    assert_eq!(parse(&body)["has_git"], false);
    assert_eq!(parse(&body)["git_path"], Value::Null);
    let id = parse(&body)["id"].as_i64().unwrap();
    assert!(!state.git.repo_path(id).exists());
    // Без имени проекта нет.
    let (status, _) = post_project(&alice, "  ", Some(team)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn project_with_taken_name_is_not_created() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let team = alice.team().await;
    let (status, _) = post_project(&alice, "app", Some(team)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post_project(&alice, "app", Some(team)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, body) = alice.get("/projects").await;
    assert_eq!(body.matches("\"name\":\"app\"").count(), 1, "{body}");
}

#[tokio::test]
async fn sessions_open_and_messages_are_written_in_project_without_git_repo() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (_, project) = team_project(&alice, None).await;
    let (status, body) = open_session(&alice, project).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let chat = parse(&body)["id"].as_i64().unwrap();
    let (status, body) = alice
        .post(
            format!("/chats/{chat}/messages"),
            json!({"body": "проект без git"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

// === Переименование, история, деактивированные ===

async fn rename(client: &Client, project: i64, name: &str) -> (StatusCode, String) {
    client
        .patch(format!("/projects/{project}"), json!({ "name": name }))
        .await
}

#[tokio::test]
async fn only_admin_renames_project() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let admin = admin(&state);
    let (team, project) = team_project(&alice, None).await;
    post_project(&alice, "taken", Some(team)).await;
    let (status, _) = rename(&alice, project, "new").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = rename(&admin, project, "  ").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = rename(&admin, project, "taken").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("уже занято"), "{body}");
    // Своё же имя — не занято.
    let (status, _) = rename(&admin, project, "p").await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = rename(&admin, project, " new ").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["name"], "new");
}

#[tokio::test]
async fn project_history_tells_who_changed_what_without_values() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let admin = admin(&state);
    let (team, project) = team_project(&alice, None).await;
    rename(&admin, project, "new").await;
    let base = format!("/projects/{project}");
    // Та же команда — не правка.
    admin
        .post(format!("{base}/teams"), json!({ "team_id": team }))
        .await;
    // Вторую команду добавили и убрали.
    let second = admin.create("/teams", json!({"name": "second"})).await;
    add_team(&admin, project, second).await;
    remove_team(&admin, project, second).await;
    admin
        .put(
            format!("{base}/secrets/TOKEN"),
            json!({"value": "s3cr3t-value"}),
        )
        .await;
    admin.delete(format!("{base}/secrets/TOKEN")).await;
    for frozen in [true, false] {
        admin
            .post(format!("{base}/frozen"), json!({ "frozen": frozen }))
            .await;
    }
    let carol = participant(&state, "carol");
    let (status, body) = carol.get(format!("{base}/history")).await;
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
    let alice = alice(&state);
    let admin = admin(&state);
    let (team, project) = team_project(&alice, None).await;
    let alice_id = alice.id().await;
    state
        .chat_store
        .set_user_active(alice_id, false)
        .await
        .unwrap();
    let (status, _) = post_project(&alice, "b", Some(team)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let other = signed_in(&state, "boss", &["admin"]);
    let other_id = other.id().await;
    // Себя админ не деактивирует — иначе вернуть его было бы некому.
    let deactivate = json!({ "active": false });
    let uri = format!("/users/{other_id}/active");
    let (status, _) = other.post(&uri, deactivate.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = admin.post(&uri, deactivate).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = rename(&other, project, "new").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = other.get("/projects").await;
    assert_eq!(status, StatusCode::OK);
}
