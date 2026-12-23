//! Общие фикстуры тестов роутера: пользователи, проект с сессией, ядро на
//! порту и команда агента на станции.

use super::*;
use crate::chat::StationAccess;
use crate::scope::{station_command, CoreAccess};

pub(super) fn admin() -> HeaderMap {
    auth_headers("root", &["admin"])
}

pub(super) fn alice() -> HeaderMap {
    auth_headers("alice", &["participant"])
}

/// Проект alice (без git), её сессия по нему. (проект, чат сессии)
pub(super) async fn project_with_session(state: &AppState) -> (i64, i64) {
    let team = create_team(&alice(), state).await;
    let (status, body) = post_json(
        "/projects",
        &alice(),
        state.clone(),
        serde_json::json!({"name": "app", "team_id": team}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let project = json_get(&body, &["id"]).unwrap().as_i64().unwrap();
    let (status, body) = post_json(
        "/sessions",
        &alice(),
        state.clone(),
        serde_json::json!({"project_id": project}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (project, json_get(&body, &["id"]).unwrap().as_i64().unwrap())
}

/// Ядро на случайном порту.
pub(super) async fn serve(state: &AppState) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::server::create_router(state.clone());
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (url, handle)
}

/// Окружение git, не зависящее от настроек машины, где идут тесты.
pub(super) fn isolated_git(cmd: &mut tokio::process::Command, home: &std::path::Path) {
    cmd.env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "agent")
        .env("GIT_AUTHOR_EMAIL", "agent@aga")
        .env("GIT_COMMITTER_NAME", "agent")
        .env("GIT_COMMITTER_EMAIL", "agent@aga");
}

/// Команда агента пользователя `user` в чате `chat` на станции — так, как её
/// строит агент: с доступом к ядру на время команды. Станция — временная папка
/// с CLI `aga` образа станции, команда идёт `sh` локально. (успех, вывод и ошибки)
pub(super) async fn on_station(
    state: &AppState,
    core: &str,
    user: i64,
    chat: impl Into<Option<i64>>,
    script: &str,
) -> (bool, String) {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let tmp = root.path().join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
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
        .issue_station_token(user, chat.into(), std::time::Duration::from_secs(60))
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
    cmd.arg("-c").arg(&command).env(
        "PATH",
        format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        ),
    );
    cmd.env("TMPDIR", &tmp);
    isolated_git(&mut cmd, root.path());
    let out = cmd.output().await.unwrap();
    // Ни ответы ядра, ни значения переменных на станции не остаются.
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "{script}");
    state.chat_store.revoke_station_token(&token).await.unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}
