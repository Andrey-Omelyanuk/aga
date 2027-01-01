//! Проект кластера: участнику его нет ни по одному адресу, а суперпользователь
//! говорит в нём с суперадмином.

use super::private_chat::superadmin;
use super::*;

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
    assert_eq!(detail["read_only"], Value::Null);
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
    assert_eq!(admin(&state).get("/chats").await.1, "[]");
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
    assert_eq!(admin.get("/chats").await.1, "[]");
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
