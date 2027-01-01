//! Проект настроек: участнику его нет ни по одному адресу, а суперпользователь
//! говорит в нём с ботом-админом.

use super::private_chat::admin_bot;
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
async fn participant_does_not_see_settings_project_in_list() {
    let state = test_state(true).await;
    let settings = settings_project(&state).await;
    let alice = alice(&state);
    let own = alice.project("app", alice.team().await).await;
    assert_eq!(listed(&alice).await, [own]);
    // У суперпользователя он есть, но не первым.
    assert_eq!(listed(&admin(&state)).await, [own, settings]);
    let (_, body) = admin(&state).get(format!("/projects/{settings}")).await;
    assert_eq!(parse(&body)["is_settings"], true);
    assert_eq!(parse(&body)["git_path"], Value::Null);
}

#[tokio::test]
async fn participant_does_not_open_settings_project_by_link() {
    let state = test_state(true).await;
    let settings = settings_project(&state).await;
    admin_bot(&state, "root-bot").await;
    let (alice, admin) = (alice(&state), admin(&state));
    for part in ["", "/history", "/env", "/env-stations", "/apps"] {
        let uri = format!("/projects/{settings}{part}");
        let (status, body) = alice.get(&uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
        assert_eq!(admin.get(&uri).await.0, StatusCode::OK, "{uri}");
    }
    let session = json!({ "project_id": settings });
    let (status, _) = alice.post("/sessions", session).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let variable = json!({ "value": "x" });
    let uri = format!("/projects/{settings}/env/MODE");
    assert_eq!(alice.put(uri, variable).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn participant_does_not_see_files_of_settings_project() {
    let state = test_state(true).await;
    let settings = settings_project(&state).await;
    let (alice, admin) = (alice(&state), admin(&state));
    let uri = format!("/files/project/{settings}?path=plan.md");
    let (status, body) = admin.put_bytes(&uri, b"plan").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let folder = format!("/files/project/{settings}?path=");
    assert!(admin.get(&folder).await.1.contains("plan.md"));
    for uri in [&uri, &folder] {
        let (status, body) = alice.get(uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }
    let (status, _) = alice.put_bytes(&uri, b"x").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn team_cannot_be_added_to_settings_project() {
    let state = test_state(true).await;
    let settings = settings_project(&state).await;
    let team = json!({ "team_id": alice(&state).team().await });
    let uri = format!("/projects/{settings}/teams");
    let (status, body) = admin(&state).post(uri, team).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("команд у него нет"), "{body}");
    let project = state.platform.get_project(settings).await.unwrap();
    assert!(project.unwrap().team_ids.is_empty());
}

#[tokio::test]
async fn settings_project_cannot_be_frozen() {
    let state = test_state(true).await;
    let settings = settings_project(&state).await;
    let uri = format!("/projects/{settings}/frozen");
    let (status, body) = admin(&state).post(uri, json!({ "frozen": true })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("не заморозить"), "{body}");
    assert!(!state.platform.project_frozen(settings).await.unwrap());
}

#[tokio::test]
async fn superuser_opens_chat_with_admin_bot_in_settings_project() {
    let state = test_state(true).await;
    let settings = settings_project(&state).await;
    let admin = admin(&state);
    let (bot, _) = admin_bot(&state, "root-bot").await;
    let chat = admin.session(settings).await;
    let (status, body) = admin.get(format!("/chats/{chat}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let detail = parse(&body);
    assert_eq!(detail["chat"]["project_id"], settings);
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
async fn without_admin_bot_chat_in_settings_project_is_not_opened() {
    let state = test_state(true).await;
    let session = json!({ "project_id": settings_project(&state).await });
    // Отвечать в нём было бы некому.
    let (status, body) = admin(&state).post("/sessions", session).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("бот-админ не назначен"), "{body}");
    assert_eq!(admin(&state).get("/chats").await.1, "[]");
}

#[tokio::test]
async fn chat_without_project_is_not_created_even_with_admin_bot() {
    let state = test_state(true).await;
    admin_bot(&state, "root-bot").await;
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
async fn change_of_settings_project_variable_does_not_call_admin_bot_there() {
    let state = test_state(true).await;
    let settings = settings_project(&state).await;
    admin_bot(&state, "root-bot").await;
    let admin = admin(&state);
    let chat = admin.session(settings).await;
    let uri = format!("/projects/{settings}/env/MODE");
    let (status, body) = admin.put(uri, json!({ "value": "x" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["notice"], "no_agent");
    let messages = state.chat_store.list_messages(chat).await.unwrap();
    assert!(messages.is_empty());
}
