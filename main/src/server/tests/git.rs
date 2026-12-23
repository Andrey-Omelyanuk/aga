//! Git проекта в ядре: проект без git, репозиторий заводит админ, станции
//! клонируют и пушат с доступом команды агента, внешний репозиторий ведёт
//! админ. git-клиенту нужен настоящий HTTP — ядро слушает случайный порт.

use super::*;
use crate::chat::StationAccess;
use crate::scope::{station_command, CoreAccess};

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

fn admin() -> HeaderMap {
    auth_headers("root", &["admin"])
}

/// Проект alice (команда — alice) с git-репозиторием в ядре, в котором
/// README в первом коммите. Возвращает id проекта.
async fn git_project(state: &AppState) -> i64 {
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
    let id = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, body) = post_json(
        &format!("/projects/{id}/git"),
        &admin(),
        state.clone(),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    state
        .git
        .seed_files(id, &[("README.md", "hello from core\n")])
        .await
        .unwrap();
    id
}

/// Окружение git, не зависящее от настроек машины, где идут тесты.
fn isolated_git(cmd: &mut tokio::process::Command, home: &std::path::Path) {
    cmd.env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "agent")
        .env("GIT_AUTHOR_EMAIL", "agent@aga")
        .env("GIT_COMMITTER_NAME", "agent")
        .env("GIT_COMMITTER_EMAIL", "agent@aga");
}

/// Команда агента пользователя `user` на станции — так, как её строит
/// агент: с доступом к ядру на время команды. Станция — временная папка,
/// команда идёт `sh` локально. (успех, вывод и ошибки)
async fn on_station(state: &AppState, core: &str, user: i64, script: &str) -> (bool, String) {
    let root = tempfile::tempdir().unwrap();
    let token = state
        .chat_store
        .issue_station_token(user, None, std::time::Duration::from_secs(60))
        .await
        .unwrap();
    let access = CoreAccess {
        url: core.to_string(),
        token: token.clone(),
    };
    let command = station_command(
        &StationAccess::Admin,
        root.path().to_str().unwrap(),
        Some(&access),
        script,
    );
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c").arg(&command);
    isolated_git(&mut cmd, root.path());
    let out = cmd.output().await.unwrap();
    state.chat_store.revoke_station_token(&token).await.unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

const CLONE_AND_PUSH: &str = "git clone -q \"$AGA_URL/git/$PROJECT.git\" project && cd project \
     && echo change > new.txt && git add new.txt && git commit -q -m change \
     && git push -q origin HEAD:main";

#[tokio::test]
async fn agent_on_station_clones_project_repo_from_core() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let alice = user_id(&state, &auth_headers("alice", &["participant"])).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice,
        &format!("git clone -q \"$AGA_URL/git/{project}.git\" project && cat project/README.md"),
    )
    .await;
    assert!(ok, "{out}");
    assert!(out.contains("hello from core"), "{out}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_of_user_outside_project_team_also_clones_project_repo() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let carol = user_id(&state, &auth_headers("carol", &["participant"])).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        carol,
        &format!("git clone -q \"$AGA_URL/git/{project}.git\" project && cat project/README.md"),
    )
    .await;
    assert!(ok, "{out}");
    assert!(out.contains("hello from core"), "{out}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_of_team_member_pushes_to_project_repo() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let alice = user_id(&state, &auth_headers("alice", &["participant"])).await;
    let (core, server) = serve(&state).await;
    let script = CLONE_AND_PUSH.replace("$PROJECT", &project.to_string());
    let (ok, out) = on_station(&state, &core, alice, &script).await;
    assert!(ok, "{out}");
    // Коммит агента — в репозитории проекта в ядре.
    let show = std::process::Command::new("git")
        .arg("--git-dir")
        .arg(state.git.repo_path(project))
        .args(["show", "main:new.txt"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&show.stdout), "change\n");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn push_of_agent_outside_project_team_is_refused_and_agent_sees_why() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let carol = user_id(&state, &auth_headers("carol", &["participant"])).await;
    let (core, server) = serve(&state).await;
    let script = CLONE_AND_PUSH.replace("$PROJECT", &project.to_string());
    let (ok, out) = on_station(&state, &core, carol, &script).await;
    assert!(!ok, "{out}");
    assert!(
        out.contains("remote: push запрещён: @carol не в команде проекта «app»"),
        "{out}"
    );
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn revoked_command_access_no_longer_opens_core_git() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let alice = user_id(&state, &auth_headers("alice", &["participant"])).await;
    let (core, server) = serve(&state).await;
    let token = state
        .chat_store
        .issue_station_token(alice, None, std::time::Duration::from_secs(60))
        .await
        .unwrap();
    state.chat_store.revoke_station_token(&token).await.unwrap();
    let home = tempfile::tempdir().unwrap();
    let access = CoreAccess {
        url: core.clone(),
        token,
    };
    let command = station_command(
        &StationAccess::Admin,
        home.path().to_str().unwrap(),
        Some(&access),
        &format!("git clone -q \"$AGA_URL/git/{project}.git\" project"),
    );
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c").arg(&command);
    isolated_git(&mut cmd, home.path());
    let out = cmd.output().await.unwrap();
    assert!(!out.status.success());
    // Без доступа (и с отозванным) git ядра закрыт.
    let (status, _) = get(
        &format!("/git/{project}.git/info/refs?service=git-upload-pack"),
        &HeaderMap::new(),
        state.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    server.abort();
    cleanup(&file).await;
}

// === Проект без git и git, который заводит админ ===

#[tokio::test]
async fn admin_creates_git_repo_for_project_in_core() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    let (_, body) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({"name": "app", "team_id": team}),
    )
    .await;
    let id = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, body) = post_json(
        &format!("/projects/{id}/git"),
        &admin(),
        state.clone(),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["has_git"]).unwrap(), true);
    assert_eq!(
        json_get(&body, &["git_path"]).unwrap(),
        format!("/git/{id}.git")
    );
    assert!(state.git.repo_path(id).join("HEAD").exists());
    // Второй раз — уже есть.
    let (status, _) = post_json(
        &format!("/projects/{id}/git"),
        &admin(),
        state.clone(),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_does_not_create_git_repo_for_project_even_team_member() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let team = create_team(&alice, &state).await;
    let (_, body) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({"name": "app", "team_id": team}),
    )
    .await;
    let id = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, _) = post_json(
        &format!("/projects/{id}/git"),
        &alice,
        state.clone(),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!state.git.repo_path(id).exists());
    cleanup(&file).await;
}

