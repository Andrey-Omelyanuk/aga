//! Задачи по расписанию в API: что о них видно в чате и кто их отменяет.

use chrono::{DateTime, Duration, Utc};

use super::chat::{centrifuge_at, mock_centrifugo};
use super::private_chat::private_chat;
use super::shared_chats::{detail, shared, Shared};
use super::*;
use crate::chat::{Every, Message, NewMessage, NewTask, Run, ScheduledTask};

/// Когда первый запуск задач этих тестов.
fn soon() -> DateTime<Utc> {
    "2030-01-01T09:00:00Z".parse().unwrap()
}

/// Бот `backend` поставил в чате ежечасную задачу в ответ на сообщение `asked`.
async fn scheduled(state: &AppState, bot: i64, asked: &Message) -> ScheduledTask {
    let task = NewTask {
        title: "Сайт",
        text: "Проверь сайт",
        asked_by_id: asked.author_id,
        first_at: soon(),
        every: Some(Every::Minutes(60)),
        utc_offset: 180,
        next_at: soon(),
    };
    let chats = &state.chat_store;
    let scheduled = chats
        .schedule_task(asked.id, bot, "Буду делать", task)
        .await;
    scheduled.unwrap().unwrap().0
}

/// Чат alice, где bob попросил бота их команды о задаче.
async fn chat_with_task() -> (Shared, ScheduledTask) {
    let s = shared().await;
    s.invite(&s.alice, &s.bob).await;
    let bot = s.state.chat_store.create_bot("backend").await.unwrap();
    let project = s.state.platform.get_project(s.project).await.unwrap();
    join_team(&s.state, project.unwrap().team_ids[0], bot).await;
    let agent = crate::testing::agent_spec(bot);
    s.state.platform.create_agent(&agent).await.unwrap();
    s.state.chat_store.ensure_member(s.chat, bot).await.unwrap();
    let (chats, bob) = (&s.state.chat_store, s.bob.id().await);
    let asked = crate::testing::say(chats, s.chat, bob, "@backend проверяй сайт").await;
    let task = scheduled(&s.state, bot, &asked).await;
    (s, task)
}

async fn tasks(client: &Client, chat: i64) -> Vec<Value> {
    let listed = detail(client, chat).await["scheduled"].take();
    listed.as_array().cloned().unwrap_or_default()
}

async fn cancel(client: &Client, task: i64) -> (StatusCode, String) {
    let uri = format!("/scheduled-tasks/{task}/cancel");
    client.post(uri, json!({})).await
}

#[tokio::test]
async fn chat_shows_its_tasks_with_next_run_and_who_asked() {
    let (s, task) = chat_with_task().await;
    let shown = tasks(&s.alice, s.chat).await;
    assert_eq!(
        shown,
        [json!({
            "id": task.id,
            "chat_id": task.chat_id,
            "title": "Сайт",
            "text": "Проверь сайт",
            "asked_by_name": "bob",
            "agent_name": "backend",
            "every": "60",
            "utc_offset": 180,
            "next_at": "2030-01-01T09:00:00Z",
            "running": false,
            "blocked": null,
            "missed": false,
        })]
    );
    // У другого чата своих задач нет.
    let other = s.alice.session(s.project).await;
    assert!(tasks(&s.alice, other).await.is_empty());
}

#[tokio::test]
async fn task_that_does_not_run_shows_reason() {
    let (s, _) = chat_with_task().await;
    let archive = |action: &str| format!("/chats/{}/{action}", s.chat);
    s.alice.post(archive("archive"), json!({})).await;
    assert_eq!(tasks(&s.bob, s.chat).await[0]["blocked"], "archived");
    s.alice.post(archive("restore"), json!({})).await;
    assert_eq!(tasks(&s.bob, s.chat).await[0]["blocked"], Value::Null);
    // bob вышел из чата сам.
    let bob = s.bob.id().await;
    s.bob
        .delete(format!("/chats/{}/members/{bob}", s.chat))
        .await;
    assert_eq!(tasks(&s.alice, s.chat).await[0]["blocked"], "asker_gone");
}

