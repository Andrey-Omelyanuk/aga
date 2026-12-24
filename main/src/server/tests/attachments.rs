//! Файлы сообщений чата: загрузка до отправки, показ, отдача частями и работа с
//! ними на станции.

use super::chat::{centrifuge_at, mock_centrifugo};
use super::files::{entries, get_raw};
use super::*;

/// Загрузить файл к будущему сообщению в чат; возвращает его id.
async fn upload(client: &Client, chat: i64, name: &str, bytes: &[u8]) -> i64 {
    let uri = format!("/chats/{chat}/files?name={name}");
    let (status, body) = client.put_bytes(uri, bytes).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["id"].as_i64().unwrap()
}

/// Сообщение с файлами — так, как его отправляет веб-клиент: сначала
/// загружаются файлы, потом уходит сообщение.
async fn send(client: &Client, chat: i64, text: &str, files: &[(&str, &[u8])]) -> Value {
    let mut uploads = Vec::new();
    for (name, bytes) in files {
        uploads.push(upload(client, chat, name, bytes).await);
    }
    let message = json!({ "body": text, "files": uploads });
    let uri = format!("/chats/{chat}/messages");
    let (status, body) = client.post(uri, message).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["message"].clone()
}

/// Сообщения чата, как их видит любой участник.
async fn messages(state: &AppState, chat: i64) -> Vec<Value> {
    let bob = participant(state, "bob");
    let (_, body) = bob.get(format!("/chats/{chat}")).await;
    parse(&body)["messages"].as_array().unwrap().clone()
}

/// Имена файлов сообщения.
fn names(message: &Value) -> Vec<&str> {
    let files = message["files"].as_array().map_or(&[][..], |f| f);
    files.iter().map(|f| f["name"].as_str().unwrap()).collect()
}

/// Байты файла сообщения по его адресу.
async fn bytes_of(state: &AppState, message: &Value, file: usize) -> Vec<u8> {
    let address = message["files"][file]["address"].as_str().unwrap();
    let (status, bytes) = get_raw(address, state).await;
    assert_eq!(status, StatusCode::OK, "{address}");
    bytes
}

#[tokio::test]
async fn person_attaches_file_to_message() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = send(&alice(&state), chat, "отчёт", &[("report.txt", b"report")]).await;
    assert_eq!(message["body"], "отчёт");
    assert_eq!(names(&message), ["report.txt"]);
}

#[tokio::test]
async fn several_files_attach_to_one_message() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let photos: [(&str, &[u8]); 2] = [("a.jpg", b"first"), ("b.jpg", b"second")];
    send(&alice(&state), chat, "сделай ролик", &photos).await;
    let all = messages(&state, chat).await;
    assert_eq!(all.len(), 1, "файлы — у одного сообщения");
    assert_eq!(names(&all[0]), ["a.jpg", "b.jpg"]);
    assert_eq!(bytes_of(&state, &all[0], 0).await, b"first");
    assert_eq!(bytes_of(&state, &all[0], 1).await, b"second");
}

#[tokio::test]
async fn files_with_same_name_in_one_message_do_not_overwrite_each_other() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    // Снимки из буфера обмена браузер называет одинаково.
    let shots: [(&str, &[u8]); 3] = [
        ("image.png", b"one"),
        ("image.png", b"two"),
        ("image.png", b"three"),
    ];
    let message = send(&alice(&state), chat, "снимки", &shots).await;
    assert_eq!(names(&message), ["image.png", "image-2.png", "image-3.png"]);
    assert_eq!(bytes_of(&state, &message, 0).await, b"one");
    assert_eq!(bytes_of(&state, &message, 2).await, b"three");
}

#[tokio::test]
async fn attached_file_shows_at_message_and_downloads() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let sent = send(&alice(&state), chat, "отчёт", &[("report.txt", b"report")]).await;
    let all = messages(&state, chat).await;
    let shown = all.iter().find(|m| m["id"] == sent["id"]).unwrap();
    assert_eq!(names(shown), ["report.txt"]);
    assert_eq!(bytes_of(&state, shown, 0).await, b"report");
}

