//! Общие помощники тестов. Убирать за собой не нужно: файлы лежат во
//! временном каталоге теста, а мок-серверы живут в его рантайме Tokio.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use crate::chat::{Chat, ChatStore, Message, NewMessage};
use crate::platform::{Actor, AgentSpec, LlmConnectionSpec, PlatformStore};

thread_local! {
    static DIR: tempfile::TempDir = tempfile::Builder::new()
        .prefix("aga-test-")
        .tempdir()
        .unwrap();
}

/// Автор правок, когда тесту всё равно, кто он.
pub const ALICE: Actor = Actor {
    id: 1,
    name: "alice",
};

/// Агент пользователя `user_id`: включён, без своего подключения к LLM.
pub fn agent_spec(user_id: i64) -> AgentSpec {
    AgentSpec {
        user_id,
        description: format!("Правила агента {user_id}"),
        max_iterations: 3,
        llm_id: None,
        skills: vec![],
        mcp: vec![],
        enabled: true,
    }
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

/// Путь к новой пустой БД. Таблицы в ней уже есть — копия одной на процесс:
/// создавать их заново в каждом тесте дольше, чем идёт сам тест.
pub fn temp_db() -> String {
    static EMPTY: OnceLock<Vec<u8>> = OnceLock::new();
    let path = temp_path("db");
    std::fs::write(&path, EMPTY.get_or_init(empty_db)).unwrap();
    path.to_string_lossy().into_owned()
}

/// Файл БД со схемой и без данных. Свой поток — потому что тест уже может идти в
/// рантайме Tokio, а ждать внутри него нельзя.
fn empty_db() -> Vec<u8> {
    let path = temp_path("empty-db");
    let file = path.clone();
    let create = move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let pool = crate::db::open(file.to_str().unwrap()).await.unwrap();
            // Закрытие переносит WAL в сам файл.
            pool.close().await;
        });
    };
    std::thread::spawn(create).join().unwrap();
    std::fs::read(path).unwrap()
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
    chat.insert_user(name, "human", false, None).await.unwrap()
}

/// Сообщение `body` от `author` в чат `chat_id`.
pub async fn say(chat: &ChatStore, chat_id: i64, author: i64, body: &str) -> Message {
    chat.send_message(chat_id, author, body)
        .await
        .unwrap()
        .unwrap()
}

/// Сообщение `body`, которое агент пользователя `author` пишет от его имени.
pub async fn agent_says(chat: &ChatStore, chat_id: i64, author: i64, body: &str) -> Message {
    let message = NewMessage {
        by_agent: true,
        ..body.into()
    };
    let sent = chat.send_message(chat_id, author, message).await;
    sent.unwrap().unwrap()
}

/// Шаг работы агента пользователя `author`: вызов `shell` и его вывод.
pub async fn agent_step(
    chat: &ChatStore,
    chat_id: i64,
    author: i64,
    arguments: Value,
    output: &str,
) -> Message {
    let station = arguments["station"].as_str();
    let command = arguments["command"].as_str().unwrap();
    let step = NewMessage {
        body: &station.map_or(command.into(), |ws| format!("{ws}$ {command}")),
        hidden: output,
        by_agent: true,
        tool_call: Some(&json!({"name": "shell", "arguments": arguments}).to_string()),
        ..Default::default()
    };
    let sent = chat.send_message(chat_id, author, step).await;
    sent.unwrap().unwrap()
}

/// Нить от сообщения с заголовком `title` и первым сообщением `body`.
pub async fn start_thread(
    chat: &ChatStore,
    message: i64,
    author: i64,
    title: &str,
    body: &str,
) -> (Chat, Message) {
    let first = NewMessage {
        title: Some(title),
        ..body.into()
    };
    let started = chat.start_thread(message, author, first).await;
    started.unwrap().unwrap()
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
