use std::sync::atomic::{AtomicUsize, Ordering};

use super::job::truncate_output;
use super::*;
use crate::chat::{Message, NewMessage};
use crate::platform::{Actor, AgentSpec, CapabilityKind, LlmConnectionSpec, ProjectAction};
use crate::testing::{
    agent_says, agent_spec, agent_step, human, llm_spec, mock_llm, mock_llm_with, say,
    start_thread, temp_db, temp_path, use_llm, ALICE,
};
use serde_json::json;
use serde_json::Value;

mod admin_bot;
mod apps;
mod duty;
mod external;
mod live;
mod originals;
mod plans;
mod resources;
mod schedule;
mod settings;
mod settings_chat;
mod stations;
mod talk;
mod to_people;
mod update;

/// Актор правок команды в тестах (имя для истории не важно).
fn by(id: i64) -> Actor<'static> {
    Actor { id, name: "test" }
}

/// Агент пользователя `user_id` в чате; просьба нужна только планам.
fn caller(user_id: i64, chat_id: i64) -> Caller {
    Caller {
        user_id,
        chat_id,
        trigger_id: 0,
    }
}

/// Рантайм на новой пустой БД и её хранилища.
async fn empty_runtime() -> (AgentRuntime, PlatformStore, ChatStore) {
    runtime_on(&temp_db()).await
}

/// То же на БД `db`.
async fn runtime_on(db: &str) -> (AgentRuntime, PlatformStore, ChatStore) {
    let platform = PlatformStore::new(db).await.unwrap();
    let chat = ChatStore::new(db).await.unwrap();
    let runtime = AgentRuntime::new(
        LlmClient::new(),
        Stores {
            platform: platform.clone(),
            trace: TraceStore::new(db).await.unwrap(),
            chat: chat.clone(),
            git: crate::git_host::GitHost::new(temp_path("git")),
        },
        cluster(),
        CentrifugeClient::disabled(),
        zone(),
    );
    (runtime, platform, chat)
}

/// Кластер с kubectl-заглушкой: каждый вызов пишется строкой в
/// `kubectl.log` рядом с ней, ответ — успех (станция «перезапускается»
/// сразу). Так видно, что рантайм делает на станции.
fn cluster() -> Cluster {
    let dir = temp_path("kubectl");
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

/// Нативный вызов `ask_human` (режим LLM-подключения по умолчанию).
const ASK_PORT: &str = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"q1","type":"function","function":{"name":"ask_human","arguments":"{\"question\":\"Какой порт открыть?\"}"}}]}"#;
const ASK_PORT_SHORT: &str = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"q1","type":"function","function":{"name":"ask_human","arguments":"{\"question\":\"Порт?\"}"}}]}"#;

/// Проект `rt` с сессией: команда — alice (с включённым агентом) и bob.
struct Stand {
    runtime: AgentRuntime,
    platform: PlatformStore,
    chat: ChatStore,
    alice: i64,
    bob: i64,
    project: i64,
    chat_id: i64,
}

/// Стенд, на котором LLM всегда отвечает `answer`.
async fn fixture(answer: &'static str) -> Stand {
    fixture_seq(vec![answer]).await
}

/// То же, но LLM отвечает по последовательности (многошаговые прогоны).
async fn fixture_seq(answers: Vec<&'static str>) -> Stand {
    let (runtime, platform, chat) = empty_runtime().await;
    let (api_url, _) = mock_llm(answers).await;
    use_llm(&platform, "mock", api_url).await;
    let alice = human(&chat, "alice").await;
    let bob = human(&chat, "bob").await;
    platform.create_agent(&agent_spec(alice)).await.unwrap();
    let team = platform.create_team("rt", by(alice)).await.unwrap();
    let added = platform.add_team_member(team, bob, "member", by(1)).await;
    added.unwrap();
    let project = platform.create_project("rt", team).await.unwrap();
    let session = chat.open_session(project, Some("сессия"), alice).await;
    Stand {
        runtime,
        platform,
        chat,
        alice,
        bob,
        project,
        chat_id: session.unwrap().id,
    }
}

impl Stand {
    /// Сообщение в чат сессии.
    async fn say(&self, author: i64, body: &str) -> Message {
        say(&self.chat, self.chat_id, author, body).await
    }

    /// Рантайм получил событие о сообщении; ответил ли на него агент.
    async fn handle(&self, message: i64) -> bool {
        self.runtime.handle_message(message).await
    }

    async fn messages(&self) -> Vec<Message> {
        self.chat.list_messages(self.chat_id).await.unwrap()
    }

    async fn last(&self) -> Message {
        self.messages().await.pop().unwrap()
    }

    async fn user(&self, name: &str) -> i64 {
        let user = self.chat.find_user_by_name(name).await.unwrap();
        user.unwrap().id
    }

    /// Агент alice.
    async fn agent(&self) -> i64 {
        let agent = self.platform.agent_for_user(self.alice).await.unwrap();
        agent.unwrap().id
    }

    /// История проекта: (кто, действие, что).
    async fn history(&self) -> Vec<(String, ProjectAction, String)> {
        let entries = self.platform.project_history(self.project).await.unwrap();
        entries
            .into_iter()
            .map(|e| (e.actor_name, e.action, e.detail))
            .collect()
    }

