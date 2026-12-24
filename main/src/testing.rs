//! Общие помощники тестов. Убирать за собой не нужно: файлы лежат во
//! временном каталоге теста, а мок-серверы живут в его рантайме Tokio.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::chat::{ChatStore, Message};
use crate::platform::{LlmConnectionSpec, PlatformStore};

thread_local! {
    static DIR: tempfile::TempDir = tempfile::Builder::new()
        .prefix("aga-test-")
        .tempdir()
        .unwrap();
}

/// Временный каталог текущего теста — вместо `std::env::temp_dir()`. Тест
/// выполняется в своём потоке, и каталог удаляется вместе с ним, даже если
/// тест упал.
pub fn temp_dir() -> PathBuf {
    DIR.with(|dir| dir.path().to_path_buf())
}

/// Новый путь во временном каталоге теста.
pub fn temp_path(name: &str) -> PathBuf {
    temp_dir().join(format!("{name}-{}", uuid::Uuid::new_v4()))
}

/// Путь к новой пустой БД.
pub fn temp_db() -> String {
    temp_path("db").to_string_lossy().into_owned()
}

/// Сервер на случайном порту этой машины; возвращает `http://адрес`.
pub async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// Записанные тела запросов к моку.
pub type Bodies = Arc<Mutex<Vec<Value>>>;

/// Мок LLM: на каждый запрос отвечает сообщением `reply(тело запроса)`.
pub async fn mock_llm_with<F, Fut>(reply: F) -> (String, Bodies)
where
    F: Fn(Value) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = Value> + Send,
{
    let bodies = Bodies::default();
    let seen = bodies.clone();
    let answer = move |axum::Json(body): axum::Json<Value>| {
        seen.lock().unwrap().push(body.clone());
        let message = reply(body);
        async move { axum::Json(json!({"choices": [{"message": message.await}]})) }
    };
    let app = axum::Router::new().route("/v1/chat/completions", axum::routing::post(answer));
    (format!("{}/v1", serve(app).await), bodies)
}

/// Мок LLM с ответами по очереди (после исчерпания — последний). JSON-объект,
/// в том числе строкой, — сообщение ассистента целиком (с tool_calls), иначе —
/// ответ текстом.
pub async fn mock_llm(answers: Vec<impl Into<Value>>) -> (String, Bodies) {
    let answers: Vec<Value> = answers.into_iter().map(|a| message(a.into())).collect();
    let next = Arc::new(Mutex::new(0));
    mock_llm_with(move |_| {
        let mut next = next.lock().unwrap();
        let answer = answers[(*next).min(answers.len() - 1)].clone();
        *next += 1;
        async move { answer }
    })
    .await
}

fn message(answer: Value) -> Value {
    match answer {
        Value::String(text) => serde_json::from_str(&text)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({"role": "assistant", "content": text})),
        message => message,
    }
}

/// Хранилище чата в новой БД.
pub async fn chat_store() -> ChatStore {
    ChatStore::new(&temp_db()).await.unwrap()
}

/// Подключение к LLM по адресу `api_url`: без ключа, с инструментами.
pub fn llm_spec(name: &str, api_url: impl Into<String>) -> LlmConnectionSpec {
    LlmConnectionSpec {
        name: name.into(),
        api_url: api_url.into(),
        api_key: None,
        model_name: "m".into(),
        native_tools: true,
        max_tokens: None,
        temperature: None,
    }
}

/// Сделать LLM по адресу `api_url` дефолтной.
pub async fn use_llm(platform: &PlatformStore, name: &str, api_url: String) {
    let spec = llm_spec(name, api_url);
    let id = platform.create_llm_connection(&spec).await.unwrap();
    platform.set_default_llm(id).await.unwrap();
}

/// Завести человека; возвращает его id.
pub async fn human(chat: &ChatStore, name: &str) -> i64 {
    chat.insert_user(name, "human", false, None, None)
        .await
        .unwrap()
}

/// Сообщение `body` от `author` в чат `chat_id`.
pub async fn say(chat: &ChatStore, chat_id: i64, author: i64, body: &str) -> Message {
    chat.send_message(chat_id, author, body, "", None, None)
        .await
        .unwrap()
        .unwrap()
}

#[test]
fn temp_dir_is_removed_with_its_thread_even_after_panic() {
    let (tx, rx) = std::sync::mpsc::channel();
    let test = std::thread::spawn(move || {
        let dir = temp_dir();
        std::fs::write(dir.join("file"), "x").unwrap();
        tx.send(dir).unwrap();
        // Без вывода паники в лог тестов.
        std::panic::resume_unwind(Box::new("тест упал"));
    });
    assert!(test.join().is_err());
    assert!(!rx.recv().unwrap().exists());
}
