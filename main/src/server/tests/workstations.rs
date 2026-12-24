//! Станции: список и просмотр (только чтение), управление человеку недоступно.

use super::*;

#[tokio::test]
async fn workstations_listed_with_state() {
    let state = test_state(true).await;
    let headers = alice();
    state.chat_store.create_workstation("ws-1").await.unwrap();
    let (status, body) = get("/workstations", &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
    let workstations: Vec<Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(workstations.len(), 1);
    assert_eq!(workstations[0]["name"], "ws-1");
    assert!(workstations[0]["state"].is_string());
}

#[tokio::test]
async fn station_list_has_no_holder_guests_or_project() {
    let state = test_state(true).await;
    state.chat_store.create_workstation("ws-1").await.unwrap();
    let (_, body) = get("/workstations", &admin(), &state).await;
    let list: Vec<Value> = serde_json::from_str(&body).unwrap();
    for field in [
        "holder_id",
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
    let (status, _) = post_json("/workstations", &admin(), &state, json!({"name": "w1"})).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let (status, _) = delete_json(&format!("/workstations/{}", ws.id), &admin(), &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for action in ["release", "down"] {
        let (status, _) = post_json(
            &format!("/workstations/{}/{action}", ws.id),
            &admin(),
            &state,
            json!({}),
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
}

#[tokio::test]
async fn workstation_tree_requires_authentication() {
    let state = test_state(true).await;
    let (status, _) = get("/workstations/1/tree", &HeaderMap::new(), &state).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn workstation_file_requires_authentication() {
    let state = test_state(true).await;
    let (status, _) = get(
        "/workstations/1/file?path=README.md",
        &HeaderMap::new(),
        &state,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn participant_browses_any_workstation_content() {
    let mut state = test_state(true).await;
    state.cluster.kubectl = "/nonexistent-kubectl".into();
    let headers = alice();
    state.chat_store.create_workstation("ws-1").await.unwrap();
    let (status, _) = get("/workstations/1/tree", &headers, &state).await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
    assert_ne!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn missing_workstation_content_returns_not_found() {
    let state = test_state(true).await;
    let headers = alice();
    let (status, _) = get("/workstations/99/tree", &headers, &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn no_write_route_for_project_files() {
    let state = test_state(true).await;
    let headers = alice();
    let (status, _) = post_json(
        "/workstations/1/file",
        &headers,
        &state,
        json!({"path": "README.md", "content": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn workstation_changes_requires_authentication() {
    let state = test_state(true).await;
    let (status, _) = get("/workstations/1/changes", &HeaderMap::new(), &state).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn missing_workstation_changes_returns_not_found() {
    let state = test_state(true).await;
    let headers = alice();
    let (status, _) = get("/workstations/99/changes", &headers, &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn participant_browses_any_workstation_changes() {
    let mut state = test_state(true).await;
    state.cluster.kubectl = "/nonexistent-kubectl".into();
    let headers = alice();
    state.chat_store.create_workstation("ws-1").await.unwrap();
    let (status, _) = get("/workstations/1/changes", &headers, &state).await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
    assert_ne!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn no_write_route_for_changes() {
    let state = test_state(true).await;
    let headers = alice();
    let (status, _) = post_json(
        "/workstations/1/changes",
        &headers,
        &state,
        json!({"message": "push"}),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn person_opens_session_by_project_without_choosing_station() {
    let state = test_state(true).await;
    let alice = alice();
    let team = create_team(&alice, &state).await;
    let project_id = create(
        "/projects",
        &alice,
        &state,
        json!({"name": "s", "team_id": team}),
    )
    .await;
    let (status, body) = post_json(
        "/sessions",
        &alice,
        &state,
        json!({"project_id": project_id, "title": "фича"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["project_id"], project_id);
    assert_eq!(parse(&body)["title"], "фича");
    let (status, _) = post_json("/sessions", &alice, &state, json!({"project_id": 999})).await;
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
    let alice = alice();
    let team = create_team(&alice, &state).await;
    let project_id = create(
        "/projects",
        &alice,
        &state,
        json!({"name": "s", "team_id": team}),
    )
    .await;
    let (status, body) = post_json(
        "/sessions",
        &alice,
        &state,
        json!({"project_id": project_id}),
    )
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
