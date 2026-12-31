//! Архив чата, возврат и удаление навсегда.

use super::attachments::upload;
use super::chat::{centrifuge_at, mock_centrifugo};
use super::files::get_raw;
use super::shared_chats::{detail, listed, shared, Shared};
use super::*;

impl Shared {
    async fn archive(&self, who: &Client) -> StatusCode {
        archive(who, self.chat).await
    }

    async fn restore(&self, who: &Client) -> StatusCode {
        let uri = format!("/chats/{}/restore", self.chat);
        who.post(uri, json!({})).await.0
    }

    async fn delete(&self, who: &Client) -> (StatusCode, String) {
        who.delete(format!("/chats/{}", self.chat)).await
    }

    /// В архиве ли чат.
    async fn archived(&self) -> bool {
        detail(&self.alice, self.chat).await["chat"]["state"] == "CLOSED"
    }
}

pub(super) async fn archive(who: &Client, chat: i64) -> StatusCode {
    who.post(format!("/chats/{chat}/archive"), json!({}))
        .await
        .0
}

#[tokio::test]
async fn owner_or_admin_moves_chat_to_archive() {
    let s = shared().await;
    for who in [&s.alice, &admin(&s.state)] {
        assert_eq!(s.archive(who).await, StatusCode::OK);
        assert!(s.archived().await);
        // В списке он остаётся, но писать в него нельзя никому.
        assert_eq!(listed(&s.alice).await, [s.chat]);
        for writer in [&s.alice, &admin(&s.state)] {
            assert_eq!(s.say(writer, "ещё").await, StatusCode::FORBIDDEN);
            assert_eq!(detail(writer, s.chat).await["read_only"], "archived");
        }
        assert_eq!(s.restore(&s.alice).await, StatusCode::OK);
    }
}

#[tokio::test]
async fn end_command_from_owner_or_admin_moves_chat_to_archive() {
    let s = shared().await;
    s.invite(&s.alice, &s.bob).await;
    for (who, archives) in [(&s.bob, false), (&s.alice, true), (&admin(&s.state), true)] {
        let (status, body) = who.say(s.chat, "#конец").await;
        assert_eq!(status, StatusCode::OK);
        // Сообщением команда остаётся в любом случае.
        assert_eq!(parse(&body)["message"]["body"], "#конец");
        assert_eq!(s.archived().await, archives);
        s.restore(&s.alice).await;
    }
}

#[tokio::test]
async fn owner_or_admin_restores_chat_from_archive_and_it_is_written_to_again() {
    let s = shared().await;
    let (_, body) = s.alice.say(s.chat, "@bob, глянь").await;
    let message = &parse(&body)["message"]["id"];
    let thread = json!({ "title": "нить", "body": "текст" });
    let started = s.alice.post(format!("/messages/{message}/thread"), thread);
    let thread = parse(&started.await.1)["chat"]["id"].as_i64().unwrap();
    for who in [&s.alice, &admin(&s.state)] {
        s.archive(&s.alice).await;
        assert_eq!(s.restore(who).await, StatusCode::OK);
        for chat in [s.chat, thread] {
            assert_eq!(s.bob.say(chat, "снова").await.0, StatusCode::OK);
        }
    }
}

#[tokio::test]
async fn participant_invited_to_chat_does_not_archive_restore_or_delete_it() {
    let s = shared().await;
    s.invite(&s.alice, &s.bob).await;
    assert_eq!(s.archive(&s.bob).await, StatusCode::FORBIDDEN);
    s.archive(&s.alice).await;
    assert_eq!(s.restore(&s.bob).await, StatusCode::FORBIDDEN);
    assert_eq!(s.delete(&s.bob).await.0, StatusCode::FORBIDDEN);
    assert!(s.archived().await);
}

#[tokio::test]
async fn frozen_chat_is_archived_restored_and_deleted_only_by_admin() {
    let s = shared().await;
    s.leave_team(&s.alice).await;
    let admin = admin(&s.state);
    assert_eq!(s.archive(&s.alice).await, StatusCode::FORBIDDEN);
    assert_eq!(s.archive(&admin).await, StatusCode::OK);
    assert_eq!(s.restore(&s.alice).await, StatusCode::FORBIDDEN);
    assert_eq!(s.restore(&admin).await, StatusCode::OK);
    s.archive(&admin).await;
    assert_eq!(s.delete(&s.alice).await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.delete(&admin).await.0, StatusCode::OK);
}

