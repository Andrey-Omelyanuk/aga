//! Голос: запись, загруженная к будущему сообщению, и её расшифровка — сервисом,
//! который выбрал админ, или локальным.

use super::attachments::upload;
use super::*;
use crate::speech::SpeechService;
use std::sync::Mutex;

/// Запросы к сервису распознавания: ключ и тело формы.
type Heard = Arc<Mutex<Vec<(String, String)>>>;

/// Сервис распознавания речи, который на всё отвечает `code` и `answer`.
async fn speech_service(code: StatusCode, answer: Value) -> (String, Heard) {
    let heard = Heard::default();
    let seen = heard.clone();
    let transcribe = move |headers: HeaderMap, body: axum::body::Bytes| {
        let key = headers.get("authorization").map(|k| k.to_str().unwrap());
        let form = String::from_utf8_lossy(&body).into_owned();
        seen.lock()
            .unwrap()
            .push((key.unwrap_or_default().into(), form));
        let answer = answer.clone();
        async move { (code, axum::Json(answer)) }
    };
    let app = Router::new().route("/v1/audio/transcriptions", post(transcribe));
    (format!("{}/v1", crate::testing::serve(app).await), heard)
}

/// Админ подключил сервис (имя — его адрес) и выбрал его для голоса; возвращает
/// id подключения.
async fn choose_speech(state: &AppState, api_url: &str) -> i64 {
    let admin = admin(state);
    let llm = json!({"name": api_url, "api_url": api_url, "api_key": "speech-key",
        "model_name": "whisper-1"});
    let id = admin.create("/llms", llm).await;
    let choice = json!({ "llm_id": id });
    let (status, body) = admin.post("/settings/llm-speech", choice).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    id
}

/// Локальное распознавание стенда по адресу `url`.
fn local(url: String) -> Option<SpeechService> {
    let model = "whisper-local".into();
    Some(SpeechService {
        url,
        key: None,
        model,
    })
}

async fn transcript(client: &Client, chat: i64, voice: i64) -> (StatusCode, String) {
    let uri = format!("/chats/{chat}/files/{voice}/transcript");
    client.post(uri, json!({})).await
}

/// Имена подключений с `is_speech` в списке, который видит участник.
async fn speech_in_list(state: &AppState) -> Vec<Value> {
    let (_, body) = alice(state).get("/llms").await;
    let all = parse(&body).as_array().unwrap().clone();
    let speech = all.into_iter().filter(|c| c["is_speech"] == true);
    speech.map(|c| c["name"].clone()).collect()
}

#[tokio::test]
async fn voice_is_transcribed_by_connection_chosen_by_admin() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let answer = json!({"text": " Почини вход \n"});
    let (url, heard) = speech_service(StatusCode::OK, answer).await;
    choose_speech(&state, &url).await;
    let voice = upload(&alice, chat, "voice-1.weba", b"opus-bytes").await;

    let (status, body) = transcript(&alice, chat, voice).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body), json!({"text": "Почини вход"}));
    let (key, form) = heard.lock().unwrap()[0].clone();
    assert_eq!(key, "Bearer speech-key");
    assert!(form.contains("whisper-1"), "{form}");
    assert!(form.contains("opus-bytes"), "{form}");
    // Формат сервис узнаёт по расширению, а `.weba` не знает.
    assert!(form.contains("filename=\"voice-1.webm\""), "{form}");
}

#[tokio::test]
async fn voice_goes_with_message_as_audio_after_transcription() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let (url, _) = speech_service(StatusCode::OK, json!({"text": "Почини вход"})).await;
    choose_speech(&state, &url).await;
    let voice = upload(&alice, chat, "voice-1.weba", b"opus-bytes").await;
    transcript(&alice, chat, voice).await;

    let message = json!({"body": "Почини вход", "files": [voice]});
    let uri = format!("/chats/{chat}/messages");
    let (status, body) = alice.post(uri, message).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let file = &parse(&body)["message"]["files"][0];
    assert_eq!(file["name"], "voice-1.weba");
    assert_eq!(file["content_type"], "audio/webm");
}

#[tokio::test]
async fn without_chosen_connection_voice_is_transcribed_locally() {
    let mut state = test_state(true).await;
    let (url, heard) = speech_service(StatusCode::OK, json!({"text": "локально"})).await;
    state.local_speech = local(url);
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let voice = upload(&alice, chat, "voice-1.weba", b"opus").await;

    let (status, body) = transcript(&alice, chat, voice).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body), json!({"text": "локально"}));
    let (key, form) = heard.lock().unwrap()[0].clone();
    assert_eq!(key, "");
    assert!(form.contains("whisper-local"), "{form}");
}

