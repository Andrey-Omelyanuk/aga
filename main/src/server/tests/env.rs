//! Переменные окружения и секреты проекта: кто задаёт, кто видит, что
//! узнают агенты-админы; CLI `aga env` со станции.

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

pub(super) async fn put_json(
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
    brief(&body)
}

/// Список переменных без автора и даты правки: имя, значение, вид.
fn brief(body: &str) -> Vec<serde_json::Value> {
    serde_json::from_str::<Vec<serde_json::Value>>(body)
        .unwrap()
        .into_iter()
        .map(|v| {
            serde_json::json!({
                "name": v["name"], "value": v["value"], "is_secret": v["is_secret"]
            })
        })
        .collect()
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
async fn human_admin_sees_project_secret_values() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_secret(&state, &admin(), project, "DB_PASSWORD", "pa55-word").await;
    // Админ видит значение секрета.
    let (_, body) = get(&format!("/projects/{project}/env"), &admin(), state.clone()).await;
    assert_eq!(
        brief(&body),
        vec![serde_json::json!({"name": "DB_PASSWORD", "value": "pa55-word", "is_secret": true})]
    );
    // Остальным — только имя.
    for headers in [alice(), auth_headers("carol", &["participant"])] {
        let (_, body) = get(&format!("/projects/{project}/env"), &headers, state.clone()).await;
        assert!(!body.contains("pa55-word"), "{body}");
        assert_eq!(
            brief(&body),
            vec![serde_json::json!({"name": "DB_PASSWORD", "value": null, "is_secret": true})]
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

// === Агент-админ узнаёт об изменениях ===

async fn admin_agent(state: &AppState, name: &str, project: i64) -> (i64, i64) {
    let uid = state
        .chat_store
        .insert_user(name, "bot", false, None, None)
        .await
        .unwrap();
    let id = state
        .trace_store
        .create_agent(&crate::trace::AgentSpec {
            user_id: uid,
            description: "админ станций".into(),
            tools: vec!["git".into()],
            max_iterations: 3,
            llm_id: None,
            skills: vec![],
            mcp: vec![],
            enabled: true,
        })
        .await
        .unwrap();
    state.trace_store.set_agent_admin(id, true).await.unwrap();
    let team = state
        .trace_store
        .get_project(project)
        .await
        .unwrap()
        .unwrap()
        .team_id
        .unwrap();
    join_team(state, team, uid).await;
    (uid, id)
}

#[tokio::test]
async fn admin_agent_gets_notification_when_project_variables_change() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let _ = admin_agent(&state, "ops", project).await;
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
            .starts_with("@ops переменные проекта «app» изменились"),
        "{}",
        last.body
    );
    cleanup(&file).await;
}

/// Первый чат проекта закрыт — уведомление приходит в следующий открытый.
#[tokio::test]
async fn admin_agent_notification_skips_closed_chat() {
    let (state, file) = test_state(true).await;
    let (project, closed) = project_with_session(&state).await;
    let _ = admin_agent(&state, "ops", project).await;
    let alice_id = user_id(&state, &alice()).await;
    let open = state
        .chat_store
        .open_session(project, None, alice_id)
        .await
        .unwrap();
    state
        .chat_store
        .close_session(closed, alice_id)
        .await
        .unwrap();
    set_var(&state, &alice(), project, "MODE", "dev").await;
    let bodies = |messages: Vec<crate::chat::Message>| {
        messages
            .into_iter()
            .filter(|m| m.body.starts_with("@ops переменные"))
            .count()
    };
    let store = &state.chat_store;
    assert_eq!(bodies(store.list_messages(closed).await.unwrap()), 0);
    assert_eq!(bodies(store.list_messages(open.id).await.unwrap()), 1);
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_agent_gets_notification_when_project_secrets_change() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let _ = admin_agent(&state, "ops", project).await;
    set_secret(&state, &admin(), project, "TOKEN", "secret-value").await;
    let last = state
        .chat_store
        .list_messages(chat)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert!(
        last.body
            .starts_with("@ops секреты проекта «app» изменились"),
        "{}",
        last.body
    );
    assert!(!last.body.contains("secret-value"), "{}", last.body);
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
        &StationAccess::Admin,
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
    // Задать секрет агент не может: есть только передача существующего секрета
    // проекта по имени (значение модели не показывается).
    let specs = crate::agent::tool_specs(true)
        .into_iter()
        .chain(crate::workstation::station_tool_specs())
        .collect::<Vec<_>>();
    let names: Vec<String> = specs
        .iter()
        .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
        .collect();
    assert!(
        names
            .iter()
            .all(|n| !n.contains("set_secret") && !n.contains("set_env")),
        "{names:?}"
    );
    let apply = specs
        .iter()
        .find(|t| t["function"]["name"] == "apply_station_secret")
        .unwrap();
    assert!(
        apply["function"]["parameters"]["properties"]
            .get("value")
            .is_none(),
        "{apply}"
    );
    server.abort();
    cleanup(&file).await;
}

// === Удаление переменных и секретов ===

async fn delete_env(
    state: &AppState,
    headers: &HeaderMap,
    project: i64,
    kind: &str,
    name: &str,
) -> (StatusCode, String) {
    delete_json(
        &format!("/projects/{project}/{kind}/{name}"),
        headers,
        state.clone(),
    )
    .await
}

#[tokio::test]
async fn team_member_deletes_variable_but_not_secret() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_var(&state, &alice(), project, "TYPO", "x").await;
    set_secret(&state, &admin(), project, "TOKEN", "t0ken-value").await;
    let carol = auth_headers("carol", &["participant"]);
    let (status, _) = delete_env(&state, &carol, project, "env", "TYPO").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = delete_env(&state, &alice(), project, "secrets", "TOKEN").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Секрет не удалить и под видом переменной.
    let (status, body) = delete_env(&state, &alice(), project, "env", "TOKEN").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = delete_env(&state, &alice(), project, "env", "TYPO").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let left = vars(&state, &alice(), project).await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["name"], "TOKEN");
    let (status, _) = delete_env(&state, &alice(), project, "env", "TYPO").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_deletes_secret() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_secret(&state, &admin(), project, "TOKEN", "t0ken-value").await;
    let (status, body) = delete_env(&state, &admin(), project, "secrets", "TOKEN").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(vars(&state, &admin(), project).await.is_empty());
    cleanup(&file).await;
}

