//! Станции: список и просмотр (только чтение), управление человеку недоступно.

use super::*;

fn admin() -> HeaderMap {
    auth_headers("root", &["admin"])
}

#[tokio::test]
async fn workstations_listed_with_state() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    state
        .chat_store
        .create_workstation("ws-1", None)
        .await
        .unwrap();
    let (status, body) = get("/workstations", &headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let workstations: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(workstations.len(), 1);
    assert_eq!(workstations[0]["name"], "ws-1");
    assert!(workstations[0]["state"].is_string());
    cleanup(&file).await;
}

#[tokio::test]
async fn station_list_has_no_holder_guests_or_project() {
    let (state, file) = test_state(true).await;
    state
        .chat_store
        .create_workstation("ws-1", None)
        .await
        .unwrap();
    let (_, body) = get("/workstations", &admin(), state.clone()).await;
    let list: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    for field in [
        "holder_id",
        "guests",
        "project_id",
        "project_name",
        "taken_chat_id",
    ] {
        assert!(list[0].get(field).is_none(), "{field}: {body}");
    }
    cleanup(&file).await;
}

#[tokio::test]
async fn human_admin_does_not_manage_stations_and_asks_admin_agent() {
    let (state, file) = test_state(true).await;
    let ws = state
        .chat_store
        .create_workstation("ws-1", None)
        .await
        .unwrap();
    // Человек-админ сам станции не создаёт, не удаляет, не отпускает и не
    // помечает упавшими — это работа агента-админа по просьбе.
    let (status, _) = post_json(
        "/workstations",
        &admin(),
        state.clone(),
        serde_json::json!({"name": "w1"}),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let (status, _) =
        delete_json(&format!("/workstations/{}", ws.id), &admin(), state.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for action in ["release", "down"] {
        let (status, _) = post_json(
            &format!("/workstations/{}/{action}", ws.id),
            &admin(),
            state.clone(),
            serde_json::json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{action}");
    }
    assert!(state
        .chat_store
        .get_workstation(ws.id)
        .await
        .unwrap()
        .is_some());
    cleanup(&file).await;
}

#[tokio::test]
async fn workstation_tree_requires_authentication() {
    let (state, file) = test_state(true).await;
    let (status, _) = get("/workstations/1/tree", &HeaderMap::new(), state.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    cleanup(&file).await;
}

#[tokio::test]
async fn workstation_file_requires_authentication() {
    let (state, file) = test_state(true).await;
    let (status, _) = get(
        "/workstations/1/file?path=README.md",
        &HeaderMap::new(),
        state.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_browses_any_workstation_content() {
    let (mut state, file) = test_state(true).await;
    state.cluster.kubectl = "/nonexistent-kubectl".into();
    let headers = auth_headers("alice", &["participant"]);
    state
        .chat_store
        .create_workstation("ws-1", None)
        .await
        .unwrap();
    let (status, _) = get("/workstations/1/tree", &headers, state.clone()).await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
    assert_ne!(status, StatusCode::FORBIDDEN);
    cleanup(&file).await;
}

#[tokio::test]
async fn missing_workstation_content_returns_not_found() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    let (status, _) = get("/workstations/99/tree", &headers, state.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn no_write_route_for_project_files() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    let (status, _) = post_json(
        "/workstations/1/file",
        &headers,
        state.clone(),
        serde_json::json!({"path": "README.md", "content": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    cleanup(&file).await;
}

#[tokio::test]
async fn workstation_changes_requires_authentication() {
    let (state, file) = test_state(true).await;
    let (status, _) = get("/workstations/1/changes", &HeaderMap::new(), state.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    cleanup(&file).await;
}

#[tokio::test]
async fn missing_workstation_changes_returns_not_found() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    let (status, _) = get("/workstations/99/changes", &headers, state.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_browses_any_workstation_changes() {
    let (mut state, file) = test_state(true).await;
    state.cluster.kubectl = "/nonexistent-kubectl".into();
    let headers = auth_headers("alice", &["participant"]);
    state
        .chat_store
        .create_workstation("ws-1", None)
        .await
        .unwrap();
    let (status, _) = get("/workstations/1/changes", &headers, state.clone()).await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
    assert_ne!(status, StatusCode::FORBIDDEN);
    cleanup(&file).await;
}

#[tokio::test]
async fn no_write_route_for_changes() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    let (status, _) = post_json(
        "/workstations/1/changes",
        &headers,
        state.clone(),
        serde_json::json!({"message": "push"}),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    cleanup(&file).await;
}

#[tokio::test]
async fn person_opens_session_by_project_without_choosing_station() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    let (_, body) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({"name": "s", "team_id": team}),
    )
    .await;
    let project_id = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, body) = post_json(
        "/sessions",
        &alice,
        state.clone(),
        serde_json::json!({"project_id": project_id, "title": "фича"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_get(&body, &["project_id"]).unwrap(), project_id);
    assert_eq!(json_get(&body, &["title"]).unwrap(), "фича");
    let (status, _) = post_json(
        "/sessions",
        &alice,
        state.clone(),
        serde_json::json!({"project_id": 999}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn opening_session_neither_takes_station_nor_deploys_project() {
    let (state, file) = test_state(true).await;
    let ws = state
        .chat_store
        .create_workstation("w1", None)
        .await
        .unwrap();
    state
        .chat_store
        .set_workstation_state(ws.id, "ready")
        .await
        .unwrap();
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    let (_, body) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({"name": "s", "team_id": team}),
    )
    .await;
    let project_id = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, body) = post_json(
        "/sessions",
        &alice,
        state.clone(),
        serde_json::json!({"project_id": project_id}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(json_get(&body, &["workstation_id"]).is_none());
    let station = state
        .chat_store
        .get_workstation(ws.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(station.state, "ready");
    cleanup(&file).await;
}
