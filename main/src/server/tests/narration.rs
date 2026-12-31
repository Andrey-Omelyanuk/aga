//! Режим «Общение»: запись ответа дежурного — кому отдаётся, чем озвучивается и
//! что видно, когда не вышло.

use super::archive::archive;
use super::*;
use crate::chat::{Message, NewMessage};
use crate::narration::Narrator;
use crate::speech::SpeechService;
use std::sync::Mutex;

/// Запросы к сервису озвучки: ключ и тело.
type Asked = Arc<Mutex<Vec<(String, Value)>>>;

/// Сервис озвучки, который на всё отвечает `code` и `answer`.
async fn narrator_service(code: StatusCode, answer: &'static str) -> (String, Asked) {
    let asked = Asked::default();
    let seen = asked.clone();
    let speak = move |headers: HeaderMap, axum::Json(body): axum::Json<Value>| {
        let key = headers.get("authorization").map(|k| k.to_str().unwrap());
        let key = key.unwrap_or_default().into();
        seen.lock().unwrap().push((key, body));
        async move { (code, answer) }
    };
    let app = Router::new().route("/v1/audio/speech", post(speak));
    (format!("{}/v1", crate::testing::serve(app).await), asked)
}

/// Админ подключил сервис (имя — его адрес) и выбрал его с голосом `alloy`;
/// возвращает id подключения.
async fn choose_narrator(state: &AppState, api_url: &str) -> i64 {
    let admin = admin(state);
    let llm = json!({"name": api_url, "api_url": api_url, "api_key": "voice-key",
        "model_name": "tts-1"});
    let id = admin.create("/llms", llm).await;
    let choice = json!({ "llm_id": id, "voice": "alloy" });
    let (status, body) = admin.post("/settings/llm-narrator", choice).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    id
}

/// Локальный голос стенда по адресу `url`.
fn local(url: String) -> Option<Narrator> {
    let (key, model) = (None, "piper-local".into());
    Some(Narrator {
        service: SpeechService { url, key, model },
        voice: "irina".into(),
    })
}

/// Чат проекта alice, где ей отвечает бот.
struct Talk {
    state: AppState,
    alice: Client,
    bot: i64,
    chat: i64,
}

async fn talk(state: AppState) -> Talk {
    let (_, chat) = project_with_session(&state).await;
    Talk {
        alice: alice(&state),
        bot: create_bot(&state, "duty").await,
        chat,
        state,
    }
}

impl Talk {
    /// Ответ бота, который слышит alice.
    async fn answer(&self, body: &str) -> Message {
        let heard_by = &[self.alice.id().await];
        let message = NewMessage {
            by_agent: true,
            heard_by,
            ..body.into()
        };
        let chats = &self.state.chat_store;
        let sent = chats.send_message(self.chat, self.bot, message).await;
        sent.unwrap().unwrap()
    }

    /// Ключи, под которыми в хранилище лежат байты чата.
    fn blobs(&self) -> usize {
        let crate::blobs::Blobs::Fs(dir) = &self.state.files else {
            unreachable!()
        };
        let areas = std::fs::read_dir(dir).into_iter().flatten();
        let files = areas.flat_map(|area| std::fs::read_dir(area.unwrap().path()).unwrap());
        files.count()
    }
}

async fn voice(who: &Client, message: &Message) -> (StatusCode, String) {
    who.get(format!("/messages/{}/voice", message.id)).await
}

#[tokio::test]
async fn message_from_talk_mode_is_remembered_with_message() {
    let t = talk(test_state(true).await).await;
    let uri = format!("/chats/{}/messages", t.chat);
    let mut ids = Vec::new();
    for message in [
        json!({ "body": "Что с входом?", "talk": true }),
        json!({ "body": "А так?" }),
    ] {
        let (status, body) = t.alice.post(&uri, message).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        ids.push(parse(&body)["message"]["id"].as_i64().unwrap());
    }
    let chats = &t.state.chat_store;
    let id = t.alice.id().await;
    assert_eq!(chats.talk_askers(&ids[..1]).await.unwrap(), [id]);
    assert!(chats.talk_askers(&ids[1..]).await.unwrap().is_empty());
}

#[tokio::test]
async fn text_of_answer_is_seen_without_waiting_for_voice() {
    let mut state = test_state(true).await;
    // Сервис озвучки не отвечает вовсе — текст уже в чате.
    state.local_narrator = local("http://127.0.0.1:1/v1".into());
    let t = talk(state).await;
    let answer = t.answer("Вход починен").await;
    let (_, body) = t.alice.get(format!("/chats/{}", t.chat)).await;
    let last = &parse(&body)["messages"][0];
    assert_eq!(last["body"], "Вход починен");
    assert_eq!(last["heard_by"], json!([t.alice.id().await]));
    assert_eq!(last["id"], answer.id);
}

