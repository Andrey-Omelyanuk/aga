//! Проект кластера: участнику его нет ни по одному адресу, а суперпользователь
//! говорит в нём с суперадмином.

use super::attachments::local_station;
use super::private_chat::superadmin;
use super::*;
use crate::runtime::{AgentRuntime, Stores};
use crate::testing::{mock_llm, use_llm};

/// Проекты в списке пользователя.
async fn listed(client: &Client) -> Vec<i64> {
    let (status, body) = client.get("/projects").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let projects = parse(&body);
    let ids = projects.as_array().unwrap().iter();
    ids.map(|p| p["id"].as_i64().unwrap()).collect()
}

#[tokio::test]
async fn participant_does_not_see_cluster_project_in_list() {
    let state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    let alice = alice(&state);
    let own = alice.project("app", alice.team().await).await;
    assert_eq!(listed(&alice).await, [own]);
    // У суперпользователя он есть, но не первым.
    assert_eq!(listed(&admin(&state)).await, [own, cluster]);
    let (_, body) = admin(&state).get(format!("/projects/{cluster}")).await;
    assert_eq!(parse(&body)["is_cluster"], true);
    assert_eq!(parse(&body)["git_path"], format!("/git/{cluster}.git"));
}

#[tokio::test]
async fn participant_does_not_open_cluster_project_by_link() {
    let state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    superadmin(&state, "root-bot").await;
    let (alice, admin) = (alice(&state), admin(&state));
    for part in ["", "/history", "/git", "/env", "/env-stations", "/apps"] {
        let uri = format!("/projects/{cluster}{part}");
        let (status, body) = alice.get(&uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
        assert_eq!(admin.get(&uri).await.0, StatusCode::OK, "{uri}");
    }
    let session = json!({ "project_id": cluster });
    let (status, _) = alice.post("/sessions", session).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let variable = json!({ "value": "x" });
    let uri = format!("/projects/{cluster}/env/MODE");
    assert_eq!(alice.put(uri, variable).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn participant_does_not_see_files_of_cluster_project() {
    let state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    let (alice, admin) = (alice(&state), admin(&state));
    let uri = format!("/files/project/{cluster}?path=plan.md");
    let (status, body) = admin.put_bytes(&uri, b"plan").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let folder = format!("/files/project/{cluster}?path=");
    assert!(admin.get(&folder).await.1.contains("plan.md"));
    for uri in [&uri, &folder] {
        let (status, body) = alice.get(uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }
    let (status, _) = alice.put_bytes(&uri, b"x").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

const CLONE: &str = "git clone -q \"$AGA_URL/git/$PROJECT.git\" project";

#[tokio::test]
async fn ordinary_agent_and_team_admin_do_not_clone_cluster_repo() {
    let state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    let (superadmin, _) = superadmin(&state, "root-bot").await;
    let files = [("README.md", "кластер\n")];
    state.git.seed_files(cluster, &files).await.unwrap();
    let admin = admin(&state);
    let ops = create_bot(&state, "ops").await;
    let agent = admin.create("/agents", agent_json(ops)).await;
    let team_admin = json!({ "admin": true });
    let uri = format!("/agents/{agent}/admin");
    assert_eq!(admin.post(uri, team_admin).await.0, StatusCode::OK);

    let core = serve(&state).await;
    let clone = CLONE.replace("$PROJECT", &cluster.to_string());
    // Агент самого суперпользователя ходит от его имени, но он — обычный.
    for user in [alice(&state).id().await, ops, admin.id().await] {
        let (ok, out) = on_station(&state, &core, user, 0, &clone).await;
        assert!(!ok, "{out}");
        assert!(out.contains("нет git-репозитория"), "{out}");
    }
    let (ok, out) = on_station(&state, &core, superadmin, 0, &clone).await;
    assert!(ok, "{out}");
}

/// Суперпользователь просит, и суперадмин выполняет `command` на `station` — в
/// папке этой машины, где вместо `/work` — она сама. Возвращает вывод команды.
async fn superadmin_runs(state: &mut AppState, station: &str, command: &str) -> String {
    let cluster = cluster_project(state).await;
    superadmin(state, "root-bot").await;
    state.cluster.kubectl = local_station();
    let args = json!({ "station": station, "command": command }).to_string();
    let shell = json!({"name": "shell", "arguments": args});
    let call = json!({"id": "c1", "type": "function", "function": shell});
    let call = json!({"role": "assistant", "content": null, "tool_calls": [call]});
    let done = json!({"role": "assistant", "content": "Готово"});
    let (url, _) = mock_llm(vec![call, done]).await;
    use_llm(&state.platform, "mock", url).await;
    let stores = Stores {
        platform: state.platform.clone(),
        trace: state.trace_store.clone(),
        chat: state.chat_store.clone(),
        git: state.git.clone(),
    };
    let runtime = AgentRuntime::new(
        crate::llm::LlmClient::new(),
        stores,
        state.cluster.clone(),
        CentrifugeClient::disabled(),
        state.apps_zone.clone(),
    )
    .with_station_core_url(Some(serve(state).await))
    .for_superadmin(false);
    let admin = admin(state);
    let chat = admin.session(cluster).await;
    let (_, body) = admin.say(chat, "опиши кластер").await;
    let asked = parse(&body)["message"]["id"].as_i64().unwrap();
    assert!(runtime.handle_message(asked).await);
    let messages = state.chat_store.list_messages(chat).await.unwrap();
    let step = messages.into_iter().find(|m| m.kind == "step");
    step.unwrap().hidden
}

const CLONE_AND_PUSH: &str = "echo \"доступ=[$AGA_TOKEN]\"; \
     git clone -q \"$AGA_URL/git/$PROJECT.git\" repo && cd repo && echo база > README.md \
     && git add README.md && git -c user.name=x -c user.email=x@x commit -q -m описание \
     && git push -q origin HEAD:main && echo отправлено";

#[tokio::test]
async fn superadmin_clones_and_pushes_cluster_repo_from_cluster_shell() {
    let mut state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    let command = CLONE_AND_PUSH.replace("$PROJECT", &cluster.to_string());
    let out = superadmin_runs(&mut state, "cluster", &command).await;
    assert!(out.contains("отправлено"), "{out}");
    let (_, branches) = state.git.branches(cluster).await.unwrap();
    let names: Vec<_> = branches.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["main"]);
}

#[tokio::test]
async fn on_stations_there_is_no_access_to_cluster_repo() {
    let mut state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    let ws = state.chat_store.create_workstation("spare").await.unwrap();
    let ready = state.chat_store.set_workstation_state(ws.id, "ready");
    ready.await.unwrap();
    // Адрес ядра станции известен и так: дело в доступе.
    let core = serve(&state).await;
    let command = CLONE_AND_PUSH
        .replace("$PROJECT", &cluster.to_string())
        .replace("$AGA_URL", &core);
    let out = superadmin_runs(&mut state, "ws-1", &command).await;
    assert!(out.contains("доступ=[]"), "{out}");
    assert!(!out.contains("отправлено"), "{out}");
    assert!(state.git.branches(cluster).await.unwrap().1.is_empty());
}

#[tokio::test]
async fn team_cannot_be_added_to_cluster_project() {
    let state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    let team = json!({ "team_id": alice(&state).team().await });
    let uri = format!("/projects/{cluster}/teams");
    let (status, body) = admin(&state).post(uri, team).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("команд у него нет"), "{body}");
    let project = state.platform.get_project(cluster).await.unwrap();
    assert!(project.unwrap().team_ids.is_empty());
}

#[tokio::test]
async fn cluster_project_cannot_be_frozen() {
    let state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    let uri = format!("/projects/{cluster}/frozen");
    let (status, body) = admin(&state).post(uri, json!({ "frozen": true })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("не заморозить"), "{body}");
    assert!(!state.platform.project_frozen(cluster).await.unwrap());
}

#[tokio::test]
async fn superuser_opens_chat_with_superadmin_in_cluster_project() {
    let state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    let admin = admin(&state);
    let (bot, _) = superadmin(&state, "root-bot").await;
    let chat = admin.session(cluster).await;
    let (status, body) = admin.get(format!("/chats/{chat}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let detail = parse(&body);
    assert_eq!(detail["chat"]["project_id"], cluster);
    assert_eq!(detail["chat"]["is_private"], true);
    assert_eq!(detail["can_write"], true);
    let participants = detail["participants"].as_array().unwrap();
    assert!(participants.iter().any(|p| p["id"] == bot), "{body}");
    // Чат обычного проекта открыт всем, как и был.
    let open = alice(&state).chat().await;
    let (_, body) = admin.get(format!("/chats/{open}")).await;
    assert_eq!(parse(&body)["chat"]["is_private"], false);
}

#[tokio::test]
async fn without_superadmin_chat_in_cluster_project_is_not_opened() {
    let state = test_state(true).await;
    let session = json!({ "project_id": cluster_project(&state).await });
    // Отвечать в нём было бы некому.
    let (status, body) = admin(&state).post("/sessions", session).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("суперадмин не назначен"), "{body}");
    assert!(state.chat_store.list_chats().await.unwrap().is_empty());
}

#[tokio::test]
async fn chat_without_project_is_not_created_even_with_superadmin() {
    let state = test_state(true).await;
    superadmin(&state, "root-bot").await;
    let admin = admin(&state);
    let (status, _) = admin.post("/private-chats", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for session in [json!({}), json!({ "project_id": null })] {
        let (status, _) = admin.post("/sessions", session).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let missing = json!({ "project_id": 77 });
    let (status, _) = admin.post("/sessions", missing).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(state.chat_store.list_chats().await.unwrap().is_empty());
}

#[tokio::test]
async fn change_of_cluster_project_variable_does_not_call_team_admins_there() {
    let state = test_state(true).await;
    let cluster = cluster_project(&state).await;
    superadmin(&state, "root-bot").await;
    let admin = admin(&state);
    let ops = create_bot(&state, "ops").await;
    let agent = admin.create("/agents", agent_json(ops)).await;
    let set = state.platform.set_agent_admin(agent, true).await;
    assert!(set.is_ok());
    let chat = admin.session(cluster).await;
    let uri = format!("/projects/{cluster}/env/MODE");
    let (status, body) = admin.put(uri, json!({ "value": "x" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["notice"], "no_agent");
    let messages = state.chat_store.list_messages(chat).await.unwrap();
    assert!(messages.is_empty());
}
