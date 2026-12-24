//! Команды: члены без ролей, состав ведёт глобальный админ, история состава.

use super::*;

async fn add_member(client: &Client, team: i64, user: i64) -> StatusCode {
    client
        .post(format!("/teams/{team}/members"), json!({ "user_id": user }))
        .await
        .0
}

async fn remove_member(client: &Client, team: i64, user: i64) -> StatusCode {
    client
        .delete(format!("/teams/{team}/members/{user}"))
        .await
        .0
}

/// id членов команды из `GET /teams/:id`.
async fn member_ids(state: &AppState, team: i64) -> Vec<i64> {
    let (status, body) = admin(state).get(format!("/teams/{team}")).await;
    assert_eq!(status, StatusCode::OK);
    parse(&body)["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["user_id"].as_i64().unwrap())
        .collect()
}

/// История команды: (действие, кого, кто) по порядку.
async fn history(client: &Client, team: i64) -> Vec<Value> {
    let (status, body) = client.get(format!("/teams/{team}/history")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn participant_cannot_create_team() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, _) = alice.post("/teams", json!({"name": "core"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = alice.get("/teams").await;
    assert_eq!(body, "[]");
}

#[tokio::test]
async fn admin_creates_team_and_becomes_its_member() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let admin_id = admin.id().await;
    let team = admin.create("/teams", json!({"name": "core"})).await;
    assert_eq!(member_ids(&state, team).await, vec![admin_id]);
    // Пустое имя — 400, занятое — 409.
    for (name, expected) in [
        (" ", StatusCode::BAD_REQUEST),
        ("core", StatusCode::CONFLICT),
    ] {
        let (status, _) = admin.post("/teams", json!({ "name": name })).await;
        assert_eq!(status, expected, "{name:?}");
    }
}

#[tokio::test]
async fn admin_renames_team() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let alice = alice(&state);
    let team = alice.team().await;
    let other = alice.team().await;
    let (_, other_body) = admin.get(format!("/teams/{other}")).await;
    let other_name = parse(&other_body)["name"].as_str().unwrap().to_string();

    // Участник не переименовывает (даже свою команду) — 403.
    let (status, _) = alice
        .patch(format!("/teams/{team}"), json!({ "name": "renamed" }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Пустое имя — 400, занятое другой командой — 409.
    for (name, expected) in [
        (" ", StatusCode::BAD_REQUEST),
        (other_name.as_str(), StatusCode::CONFLICT),
    ] {
        let (status, _) = admin
            .patch(format!("/teams/{team}"), json!({ "name": name }))
            .await;
        assert_eq!(status, expected, "{name:?}");
    }

    // Админ переименовывает — имя меняется в ответе и в списке/деталях.
    let (status, body) = admin
        .patch(format!("/teams/{team}"), json!({ "name": "  renamed  " }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["name"], "renamed");
    let (_, body) = admin.get(format!("/teams/{team}")).await;
    assert_eq!(parse(&body)["name"], "renamed");

    // Нет команды — 404.
    let (status, _) = admin.patch("/teams/999", json!({ "name": "x" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn team_members_have_no_roles_only_membership() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let team = alice.team().await;
    let (_, body) = alice.get(format!("/teams/{team}")).await;
    let members = parse(&body)["members"].clone();
    for m in members.as_array().unwrap() {
        assert!(m.get("role").is_none(), "{m}");
    }
    // Ролей менять нечего: прежней ручки смены роли нет.
    let (status, _) = admin(&state)
        .patch(
            format!("/teams/{team}/members/{alice_id}"),
            json!({"role": "admin"}),
        )
        .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn participant_cannot_change_team_members_even_own_team() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let bob = participant(&state, "bob");
    let bob_id = bob.id().await;
    let team = alice.team().await;
    let before = member_ids(&state, team).await;
    // Член команды — ни добавить, ни убрать (и себя тоже).
    assert_eq!(
        add_member(&alice, team, bob_id).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        remove_member(&alice, team, alice_id).await,
        StatusCode::FORBIDDEN
    );
    // Не член — тем более.
    assert_eq!(add_member(&bob, team, bob_id).await, StatusCode::FORBIDDEN);
    assert_eq!(member_ids(&state, team).await, before);
}

#[tokio::test]
async fn global_admin_changes_any_team() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let admin = admin(&state);
    let bob = participant(&state, "bob");
    let bob_id = bob.id().await;
    let team = alice.team().await;
    assert_eq!(add_member(&admin, team, bob_id).await, StatusCode::OK);
    assert!(member_ids(&state, team).await.contains(&bob_id));
    // Повторно — 409; неизвестный пользователь — 400.
    assert_eq!(add_member(&admin, team, bob_id).await, StatusCode::CONFLICT);
    assert_eq!(add_member(&admin, team, 999).await, StatusCode::BAD_REQUEST);
    assert_eq!(remove_member(&admin, team, bob_id).await, StatusCode::OK);
    assert!(!member_ids(&state, team).await.contains(&bob_id));
    // Не член — 404.
    assert_eq!(
        remove_member(&admin, team, bob_id).await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn team_history_shows_who_added_whom_and_when() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let admin_id = admin.id().await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let team = alice.team().await;
    // Историю видит любой участник, не только член команды.
    let carol = participant(&state, "carol");
    let entries = history(&carol, team).await;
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
    let (status, _) = carol.get("/teams/999/history").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn team_history_shows_who_removed_whom_and_when() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let admin_id = admin.id().await;
    let alice = alice(&state);
    let alice_id = alice.id().await;
    let team = alice.team().await;
    assert_eq!(remove_member(&admin, team, alice_id).await, StatusCode::OK);
    let entries = history(&alice, team).await;
    let last = entries.last().unwrap();
    assert_eq!(last["action"], "removed");
    assert_eq!(last["user_id"], alice_id);
    assert_eq!(last["user_name"], "alice");
    assert_eq!(last["actor_id"], admin_id);
    assert_eq!(last["actor_name"], "root");
    assert!(last["created_at"].as_str().is_some_and(|t| !t.is_empty()));
    // Неудачная правка в историю не попадает.
    remove_member(&admin, team, alice_id).await;
    assert_eq!(history(&alice, team).await.len(), entries.len());
}

/// Данные страницы команд: команды с составом (имена) и проектами.
#[tokio::test]
async fn teams_list_shows_members_and_projects() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = participant(&state, "bob");
    let bob_id = bob.id().await;
    let team = alice.team().await;
    join_team(&state, team, bob_id).await;
    let (status, _) = alice
        .post("/projects", json!({"name": "t", "team_id": team}))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = bob.get("/teams").await;
    assert_eq!(status, StatusCode::OK);
    let teams = parse(&body);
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
}
