//! Заморозка проекта вместо удаления: замороженный проект только читают.

use super::*;
use crate::chat::StationAccess;
use crate::scope::{station_command, CoreAccess};

fn admin() -> HeaderMap {
    auth_headers("root", &["admin"])
}

fn alice() -> HeaderMap {
    auth_headers("alice", &["participant"])
}

/// Проект alice с git в ядре (README в первом коммите) и её сессией: (проект, чат).
async fn project_with_session(state: &AppState) -> (i64, i64) {
    let team = create_team(&alice(), state).await;
    let (_, body) = post_json(
        "/projects",
        &alice(),
        state.clone(),
        serde_json::json!({"name": "app", "team_id": team}),
    )
    .await;
    let project = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    post_json(
        &format!("/projects/{project}/git"),
        &admin(),
        state.clone(),
        serde_json::json!({}),
    )
    .await;
    state
        .git
        .seed_files(project, &[("README.md", "hello\n")])
        .await
        .unwrap();
    let (_, body) = post_json(
        "/sessions",
        &alice(),
        state.clone(),
        serde_json::json!({"project_id": project}),
    )
    .await;
    (project, json_get(&body, &["id"]).unwrap().as_i64().unwrap())
}

async fn freeze(
    state: &AppState,
    headers: &HeaderMap,
    project: i64,
    frozen: bool,
) -> (StatusCode, String) {
    post_json(
        &format!("/projects/{project}/frozen"),
        headers,
        state.clone(),
        serde_json::json!({ "frozen": frozen }),
    )
    .await
}

async fn put_bytes(
    uri: &str,
    headers: &HeaderMap,
    state: &AppState,
    body: Vec<u8>,
    json: bool,
) -> (StatusCode, String) {
    let mut req = Request::builder().method("PUT").uri(uri);
    if json {
        req = req.header("content-type", "application/json");
    }
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let resp = create_router(state.clone())
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn say(state: &AppState, headers: &HeaderMap, chat: i64) -> StatusCode {
    post_json(
        &format!("/chats/{chat}/messages"),
        headers,
        state.clone(),
        serde_json::json!({"body": "сообщение"}),
    )
    .await
    .0
}

#[tokio::test]
async fn admin_freezes_project() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (status, body) = freeze(&state, &admin(), project, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["frozen"]).unwrap(), true);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_does_not_freeze_project() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (status, _) = freeze(&state, &alice(), project, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!state.trace_store.project_frozen(project).await.unwrap());
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_unfreezes_project() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    freeze(&state, &admin(), project, true).await;
    let (status, body) = freeze(&state, &admin(), project, false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["frozen"]).unwrap(), false);
    cleanup(&file).await;
}

#[tokio::test]
async fn after_unfreeze_team_members_write_to_project_chats_again() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    freeze(&state, &admin(), project, true).await;
    assert_eq!(say(&state, &alice(), chat).await, StatusCode::FORBIDDEN);
    freeze(&state, &admin(), project, false).await;
    assert_eq!(say(&state, &alice(), chat).await, StatusCode::OK);
    cleanup(&file).await;
}

#[tokio::test]
async fn project_is_deleted_by_neither_admin_nor_participant() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    for headers in [admin(), alice()] {
        let (status, _) =
            delete_json(&format!("/projects/{project}"), &headers, state.clone()).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }
    assert!(state
        .trace_store
        .get_project(project)
        .await
        .unwrap()
        .is_some());
    cleanup(&file).await;
}

#[tokio::test]
async fn frozen_project_is_marked_in_project_list() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    freeze(&state, &admin(), project, true).await;
    let (_, body) = get("/projects", &alice(), state.clone()).await;
    let list: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(list[0]["frozen"], true);
    cleanup(&file).await;
}

