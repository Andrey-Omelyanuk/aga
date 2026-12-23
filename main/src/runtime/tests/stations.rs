//! Станции: агент-админ, папки, окружение.

use super::*;
use crate::workstation::Stations;

async fn ready_station(chat: &ChatStore, name: &str) -> i64 {
    let ws = chat.create_workstation(name, None).await.unwrap();
    chat.set_workstation_state(ws.id, "ready").await.unwrap();
    ws.id
}

fn st(id: i64) -> String {
    format!("ws-{id}")
}

async fn tool(
    runtime: &AgentRuntime,
    user: i64,
    chat_id: i64,
    is_admin: bool,
    name: &str,
    args: Value,
) -> String {
    runtime
        .stations_for(user, chat_id, is_admin)
        .call(name.to_string(), args)
        .await
}

fn station_log(runtime: &AgentRuntime) -> String {
    let log = std::path::Path::new(&runtime.cluster.kubectl).with_file_name("kubectl.log");
    std::fs::read_to_string(log).unwrap_or_default()
}

const RESTART: &str = "/usr/local/bin/aga-restart";

fn last_restart(runtime: &AgentRuntime) -> String {
    let log = station_log(runtime);
    let Some(start) = log.rfind("mkdir -p /etc/aga") else {
        return String::new();
    };
    let tail = &log[start..];
    let end = tail
        .find(RESTART)
        .map(|i| i + RESTART.len())
        .unwrap_or(tail.len());
    let head = log[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    format!("{}{}", &log[head..start], &tail[..end])
}

async fn project_of(chat: &ChatStore, chat_id: i64) -> i64 {
    chat.project_id_for_chat(chat_id).await.unwrap().unwrap()
}

#[tokio::test]
async fn admin_agent_enters_any_station_as_root() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let place = runtime
        .stations_for(alice, chat_id, true)
        .place(st(ws))
        .await
        .unwrap();
    assert_eq!(place.access, crate::chat::StationAccess::Admin);
    llm.abort();
    cleanup(&file).await;
}

