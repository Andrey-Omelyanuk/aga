//! Станции: агент-админ, папки, окружение.

use super::*;
use crate::workstation::Stations;

pub(super) async fn ready_station(chat: &ChatStore, name: &str) -> i64 {
    let ws = chat.create_workstation(name).await.unwrap();
    chat.set_workstation_state(ws.id, "ready").await.unwrap();
    ws.id
}

pub(super) fn st(id: i64) -> String {
    format!("ws-{id}")
}

pub(super) async fn tool(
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

pub(super) fn station_log(runtime: &AgentRuntime) -> String {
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

/// Бот с агентом-админом в команде проекта чата: он ответит в этом чате.
pub(super) async fn admin_agent(runtime: &AgentRuntime, chat_id: i64, name: &str) -> i64 {
    let (chat, platform) = (&runtime.chat_store, &runtime.platform);
    let user = chat
        .insert_user(name, "bot", false, None, None)
        .await
        .unwrap();
    let agent = platform.create_agent(&spec(user)).await.unwrap();
    platform.set_agent_admin(agent, true).await.unwrap();
    let project = project_of(chat, chat_id).await;
    let team = platform
        .get_project(project)
        .await
        .unwrap()
        .unwrap()
        .team_id;
    platform
        .add_team_member(team.unwrap(), user, name, by(1))
        .await
        .unwrap();
    user
}

/// Список станций глазами обычного агента.
async fn stations_for_ordinary(runtime: &AgentRuntime, user: i64, chat_id: i64) -> String {
    tool(runtime, user, chat_id, false, "stations", Value::Null).await
}

pub(super) async fn project_of(chat: &ChatStore, chat_id: i64) -> i64 {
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

/// Имя станции из списка принимают остальные инструменты.
#[tokio::test]
async fn station_name_from_list_is_accepted_by_other_tools() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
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
        crate::chat::StationAccess::Folders {
            user_id: bob,
            folders: vec!["/work/project".into()]
        }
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
        crate::chat::StationAccess::Folders {
            user_id: bob,
            folders: vec!["/var/log/app".into(), "/work/project".into()]
        }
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
    assert!(err.contains("нет выданного доступа"), "{err}");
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
        crate::chat::StationAccess::Folders {
            user_id: bob,
            folders: vec!["/work/project".into()]
        }
    );
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_asks_admin_agent_for_more_access() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    admin_agent(&runtime, chat_id, "ops").await;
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
    let (runtime, _alice, chat_id, _platform, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ops = admin_agent(&runtime, chat_id, "ops").await;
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
        zone(),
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

// === Все станции видны, описания, у кого просить доступ ===

/// Заменить LLM рантайма записывающей и вернуть системный промпт первого
/// запроса прогона по сообщению `body` от bob.
async fn first_system_prompt(runtime: &AgentRuntime, chat_id: i64, body: &str) -> String {
    let (api_url, llm, bodies) =
        recording_llm_seq(vec![r#"{"role":"assistant","content":"Готово"}"#]).await;
    let conn = runtime
        .platform
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "recording".into(),
            api_url,
            api_key: None,
            model_name: "m".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    runtime.platform.set_default_llm(conn).await.unwrap();
    let bob = user_id(&runtime.chat_store, "bob").await;
    let msg = say(&runtime.chat_store, chat_id, bob, body).await;
    assert!(runtime.handle_message(msg.id).await);
    llm.abort();
    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 1, "агент ничего не запрашивал");
    bodies[0]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn agent_sees_all_stations_with_descriptions_from_first_step() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let build = ready_station(&chat, "build").await;
    let docs = ready_station(&chat, "docs").await;
    chat.describe_workstation(build, "Установлено: node 22. shop — в /work/project")
        .await
        .unwrap();
    chat.describe_workstation(docs, "Установлено: hugo")
        .await
        .unwrap();
    // Папка выдана только на одной станции, видны обе.
    chat.grant_folder(build, alice, "/work/project")
        .await
        .unwrap();
    let prompt = first_system_prompt(&runtime, chat_id, "@alice что где стоит?").await;
    assert!(
        prompt.contains("node 22. shop — в /work/project"),
        "{prompt}"
    );
    assert!(prompt.contains(&st(docs)), "{prompt}");
    assert!(prompt.contains("Установлено: hugo"), "{prompt}");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_sees_its_folders_or_no_access_at_every_station() {
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let build = ready_station(&chat, "build").await;
    let docs = ready_station(&chat, "docs").await;
    for folder in ["/work/project", "/srv/data"] {
        chat.grant_folder(build, bob, folder).await.unwrap();
    }
    let list = stations_for_ordinary(&runtime, bob, chat_id).await;
    let (first, second) = list.split_once(&st(docs)).unwrap();
    assert!(first.contains(&st(build)), "{list}");
    assert!(first.contains("папки: /srv/data, /work/project"), "{list}");
    assert!(!first.contains("доступа нет"), "{list}");
    assert!(second.contains("доступа нет"), "{list}");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_sees_names_of_admin_agents_who_will_answer_in_this_chat() {
    let (runtime, _alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    ready_station(&chat, "build").await;
    admin_agent(&runtime, chat_id, "ops").await;
    // Не ответят: выключенный и тот, кто не в команде проекта.
    let off = admin_agent(&runtime, chat_id, "sleeper").await;
    let off = platform.agent_for_user(off).await.unwrap().unwrap();
    platform.set_agent_enabled(off.id, false).await.unwrap();
    let stranger = chat
        .insert_user("stranger", "bot", false, None, None)
        .await
        .unwrap();
    let agent = platform.create_agent(&spec(stranger)).await.unwrap();
    platform.set_agent_admin(agent, true).await.unwrap();

    let list = stations_for_ordinary(&runtime, bob, chat_id).await;
    assert!(list.contains("@ops"), "{list}");
    assert!(!list.contains("sleeper"), "{list}");
    assert!(!list.contains("stranger"), "{list}");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn refusal_on_station_without_access_names_whom_to_ask() {
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    admin_agent(&runtime, chat_id, "ops").await;
    let stations = runtime.stations_for(bob, chat_id, false);
    let refused = stations.place(st(ws)).await.unwrap_err();
    assert!(refused.contains("попроси агента-админа"), "{refused}");
    assert!(refused.contains("@ops"), "{refused}");
    // И там, где станция нужна MCP-серверу агента.
    let refused = stations.mcp_place().await.unwrap_err();
    assert!(refused.contains("@ops"), "{refused}");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_sees_there_is_nobody_to_ask_when_no_admin_agent_will_answer() {
    let (runtime, _alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    let ops = admin_agent(&runtime, chat_id, "ops").await;
    let ops = platform.agent_for_user(ops).await.unwrap().unwrap();
    platform.set_agent_enabled(ops.id, false).await.unwrap();
    let refused = runtime
        .stations_for(bob, chat_id, false)
        .place(st(ws))
        .await
        .unwrap_err();
    let list = stations_for_ordinary(&runtime, bob, chat_id).await;
    for text in [refused, list] {
        assert!(text.contains("попросить доступ некого"), "{text}");
        assert!(text.contains("скажи об этом людям"), "{text}");
        assert!(!text.contains("@ops"), "{text}");
    }
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_does_not_change_station_description() {
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    chat.describe_workstation(ws, "прежнее").await.unwrap();
    let args = serde_json::json!({"station": st(ws), "description": "моё"});
    let answer = tool(&runtime, bob, chat_id, false, "describe_station", args).await;
    assert!(answer.starts_with("Отказ"), "{answer}");
    let ws = chat.get_workstation(ws).await.unwrap().unwrap();
    assert_eq!(ws.description, "прежнее");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn description_longer_than_1000_characters_is_refused_and_admin_agent_sees_the_limit() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let describe = |text: String| {
        let args = serde_json::json!({"station": st(ws), "description": text});
        tool(&runtime, alice, chat_id, true, "describe_station", args)
    };
    // Считаются символы, а не байты.
    let longest = "ё".repeat(1000);
    let answer = describe(longest.clone()).await;
    assert!(answer.contains("записано"), "{answer}");
    let answer = describe("ё".repeat(1001)).await;
    assert!(answer.starts_with("Отказ"), "{answer}");
    assert!(
        answer.contains("1001") && answer.contains("не больше 1000"),
        "{answer}"
    );
    let ws = chat.get_workstation(ws).await.unwrap().unwrap();
    assert_eq!(ws.description, longest);
    llm.abort();
    cleanup(&file).await;
}

/// БД прежней версии: у агента есть колонка `tools` со списком команд.
#[tokio::test]
async fn agent_that_had_a_list_runs_commands_outside_it() {
    let (platform, chat, file) = temp_stores().await;
    let alice = chat
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let agent = platform.create_agent(&spec(alice)).await.unwrap();
    let pool = crate::db::open(&file.to_string_lossy()).await.unwrap();
    for sql in [
        "ALTER TABLE agents ADD COLUMN tools TEXT NOT NULL DEFAULT '[]'",
        "UPDATE agents SET tools = '[\"git\"]'",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool.close().await;
    let platform = PlatformStore::new(&file.to_string_lossy()).await.unwrap();
    let agent = platform.get_agent(agent).await.unwrap().unwrap();
    assert_eq!(agent.description, format!("Правила агента {alice}"));
    let (api_url, llm, _) = recording_llm_seq(vec![
        r#"{"role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{"name":"shell","arguments":"{\"station\":\"ws-1\",\"command\":\"seq 3 | tac\"}"}}]}"#,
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
    let ws = ready_station(&chat, "build").await;
    chat.grant_folder(ws, alice, "/work/project").await.unwrap();
    let bob = chat
        .insert_user("bob", "human", false, None, None)
        .await
        .unwrap();
    let team = platform.create_team("rt", by(alice)).await.unwrap();
    let project = platform.create_project("rt", team).await.unwrap();
    let session = chat.open_session(project, None, alice).await.unwrap();
    let runtime = AgentRuntime::new(
        LlmClient::new(),
        platform,
        trace_on(&file).await,
        chat.clone(),
        cluster(),
        CentrifugeClient::disabled(),
        zone(),
    );
    let msg = say(&chat, session.id, bob, "@alice посчитай").await;
    assert!(runtime.handle_message(msg.id).await);
    let log = station_log(&runtime);
    assert!(log.contains("seq 3 | tac"), "{log}");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn folder_missing_on_station_is_not_granted_and_admin_agent_sees_why() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    // Так отвечает станция, где папки нет.
    std::fs::write(
        &runtime.cluster.kubectl,
        "#!/bin/sh\necho 'папки /srv/shop на станции нет' >&2\n\
         echo 'command terminated with exit code 1' >&2\nexit 1\n",
    )
    .unwrap();
    let args = serde_json::json!({"station": st(ws), "agent": "@bob", "folder": "/srv/shop"});
    let answer = tool(&runtime, alice, chat_id, true, "grant_station_folder", args).await;
    assert_eq!(
        answer,
        format!(
            "Отказ: {}: доступ не выдан: папки /srv/shop на станции нет",
            st(ws)
        )
    );
    assert!(chat.station_folders(ws, bob).await.unwrap().is_empty());
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn revoking_folder_inside_another_granted_one_says_access_remains() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    for folder in ["/work", "/work/project"] {
        chat.grant_folder(ws, bob, folder).await.unwrap();
    }
    let args = serde_json::json!({"station": st(ws), "agent": "bob", "folder": "/work/project"});
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "revoke_station_folder",
        args,
    )
    .await;
    assert!(answer.contains("лежит в /work"), "{answer}");
    // Права внешней папки на станции не тронуты.
    assert_eq!(station_log(&runtime), "");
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