#[tokio::test]
async fn message_in_chat_tells_that_it_came_by_schedule() {
    let (s, task) = chat_with_task().await;
    let run = Run {
        task_id: task.id,
        due_at: soon(),
        next_at: Some(soon() + Duration::hours(1)),
    };
    let message = NewMessage {
        run: Some(run),
        ..task.text.as_str().into()
    };
    let chats = &s.state.chat_store;
    let sent = chats.send_message(task.chat_id, task.asked_by_id, message);
    sent.await.unwrap().unwrap();
    let thread = detail(&s.alice, s.chat).await["threads"][0].take();
    let marks: Vec<&Value> = thread["messages"].as_array().unwrap().iter().collect();
    assert_eq!(marks[0]["scheduled"], Value::Null);
    assert_eq!(marks[1]["scheduled"], true);
    // Идущий прогон виден у задачи, а следующий запуск уже назначен.
    let shown = tasks(&s.alice, s.chat).await.remove(0);
    assert_eq!(shown["running"], true);
    assert_eq!(shown["next_at"], "2030-01-01T10:00:00Z");
}

#[tokio::test]
async fn anyone_who_writes_in_chat_cancels_task() {
    for by_admin in [false, true] {
        let (s, task) = chat_with_task().await;
        // Не звали в чат — не пишет и не отменяет.
        let stranger = participant(&s.state, "stranger");
        assert_eq!(cancel(&stranger, task.id).await.0, StatusCode::FORBIDDEN);
        let who = if by_admin {
            admin(&s.state)
        } else {
            s.alice.clone()
        };
        assert_eq!(cancel(&who, task.id).await.0, StatusCode::OK);
        assert!(tasks(&s.alice, s.chat).await.is_empty());
        let (status, reason) = cancel(&who, task.id).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(reason.contains("уже не действует"), "{reason}");
    }
}

#[tokio::test]
async fn open_pages_learn_that_task_was_cancelled() {
    let (mut s, task) = chat_with_task().await;
    let (url, published) = mock_centrifugo().await;
    s.state.centrifuge = centrifuge_at(url);
    let alice = alice(&s.state);
    cancel(&alice, task.id).await;
    let events = published.lock().await;
    let (_, data) = events.last().unwrap();
    let expected = json!({"type": "chat", "action": "schedule_changed", "chat_id": s.chat});
    assert_eq!(data, &expected);
}

#[tokio::test]
async fn participant_does_not_see_or_cancel_task_of_private_chat() {
    let state = test_state(true).await;
    let (chat, message) = private_chat(&state).await;
    let chats = &state.chat_store;
    let asked = chats.get_message(message).await.unwrap().unwrap();
    let bot = state.platform.superadmin().await.unwrap().unwrap().user_id;
    let task = scheduled(&state, bot, &asked).await;
    assert_eq!(
        cancel(&alice(&state), task.id).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(tasks(&admin(&state), chat).await.len(), 1);
}

#[tokio::test]
async fn time_zone_of_author_comes_with_message_and_with_thread() {
    let s = shared().await;
    let (alice, chats) = (s.alice.id().await, &s.state.chat_store);
    let send = |body: Value| s.alice.post(format!("/chats/{}/messages", s.chat), body);
    let (_, sent) = send(json!({"body": "привет"})).await;
    assert_eq!(chats.utc_offset(alice).await.unwrap(), None);
    send(json!({"body": "привет", "utc_offset": 180})).await;
    assert_eq!(chats.utc_offset(alice).await.unwrap(), Some(180));
    // Такого пояса не бывает: сообщение отправлено, пояс прежний.
    let (status, _) = send(json!({"body": "привет", "utc_offset": 100000})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(chats.utc_offset(alice).await.unwrap(), Some(180));
    let message = &parse(&sent)["message"]["id"];
    let thread = json!({"title": "нить", "body": "текст", "utc_offset": -210});
    s.alice
        .post(format!("/messages/{message}/thread"), thread)
        .await;
    assert_eq!(chats.utc_offset(alice).await.unwrap(), Some(-210));
}