/// На dev-стенде имя контейнера — с префиксом инстанса; агенту станция
/// называется `ws-<id>`, и это имя принимают остальные инструменты.
#[tokio::test]
async fn station_name_for_agent_has_no_container_prefix() {
    let (mut runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    runtime.cluster.ws_prefix = "aga-alice-".into();
    let ws = ready_station(&chat, "build").await;
    let none = serde_json::json!({});
    let list = tool(&runtime, alice, chat_id, true, "stations", none).await;
    let name = list.split_whitespace().next().unwrap().to_string();
    assert_eq!(name, st(ws), "{list}");
    let args = serde_json::json!({"station": name, "description": "сборка"});
    let answer = tool(&runtime, alice, chat_id, true, "describe_station", args).await;
    assert_eq!(answer, format!("Описание станции {} записано.", st(ws)));
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_agent_grants_ordinary_agent_folder_access() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "grant_station_folder",
        serde_json::json!({"station": st(ws), "agent": "@bob", "folder": "/work/project"}),
    )
    .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert_eq!(
        chat.station_folders(ws, bob).await.unwrap(),
        vec!["/work/project".to_string()]
    );
    let place = runtime
        .stations_for(bob, chat_id, false)
        .place(st(ws))
        .await
        .unwrap();
    assert_eq!(
        place.access,
        crate::chat::StationAccess::Folders(vec!["/work/project".into()])
    );
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_can_receive_several_folders_on_station() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    for folder in ["/work/project", "/var/log/app"] {
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            "grant_station_folder",
            serde_json::json!({"station": st(ws), "agent": "bob", "folder": folder}),
        )
        .await;
        assert!(!answer.starts_with("Отказ"), "{answer}");
    }
    let place = runtime
        .stations_for(bob, chat_id, false)
        .place(st(ws))
        .await
        .unwrap();
    assert_eq!(
        place.access,
        crate::chat::StationAccess::Folders(vec!["/var/log/app".into(), "/work/project".into()])
    );
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_agent_revokes_granted_folder_access() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    tool(
        &runtime,
        alice,
        chat_id,
        true,
        "grant_station_folder",
        serde_json::json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
    )
    .await;
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "revoke_station_folder",
        serde_json::json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
    )
    .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert!(runtime
        .stations_for(bob, chat_id, false)
        .place(st(ws))
        .await
        .is_err());
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_without_grant_does_not_work_on_station() {
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    let err = runtime
        .stations_for(bob, chat_id, false)
        .place(st(ws))
        .await
        .unwrap_err();
    assert!(err.contains("попроси агента-админа"), "{err}");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_runs_mcp() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    // Без доступа MCP не запускается.
    assert!(runtime
        .stations_for(bob, chat_id, false)
        .mcp_place()
        .await
        .is_err());
    tool(
        &runtime,
        alice,
        chat_id,
        true,
        "grant_station_folder",
        serde_json::json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
    )
    .await;
    let place = runtime
        .stations_for(bob, chat_id, false)
        .mcp_place()
        .await
        .unwrap();
    assert_eq!(
        place.access,
        crate::chat::StationAccess::Folders(vec!["/work/project".into()])
    );
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_asks_admin_agent_for_more_access() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    let refused = runtime
        .stations_for(bob, chat_id, false)
        .place(st(ws))
        .await
        .unwrap_err();
    assert!(refused.contains("попроси агента-админа"), "{refused}");
    // Попросил — админ выдал, доступ появился.
    tool(
        &runtime,
        alice,
        chat_id,
        true,
        "grant_station_folder",
        serde_json::json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
    )
    .await;
    assert!(runtime
        .stations_for(bob, chat_id, false)
        .place(st(ws))
        .await
        .is_ok());
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn work_request_reaches_admin_agent_as_chat_message_from_non_admin() {
    let (runtime, _alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ops = chat
        .insert_user("ops", "bot", false, None, None)
        .await
        .unwrap();
    let agent = platform
        .create_agent(&AgentSpec {
            user_id: ops,
            ..spec(ops)
        })
        .await
        .unwrap();
    platform.set_agent_admin(agent, true).await.unwrap();
    let team = platform
        .get_project(project_of(&chat, chat_id).await)
        .await
        .unwrap()
        .unwrap()
        .team_id
        .unwrap();
    platform
        .add_team_member(team, ops, "member", by(1))
        .await
        .unwrap();
    let msg = say(&chat, chat_id, bob, "@ops поставь пакет на станции").await;
    assert!(runtime.handle_message(msg.id).await);
    let reply = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
    assert_eq!(reply.author_id, ops);
    assert_eq!(reply.origin, "agent");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_agent_applies_project_variable_to_station_on_request() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    platform
        .set_project_var(project, "MODE", "dev-mode", false, alice)
        .await
        .unwrap();
    let ws = ready_station(&chat, "build").await;
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "apply_station_variable",
        serde_json::json!({"station": st(ws), "name": "MODE"}),
    )
    .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert_eq!(
        chat.station_env(ws).await.unwrap(),
        vec![("MODE".to_string(), "dev-mode".to_string())]
    );
    assert!(station_log(&runtime).contains("MODE=") && station_log(&runtime).contains("dev-mode"));
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn admin_agent_applies_project_secret_to_station_by_name() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    platform
        .set_project_var(project, "TOKEN", "s3cr3t-value-99", true, 1)
        .await
        .unwrap();
    let ws = ready_station(&chat, "build").await;
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "apply_station_secret",
        serde_json::json!({"station": st(ws), "secret": "TOKEN"}),
    )
    .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert!(!answer.contains("s3cr3t-value-99"), "{answer}");
    assert_eq!(
        chat.station_env(ws).await.unwrap(),
        vec![("TOKEN".to_string(), "s3cr3t-value-99".to_string())]
    );
    assert!(
        station_log(&runtime).contains("TOKEN=")
            && station_log(&runtime).contains("s3cr3t-value-99")
    );
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn secret_value_is_not_returned_to_model_as_tool_result() {
    let (runtime, alice, chat_id, platform, chat, _file, _llm) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    platform
        .set_project_var(project, "TOKEN", "s3cr3t-value-99", true, 1)
        .await
        .unwrap();
    let ws = ready_station(&chat, "build").await;
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "apply_station_secret",
        serde_json::json!({"station": st(ws), "secret": "TOKEN"}),
    )
    .await;
    assert!(!answer.contains("s3cr3t-value-99"), "{answer}");
}

