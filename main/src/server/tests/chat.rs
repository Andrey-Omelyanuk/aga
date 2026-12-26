//! Модель чата: пользователи, connection-JWT, нити, события Centrifugo.

use super::*;

#[tokio::test]
async fn personnel_listed_from_sso() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, body) = alice.get("/users").await;
    assert_eq!(status, StatusCode::OK);
    // Участник виден в списке.
    assert!(body.contains("alice"));
}

#[tokio::test]
async fn authenticated_user_gets_connection_jwt() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, body) = alice.get("/connection-jwt/").await;
    assert_eq!(status, StatusCode::OK);
    let value = parse(&body);
    let token = value["token"].as_str().unwrap();
    // Токен подписан тем же HMAC-секретом, что знает Centrifugo.
    let data = jsonwebtoken::decode::<Value>(
        token,
        &jsonwebtoken::DecodingKey::from_secret(b"secret"),
        &jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256),
    )
    .unwrap();
    // sub — id участника (chat_users.id), а не его SSO-субъект.
    let user_id: i64 = data.claims["sub"].as_str().unwrap().parse().unwrap();
    assert!(user_id > 0);
    assert_eq!(data.claims["channels"][0], "common");
}

#[tokio::test]
async fn connection_jwt_requires_authentication() {
    let state = test_state(true).await;
    let client = anonymous(&state);
    let (status, _) = client.get("/connection-jwt/").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn connection_jwt_missing_when_centrifuge_not_configured() {
    let mut state = test_state(false).await;
    // Центрифуго не настроен (клиент-заглушка) — токена нет.
    state.centrifuge = CentrifugeClient::disabled();
    let client = anonymous(&state);
    let (status, _) = client.get("/connection-jwt/").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn current_user_returned_by_users_me() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, body) = alice.get("/users/me").await;
    assert_eq!(status, StatusCode::OK);
    let user: crate::chat::ChatUser = serde_json::from_str(&body).unwrap();
    assert_eq!(user.name, "alice");
    assert_eq!(user.kind, "human");
    assert!(!user.is_super_user);
}