#[tokio::test]
async fn owner_or_admin_deletes_archived_chat_forever() {
    let s = shared().await;
    let second = s.alice.session(s.project).await;
    for (who, chat) in [(&s.alice, s.chat), (&admin(&s.state), second)] {
        archive(who, chat).await;
        let (status, body) = who.delete(format!("/chats/{chat}")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    assert!(listed(&s.alice).await.is_empty());
}

#[tokio::test]
async fn chat_not_in_archive_is_not_deleted() {
    let s = shared().await;
    for who in [&s.alice, &admin(&s.state)] {
        let (status, reason) = s.delete(who).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(reason.contains("из архива"), "{reason}");
    }
    assert_eq!(listed(&s.alice).await, [s.chat]);
}

#[tokio::test]
async fn deleted_chat_disappears_for_everyone_with_threads_and_messages() {
    let s = shared().await;
    let (_, body) = s.alice.say(s.chat, "@bob, глянь").await;
    let message = parse(&body)["message"]["id"].as_i64().unwrap();
    let thread = json!({ "title": "нить", "body": "текст" });
    let uri = format!("/messages/{message}/thread");
    let (_, body) = s.alice.post(&uri, thread.clone()).await;
    let nested = parse(&body)["chat"]["id"].as_i64().unwrap();
    // Соседний чат того же проекта не задет.
    let other = s.alice.session(s.project).await;
    s.alice.say(other, "остаюсь").await;
    s.archive(&s.alice).await;
    assert_eq!(s.delete(&s.alice).await.0, StatusCode::OK);

    assert_eq!(listed(&s.alice).await, [other]);
    assert!(listed(&s.bob).await.is_empty());
    for chat in [s.chat, nested] {
        for uri in [format!("/chats/{chat}"), format!("/chats/{chat}/messages")] {
            assert_eq!(s.alice.get(uri).await.0, StatusCode::NOT_FOUND);
        }
    }
    let answered = s.alice.post(uri, thread).await;
    assert_eq!(answered.0, StatusCode::NOT_FOUND);
    let left = state_of(&s, "SELECT COUNT(*) FROM messages").await;
    assert_eq!(left, 1);
    assert_eq!(state_of(&s, "SELECT COUNT(*) FROM chats").await, 1);
}

async fn state_of(s: &Shared, sql: &str) -> i64 {
    let pool = s.state.chat_store.pool();
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[tokio::test]
async fn files_of_deleted_chat_do_not_open_even_by_secret_link() {
    let s = shared().await;
    let file = upload(&s.alice, s.chat, "report.txt", b"report").await;
    // Загружен, но не отправлен: в хранилище он тоже есть.
    upload(&s.alice, s.chat, "draft.txt", b"draft").await;
    let message = json!({ "body": "отчёт", "files": [file] });
    let uri = format!("/chats/{}/messages", s.chat);
    let (_, body) = s.alice.post(uri, message).await;
    let file = parse(&body)["message"]["files"][0].clone();
    let address = file["address"].as_str().unwrap();
    assert_eq!(get_raw(address, &s.state).await.0, StatusCode::OK);

    s.archive(&s.alice).await;
    // Из архива файл ещё открывается.
    assert_eq!(get_raw(address, &s.state).await.0, StatusCode::OK);
    s.delete(&s.alice).await;
    assert_eq!(get_raw(address, &s.state).await.0, StatusCode::NOT_FOUND);
    let crate::blobs::Blobs::Fs(root) = &s.state.files else {
        unreachable!("в тестах хранилище — папка");
    };
    let folders = std::fs::read_dir(root).unwrap();
    let left: usize = folders
        .map(|dir| std::fs::read_dir(dir.unwrap().path()).unwrap().count())
        .sum();
    assert_eq!(left, 0, "байты файлов удалены");
}

#[tokio::test]
async fn trace_of_agents_in_deleted_chat_does_not_open() {
    let s = shared().await;
    let trace = &s.state.trace_store;
    trace.link_task_chat("t1", s.chat).await.unwrap();
    trace.create_task("t1", "bot").await.unwrap();
    trace.add_entry("t1", 1, "llm", "план", None).await.unwrap();
    // Агент ждал ответа, а его прогон ещё не закончился.
    let request = trace.create_human_request("t1", "Сливать?").await.unwrap();
    let call = json!({ "name": "delete", "arguments": {} });
    trace.await_confirmation(&request, &call).await.unwrap();
    let linked = trace.link_human_request_chat(&request, s.chat, 1, "bot");
    linked.await.unwrap();
    trace.start_agent_run(s.chat, 1).await.unwrap();
    assert_eq!(s.alice.get("/trace/t1").await.0, StatusCode::OK);

    s.archive(&s.alice).await;
    assert_eq!(s.delete(&s.alice).await.0, StatusCode::OK);
    for who in [&s.alice, &admin(&s.state)] {
        assert_eq!(who.get("/trace/t1").await.0, StatusCode::NOT_FOUND);
    }
    assert!(trace.active_agent_runs().await.unwrap().is_empty());
    assert_eq!(state_of(&s, "SELECT COUNT(*) FROM trace_entries").await, 0);
}

#[tokio::test]
async fn chat_is_not_deleted_in_frozen_project() {
    let s = shared().await;
    s.archive(&s.alice).await;
    let uri = format!("/projects/{}/frozen", s.project);
    admin(&s.state).post(uri, json!({ "frozen": true })).await;
    for who in [&s.alice, &admin(&s.state)] {
        let (status, reason) = s.delete(who).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(reason.contains("заморожен"), "{reason}");
    }
    assert!(s.archived().await);
}

#[tokio::test]
async fn deletion_reaches_open_pages_by_channel_of_the_chat() {
    let mut state = test_state(true).await;
    let (api_url, events) = mock_centrifugo().await;
    state.centrifuge = centrifuge_at(api_url);
    let (private, _) = super::private_chat::private_chat(&state).await;
    let (alice, admin) = (alice(&state), admin(&state));
    let open = alice.chat().await;
    for (who, chat, channel) in [
        (&alice, open, "common"),
        (&admin, private, "common-private"),
    ] {
        archive(who, chat).await;
        events.lock().await.clear();
        assert_eq!(who.delete(format!("/chats/{chat}")).await.0, StatusCode::OK);
        let expected = json!({ "type": "chat", "action": "session_deleted", "chat_id": chat });
        assert_eq!(*events.lock().await, [(channel.to_string(), expected)]);
    }
}