#[tokio::test]
async fn frozen_project_keeps_its_variables() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_var(&state, &alice(), project, "MODE", "dev").await;
    state
        .trace_store
        .set_project_frozen(project, true)
        .await
        .unwrap();
    let (status, _) = delete_env(&state, &admin(), project, "env", "MODE").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(vars(&state, &alice(), project).await.len(), 1);
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_of_team_member_deletes_project_variable() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    set_var(&state, &alice(), project, "TYPO", "x").await;
    let alice_id = user_id(&state, &alice()).await;
    let (core, server) = serve(&state).await;
    let (ok, out) = on_station(&state, &core, alice_id, chat, "aga env rm TYPO").await;
    assert!(ok, "{out}");
    assert!(vars(&state, &alice(), project).await.is_empty());
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn multiline_value_is_stored_as_is() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let pem = "-----BEGIN KEY-----\nabc\n-----END KEY-----";
    set_secret(&state, &admin(), project, "KEY", pem).await;
    assert_eq!(vars(&state, &admin(), project).await[0]["value"], pem);
    cleanup(&file).await;
}

#[tokio::test]
async fn variable_shows_who_changed_it_last() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_var(&state, &admin(), project, "MODE", "dev").await;
    set_var(&state, &alice(), project, "MODE", "prod").await;
    let (_, body) = get(&format!("/projects/{project}/env"), &alice(), state.clone()).await;
    let list: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(list[0]["updated_by"], "alice");
    assert!(list[0]["updated_at"].is_string());
    cleanup(&file).await;
}

// === Дойдёт ли новость до агента-админа ===

