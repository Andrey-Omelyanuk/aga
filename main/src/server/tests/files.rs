//! Файлы ядра: проекта, чата и личные — по правам, по адресу с секретной
//! частью (без входа) и со станции через CLI `aga` (настоящий HTTP: ядро
//! слушает случайный порт, CLI — sh-скрипт образа станции).

use super::*;
use crate::chat::StationAccess;
use crate::scope::{station_command, CoreAccess};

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

fn entries(body: &str) -> Vec<Value> {
    parse(body)["entries"].as_array().unwrap().clone()
}

// === Люди: по правам ===

#[tokio::test]
async fn team_member_uploads_file_to_project_files() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = alice();
    let (status, body) = put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice,
        &state,
        b"hello",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["path"], "docs/a.txt");
    assert_eq!(parse(&body)["size"], 5);
}

#[tokio::test]
async fn participant_outside_project_team_does_not_upload_to_project_files() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let carol = participant("carol");
    let (status, _) = put_bytes(
        &format!("/files/project/{project}?path=a.txt"),
        &carol,
        &state,
        b"x",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get(&format!("/files/project/{project}"), &carol, &state).await;
    assert!(entries(&body).is_empty(), "{body}");
}

#[tokio::test]
async fn any_participant_sees_project_files_and_downloads_them() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = alice();
    put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice,
        &state,
        b"hello",
    )
    .await;
    let carol = participant("carol");
    let (status, body) = get(
        &format!("/files/project/{project}?path=docs"),
        &carol,
        &state,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list = entries(&body);
    assert_eq!(list[0]["name"], "a.txt");
    let (status, bytes) = get_raw(list[0]["address"].as_str().unwrap(), &state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"hello");
}

#[tokio::test]
async fn project_without_git_repo_has_project_files() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = alice();
    let (_, body) = get(&format!("/projects/{project}"), &alice, &state).await;
    assert_eq!(parse(&body)["has_git"], false);
    let (status, _) = put_bytes(
        &format!("/files/project/{project}?path=a.txt"),
        &alice,
        &state,
        b"x",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = get(&format!("/files/project/{project}"), &alice, &state).await;
    assert_eq!(entries(&body).len(), 1);
}

/// Сообщение alice в чате: id сообщения.
async fn alice_says(state: &AppState, chat: i64, text: &str) -> i64 {
    let alice = alice();
    let (status, body) = post_json(
        &format!("/chats/{chat}/messages"),
        &alice,
        state,
        json!({ "body": text }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["message"]["id"].as_i64().unwrap()
}

#[tokio::test]
async fn person_attaches_file_to_message() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = alice_says(&state, chat, "отчёт").await;
    let alice = alice();
    let (status, body) = put_bytes(
        &format!("/messages/{message}/files?name=report.txt"),
        &alice,
        &state,
        b"report",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["name"], "report.txt");
}

#[tokio::test]
async fn attached_file_shows_at_message_and_downloads() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = alice_says(&state, chat, "отчёт").await;
    let alice = alice();
    put_bytes(
        &format!("/messages/{message}/files?name=report.txt"),
        &alice,
        &state,
        b"report",
    )
    .await;
    let bob = participant("bob");
    let (_, body) = get(&format!("/chats/{chat}"), &bob, &state).await;
    let messages = parse(&body)["messages"].clone();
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
}

