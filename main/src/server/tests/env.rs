//! Переменные окружения и секреты проекта: кто задаёт, кто видит, что
//! узнают агенты-админы; CLI `aga env` со станции.

use super::shared_chats::shared;
use super::*;
use crate::platform::AgentSpec;
use crate::testing::agent_spec;

async fn set_var(client: &Client, project: i64, name: &str, value: &str) -> StatusCode {
    client
        .put(
            format!("/projects/{project}/env/{name}"),
            json!({ "value": value }),
        )
        .await
        .0
}

async fn set_secret(client: &Client, project: i64, name: &str, value: &str) -> StatusCode {
    client
        .put(
            format!("/projects/{project}/secrets/{name}"),
            json!({ "value": value }),
        )
        .await
        .0
}

async fn vars(client: &Client, project: i64) -> Vec<Value> {
    let (status, body) = client.get(format!("/projects/{project}/env")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    brief(&body)
}

/// Список переменных без автора и даты правки: имя, значение, вид.
fn brief(body: &str) -> Vec<Value> {
    serde_json::from_str::<Vec<Value>>(body)
        .unwrap()
        .into_iter()
        .map(|v| {
            json!({
                "name": v["name"], "value": v["value"], "is_secret": v["is_secret"]
            })
        })
        .collect()
}

#[tokio::test]
async fn team_member_sets_project_variable() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    assert_eq!(
        set_var(&alice(&state), project, "API_URL", "https://api").await,
        StatusCode::OK
    );
    assert_eq!(
        vars(&alice(&state), project).await,
        vec![json!({"name": "API_URL", "value": "https://api", "is_secret": false})]
    );
}

#[tokio::test]
async fn participant_outside_project_team_does_not_set_project_variable() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let carol = participant(&state, "carol");
    assert_eq!(
        set_var(&carol, project, "API_URL", "x").await,
        StatusCode::FORBIDDEN
    );
    assert!(vars(&carol, project).await.is_empty());
}

#[tokio::test]
async fn project_variables_are_visible_to_any_participant() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_var(&alice(&state), project, "MODE", "dev").await;
    let carol = participant(&state, "carol");
    let list = vars(&carol, project).await;
    assert_eq!(list[0]["name"], "MODE");
    assert_eq!(list[0]["value"], "dev");
}

#[tokio::test]
async fn admin_sets_project_secret() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    assert_eq!(
        set_secret(&admin(&state), project, "DB_PASSWORD", "pa55").await,
        StatusCode::OK
    );
    assert_eq!(
        state.platform.project_env(project).await.unwrap(),
        vec![("DB_PASSWORD".to_string(), "pa55".to_string())]
    );
}

#[tokio::test]
async fn participant_does_not_set_project_secret_even_team_member() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    assert_eq!(
        set_secret(&alice(&state), project, "DB_PASSWORD", "x").await,
        StatusCode::FORBIDDEN
    );
    // И переменной под именем секрета секрет не затереть.
    set_secret(&admin(&state), project, "TOKEN", "t0ken-value").await;
    assert_eq!(
        set_var(&alice(&state), project, "TOKEN", "x").await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        state.platform.project_env(project).await.unwrap(),
        vec![("TOKEN".to_string(), "t0ken-value".to_string())]
    );
}

#[tokio::test]
async fn human_admin_sees_project_secret_values() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_secret(&admin(&state), project, "DB_PASSWORD", "pa55-word").await;
    // Админ видит значение секрета.
    let (_, body) = admin(&state).get(format!("/projects/{project}/env")).await;
    assert_eq!(
        brief(&body),
        vec![json!({"name": "DB_PASSWORD", "value": "pa55-word", "is_secret": true})]
    );
    // Остальным — только имя.
    for client in [alice(&state), participant(&state, "carol")] {
        let (_, body) = client.get(format!("/projects/{project}/env")).await;
        assert!(!body.contains("pa55-word"), "{body}");
        assert_eq!(
            brief(&body),
            vec![json!({"name": "DB_PASSWORD", "value": null, "is_secret": true})]
        );
    }
}

#[tokio::test]
async fn variable_with_bad_or_reserved_name_is_not_set() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    for bad in ["1ABC", "A-B", "AGA_TOKEN", "GIT_CONFIG_COUNT"] {
        assert_eq!(
            set_var(&alice(&state), project, bad, "x").await,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
}

// === Агент-админ узнаёт об изменениях ===

async fn admin_agent(state: &AppState, name: &str, project: i64) -> (i64, i64) {
    let uid = state
        .chat_store
        .insert_user(name, "bot", false, None)
        .await
        .unwrap();
    let id = state
        .platform
        .create_agent(&AgentSpec {
            description: "админ станций".into(),
            ..agent_spec(uid)
        })
        .await
        .unwrap();
    state.platform.set_agent_admin(id, true).await.unwrap();
    let team = state
        .platform
        .get_project(project)
        .await
        .unwrap()
        .unwrap()
        .team_ids[0];
    join_team(state, team, uid).await;
    (uid, id)
}

#[tokio::test]
async fn admin_agent_gets_notification_when_project_variables_change() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let _ = admin_agent(&state, "ops", project).await;
    set_var(&alice(&state), project, "MODE", "dev").await;
    let last = state
        .chat_store
        .list_messages(chat)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(last.author_id, alice(&state).id().await);
    assert!(
        last.body
            .starts_with("@ops переменные проекта «app» изменились"),
        "{}",
        last.body
    );
}

