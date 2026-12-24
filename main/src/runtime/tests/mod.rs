use std::sync::atomic::{AtomicUsize, Ordering};

use super::job::truncate_output;
use super::*;
use crate::platform::{Actor, AgentSpec, CapabilityKind};

mod apps;
mod stations;

/// Актор правок команды в тестах (имя для истории не важно).
fn by(id: i64) -> Actor<'static> {
    Actor { id, name: "test" }
}

async fn temp_stores() -> (PlatformStore, ChatStore, std::path::PathBuf) {
    let file =
        crate::testing::temp_dir().join(format!("aga_runtime_test_{}.db", uuid::Uuid::new_v4()));
    let path = file.to_string_lossy().into_owned();
    let platform = PlatformStore::new(&path).await.unwrap();
    let chat = ChatStore::new(&path).await.unwrap();
    (platform, chat, file)
}

/// Трассировка той же БД (своя у каждого рантайма, как в `agent_main`).
async fn trace_on(file: &std::path::Path) -> TraceStore {
    TraceStore::new(&file.to_string_lossy()).await.unwrap()
}

async fn cleanup(file: &std::path::PathBuf) {
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(format!("{}-wal", file.display()));
    let _ = std::fs::remove_file(format!("{}-shm", file.display()));
}

/// Кластер с kubectl-заглушкой: каждый вызов пишется строкой в
/// `kubectl.log` рядом с ней, ответ — успех (станция «перезапускается»
/// сразу). Так видно, что рантайм делает на станции.
fn cluster() -> Cluster {
    let dir = crate::testing::temp_dir().join(format!("aga_rt_kubectl_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("kubectl");
    std::fs::write(
        &fake,
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$(dirname \"$0\")/kubectl.log\"\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    Cluster {
        kubectl: fake.to_string_lossy().into_owned(),
        namespace: "default".into(),
    }
}

/// Зона публикаций стенда без внешнего домена.
fn zone() -> crate::apps::Zone {
    crate::apps::Zone::parse("http://app.localhost").unwrap()
}

/// Мок LLM с последовательностью ответов: каждый запрос получает следующий
/// (после исчерпания — последний).
async fn mock_llm_seq(answers: Vec<&'static str>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let idx = Arc::new(AtomicUsize::new(0));
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move || {
            let answers = answers.clone();
            let idx = Arc::clone(&idx);
            async move {
                let i = idx.fetch_add(1, Ordering::SeqCst).min(answers.len() - 1);
                // JSON-объект — сообщение ассистента целиком (с tool_calls),
                // иначе — ответ текстом.
                let message = serde_json::from_str::<serde_json::Value>(answers[i])
                    .ok()
                    .filter(|v| v.is_object())
                    .unwrap_or_else(
                        || serde_json::json!({"role": "assistant", "content": answers[i]}),
                    );
                axum::Json(serde_json::json!({ "choices": [{ "message": message }] }))
            }
        }),
    );
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/v1"), handle)
}

/// Нативный вызов `ask_human` (режим LLM-подключения по умолчанию).
const ASK_PORT: &str = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"q1","type":"function","function":{"name":"ask_human","arguments":"{\"question\":\"Какой порт открыть?\"}"}}]}"#;
const ASK_PORT_SHORT: &str = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"q1","type":"function","function":{"name":"ask_human","arguments":"{\"question\":\"Порт?\"}"}}]}"#;

/// Агент пользователя `user_id` (включён, без своего подключения к LLM).
fn spec(user_id: i64) -> AgentSpec {
    AgentSpec {
        user_id,
        description: format!("Правила агента {user_id}"),
        tools: vec!["git".to_string()],
        max_iterations: 3,
        llm_id: None,
        skills: vec![],
        mcp: vec![],
        enabled: true,
    }
}

/// Фикстура: агент alice, команда проекта (alice — админ, bob — участник),
/// сессия-чат проекта. Возвращает (рантайм, id alice, id чата).
async fn fixture(
    answer: &'static str,
) -> (
    AgentRuntime,
    i64,
    i64,
    PlatformStore,
    ChatStore,
    std::path::PathBuf,
    tokio::task::JoinHandle<()>,
) {
    fixture_seq(vec![answer]).await
}

/// То же, но LLM отвечает по последовательности (многошаговые прогоны).
async fn fixture_seq(
    answers: Vec<&'static str>,
) -> (
    AgentRuntime,
    i64,
    i64,
    PlatformStore,
    ChatStore,
    std::path::PathBuf,
    tokio::task::JoinHandle<()>,
) {
    let (platform, chat, file) = temp_stores().await;
    let (api_url, llm_server) = mock_llm_seq(answers).await;
    let conn = platform
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "mock".into(),
            api_url,
            api_key: None,
            model_name: "m".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    platform.set_default_llm(conn).await.unwrap();
    let listener_user = chat
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let other = chat
        .insert_user("bob", "human", false, None, None)
        .await
        .unwrap();
    platform.create_agent(&spec(listener_user)).await.unwrap();
    let team = platform.create_team("rt", by(listener_user)).await.unwrap();
    platform
        .add_team_member(team, other, "member", by(1))
        .await
        .unwrap();
    let project = platform.create_project("rt", team).await.unwrap();
    let session = chat
        .open_session(project, Some("сессия"), listener_user)
        .await
        .unwrap();
    let runtime = AgentRuntime::new(
        LlmClient::new(),
        platform.clone(),
        trace_on(&file).await,
        chat.clone(),
        cluster(),
        CentrifugeClient::disabled(),
        zone(),
    );
    (
        runtime,
        listener_user,
        session.id,
        platform,
        chat,
        file,
        llm_server,
    )
}

