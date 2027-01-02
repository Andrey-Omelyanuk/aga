//! Общие помощники тестов. Убирать за собой не нужно: файлы лежат во
//! временном каталоге теста, а мок-серверы живут в его рантайме Tokio.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use crate::chat::{Chat, ChatStore, Message, NewMessage};
use crate::platform::{Actor, AgentSpec, LlmConnectionSpec, PlatformStore, Request};

/// Манифесты шаблона чарта (`infra/chart/templates/<name>`), какими их получит
/// кластер при установке в namespace `aga`.
pub fn chart(name: &str) -> String {
    let only = format!("templates/{name}");
    chart_with(&[
        "--set=domain=aga.test,apps.url=https://apps.test",
        "--show-only",
        &only,
    ])
    .unwrap()
}

/// Образы, которые подставляет `make install`.
pub const IMAGES: &str = "--set=images.core=core:1,images.front=front:1,images.workstation=ws:1";

/// `helm template` чарта с аргументами `args`: манифесты или причина отказа.
pub fn chart_with(args: &[&str]) -> Result<String, String> {
    helm_template(&[&[IMAGES], args].concat())
}

/// То же, но без образов.
pub fn helm_template(args: &[&str]) -> Result<String, String> {
    let helm = std::process::Command::new("helm")
        .args(["template", "aga", "../infra/chart", "--namespace", "aga"])
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("нужен helm");
    if helm.status.success() {
        return Ok(String::from_utf8(helm.stdout).unwrap());
    }
    Err(String::from_utf8_lossy(&helm.stderr).into_owned())
}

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

/// БД прежней версии, где были суперадмин кластера (`root-bot`) и админы команд
/// (`ops`), — путь к файлу. Команда `team`: alice, bob и ops; её проект — `app`, её
/// станция — ws-4, созданная суперадмином. В проекте кластера чат `boss` и план.
pub async fn former_aga() -> String {
    let db = temp_db();
    let (platform, chat) = (
        PlatformStore::new(&db).await.unwrap(),
        ChatStore::new(&db).await.unwrap(),
    );
    let boss = chat.insert_user("boss", "human", true, None).await.unwrap();
    let (alice, bob) = (human(&chat, "alice").await, human(&chat, "bob").await);
    let (root, ops) = (
        chat.create_bot("root-bot").await.unwrap(),
        chat.create_bot("ops").await.unwrap(),
    );
    let team = platform.create_team("team", ALICE).await.unwrap();
    for user in [alice, bob, ops] {
        let added = platform.add_team_member(team, user, "member", ALICE);
        added.await.unwrap();
    }
    platform.create_project("app", team).await.unwrap();
    let superadmin = platform.create_agent(&agent_spec(root)).await.unwrap();
    let team_admin = platform.create_agent(&agent_spec(ops)).await.unwrap();
    // Чего новая версия уже не пишет: отметка админа команды, имя проекта и его git.
    sqlx::raw_sql(&format!(
        "ALTER TABLE agents ADD COLUMN is_admin INTEGER NOT NULL DEFAULT 0; \
         UPDATE agents SET is_admin = 1 WHERE id = {team_admin}; \
         INSERT INTO superadmin (id, agent_id) VALUES (1, {superadmin}); \
         INSERT INTO projects (name, has_git) VALUES ('cluster', 1); \
         INSERT INTO cluster_project (id, project_id) \
             SELECT 1, id FROM projects WHERE name = 'cluster'; \
         INSERT INTO workstations (id, name, state, description) \
             VALUES (4, 'video', 'ready', 'ffmpeg'); \
         INSERT INTO station_teams (workstation_id, team_id) VALUES (4, {team}); \
         INSERT INTO station_pods (workstation_id, pod) VALUES (4, 'ws-4-0');"
    ))
    .execute(chat.pool())
    .await
    .unwrap();
    chat.grant_folder(4, bob, "/work/video").await.unwrap();
    let cluster = platform.settings_project().await.unwrap().unwrap();
    let session = chat.open_session(cluster, None, boss).await.unwrap();
    let asked = say(&chat, session.id, boss, "что с подами?").await;
    let request = Request {
        asked_by_name: "boss".into(),
        asked_at: asked.created_at,
        chat_id: session.id,
        message_id: asked.id,
    };
    let agent = Actor {
        id: root,
        name: "root-bot",
    };
    let items = ["расписание".to_string()];
    let plan = platform.create_plan(cluster, "Копии", &items, agent, &request);
    plan.await.unwrap();
    db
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

/// Мок LLM: на каждый запрос отвечает сообщением `reply(тело запроса)`. Поле
/// `finish_reason` в нём — почему модель остановилась.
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
        async move {
            let mut message = message.await;
            let finish = message
                .as_object_mut()
                .and_then(|m| m.remove("finish_reason"));
            axum::Json(json!({"choices": [{"message": message, "finish_reason": finish}]}))
        }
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