/// Бот-админ отвечает только членам своих команд: правку автора из другой
/// команды проекта он не обработает, и ответ об этом предупреждает.
#[tokio::test]
async fn author_outside_teams_of_admin_bot_learns_nobody_handles_the_change() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let _ = admin_agent(&state, "ops", project).await;
    let bob = participant(&state, "bob");
    let other = bob.team().await;
    state
        .platform
        .add_project_team(project, other)
        .await
        .unwrap();
    alice(&state).say(chat, "@bob, настрой режим").await;
    for (client, notice) in [(alice(&state), "sent"), (bob, "no_agent")] {
        let (status, body) = client
            .put(
                format!("/projects/{project}/env/MODE"),
                json!({ "value": notice }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse(&body)["notice"], notice);
    }
}

/// Первый чат проекта в архиве — уведомление приходит в следующий открытый.
#[tokio::test]
async fn admin_agent_notification_skips_archived_chat() {
    let state = test_state(true).await;
    let (project, closed) = project_with_session(&state).await;
    let _ = admin_agent(&state, "ops", project).await;
    let alice_id = alice(&state).id().await;
    let open = state
        .chat_store
        .open_session(project, None, alice_id)
        .await
        .unwrap();
    state
        .chat_store
        .archive_chat(closed, alice_id)
        .await
        .unwrap();
    set_var(&alice(&state), project, "MODE", "dev").await;
    let bodies = |messages: Vec<crate::chat::Message>| {
        messages
            .into_iter()
            .filter(|m| m.body.starts_with("@ops переменные"))
            .count()
    };
    let store = &state.chat_store;
    assert_eq!(bodies(store.list_messages(closed).await.unwrap()), 0);
    assert_eq!(bodies(store.list_messages(open.id).await.unwrap()), 1);
}

#[tokio::test]
async fn admin_agent_gets_notification_when_project_secrets_change() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let _ = admin_agent(&state, "ops", project).await;
    set_secret(&admin(&state), project, "TOKEN", "secret-value").await;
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
}

// === Станция: CLI `aga env` ===

#[tokio::test]
async fn agent_of_team_member_sets_project_variable() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let alice_id = alice(&state).id().await;
    let core = serve(&state).await;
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
        state.platform.project_env(project).await.unwrap(),
        vec![("API_URL".to_string(), "https://api".to_string())]
    );
}

#[tokio::test]
async fn agent_of_user_outside_project_team_does_not_set_project_variable() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let carol = participant(&state, "carol").id().await;
    let core = serve(&state).await;
    let (ok, out) = on_station(&state, &core, carol, chat, "aga env set API_URL x").await;
    assert!(!ok, "{out}");
    assert!(out.contains("только член его команды"), "{out}");
    assert!(state
        .platform
        .project_env(project)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn agents_have_no_tool_to_set_secret() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    set_secret(&admin(&state), project, "TOKEN", "t0ken-value").await;
    let alice_id = alice(&state).id().await;
    let core = serve(&state).await;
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
        state.platform.project_env(project).await.unwrap(),
        vec![("TOKEN".to_string(), "t0ken-value".to_string())]
    );
    // Задать секрет агент не может: есть только передача существующего секрета
    // проекта по имени (значение модели не показывается).
    let specs = crate::workstation::agent_tool_specs();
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
}

// === Удаление переменных и секретов ===

async fn delete_env(client: &Client, project: i64, kind: &str, name: &str) -> (StatusCode, String) {
    client
        .delete(format!("/projects/{project}/{kind}/{name}"))
        .await
}

#[tokio::test]
async fn team_member_deletes_variable_but_not_secret() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_var(&alice(&state), project, "TYPO", "x").await;
    set_secret(&admin(&state), project, "TOKEN", "t0ken-value").await;
    let carol = participant(&state, "carol");
    let (status, _) = delete_env(&carol, project, "env", "TYPO").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = delete_env(&alice(&state), project, "secrets", "TOKEN").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Секрет не удалить и под видом переменной.
    let (status, body) = delete_env(&alice(&state), project, "env", "TOKEN").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = delete_env(&alice(&state), project, "env", "TYPO").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let left = vars(&alice(&state), project).await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["name"], "TOKEN");
    let (status, _) = delete_env(&alice(&state), project, "env", "TYPO").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn admin_deletes_secret() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_secret(&admin(&state), project, "TOKEN", "t0ken-value").await;
    let (status, body) = delete_env(&admin(&state), project, "secrets", "TOKEN").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(vars(&admin(&state), project).await.is_empty());
}

#[tokio::test]
async fn frozen_project_keeps_its_variables() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_var(&alice(&state), project, "MODE", "dev").await;
    state
        .platform
        .set_project_frozen(project, true)
        .await
        .unwrap();
    let (status, _) = delete_env(&admin(&state), project, "env", "MODE").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(vars(&alice(&state), project).await.len(), 1);
}