#[tokio::test]
async fn file_attached_in_thread_shows_among_files_of_its_root_chat() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = alice_says(&state, chat, "обсудим").await;
    let alice = alice();
    let (status, body) = post_json(
        &format!("/messages/{message}/thread"),
        &alice,
        &state,
        json!({"title": "нить", "body": "в нити"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let thread = parse(&body)["chat"]["id"].as_i64().unwrap();
    let in_thread = alice_says(&state, thread, "файл в нити").await;
    put_bytes(
        &format!("/messages/{in_thread}/files?name=t.txt"),
        &alice,
        &state,
        b"t",
    )
    .await;
    let (_, body) = get(&format!("/files/chat/{chat}"), &alice, &state).await;
    let names: Vec<_> = entries(&body).iter().map(|e| e["name"].clone()).collect();
    assert_eq!(names, vec![json!("t.txt")]);
}

#[tokio::test]
async fn participant_who_cannot_write_to_chat_does_not_attach_file_to_it() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = alice_says(&state, chat, "отчёт").await;
    // Чужое сообщение — нет; деактивированный автор — тоже нет.
    let carol = participant("carol");
    let (status, _) = put_bytes(
        &format!("/messages/{message}/files?name=x"),
        &carol,
        &state,
        b"x",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let alice = alice();
    let alice_id = user_id(&state, &alice).await;
    post_json(
        &format!("/users/{alice_id}/active"),
        &admin(),
        &state,
        json!({"active": false}),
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
}

#[tokio::test]
async fn user_uploads_file_to_own_personal_files() {
    let state = test_state(true).await;
    let alice = alice();
    let me = user_id(&state, &alice).await;
    let (status, body) = put_bytes(
        &format!("/files/user/{me}?path=notes.md"),
        &alice,
        &state,
        b"# me",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = get(&format!("/files/user/{me}"), &alice, &state).await;
    assert_eq!(entries(&body)[0]["name"], "notes.md");
}

#[tokio::test]
async fn personal_files_of_user_are_not_visible_to_other_users() {
    let state = test_state(true).await;
    let alice = alice();
    let me = user_id(&state, &alice).await;
    put_bytes(
        &format!("/files/user/{me}?path=notes.md"),
        &alice,
        &state,
        b"# me",
    )
    .await;
    let bob = participant("bob");
    let (status, _) = get(&format!("/files/user/{me}"), &bob, &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = put_bytes(&format!("/files/user/{me}?path=x"), &bob, &state, b"x").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn upload_under_existing_name_overwrites_file() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = alice();
    let uri = format!("/files/project/{project}?path=a.txt");
    let (_, first) = put_bytes(&uri, &alice, &state, b"one").await;
    let (_, second) = put_bytes(&uri, &alice, &state, b"two!").await;
    let address = parse(&second)["address"].clone();
    assert_eq!(parse(&first)["address"], address);
    let (_, bytes) = get_raw(address.as_str().unwrap(), &state).await;
    assert_eq!(bytes, b"two!");
    let (_, body) = get(&format!("/files/project/{project}"), &alice, &state).await;
    assert_eq!(entries(&body).len(), 1);
}

#[tokio::test]
async fn file_cannot_be_deleted() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice = alice();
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
        &state,
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let (_, body) = get(&format!("/files/project/{project}"), &alice, &state).await;
    assert_eq!(entries(&body).len(), 1);
}

// === Адрес с секретной частью ===

/// Файл проекта `docs/a.txt`: (адрес файла, адрес папки docs).
async fn addressed_file(state: &AppState) -> (String, String) {
    let (project, _) = project_with_session(state).await;
    let alice = alice();
    let (_, body) = put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice,
        state,
        b"hello",
    )
    .await;
    let file_address = parse(&body)["address"].as_str().unwrap().to_string();
    let (_, body) = get(
        &format!("/files/project/{project}?path=docs"),
        &alice,
        state,
    )
    .await;
    let dir_address = parse(&body)["address"].as_str().unwrap().to_string();
    (file_address, dir_address)
}

#[tokio::test]
async fn file_in_interface_has_address_with_secret_part() {
    let state = test_state(true).await;
    let (address, dir) = addressed_file(&state).await;
    let re =
        regex::Regex::new(r"^/f/p\d+~[0-9a-f]{32}/docs~[0-9a-f]{32}/a\.txt~[0-9a-f]{32}$").unwrap();
    assert!(re.is_match(&address), "{address}");
    assert!(address.starts_with(&format!("{dir}/")), "{address} {dir}");
}

#[tokio::test]
async fn file_downloads_by_address_with_secret_part_without_login() {
    let state = test_state(true).await;
    let (address, _) = addressed_file(&state).await;
    let (status, bytes) = get_raw(&address, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"hello");
}

#[tokio::test]
async fn address_opens_file_with_percent_and_cyrillic_in_name() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let path = format!("/files/project/{project}?path=%D0%BE%D1%82%D1%87%D1%91%D1%82%20100%25.txt");
    let (_, body) = put_bytes(&path, &alice(), &state, b"hello").await;
    assert_eq!(parse(&body)["name"], "отчёт 100%.txt");
    let address = parse(&body)["address"].as_str().unwrap().to_string();
    assert!(!address.contains(' '), "{address}");
    let (status, bytes) = get_raw(&address, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"hello");
}

#[tokio::test]
async fn folder_address_with_secret_part_shows_its_contents() {
    let state = test_state(true).await;
    let (address, dir) = addressed_file(&state).await;
    let (status, bytes) = get_raw(&dir, &state).await;
    assert_eq!(status, StatusCode::OK);
    let body = String::from_utf8(bytes).unwrap();
    let list = entries(&body);
    assert_eq!(list[0]["name"], "a.txt");
    assert_eq!(list[0]["address"], address);
}

#[tokio::test]
async fn address_with_wrong_secret_part_opens_nothing() {
    let state = test_state(true).await;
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
}

// === Станция: CLI `aga` ===

#[tokio::test]
async fn agent_on_station_uploads_file_to_project_files_with_aga() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let alice = user_id(&state, &alice()).await;
    let core = serve(&state).await;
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
        &participant("bob"),
        &state,
    )
    .await;
    assert_eq!(entries(&body)[0]["name"], "plan.md");
}