// === Внешний репозиторий: ведёт только админ ===

/// «Внешний» репозиторий — bare-репозиторий во временной папке (адрес —
/// абсолютный путь, ключ не нужен).
fn external_repo(dir: &std::path::Path) -> String {
    let path = dir.join("external.git");
    let ok = std::process::Command::new("git")
        .args(["init", "-q", "--bare", "-b", "main"])
        .arg(&path)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    path.to_string_lossy().to_string()
}

async fn set_external(
    state: &AppState,
    headers: &HeaderMap,
    project: i64,
    body: serde_json::Value,
) -> (StatusCode, String) {
    patch_json(
        &format!("/projects/{project}/external"),
        headers,
        state.clone(),
        body,
    )
    .await
}

/// Ветка `branch` внешнего репозитория по пути (sha или пусто).
fn external_head(path: &str, branch: &str) -> String {
    let out = std::process::Command::new("git")
        .args(["--git-dir", path, "rev-parse", "--verify", "-q"])
        .arg(format!("refs/heads/{branch}"))
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Коммит во внешний репозиторий поверх его `main` (или с нуля).
fn commit_to_external(path: &str, file: &str, base: Option<&str>) {
    let work = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(work.path())
            .args(["-c", "user.name=x", "-c", "user.email=x@x"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    match base {
        Some(base) => {
            git(&["init", "-q", "-b", "main"]);
            git(&["fetch", "-q", base, "main"]);
            git(&["reset", "-q", "--hard", "FETCH_HEAD"]);
        }
        None => git(&["init", "-q", "-b", "main"]),
    }
    std::fs::write(work.path().join(file), file).unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", file]);
    git(&["push", "-q", "-f", path, "HEAD:refs/heads/main"]);
}

#[tokio::test]
async fn admin_sets_external_repo_address_and_key_for_project() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let (status, body) = set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({"url": "git@github.com:acme/app.git", "key": "-----BEGIN KEY-----"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        json_get(&body, &["external_url"]).unwrap(),
        "git@github.com:acme/app.git"
    );
    assert_eq!(json_get(&body, &["has_external_key"]).unwrap(), true);
    cleanup(&file).await;
}

#[tokio::test]
async fn external_repo_key_is_not_shown_only_that_it_is_set() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({"url": "https://example.com/app.git", "key": "secret-token"}),
    )
    .await;
    for headers in [admin(), auth_headers("alice", &["participant"])] {
        for uri in ["/projects".to_string(), format!("/projects/{project}")] {
            let (status, body) = get(&uri, &headers, state.clone()).await;
            assert_eq!(status, StatusCode::OK);
            assert!(!body.contains("secret-token"), "{body}");
            assert!(body.contains("\"has_external_key\":true"), "{body}");
        }
    }
    // Правка адреса без ключа ключ не трогает, пустой ключ — удаляет.
    let (_, body) = set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({"url": "https://example.com/other.git"}),
    )
    .await;
    assert_eq!(json_get(&body, &["has_external_key"]).unwrap(), true);
    let (_, body) = set_external(&state, &admin(), project, serde_json::json!({"key": ""})).await;
    assert_eq!(json_get(&body, &["has_external_key"]).unwrap(), false);
    cleanup(&file).await;
}