#[tokio::test]
async fn session_does_not_open_in_frozen_project() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    freeze(&state, &admin(), project, true).await;
    for headers in [alice(), admin()] {
        let (status, body) = post_json(
            "/sessions",
            &headers,
            state.clone(),
            serde_json::json!({"project_id": project}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(body.contains("заморожен"), "{body}");
    }
    cleanup(&file).await;
}

#[tokio::test]
async fn nobody_writes_to_chats_of_frozen_project_even_admin() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    freeze(&state, &admin(), project, true).await;
    assert_eq!(say(&state, &alice(), chat).await, StatusCode::FORBIDDEN);
    assert_eq!(say(&state, &admin(), chat).await, StatusCode::FORBIDDEN);
    // Читать — можно.
    let (status, _) = get(&format!("/chats/{chat}"), &alice(), state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    cleanup(&file).await;
}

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

/// Команда агента пользователя `user` в чате `chat` на станции (git, `aga`).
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
        .env("HOME", root.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "agent")
        .env("GIT_AUTHOR_EMAIL", "agent@aga")
        .env("GIT_COMMITTER_NAME", "agent")
        .env("GIT_COMMITTER_EMAIL", "agent@aga")
        .output()
        .await
        .unwrap();
    state.chat_store.revoke_station_token(&token).await.unwrap();
    (
        out.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[tokio::test]
async fn agent_clones_git_repo_of_frozen_project() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    freeze(&state, &admin(), project, true).await;
    let alice_id = user_id(&state, &alice()).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice_id,
        chat,
        &format!("git clone -q \"$AGA_URL/git/{project}.git\" p && cat p/README.md"),
    )
    .await;
    assert!(ok, "{out}");
    assert!(out.contains("hello"), "{out}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn push_to_git_repo_of_frozen_project_is_refused() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let alice_id = user_id(&state, &alice()).await;
    let (core, server) = serve(&state).await;
    freeze(&state, &admin(), project, true).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice_id,
        chat,
        &format!(
            "git clone -q \"$AGA_URL/git/{project}.git\" p && cd p && echo x > x && git add x \
             && git commit -q -m x && git push -q origin HEAD:main"
        ),
    )
    .await;
    assert!(!ok, "{out}");
    assert!(
        out.contains("remote: push запрещён: проект «app» заморожен"),
        "{out}"
    );
    server.abort();
    cleanup(&file).await;
}

/// Внешний bare-репозиторий во временной папке.
fn external_repo(dir: &std::path::Path) -> String {
    let path = dir.join("external.git");
    assert!(std::process::Command::new("git")
        .args(["init", "-q", "--bare", "-b", "main"])
        .arg(&path)
        .status()
        .unwrap()
        .success());
    path.to_string_lossy().to_string()
}

