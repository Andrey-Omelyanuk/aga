//! Воркстейшны: права на управление, содержимое и изменения проекта.

use super::*;

#[tokio::test]
async fn participant_cannot_create_workstation() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    let (status, _) = post_json(
        "/workstations",
        &headers,
        state.clone(),
        serde_json::json!({"name": "w1"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    cleanup(&file).await;
}

#[tokio::test]
async fn workstations_listed_with_state() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    // Админ (внешний) поднял воркстейшн — участник видит его и состояние.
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
async fn releasing_workstation_forbidden_for_participant() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    // Отпускание воркстейшна — процедура админа.
    let (status, _) = post_json(
        "/workstations/1/release",
        &headers,
        state.clone(),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    cleanup(&file).await;
}

#[tokio::test]
async fn marking_workstation_down_forbidden_for_participant() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    // Отметка падения станции — процедура админа.
    let (status, _) = post_json(
        "/workstations/1/down",
        &headers,
        state.clone(),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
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
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    state
        .chat_store
        .create_workstation("ws-1", None)
        .await
        .unwrap();
    // Участник проходит проверку доступа к содержимому любого воркстейшна.
    // Исполнение команды в тестовом окружении может упасть по-разному
    // (нет kubectl/docker — 500; kubectl есть, но пода нет — 404), поэтому
    // проверяем не код ошибки, а то, что это не 401/403: видимость пройдена.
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
    // Просмотр только для чтения: запись файлов проекта не существует.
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
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    state
        .chat_store
        .create_workstation("ws-1", None)
        .await
        .unwrap();
    // Видимость как у содержимого проекта: участник проходит проверку
    // доступа к Changes любого воркстейшна. Исполнение git в тестовом
    // окружении может упасть (нет kubectl/docker) — проверяем, что это
    // не 401/403: видимость пройдена.
    let (status, _) = get("/workstations/1/changes", &headers, state.clone()).await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
    assert_ne!(status, StatusCode::FORBIDDEN);
    cleanup(&file).await;
}

#[tokio::test]
async fn no_write_route_for_changes() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    // Changes только показывает изменения: коммитить и пушить нельзя — на
    // ручке нет write-методов.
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

/// Станция с держателем, гостем и описанием (как после работы агентов).
async fn held_station(state: &AppState) -> i64 {
    let store = &state.chat_store;
    let holder = store
        .insert_user("carol", "human", false, None, None)
        .await
        .unwrap();
    let guest = store
        .insert_user("dave", "human", false, None, None)
        .await
        .unwrap();
    let ws = store.create_workstation("build", None).await.unwrap();
    store.set_workstation_state(ws.id, "ready").await.unwrap();
    store.take_workstation(ws.id, holder).await.unwrap();
    store
        .describe_workstation(ws.id, holder, "Rust и Docker")
        .await
        .unwrap();
    store.invite_guest(ws.id, holder, guest).await.unwrap();
    ws.id
}

#[tokio::test]
async fn people_see_holder_guests_and_description_in_station_list() {
    let (state, file) = test_state(true).await;
    held_station(&state).await;
    let headers = auth_headers("alice", &["participant"]);
    let (status, body) = get("/workstations", &headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let list: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(list[0]["holder_name"], "carol");
    assert_eq!(list[0]["description"], "Rust и Docker");
    assert_eq!(list[0]["guests"][0]["name"], "dave");
    cleanup(&file).await;
}

#[tokio::test]
async fn station_list_shows_guests_without_folders() {
    let (state, file) = test_state(true).await;
    held_station(&state).await;
    let headers = auth_headers("alice", &["participant"]);
    let (status, body) = get("/workstations", &headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let list: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    let guest = list[0]["guests"][0].as_object().unwrap();
    assert_eq!(guest["name"], "dave");
    assert!(!guest.contains_key("folder"), "{guest:?}");
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_frees_station_held_by_agent() {
    let (state, file) = test_state(true).await;
    let id = held_station(&state).await;
    let admin = auth_headers("bob", &["admin"]);
    let (status, body) = post_json(
        &format!("/workstations/{id}/release"),
        &admin,
        state.clone(),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ws: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(ws["holder_id"].is_null());
    assert_eq!(ws["guests"], serde_json::json!([]));
    // Как и при отпускании держателем, описание остаётся.
    assert_eq!(ws["description"], "Rust и Docker");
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
    // Неизвестный проект — 404.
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
    // У сессии нет станции, станция свободна и пуста по-прежнему.
    assert!(json_get(&body, &["workstation_id"]).is_none());
    let station = state
        .chat_store
        .get_workstation(ws.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(station.holder_id, None);
    // Открывать сессию «на станции» больше негде.
    let (status, _) = post_json(
        &format!("/workstations/{}/session", ws.id),
        &alice,
        state.clone(),
        serde_json::json!({"project_id": project_id}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn station_has_no_aga_ssh_key() {
    let (mut state, file) = test_state(true).await;
    // kubectl — заглушка: записывает аргументы и манифест, отвечает успехом.
    // stdin читает только `apply` (манифест): у остальных вызовов stdin может
    // быть унаследован от процесса тестов и не закрыться.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("kubectl.log");
    let fake = dir.path().join("kubectl");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho \"$@\" >> {0}\n[ \"$1\" != apply ] || cat >> {0}\nexit 0\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    state.cluster.kubectl = fake.to_string_lossy().to_string();
    let admin = auth_headers("root", &["admin"]);
    let (status, body) = post_json(
        "/workstations",
        &admin,
        state.clone(),
        serde_json::json!({"name": "w1"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        json_get(&body, &["secret"]).unwrap(),
        serde_json::Value::Null
    );
    let applied = std::fs::read_to_string(&log).unwrap();
    assert!(applied.contains("kind: Pod"), "{applied}");
    for needle in ["aga-ssh", "id_ed25519", "/etc/secrets", "kind: Secret"] {
        assert!(!applied.contains(needle), "{needle}: {applied}");
    }
    // Публичного SSH-ключа aga больше нет.
    let (status, _) = get("/settings/ssh-key", &admin, state.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}