#[tokio::test]
async fn agent_on_station_downloads_project_file_with_aga() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let alice_h = alice();
    put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice_h,
        &state,
        b"from core",
    )
    .await;
    let alice = user_id(&state, &alice_h).await;
    let core = serve(&state).await;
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
}

#[tokio::test]
async fn on_station_agent_addresses_files_by_paths_without_secret_part() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let alice_h = alice();
    put_bytes(
        &format!("/files/project/{project}?path=docs/a.txt"),
        &alice_h,
        &state,
        b"x",
    )
    .await;
    let alice = user_id(&state, &alice_h).await;
    let core = serve(&state).await;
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
}

#[tokio::test]
async fn agent_attaches_file_from_station_to_its_message() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice = user_id(&state, &alice()).await;
    let core = serve(&state).await;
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
    let (_, body) = get(&format!("/chats/{chat}"), &participant("bob"), &state).await;
    let detail = parse(&body)["messages"].clone();
    let msg = detail
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == last.id)
        .unwrap();
    assert_eq!(msg["files"][0]["name"], "report.txt");
}

#[tokio::test]
async fn agent_reads_and_writes_personal_files_of_its_user() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice_h = alice();
    let alice = user_id(&state, &alice_h).await;
    put_bytes(
        &format!("/files/user/{alice}?path=todo.md"),
        &alice_h,
        &state,
        b"- buy milk",
    )
    .await;
    let core = serve(&state).await;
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
    let (_, body) = get(&format!("/files/user/{alice}?path=notes"), &alice_h, &state).await;
    assert_eq!(entries(&body)[0]["name"], "n.md");
}

#[tokio::test]
async fn agent_does_not_see_personal_files_of_other_users() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice_h = alice();
    let alice = user_id(&state, &alice_h).await;
    put_bytes(
        &format!("/files/user/{alice}?path=secret.md"),
        &alice_h,
        &state,
        b"alice only",
    )
    .await;
    let bob = user_id(&state, &participant("bob")).await;
    let core = serve(&state).await;
    // `me` агента bob — личные файлы bob: файлов alice там нет.
    let (ok, out) = on_station(&state, &core, bob, chat, "aga files ls me:").await;
    assert!(ok, "{out}");
    assert!(!out.contains("secret.md"), "{out}");
    let (ok, out) = on_station(&state, &core, bob, chat, "aga files get me:secret.md -").await;
    assert!(!ok, "{out}");
    assert!(!out.contains("alice only"), "{out}");
}

#[tokio::test]
async fn agent_of_user_outside_project_team_does_not_write_to_project_files() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let carol = user_id(&state, &participant("carol")).await;
    let core = serve(&state).await;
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
    let (_, body) = get(&format!("/files/project/{project}"), &alice(), &state).await;
    assert!(entries(&body).is_empty(), "{body}");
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
        &StationAccess::Admin,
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
        "/../infra/k8s/core/45-stations.yaml"
    ))
    .unwrap();
    for needle in ["S3", "MINIO", "AWS"] {
        assert!(!manifest.to_uppercase().contains(needle), "{needle}");
    }
}
