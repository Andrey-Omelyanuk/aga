//! Файлы ядра: проекта, чата и личные — по правам, по адресу с секретной
//! частью (без входа) и со станции через CLI `aga` (настоящий HTTP: ядро
//! слушает случайный порт, CLI — sh-скрипт образа станции).

use super::*;
use crate::chat::StationAccess;
use crate::scope::{station_command, CoreAccess};

fn admin() -> HeaderMap {
    auth_headers("root", &["admin"])
}

/// Проект alice (без git), её сессия по нему. (проект, чат сессии)
async fn project_with_session(state: &AppState) -> (i64, i64) {
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, state).await;
    let (status, body) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({"name": "app", "team_id": team}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let project = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, body) = post_json(
        "/sessions",
        &alice,
        state.clone(),
        serde_json::json!({"project_id": project}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (project, json_get(&body, &["id"]).unwrap().as_i64().unwrap())
}

/// PUT с телом-байтами.
async fn put_bytes(
    uri: &str,
    headers: &HeaderMap,
    state: &AppState,
    bytes: &[u8],
) -> (StatusCode, String) {
    let mut req = Request::builder().method("PUT").uri(uri);
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let resp = create_router(state.clone())
        .oneshot(req.body(Body::from(bytes.to_vec())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

/// GET без входа: (статус, байты).
async fn get_raw(uri: &str, state: &AppState) -> (StatusCode, Vec<u8>) {
    let resp = create_router(state.clone())
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, body.to_vec())
}

fn entries(body: &str) -> Vec<serde_json::Value> {
    json_get(body, &["entries"])
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

// === Люди: по правам ===

#[tokio::test]
async fn team_member_uploads_file_to_project_files() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = auth_headers("alice", &["participant"]);
    let (status, body) = put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice,
        &state,
        b"hello",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["path"]).unwrap(), "docs/a.txt");
    assert_eq!(json_get(&body, &["size"]).unwrap(), 5);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_outside_project_team_does_not_upload_to_project_files() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let carol = auth_headers("carol", &["participant"]);
    let (status, _) = put_bytes(
        &format!("/files/project/{project}?path=a.txt"),
        &carol,
        &state,
        b"x",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get(&format!("/files/project/{project}"), &carol, state.clone()).await;
    assert!(entries(&body).is_empty(), "{body}");
    cleanup(&file).await;
}

#[tokio::test]
async fn any_participant_sees_project_files_and_downloads_them() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = auth_headers("alice", &["participant"]);
    put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice,
        &state,
        b"hello",
    )
    .await;
    let carol = auth_headers("carol", &["participant"]);
    let (status, body) = get(
        &format!("/files/project/{project}?path=docs"),
        &carol,
        state.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list = entries(&body);
    assert_eq!(list[0]["name"], "a.txt");
    let (status, bytes) = get_raw(list[0]["address"].as_str().unwrap(), &state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"hello");
    cleanup(&file).await;
}

#[tokio::test]
async fn project_without_git_repo_has_project_files() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = auth_headers("alice", &["participant"]);
    let (_, body) = get(&format!("/projects/{project}"), &alice, state.clone()).await;
    assert_eq!(json_get(&body, &["has_git"]).unwrap(), false);
    let (status, _) = put_bytes(
        &format!("/files/project/{project}?path=a.txt"),
        &alice,
        &state,
        b"x",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = get(&format!("/files/project/{project}"), &alice, state.clone()).await;
    assert_eq!(entries(&body).len(), 1);
    cleanup(&file).await;
}

/// Сообщение alice в чате: id сообщения.
async fn alice_says(state: &AppState, chat: i64, text: &str) -> i64 {
    let alice = auth_headers("alice", &["participant"]);
    let (status, body) = post_json(
        &format!("/chats/{chat}/messages"),
        &alice,
        state.clone(),
        serde_json::json!({ "body": text }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    json_get(&body, &["message", "id"])
        .unwrap()
        .as_i64()
        .unwrap()
}

#[tokio::test]
async fn person_attaches_file_to_message() {
    let (state, file) = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = alice_says(&state, chat, "отчёт").await;
    let alice = auth_headers("alice", &["participant"]);
    let (status, body) = put_bytes(
        &format!("/messages/{message}/files?name=report.txt"),
        &alice,
        &state,
        b"report",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["name"]).unwrap(), "report.txt");
    cleanup(&file).await;
}

#[tokio::test]
async fn attached_file_shows_at_message_and_downloads() {
    let (state, file) = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = alice_says(&state, chat, "отчёт").await;
    let alice = auth_headers("alice", &["participant"]);
    put_bytes(
        &format!("/messages/{message}/files?name=report.txt"),
        &alice,
        &state,
        b"report",
    )
    .await;
    let bob = auth_headers("bob", &["participant"]);
    let (_, body) = get(&format!("/chats/{chat}"), &bob, state.clone()).await;
    let messages = json_get(&body, &["messages"]).unwrap();
    let msg = messages
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == message)
        .unwrap();
    assert_eq!(msg["files"][0]["name"], "report.txt");
    let (status, bytes) = get_raw(msg["files"][0]["address"].as_str().unwrap(), &state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"report");
    cleanup(&file).await;
}

#[tokio::test]
async fn file_attached_in_thread_shows_among_files_of_its_root_chat() {
    let (state, file) = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = alice_says(&state, chat, "обсудим").await;
    let alice = auth_headers("alice", &["participant"]);
    let (status, body) = post_json(
        &format!("/messages/{message}/thread"),
        &alice,
        state.clone(),
        serde_json::json!({"title": "нить", "body": "в нити"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let thread = json_get(&body, &["chat", "id"]).unwrap().as_i64().unwrap();
    let in_thread = alice_says(&state, thread, "файл в нити").await;
    put_bytes(
        &format!("/messages/{in_thread}/files?name=t.txt"),
        &alice,
        &state,
        b"t",
    )
    .await;
    let (_, body) = get(&format!("/files/chat/{chat}"), &alice, state.clone()).await;
    let names: Vec<_> = entries(&body).iter().map(|e| e["name"].clone()).collect();
    assert_eq!(names, vec![serde_json::json!("t.txt")]);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_who_cannot_write_to_chat_does_not_attach_file_to_it() {
    let (state, file) = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = alice_says(&state, chat, "отчёт").await;
    // Чужое сообщение — нет; деактивированный автор — тоже нет.
    let carol = auth_headers("carol", &["participant"]);
    let (status, _) = put_bytes(
        &format!("/messages/{message}/files?name=x"),
        &carol,
        &state,
        b"x",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let alice = auth_headers("alice", &["participant"]);
    let alice_id = user_id(&state, &alice).await;
    post_json(
        &format!("/users/{alice_id}/active"),
        &admin(),
        state.clone(),
        serde_json::json!({"active": false}),
    )
    .await;
    let (status, _) = put_bytes(
        &format!("/messages/{message}/files?name=x"),
        &alice,
        &state,
        b"x",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    cleanup(&file).await;
}

#[tokio::test]
async fn user_uploads_file_to_own_personal_files() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let me = user_id(&state, &alice).await;
    let (status, body) = put_bytes(
        &format!("/files/user/{me}?path=notes.md"),
        &alice,
        &state,
        b"# me",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = get(&format!("/files/user/{me}"), &alice, state.clone()).await;
    assert_eq!(entries(&body)[0]["name"], "notes.md");
    cleanup(&file).await;
}

#[tokio::test]
async fn personal_files_of_user_are_not_visible_to_other_users() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let me = user_id(&state, &alice).await;
    put_bytes(
        &format!("/files/user/{me}?path=notes.md"),
        &alice,
        &state,
        b"# me",
    )
    .await;
    let bob = auth_headers("bob", &["participant"]);
    let (status, _) = get(&format!("/files/user/{me}"), &bob, state.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = put_bytes(&format!("/files/user/{me}?path=x"), &bob, &state, b"x").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn upload_under_existing_name_overwrites_file() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = auth_headers("alice", &["participant"]);
    let uri = format!("/files/project/{project}?path=a.txt");
    let (_, first) = put_bytes(&uri, &alice, &state, b"one").await;
    let (_, second) = put_bytes(&uri, &alice, &state, b"two!").await;
    let address = json_get(&second, &["address"]).unwrap();
    assert_eq!(json_get(&first, &["address"]).unwrap(), address);
    let (_, bytes) = get_raw(address.as_str().unwrap(), &state).await;
    assert_eq!(bytes, b"two!");
    let (_, body) = get(&format!("/files/project/{project}"), &alice, state.clone()).await;
    assert_eq!(entries(&body).len(), 1);
    cleanup(&file).await;
}

#[tokio::test]
async fn file_cannot_be_deleted() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = auth_headers("alice", &["participant"]);
    put_bytes(
        &format!("/files/project/{project}?path=a.txt"),
        &alice,
        &state,
        b"x",
    )
    .await;
    let (status, _) = delete_json(
        &format!("/files/project/{project}?path=a.txt"),
        &admin(),
        state.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let (_, body) = get(&format!("/files/project/{project}"), &alice, state.clone()).await;
    assert_eq!(entries(&body).len(), 1);
    cleanup(&file).await;
}

// === Адрес с секретной частью ===

/// Файл проекта `docs/a.txt`: (адрес файла, адрес папки docs).
async fn addressed_file(state: &AppState) -> (String, String) {
    let (project, _) = project_with_session(state).await;
    let alice = auth_headers("alice", &["participant"]);
    let (_, body) = put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice,
        state,
        b"hello",
    )
    .await;
    let file_address = json_get(&body, &["address"])
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    let (_, body) = get(
        &format!("/files/project/{project}?path=docs"),
        &alice,
        state.clone(),
    )
    .await;
    let dir_address = json_get(&body, &["address"])
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    (file_address, dir_address)
}

#[tokio::test]
async fn file_in_interface_has_address_with_secret_part() {
    let (state, file) = test_state(true).await;
    let (address, dir) = addressed_file(&state).await;
    let re =
        regex::Regex::new(r"^/f/p\d+~[0-9a-f]{32}/docs~[0-9a-f]{32}/a\.txt~[0-9a-f]{32}$").unwrap();
    assert!(re.is_match(&address), "{address}");
    assert!(address.starts_with(&format!("{dir}/")), "{address} {dir}");
    cleanup(&file).await;
}

#[tokio::test]
async fn file_downloads_by_address_with_secret_part_without_login() {
    let (state, file) = test_state(true).await;
    let (address, _) = addressed_file(&state).await;
    let (status, bytes) = get_raw(&address, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"hello");
    cleanup(&file).await;
}

#[tokio::test]
async fn folder_address_with_secret_part_shows_its_contents() {
    let (state, file) = test_state(true).await;
    let (address, dir) = addressed_file(&state).await;
    let (status, bytes) = get_raw(&dir, &state).await;
    assert_eq!(status, StatusCode::OK);
    let body = String::from_utf8(bytes).unwrap();
    let list = entries(&body);
    assert_eq!(list[0]["name"], "a.txt");
    assert_eq!(list[0]["address"], address);
    cleanup(&file).await;
}

#[tokio::test]
async fn address_with_wrong_secret_part_opens_nothing() {
    let (state, file) = test_state(true).await;
    let (address, dir) = addressed_file(&state).await;
    // Неверный секрет файла, папки или области — ничего нет.
    let bad_file = format!("{}0000", &address[..address.len() - 4]);
    let bad_dir = address.replacen(
        dir.rsplit('~').next().unwrap(),
        "0123456789abcdef0123456789abcdef",
        1,
    );
    let area_secret = dir.split('/').nth(2).unwrap().split('~').nth(1).unwrap();
    let bad_area = address.replacen(area_secret, "fedcba9876543210fedcba9876543210", 1);
    for bad in [bad_file, bad_dir, bad_area, "/f/p1".to_string()] {
        let (status, _) = get_raw(&bad, &state).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{bad}");
    }
    cleanup(&file).await;
}

// === Станция: CLI `aga` ===

/// Ядро на случайном порту.
async fn serve(state: &AppState) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::server::create_router(state.clone());
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (url, handle)
}

/// Команда агента пользователя `user` в чате `chat` на станции, как её
/// строит агент (доступ к ядру — на время команды); `aga` — CLI образа
/// станции. (успех, вывод и ошибки)
async fn on_station(
    state: &AppState,
    core: &str,
    user: i64,
    chat: i64,
    script: &str,
) -> (bool, String) {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../infra/k8s/workstation-image/aga"
        ),
        bin.join("aga"),
    )
    .unwrap();
    let token = state
        .chat_store
        .issue_station_token(user, Some(chat), std::time::Duration::from_secs(60))
        .await
        .unwrap();
    let access = CoreAccess {
        url: core.to_string(),
        token: token.clone(),
    };
    let command = station_command(
        &StationAccess::Holder,
        root.path().to_str().unwrap(),
        Some(&access),
        script,
    );
    let out = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(&command)
        .env(
            "PATH",
            format!(
                "{}:{}",
                bin.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .output()
        .await
        .unwrap();
    state.chat_store.revoke_station_token(&token).await.unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[tokio::test]
async fn agent_on_station_uploads_file_to_project_files_with_aga() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let alice = user_id(&state, &auth_headers("alice", &["participant"])).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice,
        chat,
        "echo plan > plan.md && aga files put plan.md project:docs/plan.md",
    )
    .await;
    assert!(ok, "{out}");
    let (_, body) = get(
        &format!("/files/project/{project}?path=docs"),
        &auth_headers("bob", &["participant"]),
        state.clone(),
    )
    .await;
    assert_eq!(entries(&body)[0]["name"], "plan.md");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_on_station_downloads_project_file_with_aga() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let alice_h = auth_headers("alice", &["participant"]);
    put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice_h,
        &state,
        b"from core",
    )
    .await;
    let alice = user_id(&state, &alice_h).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice,
        chat,
        "aga files get project:docs/a.txt got.txt && cat got.txt",
    )
    .await;
    assert!(ok, "{out}");
    assert!(out.contains("from core"), "{out}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn on_station_agent_addresses_files_by_paths_without_secret_part() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let alice_h = auth_headers("alice", &["participant"]);
    put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice_h,
        &state,
        b"x",
    )
    .await;
    let alice = user_id(&state, &alice_h).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice,
        chat,
        "aga files ls && aga files ls project:docs",
    )
    .await;
    assert!(ok, "{out}");
    assert_eq!(out, "docs/\na.txt\t1\n");
    assert!(!out.contains('~'), "{out}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_attaches_file_from_station_to_its_message() {
    let (state, file) = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice = user_id(&state, &auth_headers("alice", &["participant"])).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice,
        chat,
        "echo done > report.txt && aga chat attach report.txt",
    )
    .await;
    assert!(ok, "{out}");
    let messages = state.chat_store.list_messages(chat).await.unwrap();
    let last = messages.last().unwrap();
    assert_eq!((last.author_id, last.origin.as_str()), (alice, "agent"));
    let (_, body) = get(
        &format!("/chats/{chat}"),
        &auth_headers("bob", &["participant"]),
        state.clone(),
    )
    .await;
    let detail = json_get(&body, &["messages"]).unwrap();
    let msg = detail
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == last.id)
        .unwrap();
    assert_eq!(msg["files"][0]["name"], "report.txt");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_reads_and_writes_personal_files_of_its_user() {
    let (state, file) = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice_h = auth_headers("alice", &["participant"]);
    let alice = user_id(&state, &alice_h).await;
    put_bytes(
        &format!("/files/user/{alice}?path=todo.md"),
        &alice_h,
        &state,
        b"- buy milk",
    )
    .await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice,
        chat,
        "aga files get me:todo.md - && echo note > n.md && aga files put n.md me:notes/n.md",
    )
    .await;
    assert!(ok, "{out}");
    assert!(out.contains("- buy milk"), "{out}");
    let (_, body) = get(
        &format!("/files/user/{alice}?path=notes"),
        &alice_h,
        state.clone(),
    )
    .await;
    assert_eq!(entries(&body)[0]["name"], "n.md");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_does_not_see_personal_files_of_other_users() {
    let (state, file) = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice_h = auth_headers("alice", &["participant"]);
    let alice = user_id(&state, &alice_h).await;
    put_bytes(
        &format!("/files/user/{alice}?path=secret.md"),
        &alice_h,
        &state,
        b"alice only",
    )
    .await;
    let bob = user_id(&state, &auth_headers("bob", &["participant"])).await;
    let (core, server) = serve(&state).await;
    // `me` агента bob — личные файлы bob: файлов alice там нет.
    let (ok, out) = on_station(&state, &core, bob, chat, "aga files ls me:").await;
    assert!(ok, "{out}");
    assert!(!out.contains("secret.md"), "{out}");
    let (ok, out) = on_station(&state, &core, bob, chat, "aga files get me:secret.md -").await;
    assert!(!ok, "{out}");
    assert!(!out.contains("alice only"), "{out}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_of_user_outside_project_team_does_not_write_to_project_files() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let carol = user_id(&state, &auth_headers("carol", &["participant"])).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        carol,
        chat,
        "echo x > x.md && aga files put x.md project:x.md",
    )
    .await;
    assert!(!ok, "{out}");
    assert!(
        out.contains("запись запрещена: @carol не в команде проекта"),
        "{out}"
    );
    let (_, body) = get(
        &format!("/files/project/{project}"),
        &auth_headers("alice", &["participant"]),
        state.clone(),
    )
    .await;
    assert!(entries(&body).is_empty(), "{body}");
    server.abort();
    cleanup(&file).await;
}

#[test]
fn station_has_no_storage_keys() {
    // Команда агента получает только адрес ядра и свой доступ; ключей S3 в
    // её окружении нет — и под станции их не получает.
    let access = CoreAccess {
        url: "http://core:8080".into(),
        token: "tok".into(),
    };
    let command = station_command(
        &StationAccess::Holder,
        "/work",
        Some(&access),
        "aga files ls",
    );
    for needle in ["S3", "AWS", "MINIO", "SECRET_KEY", "ACCESS_KEY"] {
        assert!(
            !command.to_uppercase().contains(needle),
            "{needle}: {command}"
        );
    }
    let manifest = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../infra/k8s/workstation-pod.yaml"
    ))
    .unwrap();
    for needle in ["S3", "MINIO", "AWS"] {
        assert!(!manifest.to_uppercase().contains(needle), "{needle}");
    }
}