fn head(path: &str) -> String {
    let out = std::process::Command::new("git")
        .args([
            "--git-dir",
            path,
            "rev-parse",
            "--verify",
            "-q",
            "refs/heads/main",
        ])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[tokio::test]
async fn branch_from_external_repo_is_not_pulled_into_frozen_project() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let dir = tempfile::tempdir().unwrap();
    let external = external_repo(dir.path());
    patch_json(
        &format!("/projects/{project}/external"),
        &admin(),
        state.clone(),
        serde_json::json!({ "url": external }),
    )
    .await;
    freeze(&state, &admin(), project, true).await;
    let core_repo = state.git.repo_path(project).to_string_lossy().to_string();
    let before = head(&core_repo);
    let (status, body) = post_json(
        &format!("/projects/{project}/external/pull"),
        &admin(),
        state.clone(),
        serde_json::json!({"branch": "main"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("заморожен"), "{body}");
    assert_eq!(head(&core_repo), before);
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_sends_git_of_frozen_project_to_external_repo() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let dir = tempfile::tempdir().unwrap();
    let external = external_repo(dir.path());
    patch_json(
        &format!("/projects/{project}/external"),
        &admin(),
        state.clone(),
        serde_json::json!({ "url": external }),
    )
    .await;
    freeze(&state, &admin(), project, true).await;
    let (status, body) = post_json(
        &format!("/projects/{project}/external/push"),
        &admin(),
        state.clone(),
        serde_json::json!({"branch": "main"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        head(&external),
        head(&state.git.repo_path(project).to_string_lossy())
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn frozen_project_gets_no_git_and_its_external_repo_does_not_change() {
    let (state, file) = test_state(true).await;
    let team = create_team(&alice(), &state).await;
    let (_, body) = post_json(
        "/projects",
        &alice(),
        state.clone(),
        serde_json::json!({"name": "nogit", "team_id": team}),
    )
    .await;
    let project = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    freeze(&state, &admin(), project, true).await;
    let (status, _) = post_json(
        &format!("/projects/{project}/git"),
        &admin(),
        state.clone(),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = patch_json(
        &format!("/projects/{project}/external"),
        &admin(),
        state.clone(),
        serde_json::json!({"url": "https://example.com/x.git"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let p = state
        .trace_store
        .get_project(project)
        .await
        .unwrap()
        .unwrap();
    assert!(!p.has_git && p.external_url.is_none());
    cleanup(&file).await;
}

#[tokio::test]
async fn files_of_frozen_project_download() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (_, body) = put_bytes(
        &format!("/files/project/{project}?path=a.txt"),
        &alice(),
        &state,
        b"kept".to_vec(),
        false,
    )
    .await;
    let address = json_get(&body, &["address"])
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    freeze(&state, &admin(), project, true).await;
    let resp = create_router(state.clone())
        .oneshot(
            Request::builder()
                .uri(&address)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(&bytes[..], b"kept");
    cleanup(&file).await;
}

#[tokio::test]
async fn nothing_is_uploaded_to_files_of_frozen_project() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    freeze(&state, &admin(), project, true).await;
    for headers in [alice(), admin()] {
        let (status, body) = put_bytes(
            &format!("/files/project/{project}?path=a.txt"),
            &headers,
            &state,
            b"x".to_vec(),
            false,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
    }
    let alice_id = user_id(&state, &alice()).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice_id,
        chat,
        "echo x > x && aga files put x project:x",
    )
    .await;
    assert!(!ok, "{out}");
    assert!(out.contains("заморожен"), "{out}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn variables_of_frozen_project_do_not_change() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    freeze(&state, &admin(), project, true).await;
    let (status, _) = put_bytes(
        &format!("/projects/{project}/env/MODE"),
        &alice(),
        &state,
        serde_json::json!({"value": "x"}).to_string().into_bytes(),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let alice_id = user_id(&state, &alice()).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(&state, &core, alice_id, chat, "aga env set MODE x").await;
    assert!(!ok, "{out}");
    assert!(out.contains("заморожен"), "{out}");
    assert!(state
        .trace_store
        .project_env(project)
        .await
        .unwrap()
        .is_empty());
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn secrets_of_frozen_project_do_not_change() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    freeze(&state, &admin(), project, true).await;
    let (status, _) = put_bytes(
        &format!("/projects/{project}/secrets/TOKEN"),
        &admin(),
        &state,
        serde_json::json!({"value": "x"}).to_string().into_bytes(),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(state
        .trace_store
        .project_env(project)
        .await
        .unwrap()
        .is_empty());
    cleanup(&file).await;
}

#[tokio::test]
async fn team_of_frozen_project_cannot_be_changed() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let before = state
        .trace_store
        .get_project(project)
        .await
        .unwrap()
        .unwrap()
        .team_id;
    let other = create_team(&admin(), &state).await;
    freeze(&state, &admin(), project, true).await;
    let (status, _) = post_json(
        &format!("/projects/{project}/team"),
        &admin(),
        state.clone(),
        serde_json::json!({ "team_id": other }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        state
            .trace_store
            .get_project(project)
            .await
            .unwrap()
            .unwrap()
            .team_id,
        before
    );
    cleanup(&file).await;
}