#[tokio::test]
async fn users_me_requires_auth_with_sso() {
    let state = test_state(true).await;
    let client = anonymous(&state);
    let (status, _) = client.get("/users/me").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn thread_created_via_api_appears_collapsed_in_parent() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let (_, body) = alice
        .post(
            format!("/chats/{chat_id}/messages"),
            json!({"body": "задача"}),
        )
        .await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();

    let (status, _) = alice
        .post(
            format!("/messages/{msg_id}/thread"),
            json!({"title": "Обсуждение", "body": "Что падает?"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = alice.get(format!("/chats/{chat_id}")).await;
    assert_eq!(status, StatusCode::OK);
    // Нить привязана к сообщению и видна в родителе свёрнутой по заголовку
    // первого сообщения; у самого чата-нити заголовка нет.
    let threads = parse(&body)["threads"].clone();
    let threads = threads.as_array().unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(
        threads[0]["chat"]["start_message_id"].as_i64(),
        Some(msg_id)
    );
    assert_eq!(threads[0]["chat"]["title"], Value::Null);
    assert_eq!(
        threads[0]["messages"][0]["title"].as_str(),
        Some("Обсуждение")
    );
}

#[tokio::test]
async fn multiple_threads_from_one_message_via_api() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let (_, body) = alice
        .post(
            format!("/chats/{chat_id}/messages"),
            json!({"body": "задача"}),
        )
        .await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();
    for (title, text) in [("Разбор демо", "Первое."), ("Таймеры", "Второе.")]
    {
        let (status, _) = alice
            .post(
                format!("/messages/{msg_id}/thread"),
                json!({"title": title, "body": text}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (_, body) = alice.get(format!("/chats/{chat_id}")).await;
    let threads = parse(&body)["threads"].clone();
    let threads = threads.as_array().unwrap();
    assert_eq!(threads.len(), 2);
    let titles: Vec<&str> = threads
        .iter()
        .map(|t| t["messages"][0]["title"].as_str().unwrap())
        .collect();
    assert!(titles.contains(&"Разбор демо"));
    assert!(titles.contains(&"Таймеры"));
}

#[tokio::test]
async fn start_command_no_longer_creates_thread_via_api() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let (_, body) = alice
        .post(
            format!("/chats/{chat_id}/messages"),
            json!({"body": "задача"}),
        )
        .await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();
    // #start больше не команда: сообщение уходит как обычное, нить не
    // создаётся — нити начинаются только действием у сообщения.
    let (status, _) = alice
        .post(
            format!("/chats/{chat_id}/messages"),
            json!({"body": "#start Новая нить", "parent_id": msg_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = alice.get(format!("/chats/{chat_id}")).await;
    let threads = parse(&body)["threads"].clone();
    assert!(threads.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn message_posted_to_parent_via_api_carries_thread_link() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let (_, body) = alice
        .post(
            format!("/chats/{chat_id}/messages"),
            json!({"body": "задача"}),
        )
        .await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();
    let (_, body) = alice
        .post(
            format!("/messages/{msg_id}/thread"),
            json!({"title": "Обсуждение", "body": "Что падает?"}),
        )
        .await;
    let thread_id = parse(&body)["chat"]["id"].as_i64().unwrap();
    let (_, body) = alice
        .post(
            format!("/chats/{thread_id}/messages"),
            json!({"body": "Гоняю run-tests."}),
        )
        .await;
    let reply_id = parse(&body)["message"]["id"].as_i64().unwrap();

    let (status, _) = alice
        .post(format!("/messages/{reply_id}/to-parent"), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK);

    // В ленте родителя появилась копия со ссылкой на сообщение-источник;
    // оригинал остался в нити.
    let (_, body) = alice.get(format!("/chats/{chat_id}")).await;
    let messages = parse(&body)["messages"].clone();
    let messages = messages.as_array().unwrap();
    let copy = messages
        .iter()
        .find(|m| m["thread_of_id"].as_i64() == Some(msg_id))
        .expect("копия в родителе со ссылкой на источник");
    assert_eq!(copy["body"].as_str(), Some("Гоняю run-tests."));
    let (_, body) = alice.get(format!("/chats/{thread_id}")).await;
    let thread_messages = parse(&body)["messages"].clone();
    assert!(thread_messages
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["id"].as_i64() == Some(reply_id)));
}

#[tokio::test]
async fn list_chats_via_api_shows_only_root_chats() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let (_, body) = alice
        .post(
            format!("/chats/{chat_id}/messages"),
            json!({"body": "задача"}),
        )
        .await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();
    alice
        .post(
            format!("/messages/{msg_id}/thread"),
            json!({"title": "Обсуждение", "body": "Что падает?"}),
        )
        .await;
    // В списке чатов — только корневые: нить не показывается.
    let (status, body) = alice.get("/chats").await;
    assert_eq!(status, StatusCode::OK);
    let chats = parse(&body);
    let chats = chats.as_array().unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0]["id"].as_i64(), Some(chat_id));
}

// === События Centrifugo: чат публикует изменения в каналы чата,
// пользователя-автора и общий канал (агенты — подписчики, не часть чата).

type PublishedEvents = std::sync::Arc<tokio::sync::Mutex<Vec<(String, Value)>>>;

/// Мок HTTP API Centrifugo: записывает публикации (канал + данные).
pub(super) async fn mock_centrifugo() -> (String, PublishedEvents) {
    let sink: PublishedEvents = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let sink2 = sink.clone();
    let app = axum::Router::new().route(
        "/api",
        axum::routing::post(move |req: axum::extract::Request| {
            let sink = sink2.clone();
            async move {
                let body: Value = axum::body::to_bytes(req.into_body(), usize::MAX)
                    .await
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default();
                let channel = body["params"]["channel"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let data = body["params"]["data"].clone();
                sink.lock().await.push((channel, data));
                axum::Json(json!({ "result": {} }))
            }
        }),
    );
    let url = crate::testing::serve(app).await;
    (url, sink)
}

pub(super) fn centrifuge_at(api_url: String) -> CentrifugeClient {
    CentrifugeClient::from_config(&crate::config::CentrifugeConfig {
        api_url,
        api_key: "key".into(),
        secret: "secret".into(),
        channel: "common".into(),
    })
}

fn published(events: &[(String, Value)], channel: &str, kind: &str) -> Option<Value> {
    events
        .iter()
        .find(|(ch, data)| ch == channel && data["type"] == kind)
        .map(|(_, data)| data.clone())
}

#[tokio::test]
async fn mentioning_agent_by_name_does_not_trigger_agent() {
    // Отменено историей agent-listens-user: триггер @Agent.<имя> уходит —
    // сервер только публикует события, агенты живут в отдельном процессе.
    let state = test_state(true).await;
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let (status, _) = alice.say(chat_id, "@Agent.helper привет").await;
    assert_eq!(status, StatusCode::OK);
    // Сообщение доставлено, но никто на него не ответил — сервер агентов
    // не запускает.
    let (status, body) = alice.get(format!("/chats/{chat_id}/messages")).await;
    assert_eq!(status, StatusCode::OK);
    let messages: Vec<Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(messages.len(), 1, "лишних сообщений нет");
    // «Агент-пользователь» Agent.helper не создаётся.
    let (_, users) = alice.get("/users").await;
    let users: Vec<Value> = serde_json::from_str(&users).unwrap();
    assert!(
        !users
            .iter()
            .any(|u| u["name"].as_str() == Some("Agent.helper")),
        "агент-пользователи больше не авто-создаются"
    );
}

#[tokio::test]
async fn sent_message_event_reaches_chat_channel() {
    let mut state = test_state(true).await;
    let (api_url, events) = mock_centrifugo().await;
    state.centrifuge = centrifuge_at(api_url);
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let (status, body) = alice.say(chat_id, "привет").await;
    assert_eq!(status, StatusCode::OK);
    let message_id = parse(&body)["message"]["id"].as_i64().unwrap();
    let evs = events.lock().await;
    let data = published(&evs, &format!("chat:{chat_id}"), "message")
        .expect("событие сообщения не пришло в канал чата");
    // Событие несёт само сообщение: подписчик показывает его, ничего не читая.
    assert_eq!(data["chat_id"], chat_id);
    assert_eq!(data["message_id"], message_id);
    assert_eq!(data["message"], parse(&body)["message"]);
}

#[tokio::test]
async fn sent_message_event_reaches_author_user_channel() {
    let mut state = test_state(true).await;
    let (api_url, events) = mock_centrifugo().await;
    state.centrifuge = centrifuge_at(api_url);
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let (status, body) = alice.say(chat_id, "привет").await;
    assert_eq!(status, StatusCode::OK);
    let message_id = parse(&body)["message"]["id"].as_i64().unwrap();
    let alice_id = parse(&body)["message"]["author_id"].as_i64().unwrap();
    let evs = events.lock().await;
    let data = published(&evs, &format!("user:{alice_id}"), "message")
        .expect("событие сообщения не пришло в канал автора");
    assert_eq!(data["message_id"], message_id);
}

/// По этим событиям открытый у других чат перечитывается: сообщение их не
/// заменяет.
#[tokio::test]
async fn chat_lifecycle_events_reach_common_channel() {
    let mut state = test_state(true).await;
    let (api_url, events) = mock_centrifugo().await;
    state.centrifuge = centrifuge_at(api_url);
    let alice = alice(&state);
    let team = alice.team().await;
    let closed = alice.chat_in(team).await;
    let (status, _) = alice
        .post(format!("/chats/{closed}/close"), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK);

    let ended = alice.chat_in(team).await;
    let (_, body) = alice.say(ended, "отчёт").await;
    let message = parse(&body)["message"]["id"].as_i64().unwrap();
    let thread = json!({"title": "Нить", "body": "обсудим"});
    let started = alice.post(format!("/messages/{message}/thread"), thread);
    assert_eq!(started.await.0, StatusCode::OK);
    assert_eq!(alice.say(ended, "#end").await.0, StatusCode::OK);

    let evs = events.lock().await;
    let actions: Vec<(&str, i64)> = evs
        .iter()
        .filter(|(ch, data)| ch == "common" && data["type"] == "chat")
        .map(|(_, data)| {
            let action = data["action"].as_str().unwrap();
            (action, data["chat_id"].as_i64().unwrap())
        })
        .collect();
    assert_eq!(
        actions,
        [
            ("session_opened", closed),
            ("session_closed", closed),
            ("session_opened", ended),
            ("thread_started", ended),
            ("session_closed", ended),
        ]
    );
}

#[tokio::test]
async fn chat_list_shows_question_work_and_unread_until_read() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = signed_in(&state, "bob", &["admin"]);
    let chat_id = alice.chat().await;
    let bob_id = bob.id().await;
    let (_, body) = bob
        .post(
            format!("/chats/{chat_id}/messages"),
            json!({"body": "Сливать?"}),
        )
        .await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();
    // Вопрос агента bob ждёт ответа, и агент ещё работает.
    state.trace_store.create_task("t1", "bob").await.unwrap();
    let request = state
        .trace_store
        .create_human_request("t1", "Сливать?")
        .await
        .unwrap();
    state
        .trace_store
        .link_human_request_chat(&request, chat_id, msg_id, "bob")
        .await
        .unwrap();
    let run = state
        .trace_store
        .start_agent_run(chat_id, bob_id)
        .await
        .unwrap();

    let row = || async {
        let (status, body) = alice.get("/chats").await;
        assert_eq!(status, StatusCode::OK);
        let rows: Vec<Value> = serde_json::from_str(&body).unwrap();
        rows.into_iter().find(|c| c["id"] == chat_id).unwrap()
    };
    let item = row().await;
    assert_eq!(item["last_message"]["author"], "bob");
    assert_eq!(item["last_message"]["body"], "Сливать?");
    assert_eq!(item["unread"], 1);
    assert_eq!(item["pending_question"], true);
    assert_eq!(item["working"], json!(["bob"]));

    let (_, body) = alice.get(format!("/chats/{chat_id}")).await;
    let detail = parse(&body);
    assert_eq!(detail["messages"][0]["pending_question"], true);
    assert_eq!(detail["working"][0]["name"], "bob");
    assert_eq!(detail["can_write"], true);

    // Прочитали, ответили на вопрос, прогон закончился.
    let (status, _) = alice
        .post(
            format!("/chats/{chat_id}/read"),
            json!({"message_id": msg_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    state
        .trace_store
        .answer_human_request(&request, "да")
        .await
        .unwrap();
    state.trace_store.finish_agent_run(run).await.unwrap();
    let item = row().await;
    assert_eq!(item["unread"], 0);
    assert_eq!(item["pending_question"], false);
    assert_eq!(item["working"], json!([]));
}

#[tokio::test]
async fn closed_chat_is_not_writable_even_for_admin() {
    let state = test_state(true).await;
    let bob = signed_in(&state, "bob", &["admin"]);
    let chat_id = bob.chat().await;
    let (status, _) = bob.post(format!("/chats/{chat_id}/close"), json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = bob.get(format!("/chats/{chat_id}")).await;
    assert_eq!(parse(&body)["can_write"], false);
}

#[tokio::test]
async fn end_command_stays_in_chat_and_only_its_owner_closes_it() {
    let state = test_state(true).await;
    let (alice, bob) = (alice(&state), signed_in(&state, "bob", &["participant"]));
    let team = alice.team().await;
    let bob_id = bob.id().await;
    join_team(&state, team, bob_id).await;
    let chat_id = alice.chat_in(team).await;
    for (who, state_after) in [(&bob, "OPEN"), (&alice, "CLOSED")] {
        let (status, body) = who.say(chat_id, "#end").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(parse(&body)["message"]["body"], "#end");
        let chat = state.chat_store.get_chat(chat_id).await.unwrap().unwrap();
        assert_eq!(chat.state, state_after);
    }
}

#[tokio::test]
async fn russian_end_command_closes_chat_like_end() {
    let state = test_state(true).await;
    let alice = alice(&state);
    for command in ["#конец", "#Конец", "#END"] {
        let chat_id = alice.chat().await;
        assert_eq!(alice.say(chat_id, command).await.0, StatusCode::OK);
        let chat = state.chat_store.get_chat(chat_id).await.unwrap().unwrap();
        assert_eq!(chat.state, "CLOSED", "{command}");
    }
}

#[tokio::test]
async fn read_mark_of_missing_chat_is_not_found() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, _) = alice
        .post("/chats/999/read", json!({"message_id": 1}))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn session_without_project_is_not_created() {
    let state = test_state(true).await;
    // Даже админ: чат, видный участникам, бывает только у проекта.
    let admin = admin(&state);
    for (uri, body) in [
        ("/chats", json!({"title": "общий"})),
        ("/sessions", json!({"title": "без проекта"})),
        ("/sessions", json!({"project_id": 999})),
    ] {
        let (status, text) = admin.post(uri, body.clone()).await;
        assert!(status.is_client_error(), "{uri} {body}: {status} {text}");
    }
    let (_, body) = admin.get("/chats").await;
    assert_eq!(body, "[]");
}

#[tokio::test]
async fn invite_and_kick_in_chat_are_plain_text_and_do_not_change_participants() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let bot = create_bot(&state, "helper").await;
    let in_chat = || async {
        let (_, body) = alice.get(format!("/chats/{chat_id}")).await;
        let participants = parse(&body)["participants"].clone();
        let ids: Vec<i64> = participants
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_i64().unwrap())
            .collect();
        ids
    };
    let before = in_chat().await;
    assert!(!before.contains(&bot));
    let (status, body) = alice.say(chat_id, "#invite @helper").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["message"]["body"], "#invite @helper");
    assert_eq!(in_chat().await, before);
    let (status, _) = alice.say(chat_id, "#kick @alice").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(in_chat().await, before);
}