#[tokio::test]
async fn external_repo_key_does_not_follow_address_to_another_host() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let admin = admin();
    let set = |body| set_external(&state, &admin, project, body);
    let (_, body) = set(serde_json::json!({"url": "https://a.com/x.git", "key": "tok"})).await;
    assert_eq!(json_get(&body, &["has_external_key"]).unwrap(), true);
    let (_, body) = set(serde_json::json!({"url": "https://b.com/x.git"})).await;
    assert_eq!(json_get(&body, &["has_external_key"]).unwrap(), false);
    // Новый ключ вместе с новым адресом принимается; без адреса ключа нет.
    let (_, body) = set(serde_json::json!({"url": "https://a.com/x.git", "key": "tok"})).await;
    assert_eq!(json_get(&body, &["has_external_key"]).unwrap(), true);
    let (_, body) = set(serde_json::json!({"url": ""})).await;
    assert_eq!(json_get(&body, &["has_external_key"]).unwrap(), false);
    cleanup(&file).await;
}

#[tokio::test]
async fn external_repo_address_with_token_is_refused_and_old_one_is_hidden() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let (status, body) = set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({"url": "https://me:tok-123@example.com/app.git"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.contains("ключом"), "{body}");
    // Адрес с токеном из старой БД работает, но токен никому не виден.
    let old = "https://me:tok-123@example.com/app.git";
    state
        .trace_store
        .set_project_external(project, Some(old), None)
        .await
        .unwrap();
    let (_, body) = get(&format!("/projects/{project}"), &admin(), state.clone()).await;
    assert_eq!(
        json_get(&body, &["external_url"]).unwrap(),
        "https://example.com/app.git"
    );
    // Форма сохраняет показанный адрес — прежний не портится.
    set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({"url": "https://example.com/app.git"}),
    )
    .await;
    let stored = state.trace_store.get_project(project).await.unwrap();
    assert_eq!(stored.unwrap().external_url.as_deref(), Some(old));
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_sees_branches_of_project_repo() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let carol = auth_headers("carol", &["participant"]);
    let uri = format!("/projects/{project}/git");
    let (status, body) = get(&uri, &carol, state.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_get(&body, &["default_branch"]).unwrap(), "main");
    let branches = json_get(&body, &["branches"]).unwrap();
    let head = external_head(&state.git.repo_path(project).to_string_lossy(), "main");
    assert_eq!(branches.as_array().unwrap().len(), 1, "{body}");
    assert_eq!(branches[0]["name"], "main");
    assert!(head.starts_with(branches[0]["commit"].as_str().unwrap()));
    assert!(!branches[0]["subject"].as_str().unwrap().is_empty());
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_does_not_set_external_repo_address_or_key() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let alice = auth_headers("alice", &["participant"]);
    let (status, _) = set_external(
        &state,
        &alice,
        project,
        serde_json::json!({"url": "https://example.com/app.git", "key": "k"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = get(&format!("/projects/{project}"), &alice, state.clone()).await;
    assert_eq!(
        json_get(&body, &["external_url"]).unwrap(),
        serde_json::Value::Null
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn external_repo_address_with_garbage_is_not_accepted() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    for bad in [
        "x'; touch /tmp/pwned; echo '",
        "--upload-pack=touch /tmp/pwned",
        "not a url",
    ] {
        let (status, _) =
            set_external(&state, &admin(), project, serde_json::json!({ "url": bad })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_sends_project_branch_to_external_repo() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let dir = tempfile::tempdir().unwrap();
    let external = external_repo(dir.path());
    set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({ "url": external }),
    )
    .await;
    let (status, body) = post_json(
        &format!("/projects/{project}/external/push"),
        &admin(),
        state.clone(),
        serde_json::json!({"branch": "main"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ours = external_head(&state.git.repo_path(project).to_string_lossy(), "main");
    assert_eq!(external_head(&external, "main"), ours);
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_pulls_branch_from_external_repo_into_project_repo() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let dir = tempfile::tempdir().unwrap();
    let external = external_repo(dir.path());
    // Внешний — продолжение main проекта на один коммит.
    let core_repo = state.git.repo_path(project).to_string_lossy().to_string();
    commit_to_external(&external, "upstream.txt", Some(&core_repo));
    set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({ "url": external }),
    )
    .await;
    let (status, body) = post_json(
        &format!("/projects/{project}/external/pull"),
        &admin(),
        state.clone(),
        serde_json::json!({"branch": "main"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        external_head(&core_repo, "main"),
        external_head(&external, "main")
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn pull_that_does_not_fast_forward_is_refused_and_admin_sees_why() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let dir = tempfile::tempdir().unwrap();
    let external = external_repo(dir.path());
    // Внешний main — своя история, не продолжение main проекта.
    commit_to_external(&external, "other.txt", None);
    set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({ "url": external }),
    )
    .await;
    let core_repo = state.git.repo_path(project).to_string_lossy().to_string();
    let before = external_head(&core_repo, "main");
    let (status, body) = post_json(
        &format!("/projects/{project}/external/pull"),
        &admin(),
        state.clone(),
        serde_json::json!({"branch": "main"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("разошлась"), "{body}");
    assert_eq!(external_head(&core_repo, "main"), before);
    cleanup(&file).await;
}

#[tokio::test]
async fn failed_send_to_external_repo_shows_admin_the_reason() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({ "url": "/nonexistent/aga-external.git" }),
    )
    .await;
    let (status, body) = post_json(
        &format!("/projects/{project}/external/push"),
        &admin(),
        state.clone(),
        serde_json::json!({"branch": "main"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(body.contains("nonexistent/aga-external.git"), "{body}");
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_does_not_send_to_or_pull_from_external_repo() {
    let (state, file) = test_state(true).await;
    let project = git_project(&state).await;
    let dir = tempfile::tempdir().unwrap();
    let external = external_repo(dir.path());
    set_external(
        &state,
        &admin(),
        project,
        serde_json::json!({ "url": external }),
    )
    .await;
    let alice = auth_headers("alice", &["participant"]);
    for action in ["push", "pull"] {
        let (status, _) = post_json(
            &format!("/projects/{project}/external/{action}"),
            &alice,
            state.clone(),
            serde_json::json!({"branch": "main"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{action}");
    }
    assert_eq!(external_head(&external, "main"), "");
    cleanup(&file).await;
}

#[test]
fn agents_have_no_tool_to_send_to_external_repo() {
    let names: Vec<String> = crate::agent::tool_specs(true)
        .into_iter()
        .chain(crate::workstation::station_tool_specs())
        .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
        .collect();
    assert!(!names.is_empty());
    for name in &names {
        assert!(
            !name.contains("external") && !name.contains("push") && !name.contains("pull"),
            "{name}"
        );
    }
}