#[tokio::test]
async fn admin_agent_restarts_station_on_request() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let before = station_log(&runtime).matches(RESTART).count();
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "restart_station",
        serde_json::json!({"station": st(ws)}),
    )
    .await;
    assert!(
        answer.starts_with(&format!("Станция {} перезапущена", st(ws))),
        "{answer}"
    );
    assert_eq!(station_log(&runtime).matches(RESTART).count(), before + 1);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn restart_with_new_project_variables_and_secrets_shows_new_values() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    platform
        .set_project_var(project, "MODE", "old-mode", false, alice)
        .await
        .unwrap();
    platform
        .set_project_var(project, "TOKEN", "old-token", true, 1)
        .await
        .unwrap();
    let ws = ready_station(&chat, "build").await;
    platform
        .set_project_var(project, "MODE", "new-mode", false, alice)
        .await
        .unwrap();
    platform
        .set_project_var(project, "TOKEN", "new-token", true, 1)
        .await
        .unwrap();
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "restart_station",
        serde_json::json!({"station": st(ws)}),
    )
    .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    let restart = last_restart(&runtime);
    assert!(
        restart.contains("new-mode") && restart.contains("new-token"),
        "{restart}"
    );
    assert!(!restart.contains("old-mode"), "{restart}");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn restart_removes_variables_deleted_from_project_and_warns_about_foreign() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    let ws = ready_station(&chat, "build").await;
    for (from, name, value) in [
        (project, "TYPO", "typo-value"),
        (project + 100, "THEIRS", "theirs-value"),
        (project + 100, "SHARED", "their-shared"),
    ] {
        chat.set_station_env(ws, from, name, value, false, alice)
            .await
            .unwrap();
    }
    platform
        .set_project_var(project, "SHARED", "our-shared", false, alice)
        .await
        .unwrap();
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "restart_station",
        serde_json::json!({"station": st(ws)}),
    )
    .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert!(
        answer.contains("SHARED на станции была от проекта"),
        "{answer}"
    );
    assert!(!last_restart(&runtime).contains("typo-value"));
    // Переменные другого проекта, которых у этого нет, остаются.
    assert_eq!(
        chat.station_env(ws).await.unwrap(),
        vec![
            ("SHARED".to_string(), "our-shared".to_string()),
            ("THEIRS".to_string(), "theirs-value".to_string()),
        ]
    );
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_does_not_take_station_by_itself() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    for tool_name in ["take_station", "release_station", "hand_over_station"] {
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            tool_name,
            serde_json::json!({"station": st(ws), "to": "bob", "message": "x"}),
        )
        .await;
        assert!(answer.starts_with("Отказ"), "{tool_name}: {answer}");
    }
    for user in [alice, user_id(&chat, "bob").await] {
        assert!(chat.station_folders(ws, user).await.unwrap().is_empty());
    }
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn station_cannot_be_released_or_handed_over() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    for tool_name in ["release_station", "hand_over_station", "invite_to_station"] {
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            tool_name,
            serde_json::json!({"station": st(ws), "to": "bob", "guest": "bob"}),
        )
        .await;
        assert!(answer.starts_with("Отказ"), "{tool_name}: {answer}");
    }
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn model_of_admin_agent_does_not_see_project_secret_values() {
    let (platform, chat, file) = temp_stores().await;
    let (api_url, llm, bodies) = recording_llm_seq(vec![
            r#"{"role":"assistant","content":null,"tool_calls":[{"id":"s1","type":"function","function":{"name":"apply_station_secret","arguments":"{\"station\":\"ws-1\",\"secret\":\"TOKEN\"}"}}]}"#,
            r#"{"role":"assistant","content":"Готово"}"#,
        ])
        .await;
    let conn = platform
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "mock".into(),
            api_url,
            api_key: None,
            model_name: "m".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    platform.set_default_llm(conn).await.unwrap();
    let alice = chat
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let bob = chat
        .insert_user("bob", "human", false, None, None)
        .await
        .unwrap();
    let agent = platform.create_agent(&spec(alice)).await.unwrap();
    platform.set_agent_admin(agent, true).await.unwrap();
    let team = platform.create_team("rt", by(alice)).await.unwrap();
    platform
        .add_team_member(team, bob, "member", by(1))
        .await
        .unwrap();
    let project = platform.create_project("rt", team).await.unwrap();
    platform
        .set_project_var(project, "TOKEN", "s3cr3t-value-99", true, 1)
        .await
        .unwrap();
    let session = chat
        .open_session(project, Some("сессия"), alice)
        .await
        .unwrap();
    let ws = ready_station(&chat, "build").await;
    assert_eq!(ws, 1);
    let runtime = AgentRuntime::new(
        LlmClient::new(),
        platform.clone(),
        trace_on(&file).await,
        chat.clone(),
        cluster(),
        CentrifugeClient::disabled(),
    );
    let msg = say(
        &chat,
        session.id,
        bob,
        "@alice передай секрет TOKEN на станцию",
    )
    .await;
    assert!(runtime.handle_message(msg.id).await);
    let requests = bodies.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    for body in &requests {
        let text = body.to_string();
        assert!(!text.contains("s3cr3t-value-99"), "{text}");
    }
    let messages = chat.list_messages(session.id).await.unwrap();
    for m in &messages {
        assert!(!m.body.contains("s3cr3t-value-99"), "{}", m.body);
        assert!(!m.hidden.contains("s3cr3t-value-99"), "{}", m.hidden);
        if let Some(call) = &m.tool_call {
            assert!(!call.contains("s3cr3t-value-99"), "{call}");
        }
    }
    llm.abort();
    cleanup(&file).await;
}

/// Мок LLM с записью тел запросов и последовательностью ответов.
async fn recording_llm_seq(
    answers: Vec<&'static str>,
) -> (
    String,
    tokio::task::JoinHandle<()>,
    Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let idx = Arc::new(AtomicUsize::new(0));
    let bodies: Arc<std::sync::Mutex<Vec<serde_json::Value>>> = Arc::default();
    let bodies2 = bodies.clone();
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<serde_json::Value>| {
            let answers = answers.clone();
            let idx = Arc::clone(&idx);
            let bodies2 = bodies2.clone();
            async move {
                bodies2.lock().unwrap().push(body);
                let i = idx.fetch_add(1, Ordering::SeqCst).min(answers.len() - 1);
                let message: serde_json::Value = serde_json::from_str(answers[i]).unwrap();
                axum::Json(serde_json::json!({ "choices": [{ "message": message }] }))
            }
        }),
    );
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/v1"), handle, bodies)
}
