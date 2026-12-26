//! Станции: список и просмотр (только чтение), управление человеку недоступно.

use super::*;

#[tokio::test]
async fn workstations_listed_with_state() {
    let state = test_state(true).await;
    let alice = alice(&state);
    state.chat_store.create_workstation("ws-1").await.unwrap();
    let (status, body) = alice.get("/workstations").await;
    assert_eq!(status, StatusCode::OK);
    let workstations: Vec<Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(workstations.len(), 1);
    assert_eq!(workstations[0]["name"], "ws-1");
    assert!(workstations[0]["state"].is_string());
}

#[tokio::test]
async fn station_team_is_shown_in_station_list() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let team = alice.team().await;
    let chat = &state.chat_store;
    let given = chat.create_workstation("ws-1").await.unwrap().id;
    chat.create_workstation("ws-2").await.unwrap();
    chat.set_station_team(given, team).await.unwrap();
    let (_, body) = alice.get("/workstations").await;
    let list = parse(&body);
    assert_eq!(list[0]["team_id"], team);
    let (_, teams) = alice.get("/teams").await;
    assert_eq!(list[0]["team_name"], parse(&teams)[0]["name"]);
    assert!(list[1]["team_id"].is_null(), "{body}");
    assert!(list[1]["team_name"].is_null(), "{body}");
}

#[tokio::test]
async fn station_list_has_no_holder_guests_or_project() {
    let state = test_state(true).await;
    state.chat_store.create_workstation("ws-1").await.unwrap();
    let (_, body) = admin(&state).get("/workstations").await;
    let list: Vec<Value> = serde_json::from_str(&body).unwrap();
    for field in [
        "holder_id",
        "holder_name",
        "guests",
        "project_id",
        "project_name",
        "taken_chat_id",
    ] {
        assert!(list[0].get(field).is_none(), "{field}: {body}");
    }
}

#[tokio::test]
async fn human_admin_does_not_manage_stations_and_asks_admin_agent() {
    let state = test_state(true).await;
    let ws = state.chat_store.create_workstation("ws-1").await.unwrap();
    // Человек-админ сам станции не создаёт, не удаляет, не отпускает и не
    // помечает упавшими — это работа агента-админа по просьбе.
    let (status, _) = admin(&state)
        .post("/workstations", json!({"name": "w1"}))
        .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let (status, _) = admin(&state)
        .delete(format!("/workstations/{}", ws.id))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for action in ["release", "down"] {
        let (status, _) = admin(&state)
            .post(format!("/workstations/{}/{action}", ws.id), json!({}))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{action}");
    }
    assert!(state
        .chat_store
        .get_workstation(ws.id)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn workstation_tree_requires_authentication() {
    let state = test_state(true).await;
    let (status, _) = anonymous(&state).get("/workstations/1/tree").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn workstation_file_requires_authentication() {
    let state = test_state(true).await;
    let (status, _) = anonymous(&state)
        .get("/workstations/1/file?path=README.md")
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn participant_browses_any_workstation_content() {
    let mut state = test_state(true).await;
    state.cluster.kubectl = "/nonexistent-kubectl".into();
    let alice = alice(&state);
    state.chat_store.create_workstation("ws-1").await.unwrap();
    let (status, _) = alice.get("/workstations/1/tree").await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
    assert_ne!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn missing_workstation_content_returns_not_found() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, _) = alice.get("/workstations/99/tree").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn no_write_route_for_project_files() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, _) = alice
        .post(
            "/workstations/1/file",
            json!({"path": "README.md", "content": "x"}),
        )
        .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn workstation_changes_requires_authentication() {
    let state = test_state(true).await;
    let (status, _) = anonymous(&state).get("/workstations/1/changes").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn missing_workstation_changes_returns_not_found() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, _) = alice.get("/workstations/99/changes").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn participant_browses_any_workstation_changes() {
    let mut state = test_state(true).await;
    state.cluster.kubectl = "/nonexistent-kubectl".into();
    let alice = alice(&state);
    state.chat_store.create_workstation("ws-1").await.unwrap();
    let (status, _) = alice.get("/workstations/1/changes").await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
    assert_ne!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn no_write_route_for_changes() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, _) = alice
        .post("/workstations/1/changes", json!({"message": "push"}))
        .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn person_opens_session_by_project_without_choosing_station() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let team = alice.team().await;
    let project_id = alice
        .create("/projects", json!({"name": "s", "team_id": team}))
        .await;
    let (status, body) = alice
        .post(
            "/sessions",
            json!({"project_id": project_id, "title": "фича"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["project_id"], project_id);
    assert_eq!(parse(&body)["title"], "фича");
    let (status, _) = alice.post("/sessions", json!({"project_id": 999})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn opening_session_neither_takes_station_nor_deploys_project() {
    let state = test_state(true).await;
    let ws = state.chat_store.create_workstation("w1").await.unwrap();
    state
        .chat_store
        .set_workstation_state(ws.id, "ready")
        .await
        .unwrap();
    let alice = alice(&state);
    let team = alice.team().await;
    let project_id = alice
        .create("/projects", json!({"name": "s", "team_id": team}))
        .await;
    let (status, body) = alice
        .post("/sessions", json!({"project_id": project_id}))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(parse(&body).get("workstation_id").is_none());
    let station = state
        .chat_store
        .get_workstation(ws.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(station.state, "ready");
}