    /// Бот с агентом из второй команды проекта (команда — `<имя>-team`):
    /// писать в чат он может, но alice и bob — не из его команды.
    async fn other_team_bot(&self, name: &str) -> i64 {
        let bot = self.chat.create_bot(name).await.unwrap();
        let platform = &self.platform;
        platform.create_agent(&agent_spec(bot)).await.unwrap();
        let team = platform.create_team(&format!("{name}-team"), by(bot)).await;
        let added = platform.add_project_team(self.project, team.unwrap()).await;
        assert!(added.unwrap());
        bot
    }
}

/// Ответ `body` на сообщение `question`.
fn answer_to(question: i64, body: &str) -> NewMessage<'_> {
    NewMessage {
        parent_id: Some(question),
        ..body.into()
    }
}

#[tokio::test]
async fn mention_of_bound_user_triggers_agent_answering_as_that_user() {
    let s = fixture("Готово").await;
    let msg = s.say(s.bob, "@alice что за проект?").await;
    assert!(s.handle(msg.id).await);
    let messages = s.messages().await;
    let reply = messages.last().unwrap();
    assert_ne!(reply.id, msg.id);
    // Ответ — от имени обслуживаемого пользователя.
    assert_eq!(reply.author_id, s.alice);
    assert_eq!(reply.body, "Готово");
    assert_eq!(reply.origin, "agent");
}

#[tokio::test]
async fn mention_in_another_case_triggers_agent() {
    let s = fixture("Готово").await;
    let bot = s.chat.create_bot("Маша").await.unwrap();
    let platform = &s.platform;
    platform.create_agent(&agent_spec(bot)).await.unwrap();
    let project = platform.get_project(s.project).await.unwrap().unwrap();
    let added = platform.add_team_member(project.team_ids[0], bot, "Маша", by(s.alice));
    added.await.unwrap();
    let asked = s.say(s.bob, "@маша, посмотри").await;
    assert!(s.handle(asked.id).await);
    assert_eq!(s.last().await.author_id, bot);
}

#[tokio::test]
async fn own_reply_of_bound_user_does_not_trigger_again() {
    let s = fixture("@alice Готово").await;
    let msg = s.say(s.bob, "@alice вопрос").await;
    assert!(s.handle(msg.id).await);
    let after_first = s.messages().await.len();
    // Собственный ответ (даже с @alice внутри) своего агента не вызывает.
    let reply = s.last().await;
    assert!(!s.handle(reply.id).await);
    assert_eq!(s.messages().await.len(), after_first);
}

#[tokio::test]
async fn message_without_mention_does_not_trigger() {
    let s = fixture("Готово").await;
    // Ни чужое сообщение без @alice, ни сообщение самой alice агента не вызывают.
    for (author, body) in [
        (s.bob, "Привет всем"),
        (s.alice, "Я тут"),
        (s.alice, "@alice себе"),
    ] {
        let msg = s.say(author, body).await;
        assert!(!s.handle(msg.id).await, "{body}");
    }
    assert_eq!(s.messages().await.len(), 3);
}

/// Сообщение `body` с файлом; `by_agent` — его прислал агент автора.
async fn with_file(s: &Stand, author: i64, by_agent: bool) -> Message {
    let upload = s.chat.upload(s.chat_id, author, "clip.mp4", 1, "video/mp4");
    let upload = upload.await.unwrap();
    let message = NewMessage {
        by_agent,
        uploads: &[upload.id],
        ..NewMessage::from("📎 clip.mp4")
    };
    let sent = s.chat.send_message(s.chat_id, author, message).await;
    sent.unwrap().unwrap()
}

#[tokio::test]
async fn reply_to_agent_message_with_file_triggers_that_agent_without_mention() {
    let s = fixture("Переделал").await;
    let video = with_file(&s, s.alice, true).await;
    let remark = answer_to(video.id, "0:07 — темно");
    let remark = s.chat.send_message(s.chat_id, s.bob, remark).await;
    let remark = remark.unwrap().unwrap();
    assert!(s.handle(remark.id).await);
    let reply = s.last().await;
    assert_eq!(
        (reply.author_id, reply.body.as_str()),
        (s.alice, "Переделал")
    );
}

#[tokio::test]
async fn reply_to_text_of_agent_or_to_file_of_person_does_not_trigger() {
    let s = fixture("Готово").await;
    let text = agent_says(&s.chat, s.chat_id, s.alice, "Сделал").await;
    let file = with_file(&s, s.alice, false).await;
    for message in [text, file] {
        let reply = answer_to(message.id, "спасибо");
        let reply = s.chat.send_message(s.chat_id, s.bob, reply).await;
        assert!(!s.handle(reply.unwrap().unwrap().id).await);
    }
}

#[tokio::test]
async fn mention_of_unknown_or_unserved_user_does_not_trigger() {
    // Упоминание имени агента (а не пользователя) или пользователя без
    // агента никого не вызывает.
    let s = fixture("Готово").await;
    let ivan = human(&s.chat, "ivan").await;
    let msg = s.say(ivan, "@dev @Agent.dev @bob помогите").await;
    assert!(!s.handle(msg.id).await);
    assert_eq!(s.messages().await.len(), 1);
}

