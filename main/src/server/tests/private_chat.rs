//! Суперадмин и закрытый чат с ним: назначает и открывает суперпользователь,
//! участнику чат не виден ни одним путём.

use super::chat::{centrifuge_at, mock_centrifugo};
use super::*;

async fn bind_agent(client: &Client, user: i64) -> i64 {
    client.create("/agents", agent_json(user)).await
}

async fn appoint(client: &Client, agent: i64) -> (StatusCode, String) {
    let body = json!({ "superadmin": true });
    client
        .post(format!("/agents/{agent}/superadmin"), body)
        .await
}

/// Бот с агентом, назначенным суперадмином; возвращает id бота и агента.
pub(super) async fn superadmin(state: &AppState, name: &str) -> (i64, i64) {
    let bot = create_bot(state, name).await;
    let agent = bind_agent(&admin(state), bot).await;
    let (status, body) = appoint(&admin(state), agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (bot, agent)
}

/// Закрытый чат админа с сообщением «секрет»; возвращает чат и сообщение.
pub(super) async fn private_chat(state: &AppState) -> (i64, i64) {
    superadmin(state, "root-bot").await;
    let admin = admin(state);
    let chat = admin.session(cluster_project(state).await).await;
    let (status, body) = admin.say(chat, "секрет").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (chat, parse(&body)["message"]["id"].as_i64().unwrap())
}

#[tokio::test]
async fn superuser_appoints_bot_as_superadmin() {
    let state = test_state(true).await;
    let (_, agent) = superadmin(&state, "root-bot").await;
    let (_, body) = admin(&state).get(format!("/agents/{agent}")).await;
    assert_eq!(parse(&body)["is_superadmin"], true);
    // Участник не назначает: иначе сам дал бы себе доступ к кластеру.
    let (status, _) = appoint(&alice(&state), agent).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn agent_of_person_cannot_be_appointed_superadmin() {
    let state = test_state(true).await;
    // Даже агента самого суперпользователя: настраивает его сам человек.
    for person in [alice(&state), admin(&state)] {
        let agent = bind_agent(&person, person.id().await).await;
        let (status, body) = appoint(&admin(&state), agent).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    assert!(state.platform.superadmin().await.unwrap().is_none());
}

#[tokio::test]
async fn there_is_at_most_one_superadmin() {
    let state = test_state(true).await;
    let (_, first) = superadmin(&state, "first").await;
    let (_, second) = superadmin(&state, "second").await;
    let (_, body) = admin(&state).get("/agents").await;
    let agents = parse(&body);
    let appointed = |id: i64| {
        let found = agents.as_array().unwrap().iter().find(|a| a["id"] == id);
        found.unwrap()["is_superadmin"].clone()
    };
    assert_eq!(
        (appointed(first), appointed(second)),
        (json!(false), json!(true))
    );
    // Снять можно, не назначая другого.
    let off = json!({ "superadmin": false });
    let uri = format!("/agents/{second}/superadmin");
    let (status, _) = admin(&state).post(uri, off).await;
    assert_eq!(status, StatusCode::OK);
    assert!(state.platform.superadmin().await.unwrap().is_none());
}

#[tokio::test]
async fn superadmin_is_not_team_admin() {
    let state = test_state(true).await;
    let bot = create_bot(&state, "ops").await;
    let agent = bind_agent(&admin(&state), bot).await;
    let team_admin = json!({ "admin": true });
    let uri = format!("/agents/{agent}/admin");
    let (status, _) = admin(&state).post(&uri, team_admin.clone()).await;
    assert_eq!(status, StatusCode::OK);
    // Назначение суперадмином снимает админа команды, обратно не назначить.
    let (_, body) = appoint(&admin(&state), agent).await;
    assert_eq!(parse(&body)["is_admin"], false, "{body}");
    let (status, _) = admin(&state).post(&uri, team_admin).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn participant_does_not_see_private_chat_in_list() {
    let state = test_state(true).await;
    let (private, _) = private_chat(&state).await;
    let alice = alice(&state);
    let own = alice.chat().await;
    let listed = |body: String| -> Vec<i64> {
        let chats = parse(&body);
        let ids = chats.as_array().unwrap().iter();
        ids.map(|c| c["id"].as_i64().unwrap()).collect()
    };
    assert_eq!(listed(alice.get("/chats").await.1), [own]);
    assert!(listed(admin(&state).get("/chats").await.1).contains(&private));
}

#[tokio::test]
async fn participant_does_not_open_private_chat_by_link() {
    let state = test_state(true).await;
    let (chat, message) = private_chat(&state).await;
    let thread = json!({"title": "нить", "body": "подробности"});
    let uri = format!("/messages/{message}/thread");
    let (_, body) = admin(&state).post(&uri, thread.clone()).await;
    let nested = parse(&body)["chat"]["id"].as_i64().unwrap();

    let alice = alice(&state);
    // Нить закрыта так же, как её чат.
    for chat in [chat, nested] {
        for uri in [format!("/chats/{chat}"), format!("/chats/{chat}/messages")] {
            let (status, body) = alice.get(&uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
        }
        let read = json!({ "message_id": message });
        let (status, _) = alice.post(format!("/chats/{chat}/read"), read).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        for action in ["archive", "restore", "pin"] {
            let uri = format!("/chats/{chat}/{action}");
            let (status, _) = alice.post(uri, json!({ "pinned": true })).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{action}");
        }
        let (status, _) = alice.delete(format!("/chats/{chat}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(alice.say(chat, "привет").await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(alice.post(&uri, thread).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn deactivated_superuser_does_not_open_private_chat() {
    let state = test_state(true).await;
    let (chat, _) = private_chat(&state).await;
    let other = signed_in(&state, "former", &["admin"]);
    assert_eq!(other.get(format!("/chats/{chat}")).await.0, StatusCode::OK);
    let id = other.id().await;
    let off = json!({ "active": false });
    let (status, _) = admin(&state).post(format!("/users/{id}/active"), off).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = other.get(format!("/chats/{chat}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn participant_does_not_see_files_of_private_chat() {
    let state = test_state(true).await;
    let (chat, _) = private_chat(&state).await;
    let admin = admin(&state);
    let uri = format!("/chats/{chat}/files?name=kubeconfig.txt");
    let (status, body) = admin.put_bytes(&uri, b"token").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let message = json!({"body": "держи", "files": [parse(&body)["id"]]});
    let sent = admin.post(format!("/chats/{chat}/messages"), message).await;
    assert_eq!(sent.0, StatusCode::OK, "{}", sent.1);

    let files = format!("/files/chat/{chat}?path=");
    let (_, body) = admin.get(&files).await;
    assert!(body.contains("kubeconfig.txt"), "{body}");
    let (status, body) = alice(&state).get(&files).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, _) = alice(&state).put_bytes(&uri, b"x").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn participant_does_not_open_trace_of_private_chat() {
    let state = test_state(true).await;
    let (private, _) = private_chat(&state).await;
    let alice = alice(&state);
    let open = alice.chat().await;
    for (task, chat) in [("t-private", private), ("t-open", open)] {
        let trace = &state.trace_store;
        trace.link_task_chat(task, chat).await.unwrap();
        trace.create_task(task, "bot").await.unwrap();
    }
    let (status, body) = alice.get("/trace/t-private").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(alice.get("/trace/t-open").await.0, StatusCode::OK);
    let (status, _) = admin(&state).get("/trace/t-private").await;
    assert_eq!(status, StatusCode::OK);
}

/// Каналы, право на которые несёт токен реального времени пользователя.
async fn channels(client: &Client) -> Value {
    let (_, body) = client.get("/connection-jwt/").await;
    let token = parse(&body)["token"].as_str().unwrap().to_string();
    let key = jsonwebtoken::DecodingKey::from_secret(b"secret");
    let rules = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
    let data = jsonwebtoken::decode::<Value>(&token, &key, &rules).unwrap();
    data.claims["channels"].clone()
}

#[tokio::test]
async fn events_of_private_chat_do_not_reach_participant() {
    let mut state = test_state(true).await;
    let (api_url, events) = mock_centrifugo().await;
    state.centrifuge = centrifuge_at(api_url);
    let (chat, message) = private_chat(&state).await;
    let thread = json!({"title": "нить", "body": "секрет"});
    let uri = format!("/messages/{message}/thread");
    assert_eq!(admin(&state).post(uri, thread).await.0, StatusCode::OK);
    assert_eq!(admin(&state).say(chat, "#end").await.0, StatusCode::OK);

    let events = events.lock().await;
    assert!(events.len() >= 5, "{events:?}");
    for (channel, data) in events.iter() {
        // Ни в общем канале, ни в каналах чата и автора.
        assert_eq!(channel, "common-private", "{data}");
        // И без текста: право на канал живёт до часа после снятия админа.
        assert_eq!(data["message"], Value::Null, "{data}");
    }
    assert_eq!(channels(&alice(&state)).await, json!(["common"]));
    let of_admin = channels(&admin(&state)).await;
    assert_eq!(of_admin, json!(["common", "common-private"]));
}

/// Кого чат называет дежурным для админа — от этого зависят строка у поля ввода и
/// режим «Общение».
#[tokio::test]
async fn cluster_chat_names_superadmin_who_answers_without_being_called() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let duty = |chat: i64| {
        let admin = &admin;
        async move { parse(&admin.get(format!("/chats/{chat}")).await.1)["duty"].clone() }
    };
    let (chat, _) = private_chat(&state).await;
    assert_eq!(duty(chat).await, "root-bot");

    // В чатах проектов он не дежурит, а бот с дежурства — в чатах кластера.
    let (project, session) = project_with_session(&state).await;
    let bot = create_bot(&state, "helper").await;
    let team = state.platform.get_project(project).await.unwrap().unwrap();
    let uri = format!("/teams/{}/members", team.team_ids[0]);
    admin.post(uri, json!({ "user_id": bot })).await;
    assert_eq!(duty(session).await, Value::Null);
    let helper = bind_agent(&admin, bot).await;
    let uri = format!("/agents/{helper}/duty");
    admin.post(uri, json!({ "duty": true })).await;
    assert_eq!(duty(chat).await, "root-bot");

    // Выключили или сняли — отвечать некому.
    let agent = state.platform.superadmin().await.unwrap().unwrap().id;
    let enable = |on: bool| state.platform.set_agent_enabled(agent, on);
    enable(false).await.unwrap();
    assert_eq!(duty(chat).await, Value::Null);
    enable(true).await.unwrap();
    assert_eq!(duty(chat).await, "root-bot");
    let uri = format!("/agents/{agent}/superadmin");
    admin.post(uri, json!({ "superadmin": false })).await;
    assert_eq!(duty(chat).await, Value::Null);
}