#[tokio::test]
async fn file_attached_in_thread_shows_among_files_of_its_root_chat() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let thread = thread(&alice, chat).await;
    send(&alice, thread, "файл в нити", &[("t.txt", b"t")]).await;
    let (_, body) = alice.get(format!("/files/chat/{chat}")).await;
    let files: Vec<_> = entries(&body).iter().map(|e| e["name"].clone()).collect();
    assert_eq!(files, vec![json!("t.txt")]);
}

/// Нить от нового сообщения в чате.
async fn thread(client: &Client, chat: i64) -> i64 {
    let source = send(client, chat, "обсудим", &[]).await["id"].clone();
    let thread = json!({"title": "нить", "body": "в нити"});
    let (status, body) = client
        .post(format!("/messages/{source}/thread"), thread)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)["chat"]["id"].as_i64().unwrap()
}

#[tokio::test]
async fn participant_who_cannot_write_to_chat_does_not_attach_file_to_it() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let uri = format!("/chats/{chat}/files?name=x");
    // Не член команды проекта — нет; деактивированный член — тоже нет.
    let carol = participant(&state, "carol");
    let (status, _) = carol.put_bytes(&uri, b"x").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let alice = alice(&state);
    let user = format!("/users/{}/active", alice.id().await);
    admin(&state).post(user, json!({"active": false})).await;
    let (status, _) = alice.put_bytes(&uri, b"x").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn upload_attaches_once_and_only_by_who_uploaded_it() {
    let state = test_state(true).await;
    let (project, chat) = project_with_session(&state).await;
    let (alice, bob) = (alice(&state), participant(&state, "bob"));
    let (_, body) = alice.get(format!("/projects/{project}")).await;
    let team = parse(&body)["team_ids"][0].as_i64().unwrap();
    join_team(&state, team, bob.id().await).await;
    let file = upload(&alice, chat, "a.jpg", b"photo").await;
    let message = json!({"body": "с файлом", "files": [file]});
    let uri = format!("/chats/{chat}/messages");
    // Не вышло с файлом — нет и сообщения без него.
    assert_ne!(bob.post(&uri, message.clone()).await.0, StatusCode::OK);
    assert!(messages(&state, chat).await.is_empty());
    let (status, body) = alice.post(&uri, message.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_ne!(alice.post(&uri, message).await.0, StatusCode::OK);
    assert_eq!(messages(&state, chat).await.len(), 1);
}

/// Ответ на запрос части файла: код, `Content-Range` и байты.
async fn part(state: &AppState, address: &str, range: &str) -> (StatusCode, String, Vec<u8>) {
    let request = Request::builder().uri(address).header("range", range);
    let request = request.body(Body::empty()).unwrap();
    let resp = create_router(state.clone()).oneshot(request).await.unwrap();
    let header = resp.headers().get("content-range");
    let content_range = header.map_or("", |h| h.to_str().unwrap()).to_string();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await;
    (status, content_range, bytes.unwrap().to_vec())
}

#[tokio::test]
async fn video_seeks_without_loading_whole() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let message = send(
        &alice(&state),
        chat,
        "ролик",
        &[("clip.mp4", b"0123456789")],
    )
    .await;
    let address = message["files"][0]["address"].as_str().unwrap();
    let cases: [(&str, StatusCode, &str, &[u8]); 6] = [
        (
            "bytes=4-6",
            StatusCode::PARTIAL_CONTENT,
            "bytes 4-6/10",
            b"456",
        ),
        (
            "bytes=7-",
            StatusCode::PARTIAL_CONTENT,
            "bytes 7-9/10",
            b"789",
        ),
        (
            "bytes=-2",
            StatusCode::PARTIAL_CONTENT,
            "bytes 8-9/10",
            b"89",
        ),
        // Просят больше, чем есть, — отдаём до конца.
        (
            "bytes=8-99",
            StatusCode::PARTIAL_CONTENT,
            "bytes 8-9/10",
            b"89",
        ),
        (
            "bytes=10-",
            StatusCode::RANGE_NOT_SATISFIABLE,
            "bytes */10",
            b"",
        ),
        // Непонятная часть — файл целиком.
        ("lines=1-2", StatusCode::OK, "", b"0123456789"),
    ];
    for (range, status, content_range, bytes) in cases {
        let got = part(&state, address, range).await;
        assert_eq!(
            got,
            (status, content_range.into(), bytes.to_vec()),
            "{range}"
        );
    }
    // Без Range браузер узнаёт, что перемотка возможна, и длину ролика.
    let request = Request::builder().uri(address).body(Body::empty()).unwrap();
    let resp = create_router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(resp.headers()["accept-ranges"], "bytes");
    assert_eq!(resp.headers()["content-length"], "10");
    assert_eq!(resp.headers()["content-type"], "video/mp4");
}