async fn user_id(chat: &ChatStore, name: &str) -> i64 {
    chat.find_user_by_name(name).await.unwrap().unwrap().id
}

/// Сообщение `body` от `author` в чат `chat_id`.
async fn say(chat: &ChatStore, chat_id: i64, author: i64, body: &str) -> crate::chat::Message {
    chat.send_message(chat_id, author, body, "", None, None)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn mention_of_bound_user_triggers_agent_answering_as_that_user() {
    let (runtime, alice, chat_id, _platform, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let msg = chat
        .send_message(chat_id, bob, "@alice что за проект?", "", None, None)
        .await
        .unwrap()
        .unwrap();
    assert!(runtime.handle_message(msg.id).await);
    let messages = chat.list_messages(chat_id).await.unwrap();
    let reply = messages.last().unwrap();
    assert_ne!(reply.id, msg.id);
    // Ответ — от имени обслуживаемого пользователя.
    assert_eq!(reply.author_id, alice);
    assert_eq!(reply.body, "Готово");
    assert_eq!(reply.origin, "agent");
    // К ответу приложен артефакт, трасса задачи — в общей БД ядра.
    let artifacts = chat.list_artifacts(reply.id).await.unwrap();
    assert_eq!(artifacts.len(), 1);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn own_reply_of_bound_user_does_not_trigger_again() {
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("@alice Готово").await;
    let bob = user_id(&chat, "bob").await;
    let msg = chat
        .send_message(chat_id, bob, "@alice вопрос", "", None, None)
        .await
        .unwrap()
        .unwrap();
    assert!(runtime.handle_message(msg.id).await);
    let after_first = chat.list_messages(chat_id).await.unwrap().len();
    // Собственный ответ (даже с @alice внутри) своего агента не вызывает.
    let reply = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
    assert!(!runtime.handle_message(reply.id).await);
    assert_eq!(
        chat.list_messages(chat_id).await.unwrap().len(),
        after_first
    );
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn message_without_mention_does_not_trigger() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    // Ни чужое сообщение без @alice, ни сообщение самой alice агента не вызывают.
    for (author, body) in [
        (bob, "Привет всем"),
        (alice, "Я тут"),
        (alice, "@alice себе"),
    ] {
        let msg = say(&chat, chat_id, author, body).await;
        assert!(!runtime.handle_message(msg.id).await, "{body}");
    }
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 3);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn mention_of_unknown_or_unserved_user_does_not_trigger() {
    // Упоминание имени агента (а не пользователя) или пользователя без
    // агента никого не вызывает.
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let ivan = chat
        .insert_user("ivan", "human", false, None, None)
        .await
        .unwrap();
    let msg = say(&chat, chat_id, ivan, "@dev @Agent.dev @bob помогите").await;
    assert!(!runtime.handle_message(msg.id).await);
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 1);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ask_human_posts_question_text_to_chat_and_waits() {
    let (runtime, _alice, chat_id, _platform, chat, file, llm) = fixture_seq(vec![ASK_PORT]).await;
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice подними API").await;
    assert!(runtime.handle_message(msg.id).await);
    let messages = chat.list_messages(chat_id).await.unwrap();
    let q = messages.last().unwrap();
    // В чат уходит сам вопрос, а не служебная строка с Request ID.
    assert_eq!(q.body, "Какой порт открыть?");
    assert_eq!(q.origin, "agent");
    assert!(!q.body.contains("Request ID"));
    // Запрос привязан к сообщению вопроса; задача ждёт ответа, а не «running».
    let req = runtime
        .trace_store
        .pending_for_question_message(q.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(req.agent_name, "alice");
    assert_eq!(req.chat_id, chat_id);
    let t = runtime
        .trace_store
        .get_trace(&req.task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(t.status, "waiting_human");
    // Прогон закончился — агент больше не «работает».
    assert!(runtime
        .trace_store
        .active_agent_runs()
        .await
        .unwrap()
        .is_empty());
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn answer_to_question_resumes_agent_from_any_participant() {
    let (runtime, alice, chat_id, _platform, chat, file, llm) =
        fixture_seq(vec![ASK_PORT, "Порт 8080"]).await;
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice подними API").await;
    assert!(runtime.handle_message(msg.id).await);
    let q = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
    let req = runtime
        .trace_store
        .pending_for_question_message(q.id)
        .await
        .unwrap()
        .unwrap();
    // Отвечает несвязанный участник — «ответом на сообщение-вопрос».
    let ivan = chat
        .insert_user("ivan", "human", false, None, None)
        .await
        .unwrap();
    let answer = chat
        .send_message(chat_id, ivan, "8080", "", Some(q.id), None)
        .await
        .unwrap()
        .unwrap();
    assert!(runtime.handle_message(answer.id).await);
    // Вопрос закрыт, ответ сохранён.
    assert!(runtime
        .trace_store
        .pending_for_question_message(q.id)
        .await
        .unwrap()
        .is_none());
    let t = runtime
        .trace_store
        .get_trace(&req.task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(t.status, "answered");
    // Продолжение: финальный ответ агента — от имени связанного пользователя.
    let messages = chat.list_messages(chat_id).await.unwrap();
    let last = messages.last().unwrap();
    assert_eq!(last.body, "Порт 8080");
    assert_eq!(last.origin, "agent");
    assert_eq!(last.author_id, alice);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn thread_started_from_question_is_not_an_answer() {
    let (runtime, alice, chat_id, _platform, chat, file, llm) =
        fixture_seq(vec![ASK_PORT_SHORT]).await;
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice задача").await;
    let _ = alice;
    assert!(runtime.handle_message(msg.id).await);
    let q = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
    let ivan = chat
        .insert_user("ivan", "human", false, None, None)
        .await
        .unwrap();
    // Нить от вопроса: её первое сообщение несёт parent_id на вопрос, но
    // живёт в другом чате — ответом это не считается.
    let (_thread, first) = chat
        .start_thread(
            chat_id,
            q.id,
            "Обсудим порты",
            "а какие варианты?",
            "",
            ivan,
        )
        .await
        .unwrap()
        .unwrap();
    assert!(!runtime.handle_message(first.id).await);
    assert!(runtime
        .trace_store
        .pending_for_question_message(q.id)
        .await
        .unwrap()
        .is_some());
    llm.abort();
    cleanup(&file).await;
}

#[test]
fn long_command_output_is_truncated_short_is_kept() {
    assert_eq!(truncate_output("короткий вывод"), "короткий вывод");
    let long = "x".repeat(5000);
    let t = truncate_output(&long);
    assert!(t.chars().count() < long.chars().count());
    assert!(t.contains("вывод обрезан"));
    assert!(t.starts_with('x') && t.ends_with('x'));
}

#[tokio::test]
async fn listen_channels_cover_each_bound_user_once() {
    let (platform, chat, file) = temp_stores().await;
    let u1 = chat
        .insert_user("a", "human", false, None, None)
        .await
        .unwrap();
    let u2 = chat
        .insert_user("b", "human", false, None, None)
        .await
        .unwrap();
    platform.create_agent(&spec(u1)).await.unwrap();
    platform
        .create_agent(&AgentSpec {
            enabled: false, // выключенный тоже держит подписку
            ..spec(u2)
        })
        .await
        .unwrap();
    let runtime = AgentRuntime::new(
        LlmClient::new(),
        platform,
        trace_on(&file).await,
        chat,
        cluster(),
        CentrifugeClient::disabled(),
        zone(),
    );
    // Упоминание может прийти из любого чата и нити — слушаем общий канал.
    let channels = runtime.listen_channels().await.unwrap();
    assert_eq!(channels, vec!["common".to_string()]);
    let _ = (u1, u2);
    cleanup(&file).await;
}

#[tokio::test]
async fn without_served_users_there_is_nothing_to_listen() {
    let (platform, chat, file) = temp_stores().await;
    let runtime = AgentRuntime::new(
        LlmClient::new(),
        platform,
        trace_on(&file).await,
        chat,
        cluster(),
        CentrifugeClient::disabled(),
        zone(),
    );
    assert!(runtime.listen_channels().await.unwrap().is_empty());
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_steps_do_not_trigger() {
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let call = serde_json::json!({"name": "shell", "arguments": {"command": "echo @alice"}});
    let step = chat
        .send_step(
            chat_id,
            bob,
            "echo @alice",
            "@alice",
            &call.to_string(),
            "agent",
        )
        .await
        .unwrap()
        .unwrap();
    assert!(!runtime.handle_message(step.id).await);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn thread_started_by_served_user_triggers_on_every_message() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Понял").await;
    let bob = user_id(&chat, "bob").await;
    let source = say(&chat, chat_id, bob, "Нужен отчёт").await;
    // Нить начала alice (как её агент инструментом start_thread).
    let (thread, first) = chat
        .start_thread(
            chat_id,
            source.id,
            "Отчёт",
            "@bob за какой период?",
            "",
            alice,
        )
        .await
        .unwrap()
        .unwrap();
    // Первое сообщение — её собственное: не вызывает.
    assert!(!runtime.handle_message(first.id).await);
    // Любое чужое сообщение в нити — без упоминания — вызывает её агента.
    let reply = say(&chat, thread.id, bob, "за сентябрь").await;
    assert!(runtime.handle_message(reply.id).await);
    let last = chat.list_messages(thread.id).await.unwrap().pop().unwrap();
    assert_eq!((last.author_id, last.body.as_str()), (alice, "Понял"));
    // В нити, начатой не ею, без упоминания — тишина.
    let (other, _) = chat
        .start_thread(chat_id, source.id, "Другое", "просто мысль", "", bob)
        .await
        .unwrap()
        .unwrap();
    let msg = say(&chat, other.id, bob, "ещё мысль").await;
    assert!(!runtime.handle_message(msg.id).await);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_reply_mentioning_other_served_user_triggers_their_agent() {
    // Агенты общаются как обычные участники: ответ одного с @другим
    // вызывает другого; одно сообщение может вызвать нескольких.
    let (runtime, users, chat_id, chat, file, llm, _max) =
        parallel_fixture(&[("dev", "alice"), ("docs", "bob")]).await;
    let (alice, bob) = (users["alice"], users["bob"]);
    let carol = chat
        .insert_user("carol", "human", false, None, None)
        .await
        .unwrap();
    let both = say(&chat, chat_id, carol, "@alice @bob оба сюда").await;
    assert!(runtime.handle_message(both.id).await);
    let authors: Vec<i64> = chat
        .list_messages(chat_id)
        .await
        .unwrap()
        .iter()
        .skip(1)
        .map(|m| m.author_id)
        .collect();
    assert_eq!(authors.len(), 2);
    assert!(authors.contains(&alice) && authors.contains(&bob));
    // Реплика alice (как её агента) с @bob вызывает агента bob.
    let from_alice = chat
        .send_message_with_origin(chat_id, alice, "@bob закоммить", "", None, None, "agent")
        .await
        .unwrap()
        .unwrap();
    assert!(runtime.handle_message(from_alice.id).await);
    let last = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
    assert_eq!(last.author_id, bob);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_starts_thread_and_replies_there_trigger_it() {
    let start = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"t1","type":"function","function":{"name":"start_thread","arguments":"{\"title\":\"Коммит\",\"message\":\"@bob закоммить src\"}"}}]}"#;
    let (runtime, alice, chat_id, _trace, chat, file, llm) =
        fixture_seq(vec![start, "Попросил bob в нити", "Спасибо"]).await;
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice закончи задачу").await;
    assert!(runtime.handle_message(msg.id).await);
    // Нить начата от сообщения-триггера, от имени alice, первым сообщением — просьба.
    let thread = chat
        .list_threads(chat_id)
        .await
        .unwrap()
        .pop()
        .expect("нить не начата");
    assert_eq!(
        (thread.start_message_id, thread.created_by_id),
        (Some(msg.id), alice)
    );
    let first = chat.list_messages(thread.id).await.unwrap().remove(0);
    assert_eq!(first.title.as_deref(), Some("Коммит"));
    assert_eq!(first.body, "@bob закоммить src");
    // Ответ bob в нити снова вызывает агента alice — уже в нити.
    let done = say(&chat, thread.id, bob, "готово").await;
    assert!(runtime.handle_message(done.id).await);
    let last = chat.list_messages(thread.id).await.unwrap().pop().unwrap();
    assert_eq!((last.author_id, last.body.as_str()), (alice, "Спасибо"));
    llm.abort();
    cleanup(&file).await;
}

#[test]
fn sse_frames_split_on_blank_lines() {
    let mut buffer = b"data: {\"a\":1}\n\ndata: {\"b\"".to_vec();
    let pos = find_frame_end(&buffer).unwrap();
    assert_eq!(pos, 13);
    buffer.drain(..pos + 2);
    assert_eq!(String::from_utf8_lossy(&buffer), "data: {\"b\"");
    assert_eq!(find_frame_end(&buffer), None);
}

// === Конфиг агента (перенесено из отменённого реактивного пути): имена
// тестов переформулированы — триггера «упомянутый агент» больше нет,
// конфиг резолвится для привязанного агента. ===

#[tokio::test]
async fn bound_agent_resolves_own_rules_and_llm() {
    let (store, _chat, file) = temp_stores().await;
    let conn_a = store
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "conn-a".into(),
            api_url: "http://a/v1".into(),
            api_key: Some("key-a".into()),
            model_name: "qwen3:0.6b".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    let conn_b = store
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "conn-b".into(),
            api_url: "http://b/v1".into(),
            api_key: None,
            model_name: "qwen3:1b".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    let dev_id = store
        .create_agent(&AgentSpec {
            description: "Правила разработчика".to_string(),
            tools: vec!["git".to_string(), "make".to_string()],
            max_iterations: 4,
            llm_id: Some(conn_a),
            ..spec(1)
        })
        .await
        .unwrap();
    let deploy_id = store
        .create_agent(&AgentSpec {
            description: "Правила деплоера".to_string(),
            tools: vec!["docker".to_string()],
            max_iterations: 4,
            llm_id: Some(conn_b),
            ..spec(2)
        })
        .await
        .unwrap();

    // Агент получает свои правила, инструменты и LLM своего подключения
    // (url, ключ и модель).
    let dev = store.get_agent(dev_id).await.unwrap().unwrap();
    let dev = resolve_agent(&store, &dev).await.unwrap();
    assert_eq!(dev.prompt, "Правила разработчика");
    assert_eq!(dev.tools, vec!["git".to_string(), "make".to_string()]);
    assert_eq!(dev.max_iterations, 4);
    assert_eq!(dev.llm.api_url.as_deref(), Some("http://a/v1"));
    assert_eq!(dev.llm.api_key.as_deref(), Some("key-a"));
    assert_eq!(dev.llm.model.as_deref(), Some("qwen3:0.6b"));

    let deploy = store.get_agent(deploy_id).await.unwrap().unwrap();
    let deploy = resolve_agent(&store, &deploy).await.unwrap();
    assert_eq!(deploy.prompt, "Правила деплоера");
    assert_eq!(deploy.tools, vec!["docker".to_string()]);
    assert_eq!(deploy.llm.api_url.as_deref(), Some("http://b/v1"));
    assert!(deploy.llm.api_key.is_none());
    assert_eq!(deploy.llm.model.as_deref(), Some("qwen3:1b"));

    cleanup(&file).await;
}

#[tokio::test]
async fn agent_without_connection_and_default_has_no_llm() {
    let (store, _chat, file) = temp_stores().await;
    let id = store.create_agent(&spec(1)).await.unwrap();
    let agent = store.get_agent(id).await.unwrap().unwrap();
    let config = resolve_agent(&store, &agent).await.unwrap();
    assert!(config.llm.api_url.is_none());
    assert!(config.llm.api_key.is_none());
    assert!(config.llm.model.is_none());
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_without_connection_uses_default_llm() {
    let (store, _chat, file) = temp_stores().await;
    let default = store
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "default".into(),
            api_url: "http://default/v1".into(),
            api_key: Some("default-key".into()),
            model_name: "qwen3:0.6b".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    store.set_default_llm(default).await.unwrap();
    let id = store.create_agent(&spec(1)).await.unwrap();
    let agent = store.get_agent(id).await.unwrap().unwrap();
    let config = resolve_agent(&store, &agent).await.unwrap();
    assert_eq!(config.llm.api_url.as_deref(), Some("http://default/v1"));
    assert_eq!(config.llm.api_key.as_deref(), Some("default-key"));
    assert_eq!(config.llm.model.as_deref(), Some("qwen3:0.6b"));
    cleanup(&file).await;
}

#[tokio::test]
async fn bound_agent_applies_skills_and_tools() {
    let (store, _chat, file) = temp_stores().await;
    let skill = store
        .create_capability(CapabilityKind::Skill, "review", "Формат диффов", 1, "alice")
        .await
        .unwrap();
    store
        .update_capability_content(skill, "Прогон тестов и правки", 1, "alice")
        .await
        .unwrap();

    let id = store
        .create_agent(&AgentSpec {
            description: "Бэкенд".to_string(),
            tools: vec!["git".to_string(), "make".to_string()],
            skills: vec!["review".to_string()],
            ..spec(1)
        })
        .await
        .unwrap();
    let agent = store.get_agent(id).await.unwrap().unwrap();
    let config = resolve_agent(&store, &agent).await.unwrap();
    assert!(config.prompt.contains("Бэкенд"));
    assert!(config.prompt.contains("Прогон тестов и правки"));
    assert!(config.prompt.contains("review"));
    assert!(!config.prompt.contains("Формат диффов"));
    assert_eq!(config.tools, vec!["git".to_string(), "make".to_string()]);
    cleanup(&file).await;
}

// === Агент наследует права пользователя; выключатель ===

#[tokio::test]
async fn agent_does_not_answer_where_its_user_cannot_write() {
    let (runtime, _alice, _chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let carol = chat
        .insert_user("carol", "human", false, None, None)
        .await
        .unwrap();
    // Проект чужой команды (alice в ней нет): сессия carol.
    let other = platform.create_team("other", by(carol)).await.unwrap();
    let project = platform.create_project("other", other).await.unwrap();
    let session = chat
        .open_session(project, Some("чужая"), carol)
        .await
        .unwrap();
    let msg = say(&chat, session.id, carol, "@alice глянь").await;
    assert!(!runtime.handle_message(msg.id).await);
    assert_eq!(chat.list_messages(session.id).await.unwrap().len(), 1);
    // Общий чат, где alice не участник, — тоже нет.
    let general = chat.create_chat(None, Some("общий"), carol).await.unwrap();
    let msg = say(&chat, general.id, carol, "@alice глянь").await;
    assert!(!runtime.handle_message(msg.id).await);
    assert_eq!(chat.list_messages(general.id).await.unwrap().len(), 1);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_answers_in_general_chat_where_its_user_can_write() {
    let (runtime, alice, _chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let general = chat.create_chat(None, Some("общий"), bob).await.unwrap();
    chat.add_participant(general.id, alice).await.unwrap();
    let msg = say(&chat, general.id, bob, "@alice как дела?").await;
    assert!(runtime.handle_message(msg.id).await);
    let last = chat.list_messages(general.id).await.unwrap().pop().unwrap();
    assert_eq!(last.author_id, alice);
    assert_eq!(last.body, "Готово");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn disabled_agent_does_not_answer_for_its_user() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let agent = platform.agent_for_user(alice).await.unwrap().unwrap();
    platform.set_agent_enabled(agent.id, false).await.unwrap();
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
    assert!(!runtime.handle_message(msg.id).await);
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 1);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_of_deactivated_user_does_not_answer_messages_for_them() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture(ASK_PORT).await;
    // Агент включён — молчит потому, что его пользователь деактивирован.
    assert!(
        platform
            .agent_for_user(alice)
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    chat.set_user_active(alice, false).await.unwrap();
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
    assert!(!runtime.handle_message(msg.id).await);
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 1);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_does_not_answer_in_chats_of_frozen_project() {
    let (runtime, _alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let project = chat.project_id_for_chat(chat_id).await.unwrap().unwrap();
    // Сообщение написано до заморозки — после неё агент на него молчит.
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
    platform.set_project_frozen(project, true).await.unwrap();
    assert!(!runtime.handle_message(msg.id).await);
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 1);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_answers_again_after_user_is_reactivated() {
    let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    chat.set_user_active(alice, false).await.unwrap();
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
    assert!(!runtime.handle_message(msg.id).await);
    chat.set_user_active(alice, true).await.unwrap();
    let msg = say(&chat, chat_id, bob, "@alice а теперь?").await;
    assert!(runtime.handle_message(msg.id).await);
    let last = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
    assert_eq!(last.author_id, alice);
    assert_eq!(last.body, "Готово");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn agent_of_deactivated_user_finishes_current_step_and_starts_no_new_one() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    // LLM: на первом же запросе пользователя агента деактивируют (агент
    // уже в шаге), ответ — вызов инструмента `stations`; второй ответ
    // был бы финальным текстом.
    let requests = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = {
        let requests = Arc::clone(&requests);
        let chat = chat.clone();
        axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move || {
                let requests = Arc::clone(&requests);
                let chat = chat.clone();
                async move {
                    let n = requests.fetch_add(1, Ordering::SeqCst);
                    let message = if n == 0 {
                        chat.set_user_active(alice, false).await.unwrap();
                        serde_json::json!({"role": "assistant", "content": null, "tool_calls": [
                                {"id": "s1", "type": "function",
                                 "function": {"name": "stations", "arguments": "{}"}}]})
                    } else {
                        serde_json::json!({"role": "assistant", "content": "Готово"})
                    };
                    axum::Json(serde_json::json!({ "choices": [{ "message": message }] }))
                }
            }),
        )
    };
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let conn = platform
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "stop".into(),
            api_url: format!("http://{addr}/v1"),
            api_key: None,
            model_name: "m".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    platform.set_default_llm(conn).await.unwrap();

    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice глянь станции").await;
    assert!(runtime.handle_message(msg.id).await);
    // Начатый шаг доделан: вызов `stations` выполнен и лежит в чате.
    let messages = chat.list_messages(chat_id).await.unwrap();
    let after: Vec<_> = messages.iter().filter(|m| m.id > msg.id).collect();
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0].kind, KIND_STEP);
    assert_eq!(after[0].author_id, alice);
    // Нового шага нет: модель больше не спрашивали, финального ответа нет.
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    assert!(runtime
        .trace_store
        .task_statuses()
        .await
        .unwrap()
        .contains(&"stopped".to_string()));
    server.abort();
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn re_enabled_agent_answers_for_its_user() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let agent = platform.agent_for_user(alice).await.unwrap().unwrap();
    platform.set_agent_enabled(agent.id, false).await.unwrap();
    platform.set_agent_enabled(agent.id, true).await.unwrap();
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
    assert!(runtime.handle_message(msg.id).await);
    let last = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
    assert_eq!(last.author_id, alice);
    llm.abort();
    cleanup(&file).await;
}

/// Мок LLM, записывающий тела запросов; отвечает текстом «Готово».
async fn recording_llm() -> (
    String,
    Arc<StdMutex<Vec<serde_json::Value>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen: Arc<StdMutex<Vec<serde_json::Value>>> = Default::default();
    let rec = seen.clone();
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<serde_json::Value>| {
            let rec = rec.clone();
            async move {
                rec.lock().unwrap().push(body);
                axum::Json(serde_json::json!({
                    "choices": [{"message": {"role": "assistant", "content": "Готово"}}]
                }))
            }
        }),
    );
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/v1"), seen, handle)
}

#[tokio::test]
async fn agent_tools_skills_mcp_and_llm_are_same_in_every_project() {
    let (platform, chat, file) = temp_stores().await;
    let (api_url, seen, llm) = recording_llm().await;
    let conn = platform
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "own".into(),
            api_url,
            api_key: None,
            model_name: "own-model".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    let (mcp_url, mcp, _mcp_seen) = crate::mcp::tests::http_server().await;
    platform
        .create_mcp_server(&crate::platform::McpServerSpec {
            name: "gh".into(),
            transport: "http".into(),
            url: mcp_url,
            command: String::new(),
            api_key: None,
        })
        .await
        .unwrap();
    platform
        .create_capability(CapabilityKind::Skill, "review", "Чеклист ревью", 1, "x")
        .await
        .unwrap();
    let coder = chat
        .insert_user("coder", "human", false, None, None)
        .await
        .unwrap();
    platform
        .create_agent(&AgentSpec {
            tools: vec!["git".into(), "make".into()],
            skills: vec!["review".into()],
            mcp: vec!["gh".into()],
            llm_id: Some(conn),
            ..spec(coder)
        })
        .await
        .unwrap();
    // Два проекта двух разных команд, coder — в обеих.
    let mut sessions = Vec::new();
    for (team_name, owner_name) in [("a", "alice"), ("b", "bob")] {
        let owner = chat
            .insert_user(owner_name, "human", false, None, None)
            .await
            .unwrap();
        let team = platform.create_team(team_name, by(owner)).await.unwrap();
        platform
            .add_team_member(team, coder, "member", by(1))
            .await
            .unwrap();
        let project = platform.create_project(team_name, team).await.unwrap();
        let session = chat
            .open_session(project, Some("сессия"), owner)
            .await
            .unwrap();
        sessions.push((session.id, owner));
    }
    let runtime = AgentRuntime::new(
        LlmClient::new(),
        platform.clone(),
        trace_on(&file).await,
        chat.clone(),
        cluster(),
        CentrifugeClient::disabled(),
        zone(),
    );
    for (session, owner) in &sessions {
        let msg = say(&chat, *session, *owner, "@coder посмотри").await;
        assert!(runtime.handle_message(msg.id).await);
    }
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    let system = |r: &serde_json::Value| r["messages"][0]["content"].as_str().unwrap().to_string();
    let tool_names = |r: &serde_json::Value| -> Vec<String> {
        r["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap().to_string())
            .collect()
    };
    // Тот же промпт со скиллом, те же инструменты (с MCP), та же модель.
    assert_eq!(system(&requests[0]), system(&requests[1]));
    assert!(system(&requests[0]).contains("Чеклист ревью"));
    assert!(system(&requests[0]).contains("git"));
    assert_eq!(tool_names(&requests[0]), tool_names(&requests[1]));
    assert!(
        tool_names(&requests[0])
            .iter()
            .any(|n| n.starts_with("gh__")),
        "{:?}",
        tool_names(&requests[0])
    );
    assert_eq!(requests[0]["model"], "own-model");
    assert_eq!(requests[1]["model"], "own-model");
    llm.abort();
    mcp.abort();
    cleanup(&file).await;
}

// === Параллелизм рантайма: разные агенты станции работают одновременно,
// один агент — строго последовательно; redelivery не дублирует запуск. ===

/// Мок LLM с задержкой: отвечает фиксированным текстом и считает пик
/// одновременных in-flight запросов.
async fn mock_llm_slow(
    answer: &'static str,
    delay_ms: u64,
) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let max = Arc::new(AtomicUsize::new(0));
    let inflight = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (max2, inflight2) = (Arc::clone(&max), Arc::clone(&inflight));
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move || {
            let max = Arc::clone(&max2);
            let inflight = Arc::clone(&inflight2);
            async move {
                let cur = inflight.fetch_add(1, Ordering::SeqCst) + 1;
                max.fetch_max(cur, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                inflight.fetch_sub(1, Ordering::SeqCst);
                axum::Json(serde_json::json!({
                    "choices": [{"message": {"role": "assistant", "content": answer}}]
                }))
            }
        }),
    );
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/v1"), max, handle)
}

/// Фикстура параллелизма: агенты (имя, пользователь) привязаны к своим
/// юзерам, одна ready-станция, одна сессия. Возвращает рантайм, id юзеров
/// по имени, id чата и счётчик пика одновременных LLM-запросов.
#[allow(clippy::type_complexity)]
async fn parallel_fixture(
    agents: &[(&str, &str)],
) -> (
    AgentRuntime,
    HashMap<String, i64>,
    i64,
    ChatStore,
    std::path::PathBuf,
    tokio::task::JoinHandle<()>,
    Arc<AtomicUsize>,
) {
    parallel_fixture_with_delay(agents, 150).await
}

/// То же с заданной задержкой ответа LLM (мс).
#[allow(clippy::type_complexity)]
async fn parallel_fixture_with_delay(
    agents: &[(&str, &str)],
    delay_ms: u64,
) -> (
    AgentRuntime,
    HashMap<String, i64>,
    i64,
    ChatStore,
    std::path::PathBuf,
    tokio::task::JoinHandle<()>,
    Arc<AtomicUsize>,
) {
    let (platform, chat, file) = temp_stores().await;
    let (api_url, max, llm_server) = mock_llm_slow("Готово", delay_ms).await;
    let conn = platform
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "mock".into(),
            api_url,
            api_key: None,
            model_name: "m".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    platform.set_default_llm(conn).await.unwrap();
    // Агент у пользователя один: имя агента — только метка в тестах.
    let mut users: HashMap<String, i64> = HashMap::new();
    let mut order = Vec::new();
    for (agent_name, user_name) in agents {
        let uid = chat
            .insert_user(user_name, "human", false, None, None)
            .await
            .unwrap();
        users.insert((*user_name).to_string(), uid);
        order.push(uid);
        platform
            .create_agent(&AgentSpec {
                description: format!("Правила {agent_name}"),
                max_iterations: 1,
                ..spec(uid)
            })
            .await
            .unwrap();
    }
    let owner = order[0];
    let team = platform.create_team("par", by(owner)).await.unwrap();
    for uid in &order[1..] {
        platform
            .add_team_member(team, *uid, "member", by(1))
            .await
            .unwrap();
    }
    let project = platform.create_project("par", team).await.unwrap();
    let session = chat
        .open_session(project, Some("сессия"), owner)
        .await
        .unwrap();
    let runtime = AgentRuntime::new(
        LlmClient::new(),
        platform,
        trace_on(&file).await,
        chat.clone(),
        cluster(),
        CentrifugeClient::disabled(),
        zone(),
    );
    (runtime, users, session.id, chat, file, llm_server, max)
}

#[tokio::test]
async fn same_agent_two_messages_serialize() {
    let (runtime, _users, chat_id, chat, file, llm, max) =
        parallel_fixture(&[("dev", "alice")]).await;
    let carol = chat
        .insert_user("carol", "human", false, None, None)
        .await
        .unwrap();
    let m1 = say(&chat, chat_id, carol, "@alice первое").await;
    let m2 = say(&chat, chat_id, carol, "@alice второе").await;
    let (a, b) = tokio::join!(runtime.handle_message(m1.id), runtime.handle_message(m2.id));
    assert!(a && b);
    // Один агент никогда не был в двух экземплярах одновременно.
    assert_eq!(max.load(Ordering::SeqCst), 1);
    // Оба ответа записаны: вопрос, вопрос, ответ, ответ.
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 4);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn different_agents_run_in_parallel() {
    let (runtime, users, chat_id, chat, file, llm, max) =
        parallel_fixture(&[("dev", "alice"), ("docs", "bob")]).await;
    let carol = chat
        .insert_user("carol", "human", false, None, None)
        .await
        .unwrap();
    let m1 = say(&chat, chat_id, carol, "@alice задача dev").await;
    let m2 = say(&chat, chat_id, carol, "@bob задача docs").await;
    let _ = users;
    let (a, b) = tokio::join!(runtime.handle_message(m1.id), runtime.handle_message(m2.id));
    assert!(a && b);
    // Разные агенты пересеклись в LLM одновременно.
    assert_eq!(max.load(Ordering::SeqCst), 2);
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 4);
    llm.abort();
    cleanup(&file).await;
}

/// Сообщения занятому агенту ждут его очереди, не занимая слоты общего
/// параллелизма: другой агент стартует сразу, а не после очереди первого.
#[tokio::test]
async fn queued_runs_of_busy_agent_do_not_block_other_agents() {
    let (runtime, _users, chat_id, chat, file, llm, _max) =
        parallel_fixture_with_delay(&[("dev", "alice"), ("docs", "bob")], 400).await;
    let runtime = runtime.with_max_concurrent_runs(2);
    let carol = chat
        .insert_user("carol", "human", false, None, None)
        .await
        .unwrap();
    let m1 = say(&chat, chat_id, carol, "@alice первое").await;
    let m2 = say(&chat, chat_id, carol, "@alice второе").await;
    let m3 = say(&chat, chat_id, carol, "@bob третье").await;
    let started = std::time::Instant::now();
    let run = |id| {
        let runtime = &runtime;
        async move { (runtime.handle_message(id).await, started.elapsed()) }
    };
    let ((a, first), (b, second), (c, docs)) = tokio::join!(run(m1.id), run(m2.id), run(m3.id));
    assert!(a && b && c);
    // docs отработал рядом с первым прогоном dev, а не после него (прогон —
    // 400 мс). Сравнение с соседом, а не с часами: под нагрузкой медленнее все.
    let dev = first.min(second);
    assert!(
        docs < dev + std::time::Duration::from_millis(200),
        "docs {docs:?}, dev {dev:?}"
    );
    llm.abort();
    cleanup(&file).await;
}

/// Пинг-понг агентов без человека ограничен: после `AGA_MAX_AGENT_CHAIN`
/// агентских сообщений подряд следующее никого не вызывает; реплика
/// человека сбрасывает счёт.
#[tokio::test]
async fn long_agent_chain_without_human_stops_triggering() {
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    say(&chat, chat_id, bob, "начинаем").await;
    let limit = crate::chat::max_agent_chain();
    let mut ids = Vec::new();
    for i in 0..=limit {
        let m = chat
            .send_message_with_origin(
                chat_id,
                bob,
                &format!("@alice шаг {i}"),
                "",
                None,
                None,
                "agent",
            )
            .await
            .unwrap()
            .unwrap();
        ids.push(m.id);
    }
    // limit-е подряд ещё вызывает, limit+1-е — уже нет.
    assert_eq!(runtime.route(ids[limit as usize - 1]).await.len(), 1);
    assert!(runtime.route(ids[limit as usize]).await.is_empty());
    // Человек вмешался — агентские сообщения снова вызывают.
    say(&chat, chat_id, bob, "продолжайте").await;
    let next = chat
        .send_message_with_origin(chat_id, bob, "@alice снова", "", None, None, "agent")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(runtime.route(next.id).await.len(), 1);
    llm.abort();
    cleanup(&file).await;
}

/// Упавший прогон (LLM не настроена) отвечает ошибкой в чат и закрывает
/// задачу статусом `failed`, а не оставляет её `running` навсегда.
#[tokio::test]
async fn failed_run_marks_task_failed() {
    let (runtime, _alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    platform.clear_default_llm().await.unwrap();
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice сделай").await;
    assert!(runtime.handle_message(msg.id).await);
    assert_eq!(
        runtime.trace_store.task_statuses().await.unwrap(),
        vec!["failed"]
    );
    let last = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
    assert!(last.body.starts_with("Ошибка"), "{}", last.body);
    llm.abort();
    cleanup(&file).await;
}

#[test]
fn seen_set_forgets_ids_far_below_watermark() {
    let state = RuntimeState::default();
    for id in 1..=(2 * SEEN_WINDOW + 1) {
        assert!(state.mark_seen(id));
    }
    // Память ограничена окном, свежий id — по-прежнему дубль.
    assert!(state.seen.lock().unwrap().len() as i64 <= SEEN_WINDOW + 1);
    assert!(!state.mark_seen(2 * SEEN_WINDOW + 1));
}

#[tokio::test]
async fn redelivered_event_triggers_single_run() {
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let msg = say(&chat, chat_id, bob, "@alice дубли?").await;
    let data = serde_json::json!({"type": "message", "chat_id": chat_id, "message_id": msg.id});
    runtime.on_event(&data).await;
    runtime.on_event(&data).await; // redelivery того же message_id
    for _ in 0..100 {
        if chat.list_messages(chat_id).await.unwrap().len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    // Ровно один ответ, несмотря на два события.
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 2);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn message_missed_by_stream_is_caught_up_once_old_ones_are_not() {
    let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    // До старта процесса: старое упоминание рантайм не трогает.
    say(&chat, chat_id, bob, "@alice старое").await;
    runtime.mark_start().await;
    // Стрим не подключён (переподключение, рестарт Centrifugo) — события нет.
    let missed = say(&chat, chat_id, bob, "@alice пропущенное").await;
    runtime.catch_up().await;
    for _ in 0..100 {
        if chat.list_messages(chat_id).await.unwrap().len() >= 3 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // Запоздалое событие того же сообщения и повторная догрузка — не дубли.
    let data = serde_json::json!({"type": "message", "chat_id": chat_id, "message_id": missed.id});
    runtime.on_event(&data).await;
    runtime.catch_up().await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let messages = chat.list_messages(chat_id).await.unwrap();
    // Два упоминания + один ответ — на пропущенное, не на старое.
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[2].origin, "agent");
    assert!(messages[2].id > missed.id);
    llm.abort();
    cleanup(&file).await;
}