#[tokio::test]
async fn chosen_connection_takes_priority_over_local_transcription() {
    let mut state = test_state(true).await;
    let (url, local_heard) = speech_service(StatusCode::OK, json!({"text": "локально"})).await;
    state.local_speech = local(url);
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let voice = upload(&alice, chat, "voice-1.weba", b"opus").await;

    let (url, _) = speech_service(StatusCode::OK, json!({"text": "подключение"})).await;
    let chosen = choose_speech(&state, &url).await;
    let (_, body) = transcript(&alice, chat, voice).await;
    assert_eq!(parse(&body), json!({"text": "подключение"}));

    // Подключение отказало — причина видна, запись молча локальному не уходит.
    let (url, _) = speech_service(StatusCode::UNAUTHORIZED, json!({})).await;
    let broken = choose_speech(&state, &url).await;
    let (status, _) = transcript(&alice, chat, voice).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(local_heard.lock().unwrap().is_empty());

    // Выбранное удалили — снова локальное, хотя другие подключения есть.
    let admin = admin(&state);
    admin.delete(format!("/llms/{broken}")).await;
    let (_, body) = transcript(&alice, chat, voice).await;
    assert_eq!(parse(&body), json!({"text": "локально"}));
    let (_, body) = admin.get("/llms").await;
    assert_eq!(parse(&body)[0]["id"], chosen);
}

#[tokio::test]
async fn unavailable_local_transcription_says_what_to_do() {
    let mut state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let voice = upload(&alice(&state), chat, "voice-1.weba", b"opus").await;

    // Ни подключения, ни локального.
    let (status, body) = transcript(&alice(&state), chat, voice).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("не настроено"), "{body}");

    // Локальное на стенде есть, но не запущено: порт никто не слушает.
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = free.local_addr().unwrap();
    drop(free);
    state.local_speech = local(format!("http://{addr}/v1"));
    let (status, body) = transcript(&alice(&state), chat, voice).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("make speech-up"), "{body}");
}

#[tokio::test]
async fn failed_transcription_names_reason_and_can_be_repeated() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let voice = upload(&alice, chat, "voice-1.weba", b"opus").await;

    let refusal = json!({"error": "bad key speech-key"});
    let (url, _) = speech_service(StatusCode::UNAUTHORIZED, refusal).await;
    choose_speech(&state, &url).await;
    let (status, body) = transcript(&alice, chat, voice).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(body.contains("распознавания речи"), "{body}");
    assert!(!body.contains("speech-key"), "{body}");

    let (url, _) = speech_service(StatusCode::OK, json!({"text": ""})).await;
    choose_speech(&state, &url).await;
    let (status, body) = transcript(&alice, chat, voice).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("не слышно"), "{body}");

    let (url, _) = speech_service(StatusCode::OK, json!({"text": "Почини"})).await;
    choose_speech(&state, &url).await;
    let (status, body) = transcript(&alice, chat, voice).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn only_own_unsent_voice_can_be_transcribed() {
    let state = test_state(true).await;
    let (_, chat) = project_with_session(&state).await;
    let alice = alice(&state);
    let (url, heard) = speech_service(StatusCode::OK, json!({"text": "Почини"})).await;
    choose_speech(&state, &url).await;
    let voice = upload(&alice, chat, "voice-1.weba", b"opus").await;

    // Не из команды проекта — писать в чат нельзя; админу можно, но запись чужая.
    let carol = participant(&state, "carol");
    let (status, _) = transcript(&carol, chat, voice).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = transcript(&admin(&state), chat, voice).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let message = json!({"body": "Почини", "files": [voice]});
    alice.post(format!("/chats/{chat}/messages"), message).await;
    let (status, _) = transcript(&alice, chat, voice).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(heard.lock().unwrap().is_empty(), "сервису ничего не ушло");
}

#[tokio::test]
async fn only_admin_chooses_and_clears_speech_connection() {
    let state = test_state(true).await;
    let id = choose_speech(&state, "http://speech/v1").await;
    assert_eq!(speech_in_list(&state).await, ["http://speech/v1"]);

    let none = json!({ "llm_id": null });
    let (status, _) = alice(&state)
        .post("/settings/llm-speech", none.clone())
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Несуществующее подключение прежнего выбора не снимает.
    let admin = admin(&state);
    let unknown = json!({ "llm_id": 9999 });
    let (status, _) = admin.post("/settings/llm-speech", unknown).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(speech_in_list(&state).await, ["http://speech/v1"]);

    let (status, _) = admin.post("/settings/llm-speech", none.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(speech_in_list(&state).await.is_empty());

    // Удалили выбранное — выбора больше нет.
    let again = json!({ "llm_id": id });
    admin.post("/settings/llm-speech", again).await;
    admin.delete(format!("/llms/{id}")).await;
    assert!(state.platform.speech_llm().await.unwrap().is_none());
}
