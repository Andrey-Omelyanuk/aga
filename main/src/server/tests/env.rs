//! Переменные окружения и секреты проекта: кто задаёт, кто видит, что
//! узнаёт держатель станции проекта; CLI `aga env` со станции.

use super::*;
use crate::chat::StationAccess;
use crate::scope::{station_command, CoreAccess};

fn admin() -> HeaderMap {
    auth_headers("root", &["admin"])
}

fn alice() -> HeaderMap {
    auth_headers("alice", &["participant"])
}

/// Проект alice и её сессия: (проект, чат сессии).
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
    let (_, body) = post_json(
        "/sessions",
        &alice(),
        state.clone(),
        serde_json::json!({"project_id": project}),
    )
    .await;
    (project, json_get(&body, &["id"]).unwrap().as_i64().unwrap())
}

async fn put_json(
    uri: &str,
    headers: &HeaderMap,
    state: &AppState,
    body: serde_json::Value,
) -> (StatusCode, String) {
    let mut req = Request::builder()
        .method("PUT")
        .uri(uri)
        .header("content-type", "application/json");
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let resp = create_router(state.clone())
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn set_var(
    state: &AppState,
    headers: &HeaderMap,
    project: i64,
    name: &str,
    value: &str,
) -> StatusCode {
    put_json(
        &format!("/projects/{project}/env/{name}"),
        headers,
        state,
        serde_json::json!({ "value": value }),
    )
    .await
    .0
}

async fn set_secret(
    state: &AppState,
    headers: &HeaderMap,
    project: i64,
    name: &str,
    value: &str,
) -> StatusCode {
    put_json(
        &format!("/projects/{project}/secrets/{name}"),
        headers,
        state,
        serde_json::json!({ "value": value }),
    )
    .await
    .0
}

async fn vars(state: &AppState, headers: &HeaderMap, project: i64) -> Vec<serde_json::Value> {
    let (status, body) = get(&format!("/projects/{project}/env"), headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn team_member_sets_project_variable() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    assert_eq!(
        set_var(&state, &alice(), project, "API_URL", "https://api").await,
        StatusCode::OK
    );
    assert_eq!(
        vars(&state, &alice(), project).await,
        vec![serde_json::json!({"name": "API_URL", "value": "https://api", "is_secret": false})]
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_outside_project_team_does_not_set_project_variable() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let carol = auth_headers("carol", &["participant"]);
    assert_eq!(
        set_var(&state, &carol, project, "API_URL", "x").await,
        StatusCode::FORBIDDEN
    );
    assert!(vars(&state, &carol, project).await.is_empty());
    cleanup(&file).await;
}

#[tokio::test]
async fn project_variables_are_visible_to_any_participant() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_var(&state, &alice(), project, "MODE", "dev").await;
    let carol = auth_headers("carol", &["participant"]);
    let list = vars(&state, &carol, project).await;
    assert_eq!(list[0]["name"], "MODE");
    assert_eq!(list[0]["value"], "dev");
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_sets_project_secret() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    assert_eq!(
        set_secret(&state, &admin(), project, "DB_PASSWORD", "pa55").await,
        StatusCode::OK
    );
    assert_eq!(
        state.trace_store.project_env(project).await.unwrap(),
        vec![("DB_PASSWORD".to_string(), "pa55".to_string())]
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_does_not_set_project_secret_even_team_member() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    assert_eq!(
        set_secret(&state, &alice(), project, "DB_PASSWORD", "x").await,
        StatusCode::FORBIDDEN
    );
    // И переменной под именем секрета секрет не затереть.
    set_secret(&state, &admin(), project, "TOKEN", "t0ken-value").await;
    assert_eq!(
        set_var(&state, &alice(), project, "TOKEN", "x").await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        state.trace_store.project_env(project).await.unwrap(),
        vec![("TOKEN".to_string(), "t0ken-value".to_string())]
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn secret_value_is_shown_to_nobody_only_its_name() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_secret(&state, &admin(), project, "DB_PASSWORD", "pa55-word").await;
    for headers in [admin(), alice(), auth_headers("carol", &["participant"])] {
        let (_, body) = get(&format!("/projects/{project}/env"), &headers, state.clone()).await;
        assert!(!body.contains("pa55-word"), "{body}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&body).unwrap(),
            serde_json::json!([{"name": "DB_PASSWORD", "value": null, "is_secret": true}])
        );
    }
    cleanup(&file).await;
}

#[tokio::test]
async fn variable_with_bad_or_reserved_name_is_not_set() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    for bad in ["1ABC", "A-B", "AGA_TOKEN", "GIT_CONFIG_COUNT"] {
        assert_eq!(
            set_var(&state, &alice(), project, bad, "x").await,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    cleanup(&file).await;
}

// === Держатель станции проекта узнаёт об изменениях ===

/// Станция ws, занятая bob (член команды) в чате `chat` под проект.
async fn held_project_station(state: &AppState, project: i64, chat: i64) -> (i64, i64) {
    let bob_h = auth_headers("bob", &["participant"]);
    let bob = user_id(state, &bob_h).await;
    let team = state
        .trace_store
        .get_project(project)
        .await
        .unwrap()
        .unwrap()
        .team_id
        .unwrap();
    join_team(state, team, bob).await;
    let ws = state
        .chat_store
        .create_workstation("build", None)
        .await
        .unwrap();
    state
        .chat_store
        .set_workstation_state(ws.id, "ready")
        .await
        .unwrap();
    state.chat_store.take_workstation(ws.id, bob).await.unwrap();
    state
        .chat_store
        .bind_station(ws.id, Some(project), chat)
        .await
        .unwrap();
    (ws.id, bob)
}

#[tokio::test]
async fn after_project_variable_change_holder_of_each_its_station_gets_message_with_mention_in_chat_where_station_was_taken(
) {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let (ws, _) = held_project_station(&state, project, chat).await;
    set_var(&state, &alice(), project, "MODE", "dev").await;
    let last = state
        .chat_store
        .list_messages(chat)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(last.author_id, user_id(&state, &alice()).await);
    assert!(
        last.body
            .starts_with("@bob переменные проекта «app» изменились"),
        "{}",
        last.body
    );
    assert!(last.body.contains(&format!("ws-{ws}")), "{}", last.body);
    cleanup(&file).await;
}

#[tokio::test]
async fn after_project_secret_change_holder_of_each_its_station_gets_message_with_mention_in_chat_where_station_was_taken(
) {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let (ws, _) = held_project_station(&state, project, chat).await;
    set_secret(&state, &admin(), project, "TOKEN", "secret-value").await;
    let last = state
        .chat_store
        .list_messages(chat)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(last.author_id, user_id(&state, &admin()).await);
    assert!(
        last.body
            .starts_with("@bob секреты проекта «app» изменились"),
        "{}",
        last.body
    );
    assert!(last.body.contains(&format!("ws-{ws}")), "{}", last.body);
    assert!(!last.body.contains("secret-value"), "{}", last.body);
    cleanup(&file).await;
}

#[tokio::test]
async fn values_on_station_stay_previous_until_restart() {
    let (mut state, file) = test_state(true).await;
    // kubectl — заглушка: всё, что ядро сделало бы на станции, — в лог.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("kubectl.log");
    let fake = dir.path().join("kubectl");
    std::fs::write(
        &fake,
        format!("#!/bin/sh\necho \"$@\" >> {}\nexit 0\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    state.cluster.kubectl = fake.to_string_lossy().to_string();
    let (project, chat) = project_with_session(&state).await;
    held_project_station(&state, project, chat).await;
    set_var(&state, &alice(), project, "MODE", "dev").await;
    set_secret(&state, &admin(), project, "TOKEN", "t").await;
    // Изменение — только сообщение держателю; на станцию ничего не уходит.
    assert!(
        !log.exists(),
        "{}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn station_project_shows_in_station_list() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    held_project_station(&state, project, chat).await;
    let (_, body) = get("/workstations", &alice(), state.clone()).await;
    let list: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(list[0]["project_id"], project);
    assert_eq!(list[0]["project_name"], "app");
    cleanup(&file).await;
}

// === Станция: CLI `aga env` ===

async fn serve(state: &AppState) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::server::create_router(state.clone());
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (url, handle)
}

/// Команда агента пользователя `user` в чате `chat` на станции (CLI `aga`).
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
async fn agent_of_team_member_sets_project_variable() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let alice_id = user_id(&state, &alice()).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(
        &state,
        &core,
        alice_id,
        chat,
        "aga env set API_URL https://api && aga env ls",
    )
    .await;
    assert!(ok, "{out}");
    assert!(out.contains("API_URL=https://api"), "{out}");
    assert_eq!(
        state.trace_store.project_env(project).await.unwrap(),
        vec![("API_URL".to_string(), "https://api".to_string())]
    );
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_of_user_outside_project_team_does_not_set_project_variable() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let carol = user_id(&state, &auth_headers("carol", &["participant"])).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(&state, &core, carol, chat, "aga env set API_URL x").await;
    assert!(!ok, "{out}");
    assert!(out.contains("только член его команды"), "{out}");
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
async fn agents_have_no_tool_to_set_secret() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    set_secret(&state, &admin(), project, "TOKEN", "t0ken-value").await;
    let alice_id = user_id(&state, &alice()).await;
    let (core, server) = serve(&state).await;
    // Секрет агент видит только именем и не может ни задать, ни затереть.
    let (ok, out) = on_station(&state, &core, alice_id, chat, "aga env ls").await;
    assert!(ok, "{out}");
    assert_eq!(out, "TOKEN=***\n");
    let (ok, out) = on_station(&state, &core, alice_id, chat, "aga env set TOKEN mine").await;
    assert!(!ok, "{out}");
    assert!(out.contains("секрет проекта: его задаёт админ"), "{out}");
    let (ok, _) = on_station(&state, &core, alice_id, chat, "aga env secret TOKEN mine").await;
    assert!(!ok);
    assert_eq!(
        state.trace_store.project_env(project).await.unwrap(),
        vec![("TOKEN".to_string(), "t0ken-value".to_string())]
    );
    let names: Vec<String> = crate::agent::tool_specs(true)
        .into_iter()
        .chain(crate::workstation::station_tool_specs())
        .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
        .collect();
    assert!(
        names
            .iter()
            .all(|n| !n.contains("secret") && !n.contains("env")),
        "{names:?}"
    );
    server.abort();
    cleanup(&file).await;
}