async fn notice(state: &AppState, headers: &HeaderMap, project: i64) -> String {
    let (status, body) = put_json(
        &format!("/projects/{project}/env/MODE"),
        headers,
        state,
        serde_json::json!({ "value": "dev" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    json_get(&body, &["notice"])
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn author_learns_whether_admin_agent_will_react() {
    let (state, file) = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    assert_eq!(notice(&state, &alice(), project).await, "no_agent");
    let (_, agent) = admin_agent(&state, "ops", project).await;
    assert_eq!(notice(&state, &alice(), project).await, "sent");
    // Выключенный агент сообщение не прочтёт.
    state
        .trace_store
        .set_agent_enabled(agent, false)
        .await
        .unwrap();
    assert_eq!(notice(&state, &alice(), project).await, "no_agent");
    state
        .trace_store
        .set_agent_enabled(agent, true)
        .await
        .unwrap();
    // Все чаты закрыты — писать некуда.
    let alice_id = user_id(&state, &alice()).await;
    state
        .chat_store
        .close_session(chat, alice_id)
        .await
        .unwrap();
    assert_eq!(notice(&state, &alice(), project).await, "no_chat");
    cleanup(&file).await;
}

#[tokio::test]
async fn own_admin_agent_is_not_called_by_its_users_change() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice_id = user_id(&state, &alice()).await;
    let agent = state
        .trace_store
        .create_agent(&crate::trace::AgentSpec {
            user_id: alice_id,
            description: "админ станций".into(),
            tools: vec![],
            max_iterations: 3,
            llm_id: None,
            skills: vec![],
            mcp: vec![],
            enabled: true,
        })
        .await
        .unwrap();
    state
        .trace_store
        .set_agent_admin(agent, true)
        .await
        .unwrap();
    assert_eq!(notice(&state, &alice(), project).await, "no_agent");
    assert_eq!(notice(&state, &admin(), project).await, "sent");
    cleanup(&file).await;
}

// === Что сейчас на станциях ===

#[tokio::test]
async fn station_status_shows_stale_missing_deleted_and_foreign_variables() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let me = user_id(&state, &alice()).await;
    let chat = &state.chat_store;
    let ws = chat.create_workstation("build", None).await.unwrap().id;
    let empty = chat.create_workstation("other", None).await.unwrap().id;
    let other_project = project + 100;
    for (from, name, value) in [
        (project, "SAME", "1"),
        (project, "CHANGED", "old"),
        (project, "GONE", "1"),
        (other_project, "SHARED", "theirs"),
    ] {
        chat.set_station_env(ws, from, name, value, false, me)
            .await
            .unwrap();
    }
    chat.set_station_env(empty, other_project, "SAME", "1", false, me)
        .await
        .unwrap();
    for (name, value) in [
        ("SAME", "1"),
        ("CHANGED", "new"),
        ("SHARED", "ours"),
        ("NEW", "1"),
    ] {
        set_var(&state, &alice(), project, name, value).await;
    }
    let carol = auth_headers("carol", &["participant"]);
    let (status, body) = get(
        &format!("/projects/{project}/env-stations"),
        &carol,
        state.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Станции без переменных этого проекта нет, значений в ответе — тоже.
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap(),
        serde_json::json!([{ "workstation_id": ws, "vars": [
            {"name": "CHANGED", "state": "stale"},
            {"name": "NEW", "state": "missing"},
            {"name": "SAME", "state": "current"},
            {"name": "SHARED", "state": "other_project"},
            {"name": "GONE", "state": "deleted"},
        ]}])
    );
    cleanup(&file).await;
}

/// Переменная передана до того, как станция стала помнить проект, и проект
/// определить не удалось: это видно, но проект на станции не считается.
#[tokio::test]
async fn station_status_shows_variable_of_unknown_project() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let me = user_id(&state, &alice()).await;
    let chat = &state.chat_store;
    let ws = chat.create_workstation("build", None).await.unwrap().id;
    for name in ["SAME", "OTHER", "ALIEN"] {
        chat.set_station_env(ws, project, name, "1", false, me)
            .await
            .unwrap();
    }
    let db = sqlx::SqlitePool::connect(&format!("sqlite:{}", file.display()))
        .await
        .unwrap();
    sqlx::query("UPDATE workstation_env SET project_id = NULL")
        .execute(&db)
        .await
        .unwrap();
    for (name, value) in [("SAME", "1"), ("OTHER", "2"), ("NEW", "1")] {
        set_var(&state, &alice(), project, name, value).await;
    }
    let (_, body) = get(
        &format!("/projects/{project}/env-stations"),
        &alice(),
        state.clone(),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap(),
        serde_json::json!([{ "workstation_id": ws, "vars": [
            {"name": "OTHER", "state": "unknown_project"},
            {"name": "SAME", "state": "current"},
        ]}])
    );
    cleanup(&file).await;
}