#[tokio::test]
async fn ask_human_posts_question_text_to_chat_and_waits() {
    let s = fixture_seq(vec![ASK_PORT]).await;
    let msg = s.say(s.bob, "@alice подними API").await;
    assert!(s.handle(msg.id).await);
    let messages = s.messages().await;
    let q = messages.last().unwrap();
    // В чат уходит сам вопрос, а не служебная строка с Request ID.
    assert_eq!(q.body, "Какой порт открыть?");
    assert_eq!(q.origin, "agent");
    assert!(!q.body.contains("Request ID"));
    // Запрос привязан к сообщению вопроса; задача ждёт ответа, а не «running».
    let req = s
        .runtime
        .trace_store
        .pending_for_question_message(q.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(req.agent_name, "alice");
    assert_eq!(req.chat_id, s.chat_id);
    let t = s
        .runtime
        .trace_store
        .get_trace(&req.task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(t.status, "waiting_human");
    // Прогон закончился — агент больше не «работает».
    assert!(s
        .runtime
        .trace_store
        .active_agent_runs()
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn answer_to_question_resumes_agent_from_any_participant() {
    let s = fixture_seq(vec![ASK_PORT, "Порт 8080"]).await;
    let msg = s.say(s.bob, "@alice подними API").await;
    assert!(s.handle(msg.id).await);
    let q = s.last().await;
    let req = s
        .runtime
        .trace_store
        .pending_for_question_message(q.id)
        .await
        .unwrap()
        .unwrap();
    // Отвечает несвязанный участник — «ответом на сообщение-вопрос».
    let ivan = human(&s.chat, "ivan").await;
    let answer = s
        .chat
        .send_message(s.chat_id, ivan, answer_to(q.id, "8080"))
        .await
        .unwrap()
        .unwrap();
    assert!(s.handle(answer.id).await);
    // Вопрос закрыт, ответ сохранён.
    assert!(s
        .runtime
        .trace_store
        .pending_for_question_message(q.id)
        .await
        .unwrap()
        .is_none());
    let t = s
        .runtime
        .trace_store
        .get_trace(&req.task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(t.status, "answered");
    // Продолжение: финальный ответ агента — от имени связанного пользователя.
    let messages = s.messages().await;
    let last = messages.last().unwrap();
    assert_eq!(last.body, "Порт 8080");
    assert_eq!(last.origin, "agent");
    assert_eq!(last.author_id, s.alice);
}

#[tokio::test]
async fn thread_started_from_question_is_not_an_answer() {
    let s = fixture_seq(vec![ASK_PORT_SHORT]).await;
    let msg = s.say(s.bob, "@alice задача").await;
    assert!(s.handle(msg.id).await);
    let q = s.last().await;
    let ivan = human(&s.chat, "ivan").await;
    // Нить от вопроса: её первое сообщение несёт parent_id на вопрос, но
    // живёт в другом чате — ответом это не считается.
    let (_thread, first) =
        start_thread(&s.chat, q.id, ivan, "Обсудим порты", "а какие варианты?").await;
    assert!(!s.handle(first.id).await);
    assert!(s
        .runtime
        .trace_store
        .pending_for_question_message(q.id)
        .await
        .unwrap()
        .is_some());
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
    let (runtime, platform, chat) = empty_runtime().await;
    let u1 = human(&chat, "a").await;
    let u2 = human(&chat, "b").await;
    platform.create_agent(&agent_spec(u1)).await.unwrap();
    platform
        .create_agent(&AgentSpec {
            enabled: false, // выключенный тоже держит подписку
            ..agent_spec(u2)
        })
        .await
        .unwrap();
    // Упоминание может прийти из любого чата и нити — слушаем общий канал и канал
    // чатов настроек.
    let channels = runtime.listen_channels().await.unwrap();
    assert_eq!(channels, ["common", "common-private"]);
    let _ = (u1, u2);
}

#[tokio::test]
async fn without_served_users_there_is_nothing_to_listen() {
    let (runtime, _, _) = empty_runtime().await;
    assert!(runtime.listen_channels().await.unwrap().is_empty());
}

#[tokio::test]
async fn agent_steps_do_not_trigger() {
    let s = fixture("Готово").await;
    let call = json!({"command": "echo @alice"});
    let step = agent_step(&s.chat, s.chat_id, s.bob, call, "@alice").await;
    assert!(!s.handle(step.id).await);
}

#[tokio::test]
async fn thread_started_by_served_user_triggers_on_every_message() {
    let s = fixture("Понял").await;
    let source = s.say(s.bob, "Нужен отчёт").await;
    // Нить начала alice (как её агент инструментом start_thread).
    let (thread, first) = start_thread(
        &s.chat,
        source.id,
        s.alice,
        "Отчёт",
        "@bob за какой период?",
    )
    .await;
    // Первое сообщение — её собственное: не вызывает.
    assert!(!s.handle(first.id).await);
    // Любое чужое сообщение в нити — без упоминания — вызывает её агента.
    let reply = say(&s.chat, thread.id, s.bob, "за сентябрь").await;
    assert!(s.handle(reply.id).await);
    let last = s
        .chat
        .list_messages(thread.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!((last.author_id, last.body.as_str()), (s.alice, "Понял"));
    // В нити, начатой не ею, без упоминания — тишина.
    let (other, _) = start_thread(&s.chat, source.id, s.bob, "Другое", "просто мысль").await;
    let msg = say(&s.chat, other.id, s.bob, "ещё мысль").await;
    assert!(!s.handle(msg.id).await);
}

#[tokio::test]
async fn agent_reply_mentioning_other_served_user_triggers_their_agent() {
    // Агенты общаются как обычные участники: ответ одного с @другим
    // вызывает другого; одно сообщение может вызвать нескольких.
    let (runtime, users, chat_id, chat, _) =
        parallel_fixture(&[("dev", "alice"), ("docs", "bob")]).await;
    let (alice, bob) = (users["alice"], users["bob"]);
    let carol = human(&chat, "carol").await;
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
    let from_alice = agent_says(&chat, chat_id, alice, "@bob закоммить").await;
    assert!(runtime.handle_message(from_alice.id).await);
    let last = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
    assert_eq!(last.author_id, bob);
}

#[tokio::test]
async fn agent_starts_thread_and_replies_there_trigger_it() {
    let start = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"t1","type":"function","function":{"name":"start_thread","arguments":"{\"title\":\"Коммит\",\"message\":\"@bob закоммить src\"}"}}]}"#;
    let s = fixture_seq(vec![start, "Попросил bob в нити", "Спасибо"]).await;
    let msg = s.say(s.bob, "@alice закончи задачу").await;
    assert!(s.handle(msg.id).await);
    // Нить начата от сообщения-триггера, от имени alice, первым сообщением — просьба.
    let thread = s
        .chat
        .list_threads(s.chat_id)
        .await
        .unwrap()
        .pop()
        .expect("нить не начата");
    assert_eq!(
        (thread.start_message_id, thread.created_by_id),
        (Some(msg.id), s.alice)
    );
    let first = s.chat.list_messages(thread.id).await.unwrap().remove(0);
    assert_eq!(first.title.as_deref(), Some("Коммит"));
    assert_eq!(first.body, "@bob закоммить src");
    // Ответ bob в нити снова вызывает агента alice — уже в нити.
    let done = say(&s.chat, thread.id, s.bob, "готово").await;
    assert!(s.handle(done.id).await);
    let last = s
        .chat
        .list_messages(thread.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!((last.author_id, last.body.as_str()), (s.alice, "Спасибо"));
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
    let store = PlatformStore::new(&temp_db()).await.unwrap();
    let conn_a = store
        .create_llm_connection(&LlmConnectionSpec {
            api_key: Some("key-a".into()),
            model_name: "qwen3:0.6b".into(),
            ..llm_spec("conn-a", "http://a/v1")
        })
        .await
        .unwrap();
    let conn_b = store
        .create_llm_connection(&LlmConnectionSpec {
            model_name: "qwen3:1b".into(),
            ..llm_spec("conn-b", "http://b/v1")
        })
        .await
        .unwrap();
    let dev_id = store
        .create_agent(&AgentSpec {
            description: "Правила разработчика".to_string(),
            max_iterations: 4,
            llm_id: Some(conn_a),
            ..agent_spec(1)
        })
        .await
        .unwrap();
    let deploy_id = store
        .create_agent(&AgentSpec {
            description: "Правила деплоера".to_string(),
            max_iterations: 4,
            llm_id: Some(conn_b),
            ..agent_spec(2)
        })
        .await
        .unwrap();

    // Агент получает свои правила и LLM своего подключения
    // (url, ключ и модель).
    let dev = store.get_agent(dev_id).await.unwrap().unwrap();
    let dev = resolve_agent(&store, &dev, false).await.unwrap();
    assert_eq!(dev.prompt, "Правила разработчика");
    assert_eq!(dev.max_iterations, 4);
    assert_eq!(dev.llm.api_url.as_deref(), Some("http://a/v1"));
    assert_eq!(dev.llm.api_key.as_deref(), Some("key-a"));
    assert_eq!(dev.llm.model.as_deref(), Some("qwen3:0.6b"));

    let deploy = store.get_agent(deploy_id).await.unwrap().unwrap();
    let deploy = resolve_agent(&store, &deploy, false).await.unwrap();
    assert_eq!(deploy.prompt, "Правила деплоера");
    assert_eq!(deploy.llm.api_url.as_deref(), Some("http://b/v1"));
    assert!(deploy.llm.api_key.is_none());
    assert_eq!(deploy.llm.model.as_deref(), Some("qwen3:1b"));
}

#[tokio::test]
async fn agent_without_connection_and_default_has_no_llm() {
    let store = PlatformStore::new(&temp_db()).await.unwrap();
    let id = store.create_agent(&agent_spec(1)).await.unwrap();
    let agent = store.get_agent(id).await.unwrap().unwrap();
    let config = resolve_agent(&store, &agent, false).await.unwrap();
    assert!(config.llm.api_url.is_none());
    assert!(config.llm.api_key.is_none());
    assert!(config.llm.model.is_none());
}

#[tokio::test]
async fn agent_without_connection_uses_default_llm() {
    let store = PlatformStore::new(&temp_db()).await.unwrap();
    let default = store
        .create_llm_connection(&LlmConnectionSpec {
            api_key: Some("default-key".into()),
            model_name: "qwen3:0.6b".into(),
            ..llm_spec("default", "http://default/v1")
        })
        .await
        .unwrap();
    store.set_default_llm(default).await.unwrap();
    let id = store.create_agent(&agent_spec(1)).await.unwrap();
    let agent = store.get_agent(id).await.unwrap().unwrap();
    let config = resolve_agent(&store, &agent, false).await.unwrap();
    assert_eq!(config.llm.api_url.as_deref(), Some("http://default/v1"));
    assert_eq!(config.llm.api_key.as_deref(), Some("default-key"));
    assert_eq!(config.llm.model.as_deref(), Some("qwen3:0.6b"));
}

#[tokio::test]
async fn bound_agent_applies_skills_and_tools() {
    let store = PlatformStore::new(&temp_db()).await.unwrap();
    let skill = store
        .create_capability(CapabilityKind::Skill, "review", "Формат диффов", ALICE)
        .await
        .unwrap();
    store
        .update_capability_content(skill, "Прогон тестов и правки", ALICE)
        .await
        .unwrap();

    let id = store
        .create_agent(&AgentSpec {
            description: "Бэкенд".to_string(),
            skills: vec!["review".to_string()],
            ..agent_spec(1)
        })
        .await
        .unwrap();
    let agent = store.get_agent(id).await.unwrap().unwrap();
    let config = resolve_agent(&store, &agent, false).await.unwrap();
    assert!(config.prompt.contains("Бэкенд"));
    assert!(config.prompt.contains("Прогон тестов и правки"));
    assert!(config.prompt.contains("review"));
    assert!(!config.prompt.contains("Формат диффов"));
}

// === Агент наследует права пользователя; выключатель ===

#[tokio::test]
async fn agent_does_not_answer_where_its_user_cannot_write() {
    let s = fixture("Готово").await;
    let carol = human(&s.chat, "carol").await;
    // Проект чужой команды (alice в ней нет): сессия carol.
    let other = s.platform.create_team("other", by(carol)).await.unwrap();
    let project = s.platform.create_project("other", other).await.unwrap();
    let session = s
        .chat
        .open_session(project, Some("чужая"), carol)
        .await
        .unwrap();
    let msg = say(&s.chat, session.id, carol, "@alice глянь").await;
    assert!(!s.handle(msg.id).await);
    assert_eq!(s.chat.list_messages(session.id).await.unwrap().len(), 1);
}

// === Бот отвечает только членам своих команд ===

#[tokio::test]
async fn bot_answers_members_of_its_team_and_ignores_other_teams_of_project() {
    let s = fixture("Готово").await;
    let bot = s.other_team_bot("helper").await;
    let msg = s.say(s.bob, "@helper помоги").await;
    assert!(!s.handle(msg.id).await);
    // Тот же bob, но уже в команде бота.
    let team = s.platform.list_teams().await.unwrap().pop().unwrap();
    assert_eq!(team.name, "helper-team");
    s.platform
        .add_team_member(team.id, s.bob, "bob", by(1))
        .await
        .unwrap();
    let msg = s.say(s.bob, "@helper помоги").await;
    assert!(s.handle(msg.id).await);
    let last = s.last().await;
    assert_eq!(last.author_id, bot);
}

#[tokio::test]
async fn bot_ignores_admin_and_bot_outside_its_teams() {
    let s = fixture("Готово").await;
    s.other_team_bot("helper").await;
    let foreign = s.other_team_bot("foreign").await;
    let root = s
        .chat
        .insert_user("root", "human", true, None)
        .await
        .unwrap();
    for author in [root, foreign] {
        let msg = s.say(author, "@helper помоги").await;
        assert!(!s.handle(msg.id).await, "{author}");
    }
}

#[tokio::test]
async fn in_thread_started_by_bot_only_its_team_triggers_it() {
    let s = fixture("Готово").await;
    let bot = s.other_team_bot("helper").await;
    let source = s.say(s.alice, "Нужен отчёт").await;
    let (thread, _) = start_thread(&s.chat, source.id, bot, "Отчёт", "за какой период?").await;
    let msg = say(&s.chat, thread.id, s.alice, "за сентябрь").await;
    assert!(!s.handle(msg.id).await);
}

#[tokio::test]
async fn question_of_bot_stays_open_until_member_of_its_team_answers() {
    let s = fixture_seq(vec![ASK_PORT, "Порт 8080"]).await;
    let bot = s.other_team_bot("helper").await;
    let mate = human(&s.chat, "mate").await;
    let team = s.platform.list_teams().await.unwrap().pop().unwrap();
    s.platform
        .add_team_member(team.id, mate, "mate", by(1))
        .await
        .unwrap();
    let msg = s.say(mate, "@helper подними API").await;
    assert!(s.handle(msg.id).await);
    let q = s.last().await;
    for (author, resumes) in [(s.bob, false), (mate, true)] {
        let answer = s
            .chat
            .send_message(s.chat_id, author, answer_to(q.id, "8080"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(s.handle(answer.id).await, resumes);
        let pending = s
            .runtime
            .trace_store
            .pending_for_question_message(q.id)
            .await
            .unwrap();
        assert_eq!(pending.is_none(), resumes);
    }
    let last = s.last().await;
    assert_eq!((last.author_id, last.body.as_str()), (bot, "Порт 8080"));
}

#[tokio::test]
async fn agent_of_human_answers_member_of_another_team_of_project() {
    let s = fixture("Готово").await;
    let foreign = s.other_team_bot("foreign").await;
    let msg = s.say(foreign, "@alice глянь").await;
    assert!(s.handle(msg.id).await);
    let last = s.last().await;
    assert_eq!(last.author_id, s.alice);
}

#[tokio::test]
async fn disabled_agent_does_not_answer_for_its_user() {
    let s = fixture("Готово").await;
    let agent = s.agent().await;
    s.platform.set_agent_enabled(agent, false).await.unwrap();
    let msg = s.say(s.bob, "@alice ты тут?").await;
    assert!(!s.handle(msg.id).await);
    assert_eq!(s.messages().await.len(), 1);
}

#[tokio::test]
async fn agent_of_deactivated_user_does_not_answer_messages_for_them() {
    let s = fixture(ASK_PORT).await;
    // Агент включён — молчит потому, что его пользователь деактивирован.
    assert!(
        s.platform
            .agent_for_user(s.alice)
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    s.chat.set_user_active(s.alice, false).await.unwrap();
    let msg = s.say(s.bob, "@alice ты тут?").await;
    assert!(!s.handle(msg.id).await);
    assert_eq!(s.messages().await.len(), 1);
}

#[tokio::test]
async fn agent_does_not_answer_in_chats_of_frozen_project() {
    let s = fixture("Готово").await;
    // Сообщение написано до заморозки — после неё агент на него молчит.
    let msg = s.say(s.bob, "@alice ты тут?").await;
    s.platform
        .set_project_frozen(s.project, true)
        .await
        .unwrap();
    assert!(!s.handle(msg.id).await);
    assert_eq!(s.messages().await.len(), 1);
}

#[tokio::test]
async fn agents_are_silent_in_frozen_chat() {
    let s = fixture("Готово").await;
    let project = s.platform.get_project(s.project).await.unwrap().unwrap();
    let team = project.team_ids[0];
    let backend = s.chat.create_bot("backend").await.unwrap();
    let agent = agent_spec(backend);
    s.platform.create_agent(&agent).await.unwrap();
    let added = s.platform.add_team_member(team, backend, "backend", by(1));
    added.await.unwrap();
    let msg = s.say(s.bob, "@backend почини вход").await;
    // Автора чата убрали из команды проекта; bob и backend в ней остались.
    let removed = s
        .platform
        .remove_team_member(team, s.alice, "alice", by(1))
        .await;
    removed.unwrap();
    assert!(!s.handle(msg.id).await);
    // И тот, кто уже работал, ответа не допишет.
    let late = NewMessage {
        by_agent: true,
        ..NewMessage::from("Починил")
    };
    let sent = s.chat.send_message(s.chat_id, backend, late).await;
    assert!(sent.unwrap().is_none());
    assert_eq!(s.messages().await.len(), 1);
}

#[tokio::test]
async fn agent_does_not_answer_for_user_who_left_chat() {
    let s = fixture("Готово").await;
    let source = s.say(s.alice, "вход").await;
    // Нить начал bob: на реплики в ней отвечает его агент, пока он в чате.
    s.platform.create_agent(&agent_spec(s.bob)).await.unwrap();
    let (thread, _) = start_thread(&s.chat, source.id, s.bob, "Вход", "обсудим").await;
    let asked = say(&s.chat, thread.id, s.alice, "что с ним?").await;
    assert!(s.handle(asked.id).await);
    s.chat.remove_member(s.chat_id, s.bob).await.unwrap();
    let asked = say(&s.chat, thread.id, s.alice, "а теперь?").await;
    assert!(!s.handle(asked.id).await);
    // Позвали снова — отвечает.
    let asked = say(&s.chat, thread.id, s.alice, "@bob, вернись").await;
    assert!(s.handle(asked.id).await);
}

#[tokio::test]
async fn agent_answers_again_after_user_is_reactivated() {
    let s = fixture("Готово").await;
    s.chat.set_user_active(s.alice, false).await.unwrap();
    let msg = s.say(s.bob, "@alice ты тут?").await;
    assert!(!s.handle(msg.id).await);
    s.chat.set_user_active(s.alice, true).await.unwrap();
    let msg = s.say(s.bob, "@alice а теперь?").await;
    assert!(s.handle(msg.id).await);
    let last = s.last().await;
    assert_eq!(last.author_id, s.alice);
    assert_eq!(last.body, "Готово");
}

#[tokio::test]
async fn agent_of_deactivated_user_finishes_current_step_and_starts_no_new_one() {
    let s = fixture("Готово").await;
    // LLM: на первом же запросе пользователя агента деактивируют (агент
    // уже в шаге), ответ — вызов инструмента `stations`; второй ответ
    // был бы финальным текстом.
    let (deactivator, alice) = (s.chat.clone(), s.alice);
    let (api_url, requests) = mock_llm_with(move |body| {
        let chat = deactivator.clone();
        async move {
            if body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "tool")
            {
                return json!({"role": "assistant", "content": "Готово"});
            }
            chat.set_user_active(alice, false).await.unwrap();
            json!({"role": "assistant", "content": null, "tool_calls": [
                {"id": "s1", "type": "function",
                 "function": {"name": "stations", "arguments": "{}"}}]})
        }
    })
    .await;
    use_llm(&s.platform, "stop", api_url).await;
    let msg = s.say(s.bob, "@alice глянь станции").await;
    assert!(s.handle(msg.id).await);
    // Начатый шаг доделан: вызов `stations` выполнен и лежит в чате.
    let messages = s.messages().await;
    let after: Vec<_> = messages.iter().filter(|m| m.id > msg.id).collect();
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0].kind, KIND_STEP);
    assert_eq!(after[0].author_id, s.alice);
    // Нового шага нет: модель больше не спрашивали, финального ответа нет.
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert!(s
        .runtime
        .trace_store
        .task_statuses()
        .await
        .unwrap()
        .contains(&"stopped".to_string()));
}

#[tokio::test]
async fn re_enabled_agent_answers_for_its_user() {
    let s = fixture("Готово").await;
    let agent = s.agent().await;
    s.platform.set_agent_enabled(agent, false).await.unwrap();
    s.platform.set_agent_enabled(agent, true).await.unwrap();
    let msg = s.say(s.bob, "@alice ты тут?").await;
    assert!(s.handle(msg.id).await);
    let last = s.last().await;
    assert_eq!(last.author_id, s.alice);
}

#[tokio::test]
async fn agent_tools_skills_mcp_and_llm_are_same_in_every_project() {
    let (runtime, platform, chat) = empty_runtime().await;
    let (api_url, seen) = mock_llm(vec!["Готово"]).await;
    let conn = platform
        .create_llm_connection(&LlmConnectionSpec {
            model_name: "own-model".into(),
            ..llm_spec("own", api_url)
        })
        .await
        .unwrap();
    let (mcp_url, _) = crate::mcp::tests::http_server().await;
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
        .create_capability(CapabilityKind::Skill, "review", "Чеклист ревью", ALICE)
        .await
        .unwrap();
    let coder = human(&chat, "coder").await;
    platform
        .create_agent(&AgentSpec {
            skills: vec!["review".into()],
            mcp: vec!["gh".into()],
            llm_id: Some(conn),
            ..agent_spec(coder)
        })
        .await
        .unwrap();
    // Два проекта двух разных команд, coder — в обеих.
    let mut sessions = Vec::new();
    for (team_name, owner_name) in [("a", "alice"), ("b", "bob")] {
        let owner = human(&chat, owner_name).await;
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
    for (session, owner) in &sessions {
        let msg = say(&chat, *session, *owner, "@coder посмотри").await;
        assert!(runtime.handle_message(msg.id).await);
    }
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    // Без строки о времени: она о том, кто попросил, а не о проекте.
    let system = |r: &Value| -> String {
        let prompt = r["messages"][0]["content"].as_str().unwrap();
        let lines = prompt.lines().filter(|l| !l.starts_with("Сейчас "));
        lines.collect::<Vec<_>>().join("\n")
    };
    let tool_names = |r: &Value| -> Vec<String> {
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
}

// === Параллелизм рантайма: разные агенты станции работают одновременно,
// один агент — строго последовательно; redelivery не дублирует запуск. ===

/// Мок LLM с задержкой: отвечает фиксированным текстом и считает пик
/// одновременных in-flight запросов.
async fn mock_llm_slow(delay_ms: u64) -> (String, Arc<AtomicUsize>) {
    let max = Arc::new(AtomicUsize::new(0));
    let inflight = Arc::new(AtomicUsize::new(0));
    let peak = max.clone();
    let (url, _) = mock_llm_with(move |_| {
        let (peak, inflight) = (peak.clone(), inflight.clone());
        async move {
            let cur = inflight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(cur, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            inflight.fetch_sub(1, Ordering::SeqCst);
            json!({"role": "assistant", "content": "Готово"})
        }
    })
    .await;
    (url, max)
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
    Arc<AtomicUsize>,
) {
    let (runtime, platform, chat) = empty_runtime().await;
    let (api_url, max) = mock_llm_slow(delay_ms).await;
    use_llm(&platform, "mock", api_url).await;
    // Агент у пользователя один: имя агента — только метка в тестах.
    let mut users: HashMap<String, i64> = HashMap::new();
    let mut order = Vec::new();
    for (agent_name, user_name) in agents {
        let uid = human(&chat, user_name).await;
        users.insert((*user_name).to_string(), uid);
        order.push(uid);
        platform
            .create_agent(&AgentSpec {
                description: format!("Правила {agent_name}"),
                max_iterations: 1,
                ..agent_spec(uid)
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
    (runtime, users, session.id, chat, max)
}

#[tokio::test]
async fn same_agent_two_messages_serialize() {
    let (runtime, _, chat_id, chat, max) = parallel_fixture(&[("dev", "alice")]).await;
    let carol = human(&chat, "carol").await;
    let m1 = say(&chat, chat_id, carol, "@alice первое").await;
    let m2 = say(&chat, chat_id, carol, "@alice второе").await;
    let (a, b) = tokio::join!(runtime.handle_message(m1.id), runtime.handle_message(m2.id));
    assert!(a && b);
    // Один агент никогда не был в двух экземплярах одновременно.
    assert_eq!(max.load(Ordering::SeqCst), 1);
    // Оба ответа записаны: вопрос, вопрос, ответ, ответ.
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 4);
}

#[tokio::test]
async fn different_agents_run_in_parallel() {
    let (runtime, users, chat_id, chat, max) =
        parallel_fixture(&[("dev", "alice"), ("docs", "bob")]).await;
    let carol = human(&chat, "carol").await;
    let m1 = say(&chat, chat_id, carol, "@alice задача dev").await;
    let m2 = say(&chat, chat_id, carol, "@bob задача docs").await;
    let _ = users;
    let (a, b) = tokio::join!(runtime.handle_message(m1.id), runtime.handle_message(m2.id));
    assert!(a && b);
    // Разные агенты пересеклись в LLM одновременно.
    assert_eq!(max.load(Ordering::SeqCst), 2);
    assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 4);
}

/// Сообщения занятому агенту ждут его очереди, не занимая слоты общего
/// параллелизма: другой агент стартует сразу, а не после очереди первого.
#[tokio::test]
async fn queued_runs_of_busy_agent_do_not_block_other_agents() {
    let (runtime, _, chat_id, chat, _) =
        parallel_fixture_with_delay(&[("dev", "alice"), ("docs", "bob")], 400).await;
    let runtime = runtime.with_max_concurrent_runs(2);
    let carol = human(&chat, "carol").await;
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
}

/// Пинг-понг агентов без человека ограничен: после `AGA_MAX_AGENT_CHAIN`
/// агентских сообщений подряд следующее никого не вызывает; реплика
/// человека сбрасывает счёт.
#[tokio::test]
async fn long_agent_chain_without_human_stops_triggering() {
    let s = fixture("Готово").await;
    s.say(s.bob, "начинаем").await;
    let limit = crate::chat::max_agent_chain();
    let mut ids = Vec::new();
    for i in 0..=limit {
        let m = agent_says(&s.chat, s.chat_id, s.bob, &format!("@alice шаг {i}")).await;
        ids.push(m.id);
    }
    // limit-е подряд ещё вызывает, limit+1-е — уже нет.
    assert_eq!(s.runtime.route(ids[limit as usize - 1]).await.len(), 1);
    assert!(s.runtime.route(ids[limit as usize]).await.is_empty());
    // Человек вмешался — агентские сообщения снова вызывают.
    s.say(s.bob, "продолжайте").await;
    let next = agent_says(&s.chat, s.chat_id, s.bob, "@alice снова").await;
    assert_eq!(s.runtime.route(next.id).await.len(), 1);
}

/// Упавший прогон (LLM не настроена) отвечает ошибкой в чат и закрывает
/// задачу статусом `failed`, а не оставляет её `running` навсегда.
#[tokio::test]
async fn failed_run_marks_task_failed() {
    let s = fixture("Готово").await;
    s.platform.clear_default_llm().await.unwrap();
    let msg = s.say(s.bob, "@alice сделай").await;
    assert!(s.handle(msg.id).await);
    assert_eq!(
        s.runtime.trace_store.task_statuses().await.unwrap(),
        vec!["failed"]
    );
    let last = s.last().await;
    assert!(last.body.starts_with("Ошибка"), "{}", last.body);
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
    let s = fixture("Готово").await;
    let msg = s.say(s.bob, "@alice дубли?").await;
    let data = json!({"type": "message", "chat_id": s.chat_id, "message_id": msg.id});
    s.runtime.on_event(&data).await;
    s.runtime.on_event(&data).await; // redelivery того же message_id
    for _ in 0..100 {
        if s.messages().await.len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    // Ровно один ответ, несмотря на два события.
    assert_eq!(s.messages().await.len(), 2);
}

#[tokio::test]
async fn message_missed_by_stream_is_caught_up_once_old_ones_are_not() {
    let s = fixture("Готово").await;
    // До старта процесса: старое упоминание рантайм не трогает.
    s.say(s.bob, "@alice старое").await;
    s.runtime.mark_start().await;
    // Стрим не подключён (переподключение, рестарт Centrifugo) — события нет.
    let missed = s.say(s.bob, "@alice пропущенное").await;
    s.runtime.catch_up().await;
    for _ in 0..100 {
        if s.messages().await.len() >= 3 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // Запоздалое событие того же сообщения и повторная догрузка — не дубли.
    let data = json!({"type": "message", "chat_id": s.chat_id, "message_id": missed.id});
    s.runtime.on_event(&data).await;
    s.runtime.catch_up().await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let messages = s.messages().await;
    // Два упоминания + один ответ — на пропущенное, не на старое.
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[2].origin, "agent");
    assert!(messages[2].id > missed.id);
}