#[tokio::test]
async fn voice_of_answer_is_given_only_to_who_asked_from_talk_mode() {
    let t = talk(test_state(true).await).await;
    let (url, _) = narrator_service(StatusCode::OK, "mp3-bytes").await;
    choose_narrator(&t.state, &url).await;
    let answer = t.answer("Вход починен").await;
    let (status, body) = voice(&t.alice, &answer).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "mp3-bytes"));

    // Остальным, даже админу, — будто записи нет; текст они видят.
    for other in [&admin(&t.state), &participant(&t.state, "carol")] {
        assert_eq!(voice(other, &answer).await.0, StatusCode::NOT_FOUND);
        let (_, body) = other.get(format!("/chats/{}", t.chat)).await;
        assert_eq!(parse(&body)["messages"][0]["body"], "Вход починен");
    }
    // Ответ не из режима не озвучен ни для кого.
    let id = t.alice.id().await;
    let plain = crate::testing::agent_says(&t.state.chat_store, t.chat, t.bot, "Готово");
    let plain = plain.await;
    assert!(!plain.heard_by.contains(&id));
    assert_eq!(voice(&t.alice, &plain).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn chosen_connection_reads_answer_once_with_chosen_voice() {
    let t = talk(test_state(true).await).await;
    let (url, asked) = narrator_service(StatusCode::OK, "mp3-bytes").await;
    choose_narrator(&t.state, &url).await;
    let answer = t
        .answer("**Вход** починен: [страница](https://dev.localhost)")
        .await;
    for _ in 0..2 {
        assert_eq!(voice(&t.alice, &answer).await.1, "mp3-bytes");
    }
    let expected = json!({"model": "tts-1", "voice": "alloy", "response_format": "mp3",
        "input": "Вход починен: страница."});
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked, [("Bearer voice-key".to_string(), expected)]);
}

#[tokio::test]
async fn without_chosen_connection_answer_is_read_by_local_voice() {
    let mut state = test_state(true).await;
    let (url, asked) = narrator_service(StatusCode::OK, "local-bytes").await;
    state.local_narrator = local(url);
    let t = talk(state).await;
    let answer = t.answer("Готово").await;
    assert_eq!(voice(&t.alice, &answer).await.1, "local-bytes");
    let (key, body) = asked.lock().unwrap()[0].clone();
    assert_eq!(key, "");
    assert_eq!(
        (&body["model"], &body["voice"]),
        (&json!("piper-local"), &json!("irina"))
    );
}

#[tokio::test]
async fn refusal_of_chosen_connection_is_seen_and_not_replaced_with_local_voice() {
    let mut state = test_state(true).await;
    let (url, local_asked) = narrator_service(StatusCode::OK, "local-bytes").await;
    state.local_narrator = local(url);
    let t = talk(state).await;
    let (url, _) = narrator_service(StatusCode::UNAUTHORIZED, "bad key voice-key").await;
    let broken = choose_narrator(&t.state, &url).await;
    let answer = t.answer("Готово").await;
    let (status, reason) = voice(&t.alice, &answer).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(reason.contains("сервис озвучки"), "{reason}");
    assert!(!reason.contains("voice-key"), "{reason}");
    assert!(local_asked.lock().unwrap().is_empty());

    // Выбранное удалили — та же запись читается локальным голосом.
    admin(&t.state).delete(format!("/llms/{broken}")).await;
    assert_eq!(voice(&t.alice, &answer).await.1, "local-bytes");
}

#[tokio::test]
async fn unavailable_local_voice_says_what_admin_should_do() {
    let state = test_state(true).await;
    let mut t = talk(state).await;
    let answer = t.answer("Готово").await;
    let (status, reason) = voice(&t.alice, &answer).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(reason.contains("на странице «LLM»"), "{reason}");

    // Локальный голос на стенде есть, но не запущен или ещё не скачан.
    let (no_model, _) = narrator_service(StatusCode::NOT_FOUND, "no such model").await;
    for url in ["http://127.0.0.1:1/v1".into(), no_model] {
        t.state.local_narrator = local(url);
        let (status, reason) = voice(&alice(&t.state), &answer).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(reason.contains("make speech-up"), "{reason}");
    }
}