#[tokio::test]
async fn agent_of_team_member_deletes_project_variable() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    set_var(&alice(&state), project, "TYPO", "x").await;
    let alice_id = alice(&state).id().await;
    let core = serve(&state).await;
    let (ok, out) = on_station(&state, &core, alice_id, chat, "aga env rm TYPO").await;
    assert!(ok, "{out}");
    assert!(vars(&alice(&state), project).await.is_empty());
}

#[tokio::test]
async fn multiline_value_is_stored_as_is() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let pem = "-----BEGIN KEY-----\nabc\n-----END KEY-----";
    set_secret(&admin(&state), project, "KEY", pem).await;
    assert_eq!(vars(&admin(&state), project).await[0]["value"], pem);
}

#[tokio::test]
async fn variable_shows_who_changed_it_last() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    set_var(&admin(&state), project, "MODE", "dev").await;
    set_var(&alice(&state), project, "MODE", "prod").await;
    let (_, body) = alice(&state).get(format!("/projects/{project}/env")).await;
    let list = parse(&body);
    assert_eq!(list[0]["updated_by"], "alice");
    assert!(list[0]["updated_at"].is_string());
}

// === Дойдёт ли новость до агента-админа ===

async fn notice(client: &Client, project: i64) -> String {
    let (status, body) = client
        .put(
            format!("/projects/{project}/env/MODE"),
            json!({ "value": "dev" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["notice"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn author_learns_whether_admin_agent_will_react() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    assert_eq!(notice(&alice(&state), project).await, "no_agent");
    let (_, agent) = admin_agent(&state, "ops", project).await;
    assert_eq!(notice(&alice(&state), project).await, "sent");
    // Выключенный агент сообщение не прочтёт.
    state
        .platform
        .set_agent_enabled(agent, false)
        .await
        .unwrap();
    assert_eq!(notice(&alice(&state), project).await, "no_agent");
    state.platform.set_agent_enabled(agent, true).await.unwrap();
    // Все чаты в архиве — писать некуда.
    let alice_id = alice(&state).id().await;
    state.chat_store.archive_chat(chat, alice_id).await.unwrap();
    assert_eq!(notice(&alice(&state), project).await, "no_chat");
}

#[tokio::test]
async fn variable_change_notice_goes_to_chat_where_its_author_can_write() {
    let s = shared().await;
    let _ = admin_agent(&s.state, "ops", s.project).await;
    let notices = |chat: i64| {
        let store = s.state.chat_store.clone();
        async move { store.list_messages(chat).await.unwrap().len() }
    };
    // В первый чат проекта bob не звали.
    let own = s.bob.session(s.project).await;
    assert_eq!(notice(&s.bob, s.project).await, "sent");
    assert_eq!((notices(s.chat).await, notices(own).await), (0, 1));
    // Админ пишет в любой чат, но выбирает из своих.
    let boss = signed_in(&s.state, "boss", &["admin"]);
    let boss_chat = boss.session(s.project).await;
    notice(&boss, s.project).await;
    assert_eq!(notices(s.chat).await, 0);
    assert_eq!(notices(boss_chat).await, 1);
}

#[tokio::test]
async fn author_without_chat_to_write_in_learns_there_is_nobody_to_notify() {
    let s = shared().await;
    let _ = admin_agent(&s.state, "ops", s.project).await;
    // Открытый чат в проекте есть, но bob в него не звали.
    assert_eq!(notice(&s.bob, s.project).await, "no_chat");
    let messages = s.state.chat_store.list_messages(s.chat).await;
    assert!(messages.unwrap().is_empty());
}

#[tokio::test]
async fn own_admin_agent_is_not_called_by_its_users_change() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let alice_id = alice(&state).id().await;
    let agent = state
        .platform
        .create_agent(&AgentSpec {
            description: "админ станций".into(),
            ..agent_spec(alice_id)
        })
        .await
        .unwrap();
    state.platform.set_agent_admin(agent, true).await.unwrap();
    assert_eq!(notice(&alice(&state), project).await, "no_agent");
    assert_eq!(notice(&admin(&state), project).await, "sent");
}

// === Что сейчас на станциях ===

#[tokio::test]
async fn station_status_shows_stale_missing_deleted_and_foreign_variables() {
    let state = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let me = alice(&state).id().await;
    let chat = &state.chat_store;
    let ws = chat.create_workstation("build").await.unwrap().id;
    let empty = chat.create_workstation("other").await.unwrap().id;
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
        set_var(&alice(&state), project, name, value).await;
    }
    let carol = participant(&state, "carol");
    let (status, body) = carol.get(format!("/projects/{project}/env-stations")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Станции без переменных этого проекта нет, значений в ответе — тоже.
    assert_eq!(
        parse(&body),
        json!([{ "workstation_id": ws, "vars": [
            {"name": "CHANGED", "state": "stale"},
            {"name": "NEW", "state": "missing"},
            {"name": "SAME", "state": "current"},
            {"name": "SHARED", "state": "other_project"},
            {"name": "GONE", "state": "deleted"},
        ]}])
    );
}