#[tokio::test]
async fn message_with_video_sent_from_thread_to_main_chat_shows_same_video() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let thread = thread(&alice, chat).await;
    let video = send(&alice, thread, "готово", &[("clip.mp4", b"video")]).await;
    let uri = format!("/messages/{}/to-parent", video["id"]);
    let (status, body) = alice.post(uri, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let copy = messages(&state, chat).await.pop().unwrap();
    assert_ne!(copy["id"], video["id"]);
    assert_eq!(names(&copy), ["clip.mp4"]);
    assert_eq!(bytes_of(&state, &copy, 0).await, b"video");
}

#[tokio::test]
async fn agent_starts_work_when_all_message_files_are_already_uploaded() {
    let mut state = test_state(true).await;
    let (api_url, events) = mock_centrifugo().await;
    state.centrifuge = centrifuge_at(api_url);
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let files = [
        upload(&alice, chat, "a.jpg", b"first").await,
        upload(&alice, chat, "b.jpg", b"second").await,
    ];
    let sent_messages = || async {
        let events = events.lock().await;
        let messages = events
            .iter()
            .filter(|(channel, data)| channel == "common" && data["type"] == "message");
        messages.map(|(_, data)| data.clone()).collect::<Vec<_>>()
    };
    // Агента запускает событие (или догрузка) сообщения: пока файлы
    // загружаются, нет ни того, ни другого.
    assert!(sent_messages().await.is_empty());
    assert!(messages(&state, chat).await.is_empty());

    let message = json!({"body": "сделай ролик", "files": files});
    let uri = format!("/chats/{chat}/messages");
    assert_eq!(alice.post(uri, message).await.0, StatusCode::OK);
    let sent = sent_messages().await;
    assert_eq!(sent.len(), 1);
    assert_eq!(names(&sent[0]["message"]), ["a.jpg", "b.jpg"]);
    let id = sent[0]["message_id"].as_i64().unwrap();
    let stored = state.chat_store.get_message(id).await.unwrap().unwrap();
    assert_eq!(stored.files.len(), 2);
}

#[tokio::test]
async fn agent_downloads_to_station_file_attached_to_message() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let message = send(&alice, chat, "фото", &[("a.jpg", b"photo")]).await;
    let path = format!("m{}/a.jpg", message["id"]);
    let core = serve(&state).await;
    let user = alice.id().await;
    // Список файлов чата называет путь, по которому файл и скачивается.
    let (ok, out) = on_station(&state, &core, user, chat, "aga files ls chat:").await;
    assert!(ok, "{out}");
    assert_eq!(out, format!("{path}\t5\n"));
    let get = format!("aga files get chat:{path} && cat a.jpg");
    let (ok, out) = on_station(&state, &core, user, chat, &get).await;
    assert!(ok, "{out}");
    assert!(out.contains("photo"), "{out}");
}

#[tokio::test]
async fn new_video_version_comes_as_new_message_and_previous_stays_in_chat() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let user = alice(&state).id().await;
    let core = serve(&state).await;
    for version in ["первая", "вторая"] {
        let attach = format!("printf {version} > clip.mp4 && aga chat attach clip.mp4");
        let (ok, out) = on_station(&state, &core, user, chat, &attach).await;
        assert!(ok, "{out}");
    }
    let all = messages(&state, chat).await;
    assert_eq!(all.len(), 2);
    for (message, version) in all.iter().zip(["первая", "вторая"]) {
        assert_eq!(names(message), ["clip.mp4"]);
        assert_eq!(bytes_of(&state, message, 0).await, version.as_bytes());
    }
}