#[tokio::test]
async fn when_answer_is_not_voiced_its_text_stays_and_reason_is_told() {
    let t = talk(test_state(true).await).await;
    let (url, _) = narrator_service(StatusCode::OK, "").await;
    choose_narrator(&t.state, &url).await;
    // Сервис ответил пустотой; в ответе один код; то и другое называется.
    for (body, code, told) in [
        ("Готово", StatusCode::BAD_GATEWAY, "сервис озвучки"),
        (
            "```\nls\n```",
            StatusCode::UNPROCESSABLE_ENTITY,
            "читать нечего",
        ),
    ] {
        let answer = t.answer(body).await;
        let (status, reason) = voice(&t.alice, &answer).await;
        assert_eq!(status, code);
        assert!(reason.contains(told), "{reason}");
        let still = t.state.chat_store.get_message(answer.id).await.unwrap();
        assert_eq!(still.unwrap().body, body);
    }
    assert_eq!(t.blobs(), 0, "неудача записью не становится");
}

#[tokio::test]
async fn only_admin_chooses_connection_and_voice_for_answers() {
    let state = test_state(true).await;
    let id = choose_narrator(&state, "http://voice/v1").await;
    let voices = || async {
        let (_, body) = alice(&state).get("/llms").await;
        let all = parse(&body).as_array().unwrap().clone();
        let voices = all.into_iter().map(|c| c["narrator_voice"].clone());
        voices.collect::<Vec<_>>()
    };
    assert_eq!(voices().await, ["alloy"]);

    let uri = "/settings/llm-narrator";
    let none = json!({ "llm_id": null });
    assert_eq!(
        alice(&state).post(uri, none.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    // Нет подключения или голоса — прежний выбор остаётся.
    let admin = admin(&state);
    for (wrong, code) in [
        (
            json!({ "llm_id": 9999, "voice": "nova" }),
            StatusCode::NOT_FOUND,
        ),
        (
            json!({ "llm_id": id, "voice": " " }),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        assert_eq!(admin.post(uri, wrong).await.0, code);
        assert_eq!(voices().await, ["alloy"]);
    }
    let another = json!({ "llm_id": id, "voice": " nova " });
    admin.post(uri, another).await;
    assert_eq!(voices().await, ["nova"]);
    assert_eq!(admin.post(uri, none).await.0, StatusCode::OK);
    assert_eq!(voices().await, [Value::Null]);
}

#[tokio::test]
async fn duty_bot_does_not_see_voice_of_its_answer_among_files() {
    let t = talk(test_state(true).await).await;
    let (url, _) = narrator_service(StatusCode::OK, "mp3-bytes").await;
    choose_narrator(&t.state, &url).await;
    let answer = t.answer("Готово").await;
    assert_eq!(voice(&t.alice, &answer).await.0, StatusCode::OK);
    assert_eq!(t.blobs(), 1);

    let core = serve(&t.state).await;
    let ls = "aga files ls chat:";
    let listed = on_station(&t.state, &core, t.bot, t.chat, ls).await;
    assert_eq!(listed, (true, String::new()));
    let (_, asked) = t.alice.say(t.chat, "@duty ещё").await;
    let asked = parse(&asked)["message"]["id"].as_i64().unwrap();
    let chats = &t.state.chat_store;
    let context = crate::context::build_context(chats, t.chat, t.bot, &[asked], true).await;
    let context = format!("{:?}", context.unwrap());
    assert!(context.contains("Готово"), "{context}");
    assert!(!context.contains("voice"), "{context}");
    let (_, files) = t.alice.get(format!("/files/chat/{}", t.chat)).await;
    assert_eq!(parse(&files)["entries"], json!([]));
}

#[tokio::test]
async fn voices_of_answers_are_deleted_with_chat() {
    let t = talk(test_state(true).await).await;
    let (url, _) = narrator_service(StatusCode::OK, "mp3-bytes").await;
    choose_narrator(&t.state, &url).await;
    let answer = t.answer("Готово").await;
    voice(&t.alice, &answer).await;
    // Вторую никто не слушал: записи нет, и удалению это не мешает.
    t.answer("Ещё").await;
    let talked = json!({ "body": "Что с входом?", "talk": true });
    let uri = format!("/chats/{}/messages", t.chat);
    t.alice.post(uri, talked).await;
    assert_eq!(t.blobs(), 1);

    archive(&t.alice, t.chat).await;
    let (status, body) = t.alice.delete(format!("/chats/{}", t.chat)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(t.blobs(), 0);
    assert_eq!(voice(&t.alice, &answer).await.0, StatusCode::NOT_FOUND);
}
