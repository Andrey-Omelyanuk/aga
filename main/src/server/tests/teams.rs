//! Команды: члены без ролей, состав ведёт глобальный админ, история состава.

use super::*;

async fn add_member(state: &AppState, headers: &HeaderMap, team: i64, user: i64) -> StatusCode {
    post_json(
        &format!("/teams/{team}/members"),
        headers,
        state.clone(),
        serde_json::json!({ "user_id": user }),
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

/// id членов команды из `GET /teams/:id`.
async fn member_ids(state: &AppState, team: i64) -> Vec<i64> {
    let (status, body) = get(
        &format!("/teams/{team}"),
        &auth_headers("root", &["admin"]),
        state.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    json_get(&body, &["members"])
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["user_id"].as_i64().unwrap())
        .collect()
}

/// История команды: (действие, кого, кто) по порядку.
async fn history(state: &AppState, headers: &HeaderMap, team: i64) -> Vec<serde_json::Value> {
    let (status, body) = get(&format!("/teams/{team}/history"), headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn participant_cannot_create_team() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let (status, _) = post_json(
        "/teams",
        &alice,
        state.clone(),
        serde_json::json!({"name": "core"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get("/teams", &alice, state.clone()).await;
    assert_eq!(body, "[]");
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_creates_team_and_becomes_its_member() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let admin_id = user_id(&state, &admin).await;
    let (status, body) = post_json(
        "/teams",
        &admin,
        state.clone(),
        serde_json::json!({"name": "core"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let team = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    assert_eq!(member_ids(&state, team).await, vec![admin_id]);
    // Пустое имя — 400, занятое — 409.
    for (name, expected) in [
        (" ", StatusCode::BAD_REQUEST),
        ("core", StatusCode::CONFLICT),
    ] {
        let (status, _) = post_json(
            "/teams",
            &admin,
            state.clone(),
            serde_json::json!({ "name": name }),
        )
        .await;
        assert_eq!(status, expected, "{name:?}");
    }
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_renames_team() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    let other = create_team(&alice, &state).await;
    let (_, other_body) = get(&format!("/teams/{other}"), &admin, state.clone()).await;
    let other_name = json_get(&other_body, &["name"])
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();

    // Участник не переименовывает (даже свою команду) — 403.
    let (status, _) = patch_json(
        &format!("/teams/{team}"),
        &alice,
        state.clone(),
        serde_json::json!({ "name": "renamed" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Пустое имя — 400, занятое другой командой — 409.
    for (name, expected) in [
        (" ", StatusCode::BAD_REQUEST),
        (other_name.as_str(), StatusCode::CONFLICT),
    ] {
        let (status, _) = patch_json(
            &format!("/teams/{team}"),
            &admin,
            state.clone(),
            serde_json::json!({ "name": name }),
        )
        .await;
        assert_eq!(status, expected, "{name:?}");
    }

    // Админ переименовывает — имя меняется в ответе и в списке/деталях.
    let (status, body) = patch_json(
        &format!("/teams/{team}"),
        &admin,
        state.clone(),
        serde_json::json!({ "name": "  renamed  " }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["name"]).unwrap(), "renamed");
    let (_, body) = get(&format!("/teams/{team}"), &admin, state.clone()).await;
    assert_eq!(json_get(&body, &["name"]).unwrap(), "renamed");

    // Нет команды — 404.
    let (status, _) = patch_json(
        "/teams/999",
        &admin,
        state.clone(),
        serde_json::json!({ "name": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn team_members_have_no_roles_only_membership() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let team = create_team(&alice, &state).await;
    let (_, body) = get(&format!("/teams/{team}"), &alice, state.clone()).await;
    let members = json_get(&body, &["members"]).unwrap();
    for m in members.as_array().unwrap() {
        assert!(m.get("role").is_none(), "{m}");
    }
    // Ролей менять нечего: прежней ручки смены роли нет.
    let (status, _) = patch_json(
        &format!("/teams/{team}/members/{alice_id}"),
        &auth_headers("root", &["admin"]),
        state.clone(),
        serde_json::json!({"role": "admin"}),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_cannot_change_team_members_even_own_team() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let team = create_team(&alice, &state).await;
    let before = member_ids(&state, team).await;
    // Член команды — ни добавить, ни убрать (и себя тоже).
    assert_eq!(
        add_member(&state, &alice, team, bob_id).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        remove_member(&state, &alice, team, alice_id).await,
        StatusCode::FORBIDDEN
    );
    // Не член — тем более.
    assert_eq!(
        add_member(&state, &bob, team, bob_id).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(member_ids(&state, team).await, before);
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
    assert_eq!(
        add_member(&state, &admin, team, bob_id).await,
        StatusCode::OK
    );
    assert!(member_ids(&state, team).await.contains(&bob_id));
    // Повторно — 409; неизвестный пользователь — 400.
    assert_eq!(
        add_member(&state, &admin, team, bob_id).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        add_member(&state, &admin, team, 999).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        remove_member(&state, &admin, team, bob_id).await,
        StatusCode::OK
    );
    assert!(!member_ids(&state, team).await.contains(&bob_id));
    // Не член — 404.
    assert_eq!(
        remove_member(&state, &admin, team, bob_id).await,
        StatusCode::NOT_FOUND
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn team_history_shows_who_added_whom_and_when() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let admin_id = user_id(&state, &admin).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let team = create_team(&alice, &state).await;
    // Историю видит любой участник, не только член команды.
    let carol = auth_headers("carol", &["participant"]);
    let entries = history(&state, &carol, team).await;
    let added: Vec<(i64, i64, &str, &str)> = entries
        .iter()
        .map(|e| {
            assert_eq!(e["action"], "added");
            assert!(e["created_at"].as_str().is_some_and(|t| !t.is_empty()));
            (
                e["user_id"].as_i64().unwrap(),
                e["actor_id"].as_i64().unwrap(),
                e["user_name"].as_str().unwrap(),
                e["actor_name"].as_str().unwrap(),
            )
        })
        .collect();
    // Создатель — первым («добавил себя»), потом alice.
    assert_eq!(
        added,
        vec![
            (admin_id, admin_id, "root", "root"),
            (alice_id, admin_id, "alice", "root")
        ]
    );
    // Нет команды — 404.
    let (status, _) = get("/teams/999/history", &carol, state.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn team_history_shows_who_removed_whom_and_when() {
    let (state, file) = test_state(true).await;
    let admin = auth_headers("root", &["admin"]);
    let admin_id = user_id(&state, &admin).await;
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    let team = create_team(&alice, &state).await;
    assert_eq!(
        remove_member(&state, &admin, team, alice_id).await,
        StatusCode::OK
    );
    let entries = history(&state, &alice, team).await;
    let last = entries.last().unwrap();
    assert_eq!(last["action"], "removed");
    assert_eq!(last["user_id"], alice_id);
    assert_eq!(last["user_name"], "alice");
    assert_eq!(last["actor_id"], admin_id);
    assert_eq!(last["actor_name"], "root");
    assert!(last["created_at"].as_str().is_some_and(|t| !t.is_empty()));
    // Неудачная правка в историю не попадает.
    remove_member(&state, &admin, team, alice_id).await;
    assert_eq!(history(&state, &alice, team).await.len(), entries.len());
    cleanup(&file).await;
}

/// Данные страницы команд: команды с составом (имена) и проектами.
#[tokio::test]
async fn teams_list_shows_members_and_projects() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let bob = auth_headers("bob", &["participant"]);
    let bob_id = user_id(&state, &bob).await;
    let team = create_team(&alice, &state).await;
    join_team(&state, team, bob_id).await;
    let (status, _) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({"name": "t", "team_id": team}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = get("/teams", &bob, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let teams: serde_json::Value = serde_json::from_str(&body).unwrap();
    let t = &teams[0];
    assert_eq!(t["id"], team);
    let mut members: Vec<&str> = t["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    members.sort();
    assert_eq!(members, vec!["alice", "bob", "root"]);
    assert_eq!(t["projects"][0]["name"], "t");
    cleanup(&file).await;
}
