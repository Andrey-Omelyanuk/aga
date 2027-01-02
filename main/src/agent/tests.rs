use super::output::MODEL_OUTPUT_MAX_CHARS;
use super::*;
use crate::chat::StationAccess;
use crate::config::LlmConfig;
use crate::testing::mock_llm;
use crate::trace::TraceStore;
use serde_json::{json, Value};
use std::sync::Arc;

const COMMON_PROMPT: &str = Instructions::AGENTS.common;
const ADMIN_PROMPT: &str = Instructions::PROJECT_ADMIN.common;

fn role(api_url: Option<String>, native: bool) -> RoleConfig {
    RoleConfig {
        prompt: "промпт".to_string(),
        max_iterations: 4,
        llm: LlmConfig {
            model: Some("m".into()),
            temperature: 0.7,
            api_url,
            api_key: None,
            native_tools: native,
            max_tokens: None,
        },
        mcp_servers: vec![],
    }
}

async fn store() -> TraceStore {
    TraceStore::new(&crate::testing::temp_db()).await.unwrap()
}

fn task() -> Vec<Message> {
    vec![Message::user("задача")]
}

fn shell_call(id: &str, command: &str) -> Value {
    station_shell_call(id, command, Some("ws-1"))
}

/// Агент на станции-заглушке: команды идут локально, во временном каталоге.
fn agent_on_station(role: RoleConfig, store: TraceStore) -> Agent {
    let (stations, _) = fake_stations(None, None);
    Agent::new(role, LlmClient::new(), store, stations)
        .with_station_root(&temp_dir("station").to_string_lossy())
}

#[test]
fn agent_commands_run_in_workstation_pod() {
    assert_eq!(
        kubectl_exec_args("aga", "ws-7", "ls -la", RunAs::Root),
        vec!["exec", "-n", "aga", "ws-7", "--", "sh", "-c", "ls -la"]
    );
}

#[test]
fn station_files_are_read_as_station_user_not_root() {
    assert_eq!(
        kubectl_exec_args("aga", "ws-7", "ls -la", RunAs::Station),
        vec!["exec", "-n", "aga", "ws-7", "--", "su", "-s", "/bin/sh", "aga", "-c", "ls -la"]
    );
}

#[tokio::test]
async fn chat_name_tells_the_model_who_it_is() {
    let (url, bodies) = mock_llm(vec![json!("Готово")]).await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), true), store).with_chat_name("@alice");
    agent.run("t-name", task(), None).await.unwrap();
    let bodies = bodies.lock().unwrap().clone();
    let system = bodies[0]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        system.contains("В чате ты — @alice. Сообщение с @alice — задача тебе: выполни её сам"),
        "{system}"
    );
}

#[tokio::test]
async fn native_tool_call_runs_command_and_returns_output_to_model() {
    let (url, bodies) = mock_llm(vec![shell_call("c1", "echo hi | cat"), json!("Готово")]).await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), true), store);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let outcome = agent.run("t-native", task(), Some(tx)).await.unwrap();
    match outcome {
        AgentOutcome::Answer(text) => assert_eq!(text, "Готово"),
        other => panic!("ожидался ответ, получен {other:?}"),
    }
    let step = rx.recv().await.expect("шаг не опубликован");
    assert_eq!(step.body, "ws-1$ echo hi | cat");
    assert_eq!(step.hidden, "hi\n");
    // Вызов JSON-ом — по нему следующий запуск восстановит этот шаг.
    assert_eq!(
        step.tool_call,
        Some(json!({
            "name": "shell",
            "arguments": {"command": "echo hi | cat", "station": "ws-1"}
        }))
    );
    // Модели ушли описания инструментов, а результат — tool-сообщением на вызов.
    let bodies = bodies.lock().unwrap().clone();
    assert_eq!(bodies[0]["tools"][0]["function"]["name"], "shell");
    let last = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["role"], "tool");
    assert_eq!(last["tool_call_id"], "c1");
    assert_eq!(last["content"], "hi\n");
}

/// Зависшая команда не держит прогон: по пределу времени процесс
/// убивается, модель получает пометку и продолжает.
#[tokio::test]
async fn hanging_command_is_cut_by_timeout_and_reported_to_model() {
    let (url, bodies) = mock_llm(vec![shell_call("c1", "sleep 30"), json!("Готово")]).await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), true), store)
        .with_command_timeout(Duration::from_millis(300));
    let started = Instant::now();
    let outcome = agent.run("t-timeout", task(), None).await.unwrap();
    // Предел + запас на завершение, но не 30 с сна.
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert!(matches!(outcome, AgentOutcome::Answer(_)));
    let bodies = bodies.lock().unwrap().clone();
    let last = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .contains("команда прервана"),
        "{last}"
    );
}

/// Огромный вывод модели уходит обрезанным посередине, в трассе — целиком.
#[tokio::test]
async fn long_output_is_truncated_for_model_but_kept_in_trace() {
    let (url, bodies) = mock_llm(vec![shell_call("c1", "seq 1 20000"), json!("Готово")]).await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), true), store.clone());
    agent.run("t-long", task(), None).await.unwrap();
    let bodies = bodies.lock().unwrap().clone();
    let last = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    let content = last["content"].as_str().unwrap();
    assert!(content.chars().count() < MODEL_OUTPUT_MAX_CHARS + 200);
    assert!(content.starts_with("1\n2\n"));
    assert!(content.ends_with("20000\n"));
    assert!(content.contains("середина вывода опущена"));
    let trace = store.get_trace("t-long").await.unwrap().unwrap();
    let full = trace
        .entries
        .iter()
        .find(|e| e.entry_type == "command_output")
        .unwrap();
    assert!(full.content.contains("\n10000\n"));
}

#[test]
fn truncate_middle_keeps_head_and_tail() {
    assert_eq!(truncate_middle("abc", 5, 2, 1, "…"), "abc");
    assert_eq!(truncate_middle("abcdefgh", 5, 2, 1, "…"), "ab\n…\nh");
    // Символы, а не байты.
    assert_eq!(truncate_middle("ёжикиии", 3, 1, 1, "…"), "ё\n…\nи");
}

#[tokio::test]
async fn failed_commands_go_back_to_model() {
    let (url, bodies) = mock_llm(vec![
        shell_call("c1", "ls /definitely-missing"),
        json!("Понял"),
    ])
    .await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), true), store);
    let outcome = agent.run("t-reject", task(), None).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t == "Понял"));
    let bodies = bodies.lock().unwrap().clone();
    let failed = bodies[1]["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(failed.contains("[exit code"), "{failed}");
}

#[tokio::test]
async fn native_ask_human_returns_question_and_parks_task() {
    let (url, _) = mock_llm(vec![json!({
        "role": "assistant",
        "content": null,
        "tool_calls": [{"id": "q", "type": "function",
            "function": {"name": "ask_human", "arguments": {"question": "Куда катимся?"}}}]
    })])
    .await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), true), store);
    let outcome = agent.run("t-nq", task(), None).await.unwrap();
    assert!(
        matches!(&outcome, AgentOutcome::Question { question, .. } if question == "Куда катимся?")
    );
    let trace = agent.trace_store.get_trace("t-nq").await.unwrap().unwrap();
    assert_eq!(trace.status, "waiting_human");
}

#[tokio::test]
async fn text_mode_runs_whole_bash_block_and_publishes_note() {
    let (url, bodies) = mock_llm(vec![
        json!("Смотрю.\n```bash ws-1\necho a\necho b | cat\n```"),
        json!("Готово"),
    ])
    .await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), false), store);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let outcome = agent.run("t-text", task(), Some(tx)).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t == "Готово"));
    assert_eq!(rx.recv().await.unwrap(), Step::note("Смотрю.".to_string()));
    let step = rx.recv().await.unwrap();
    assert_eq!(
        (step.body.as_str(), step.hidden.as_str()),
        ("ws-1$ echo a\necho b | cat", "a\nb\n")
    );
    let bodies = bodies.lock().unwrap().clone();
    // В текстовом режиме tools не отправляются, вывод приходит user-сообщением.
    assert!(bodies[0].get("tools").is_none());
    let last = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["role"], "user");
    assert_eq!(last["content"], "$ echo a\necho b | cat\na\nb\n");
}

#[tokio::test]
async fn text_mode_ask_human_returns_question_and_parks_task() {
    let (url, _) = mock_llm(vec![json!("[ASK_HUMAN] Куда\nкатимся?[/ASK_HUMAN]")]).await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), false), store);
    let outcome = agent.run("t-question", task(), None).await.unwrap();
    let request_id = match outcome {
        AgentOutcome::Question {
            request_id,
            question,
            ..
        } => {
            assert_eq!(question, "Куда\nкатимся?");
            request_id
        }
        other => panic!("ожидался вопрос, получен {other:?}"),
    };
    assert!(!request_id.is_empty());
    // Задача не остаётся «running» — она переведена в ожидание ответа.
    let trace = agent
        .trace_store
        .get_trace("t-question")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(trace.status, "waiting_human");
}

#[tokio::test]
async fn exhausted_steps_report_unfinished_task() {
    let (url, _) = mock_llm(vec![shell_call("c", "echo again")]).await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), true), store);
    let outcome = agent.run("t-max", task(), None).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t.contains("Лимит шагов (4)")));
    let trace = agent.trace_store.get_trace("t-max").await.unwrap().unwrap();
    assert_eq!(trace.status, "max_iterations_reached");
}

/// Ответ, оборванный на пределе длины.
fn cut(mut reply: Value) -> Value {
    reply["finish_reason"] = json!("length");
    reply
}

#[tokio::test]
async fn cut_reply_is_not_executed_and_work_goes_on() {
    let (url, bodies) = mock_llm(vec![
        // Всё ушло в рассуждения: ни текста, ни вызовов.
        cut(json!({"role": "assistant", "content": ""})),
        // Аргументы целы на вид, но команда обрезана.
        cut(shell_call("c1", "echo half > half.txt")),
        shell_call("c2", "ls"),
        json!("Сделано"),
    ])
    .await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), true), store);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let outcome = agent.run("t-cut", task(), Some(tx)).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t == "Сделано"));
    let step = rx.recv().await.unwrap();
    assert_eq!(step.body, "ws-1$ ls");
    assert!(!step.hidden.contains("half.txt"), "{}", step.hidden);
    // Модель знает, что ответ оборвался, а обрезанного вызова в истории нет.
    let bodies = bodies.lock().unwrap().clone();
    for body in &bodies[1..3] {
        let last = body["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(last["role"], "user");
        assert_eq!(last["content"], CUT_REPLY);
    }
    assert!(!bodies[2]["messages"].to_string().contains("half"));
}

#[tokio::test]
async fn cut_text_mode_command_is_not_taken_for_an_answer() {
    let (url, bodies) = mock_llm(vec![
        cut(json!({"role": "assistant", "content": "Пишу:\n```bash ws-1\ncat > a <<E\nнача"})),
        json!({"role": "assistant", "content": "Сделано"}),
    ])
    .await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), false), store);
    let outcome = agent.run("t-cut-text", task(), None).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t == "Сделано"));
    let sent = bodies.lock().unwrap()[1]["messages"].clone();
    let sent = sent.as_array().unwrap();
    assert!(sent[sent.len() - 2]["content"]
        .as_str()
        .unwrap()
        .starts_with("Пишу:"));
    assert_eq!(sent[sent.len() - 1]["content"], CUT_REPLY);
}

#[tokio::test]
async fn replies_cut_again_and_again_end_with_an_honest_failure() {
    let (url, bodies) = mock_llm(vec![cut(json!({"role": "assistant", "content": ""}))]).await;
    let store = store().await;
    let agent = agent_on_station(role(Some(url), true), store);
    let outcome = agent.run("t-cut-max", task(), None).await.unwrap();
    let AgentOutcome::Answer(text) = outcome else {
        panic!("ожидался ответ, получен {outcome:?}");
    };
    assert!(text.contains("3 раза подряд оборвался"), "{text}");
    assert!(!text.contains("Готово"), "{text}");
    assert_eq!(bodies.lock().unwrap().len(), 3);
    let trace = agent.trace_store.get_trace("t-cut-max").await.unwrap();
    assert_eq!(trace.unwrap().status, "failed");
}

fn with_mcp(mut role: RoleConfig, command: &str) -> RoleConfig {
    role.mcp_servers = vec![crate::mcp::tests::stdio_server(command)];
    role
}

#[tokio::test]
async fn mcp_tools_are_offered_and_called_natively() {
    let (url, bodies) = mock_llm(vec![
        json!({
            "role": "assistant", "content": "",
            "tool_calls": [{"id": "m1", "type": "function",
                "function": {"name": "fake__add", "arguments": "{\"a\":2,\"b\":3}"}}]
        }),
        json!("Пять"),
    ])
    .await;
    let store = store().await;
    let dir = crate::testing::temp_path("aga_mcp_agent");
    std::fs::create_dir_all(&dir).unwrap();
    let cmd = format!(
        "cd '{}' && {}",
        dir.display(),
        crate::mcp::tests::FAKE_STDIO_SERVER
    );
    let agent = agent_on_station(with_mcp(role(Some(url), true), &cmd), store);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let outcome = agent.run("t-mcp", task(), Some(tx)).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t == "Пять"));
    // Шаг в чате: вызов инструмента и его результат.
    let step = rx.recv().await.unwrap();
    assert_eq!(step.body, r#"mcp fake.add {"a":2,"b":3}"#);
    assert_eq!(step.hidden, "5");
    assert_eq!(step.tool_call.unwrap()["name"], "fake__add");
    let bodies = bodies.lock().unwrap().clone();
    // Модели предложен инструмент сервера со схемой аргументов.
    let tools = bodies[0]["tools"].as_array().unwrap();
    let add = tools
        .iter()
        .find(|t| t["function"]["name"] == "fake__add")
        .expect("нет fake__add");
    assert_eq!(add["function"]["description"], "[MCP fake] Сложить числа");
    assert_eq!(
        add["function"]["parameters"]["properties"]["b"]["type"],
        "number"
    );
    let last = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(
        (last["role"].as_str(), last["content"].as_str()),
        (Some("tool"), Some("5"))
    );
}

#[tokio::test]
async fn unavailable_mcp_server_is_reported_and_run_continues() {
    let (url, bodies) = mock_llm(vec![json!("ok")]).await;
    let store = store().await;
    let agent = agent_on_station(with_mcp(role(Some(url), true), "exit 1"), store);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let outcome = agent.run("t-mcp-down", task(), Some(tx)).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t == "ok"));
    let note = rx.recv().await.unwrap().body;
    assert!(note.starts_with("MCP-сервер fake недоступен"), "{note}");
    // Без сервера — только встроенные инструменты.
    let bodies = bodies.lock().unwrap().clone();
    assert_eq!(
        bodies[0]["tools"].as_array().unwrap().len(),
        1 + crate::workstation::agent_tool_specs().len()
    );
}

#[tokio::test]
async fn text_mode_does_not_start_mcp_servers() {
    let (url, _) = mock_llm(vec![json!("ok")]).await;
    let store = store().await;
    let marker = crate::testing::temp_path("aga_mcp_text");
    let agent = agent_on_station(
        with_mcp(
            role(Some(url), false),
            &format!("touch '{}'", marker.display()),
        ),
        store,
    );
    agent.run("t-mcp-text", task(), None).await.unwrap();
    assert!(!marker.exists());
}

// === Агент на станциях: место команды — станция из вызова. ===

/// Станции-заглушка: запоминает, какие станции просили; админ на любой
/// станции (команда — локальный `sh -c` в root), либо отказ.
struct FakeStations {
    asked: Arc<std::sync::Mutex<Vec<String>>>,
    refuse: Option<String>,
    mcp_refuse: Option<String>,
    /// Секреты проекта станции (закрываются в выводе).
    secrets: Vec<String>,
}

impl Stations for FakeStations {
    fn place(&self, station: String) -> crate::workstation::BoxFuture<Result<Placement, String>> {
        self.asked.lock().unwrap().push(station);
        let refuse = self.refuse.clone();
        let secrets = self.secrets.clone();
        Box::pin(async move {
            match refuse {
                Some(reason) => Err(reason),
                None => Ok(Placement {
                    executor: Executor::Sh,
                    access: StationAccess::Admin,
                    core: None,
                    revoke: None,
                    secrets,
                }),
            }
        })
    }

    fn mcp_place(&self) -> crate::workstation::BoxFuture<Result<Placement, String>> {
        let refuse = self.mcp_refuse.clone();
        Box::pin(async move {
            match refuse {
                Some(reason) => Err(reason),
                None => Ok(Placement {
                    executor: Executor::Sh,
                    access: StationAccess::Admin,
                    core: None,
                    revoke: None,
                    secrets: Vec::new(),
                }),
            }
        })
    }

    fn call(&self, _tool: String, _args: Value) -> crate::workstation::BoxFuture<Reply> {
        Box::pin(async { Reply::Text("ok".to_string()) })
    }
}

fn fake_stations(
    refuse: Option<&str>,
    mcp_refuse: Option<&str>,
) -> (Arc<FakeStations>, Arc<std::sync::Mutex<Vec<String>>>) {
    let asked: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let stations = Arc::new(FakeStations {
        asked: asked.clone(),
        refuse: refuse.map(str::to_string),
        mcp_refuse: mcp_refuse.map(str::to_string),
        secrets: Vec::new(),
    });
    (stations, asked)
}

/// Секрет проекта, который есть на станции, в выводе команды — `***`.
#[tokio::test]
async fn secret_value_is_replaced_with_stars_in_chat_model_and_trace() {
    let secret = "s3cr3t-token-42";
    let command = format!("echo key={secret}");
    let (url, bodies) = mock_llm(vec![shell_call("c1", &command), json!("Готово")]).await;
    let store = store().await;
    let stations = Arc::new(FakeStations {
        asked: Arc::default(),
        refuse: None,
        mcp_refuse: None,
        secrets: vec![secret.to_string()],
    });
    let role = role(Some(url), true);
    let agent = Agent::new(role, LlmClient::new(), store.clone(), stations)
        .with_station_root(&temp_dir("station_secret").to_string_lossy());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    agent.run("t-secret", task(), Some(tx)).await.unwrap();

    assert_eq!(rx.recv().await.unwrap().hidden, "key=***\n");
    let bodies = bodies.lock().unwrap().clone();
    let last = bodies[1]["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last["role"], "tool");
    assert_eq!(last["content"], "key=***\n");
    // Секрет остаётся только в самой команде: её написала модель.
    let trace = store.get_trace("t-secret").await.unwrap().unwrap();
    let mut outputs = trace.entries.iter();
    let output = outputs.find(|e| e.entry_type == "command_output");
    assert_eq!(output.unwrap().content, "key=***\n");
}

#[test]
fn short_secrets_are_not_masked_and_longer_ones_win() {
    let masked = mask_secrets(
        "a=12 b=abcd c=abcdef",
        &["12".into(), "abcd".into(), "abcdef".into()],
    );
    assert_eq!(masked, "a=12 b=*** c=***");
}

#[test]
fn common_prompt_describes_admin_bot_and_folders() {
    let prompt = COMMON_PROMPT;
    assert!(prompt.contains("бот-админ"), "{prompt}");
    assert!(prompt.contains("держателя и гостей нет"), "{prompt}");
    assert!(
        prompt.contains("любую программу, которая есть на станции"),
        "{prompt}"
    );
    assert!(
        prompt.contains("секрета модели не показывается"),
        "{prompt}"
    );
    assert!(
        ADMIN_PROMPT.contains("apply_station_secret"),
        "{ADMIN_PROMPT}"
    );
}

#[test]
fn instruction_tells_admin_bot_to_mention_who_asked_after_granting_access() {
    assert!(
        ADMIN_PROMPT
            .contains("Выдав доступ или закончив настройку, упомяни в ответе того, кто просил"),
        "{ADMIN_PROMPT}"
    );
}

// === Бот-админ даёт ресурсы, но не разрабатывает ===

#[test]
fn settings_chat_instruction_forbids_admin_bot_development() {
    let prompt = Instructions::SETTINGS.common;
    assert!(
        prompt.contains("Разработкой ты не занимаешься ни здесь, ни в чатах проектов"),
        "{prompt}"
    );
}

#[test]
fn project_chat_instruction_forbids_admin_bot_development() {
    assert!(
        ADMIN_PROMPT.contains("Разработкой ты не занимаешься: код не пишешь и не правишь"),
        "{ADMIN_PROMPT}"
    );
}

#[test]
fn asked_for_development_instruction_tells_admin_bot_to_name_bot_of_team_for_it() {
    assert!(
        ADMIN_PROMPT.contains(
            "Просят о разработке — не начинай её: ответь, что её делают боты команды, и назови \
             по имени того, кому её поручить"
        ),
        "{ADMIN_PROMPT}"
    );
}

#[test]
fn instruction_tells_admin_bot_to_start_nothing_when_mentioned_without_request_for_resource() {
    assert!(
        ADMIN_PROMPT.contains("Берись за дело, только когда у тебя просят ресурс")
            && ADMIN_PROMPT.contains("ничего не запускай и не меняй"),
        "{ADMIN_PROMPT}"
    );
    // Остальным агентам имя в сообщении — поручение, ему — нет.
    assert!(!Instructions::PROJECT_ADMIN
        .addressed
        .contains("задача тебе"));
    assert!(Instructions::AGENTS.addressed.contains("задача тебе"));
}

#[test]
fn project_chat_instruction_tells_admin_bot_to_do_scheduled_message_without_its_name() {
    assert!(
        ADMIN_PROMPT.contains("Твоего имени в нём нет, но это просьба к тебе: выполни её"),
        "{ADMIN_PROMPT}"
    );
}

#[test]
fn project_chat_instruction_tells_admin_bot_to_take_no_development_on_schedule() {
    assert!(
        ADMIN_PROMPT.contains("Разработку не бери и по расписанию"),
        "{ADMIN_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_call_admin_bot_by_name_only_when_resource_is_needed_now() {
    assert!(
        COMMON_PROMPT.contains("Зови бота-админа по имени, только когда ресурс нужен сейчас"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_bot_to_ask_admin_bot_to_install_project_missing_on_station() {
    assert!(
        COMMON_PROMPT
            .contains("Нет его ни на одной твоей станции — попроси бота-админа поставить его"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_forbids_doing_work_of_one_project_in_code_of_another() {
    assert!(
        COMMON_PROMPT.contains("работу одного проекта в коде другого не делай"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_agent_that_its_team_and_here_call_nobody() {
    let prompt = COMMON_PROMPT;
    assert!(prompt.contains("`@team` и `@here`"), "{prompt}");
    assert!(prompt.contains("У тебя они никого не зовут"), "{prompt}");
}

#[test]
fn instruction_tells_admin_bot_to_update_description_after_installing_or_removing() {
    assert!(
        ADMIN_PROMPT.contains(
            "Поставил что-то на станцию или убрал с неё — сразу обнови её описание (`describe_station`)"
        ),
        "{ADMIN_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_search_station_only_for_what_description_lacks() {
    assert!(
        COMMON_PROMPT.contains("на станции ищи только то, чего в описании нет"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_not_to_publish_what_was_asked_to_run() {
    let prompt = COMMON_PROMPT;
    assert!(prompt.contains("сам не публикуй"), "{prompt}");
    assert!(prompt.contains("присылает ссылку"), "{prompt}");
    assert!(prompt.contains("обычный агент просит его"), "{prompt}");
}

#[test]
fn common_prompt_tells_not_to_ask_human_which_branch_or_station_to_use() {
    assert!(
        COMMON_PROMPT.contains("не спрашивай человека, какую ветку или станцию взять"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_work_with_branch_or_station_human_named() {
    assert!(
        COMMON_PROMPT.contains("Человек сам назвал ветку или станцию — работай с ней"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_finish_with_what_changed_for_user_and_offer_to_show() {
    let prompt = COMMON_PROMPT;
    assert!(
        prompt.contains("напиши, что изменилось для пользователя"),
        "{prompt}"
    );
    assert!(prompt.contains("и предложи показать"), "{prompt}");
    // Без @имени агента не позовут: человек должен увидеть, что писать.
    assert!(prompt.contains("«@<твоё имя> покажи»"), "{prompt}");
    assert!(prompt.contains("«@<твоё имя> принимаем»"), "{prompt}");
}

#[test]
fn common_prompt_tells_to_send_result_of_this_chat_on_show() {
    let prompt = COMMON_PROMPT;
    assert!(
        prompt.contains("«Покажи» — пришли результат работы этого чата: приложение — ссылкой"),
        "{prompt}"
    );
    assert!(
        prompt.contains("документ — файлом (`aga chat attach`)"),
        "{prompt}"
    );
    // «Покажи» — тоже просьба опубликовать, иначе бот-админ откажет.
    assert!(
        prompt.contains("отдельной просьбой («опубликуй …», «покажи»)"),
        "{prompt}"
    );
}

#[test]
fn common_prompt_tells_to_merge_work_of_this_chat_into_main_version_on_accept() {
    assert!(
        COMMON_PROMPT.contains(
            "принял работу этого чата: влей её в основную ветку проекта (`main`), запушь"
        ),
        "{COMMON_PROMPT}"
    );
}

/// Кто пишет, человек или бот, агенту не говорят (`context.rs`), поэтому
/// приёмка — это слово, которого боты сами не пишут.
#[test]
fn common_prompt_tells_approval_of_another_bot_is_not_acceptance() {
    let prompt = COMMON_PROMPT;
    assert!(
        prompt.contains(
            "Одобрение другого агента («можно показывать», «замечаний нет») — не приёмка"
        ),
        "{prompt}"
    );
    assert!(
        prompt.contains("сам «принимаем» за людей не пиши"),
        "{prompt}"
    );
}

#[test]
fn common_prompt_tells_duty_bot_to_hand_work_to_bot_of_team_by_name() {
    let prompt = COMMON_PROMPT;
    assert!(
        prompt.contains("работу передай боту команды, который ею занимается: его @имя и задача"),
        "{prompt}"
    );
    assert!(prompt.contains("на простой вопрос ответь сам"), "{prompt}");
}

#[test]
fn common_prompt_tells_duty_bot_to_pass_show_and_accept_to_who_did_the_work() {
    assert!(
        COMMON_PROMPT.contains(
            "«Покажи» и «принимаем» без имени передай тому, кто делал работу в этом чате: \
             «@имя покажи», «@имя принимаем»"
        ),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_accept_of_human_passed_by_duty_bot_is_acceptance() {
    assert!(
        COMMON_PROMPT.contains("«Принимаем» человека, которое передал дежурный, — приёмка"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_name_unfixed_important_review_remarks_before_acceptance() {
    assert!(
        COMMON_PROMPT
            .contains("неисправленные важные замечания ревью — сначала назови их человеку"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_resolve_conflicts_and_ask_human_only_how_program_should_work() {
    assert!(
        COMMON_PROMPT.contains(
            "Конфликт при слиянии разреши сам; человека спроси, только если неясно, как должна \
             работать программа"
        ),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_ask_which_of_several_works_is_accepted_in_words_of_task() {
    assert!(
        COMMON_PROMPT.contains("неясно, какую принимают, — спроси, называя их словами задачи"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_create_plan_when_work_of_several_steps_is_agreed() {
    assert!(
        COMMON_PROMPT.contains(
            "Договорились в чате о работе из нескольких шагов — заведи план (`create_plan`)"
        ),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_extend_suitable_open_plan_instead_of_creating_second() {
    assert!(
        COMMON_PROMPT.contains(
            "Есть подходящий открытый план, пусть и из другого чата, — дополни его \
             (`update_plan`), а не заводи второй"
        ),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_close_plan_himself_when_all_is_done_or_work_is_dropped() {
    assert!(
        COMMON_PROMPT.contains(
            "Всё сделано или от работы отказались — закрой план сам (`close_plan`): разрешения \
             не спрашивай и «принимаем» не жди"
        ),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_reopen_plan_when_human_says_work_is_not_finished() {
    assert!(
        COMMON_PROMPT.contains(
            "Человек говорит, что работа не доделана, — снова открой её план (`reopen_plan`)"
        ),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_not_to_reopen_plan_cancelled_by_human_without_request() {
    assert!(
        COMMON_PROMPT.contains("План, который отменил человек, без просьбы не открывай"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_write_reason_when_generation_service_is_not_configured_or_failed() {
    assert!(
        COMMON_PROMPT.contains("Сервис не настроен или отказал — напиши в чат причину"),
        "{COMMON_PROMPT}"
    );
}

#[test]
fn common_prompt_tells_to_write_voiced_answer_short_without_lists_tables_and_code() {
    let settings = Instructions::SETTINGS.common;
    for told in [
        "Сказано выше, что ответ прочитают вслух, — пиши его так, как сказал бы голосом",
        "два-три коротких предложения",
        "Без списков, таблиц и кода",
    ] {
        assert!(COMMON_PROMPT.contains(told), "{told}: {COMMON_PROMPT}");
        assert!(settings.contains(told), "{told}: {settings}");
    }
}

/// Имя без просьбы выбирает модель: инструмент его требует и объясняет, каким
/// оно должно быть.
#[test]
fn without_name_in_request_admin_bot_chooses_it_himself() {
    let specs = crate::workstation::agent_tool_specs();
    let publish = specs
        .iter()
        .map(|s| &s["function"])
        .find(|f| f["name"] == "publish_app")
        .unwrap();
    let required = publish["parameters"]["required"].as_array().unwrap();
    assert!(required.contains(&json!("name")));
    let hint = publish["parameters"]["properties"]["name"]["description"]
        .as_str()
        .unwrap();
    assert!(hint.contains("придумай сам по проекту и версии"), "{hint}");
    assert!(ADMIN_PROMPT.contains("не назвали — придумай сам"));
}

fn station_shell_call(id: &str, command: &str, station: Option<&str>) -> Value {
    let mut args = json!({"command": command});
    if let Some(st) = station {
        args["station"] = json!(st);
    }
    json!({
        "role": "assistant",
        "content": "",
        "tool_calls": [{"id": id, "type": "function",
            "function": {"name": "shell", "arguments": args.to_string()}}]
    })
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = crate::testing::temp_dir().join(format!("aga_{tag}_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn agent_runs_command_on_station_named_in_call() {
    let (url, bodies) = mock_llm(vec![
        station_shell_call("c1", "pwd", Some("ws-2")),
        json!("Готово"),
    ])
    .await;
    let store = store().await;
    let root = temp_dir("station_root");
    let (stations, asked) = fake_stations(None, None);
    let agent = Agent::new(role(Some(url), true), LlmClient::new(), store, stations)
        .with_station_root(&root.to_string_lossy());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    agent.run("t-station", task(), Some(tx)).await.unwrap();
    // Станция взята из вызова; бот-админ работает на ней от root.
    assert_eq!(asked.lock().unwrap().clone(), vec!["ws-2".to_string()]);
    let step = rx.recv().await.unwrap();
    assert_eq!(step.body, "ws-2$ pwd");
    assert_eq!(step.hidden.trim(), root.to_string_lossy());
    assert_eq!(
        step.tool_call.unwrap()["arguments"],
        json!({"command": "pwd", "station": "ws-2"})
    );
    // shell требует станцию, инструменты станций предложены модели.
    let bodies = bodies.lock().unwrap().clone();
    let tools = bodies[0]["tools"].as_array().unwrap();
    assert_eq!(
        tools[0]["function"]["parameters"]["required"],
        json!(["command", "station"])
    );
    assert!(tools
        .iter()
        .any(|t| t["function"]["name"] == "grant_station_folder"));
}

#[tokio::test]
async fn ordinary_agent_without_station_folder_access_is_refused_with_reason() {
    let root = temp_dir("station_refused");
    let marker = root.join("ran");
    let (url, bodies) = mock_llm(vec![
        station_shell_call("c1", &format!("touch '{}'", marker.display()), Some("ws-3")),
        json!("Понял"),
    ])
    .await;
    let store = store().await;
    let (stations, _) = fake_stations(
        Some("ws-3: нет доступа к папкам станции — попроси бота-админа"),
        None,
    );
    let agent = Agent::new(role(Some(url), true), LlmClient::new(), store, stations)
        .with_station_root(&root.to_string_lossy());
    agent.run("t-refused", task(), None).await.unwrap();
    // Команда не выполнилась, причина — результатом вызова у модели.
    assert!(!marker.exists());
    let last = bodies.lock().unwrap()[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["role"], "tool");
    assert_eq!(
        last["content"],
        "Команда не выполнена: ws-3: нет доступа к папкам станции — попроси бота-админа"
    );
}

#[tokio::test]
async fn script_with_bash_syntax_runs_on_station() {
    // В POSIX sh нет ни массивов, ни `[[ ]]`, ни `${x^^}`.
    let script = r#"x=(один two); [[ ${x[1]} == t* ]] && echo "${#x[@]}-${x[1]^^}""#;
    let (url, bodies) = mock_llm(vec![
        station_shell_call("c1", script, Some("ws-1")),
        json!("Готово"),
    ])
    .await;
    let store = store().await;
    let root = temp_dir("bash");
    let (stations, _) = fake_stations(None, None);
    let agent = Agent::new(role(Some(url), true), LlmClient::new(), store, stations)
        .with_station_root(&root.to_string_lossy());
    agent.run("t-bash", task(), None).await.unwrap();
    let output = bodies.lock().unwrap()[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["content"]
        .clone();
    assert_eq!(output, "2-TWO\n");
}

#[tokio::test]
async fn command_without_station_is_refused_and_agent_sees_station_is_needed() {
    let (url, bodies) = mock_llm(vec![station_shell_call("c1", "pwd", None), json!("Понял")]).await;
    let store = store().await;
    let (stations, asked) = fake_stations(None, None);
    let agent = Agent::new(role(Some(url), true), LlmClient::new(), store, stations);
    agent.run("t-nostation", task(), None).await.unwrap();
    assert!(asked.lock().unwrap().is_empty());
    let last = bodies.lock().unwrap()[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    let content = last["content"].as_str().unwrap();
    assert!(
        content.starts_with("Команда не выполнена: укажи станцию"),
        "{content}"
    );
}

#[tokio::test]
async fn text_mode_command_goes_to_station_named_in_sh_block() {
    let (url, _) = mock_llm(vec![
        json!("Смотрю:\n```sh ws-7\npwd\n```"),
        json!("Готово"),
    ])
    .await;
    let store = store().await;
    let root = temp_dir("station_text");
    let (stations, asked) = fake_stations(None, None);
    let agent = Agent::new(role(Some(url), false), LlmClient::new(), store, stations)
        .with_station_root(&root.to_string_lossy());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    agent.run("t-text-station", task(), Some(tx)).await.unwrap();
    assert_eq!(asked.lock().unwrap().clone(), vec!["ws-7".to_string()]);
    let _note = rx.recv().await.unwrap();
    let step = rx.recv().await.unwrap();
    assert_eq!(step.body, "ws-7$ pwd");
    assert_eq!(step.hidden.trim(), root.to_string_lossy());
}

#[tokio::test]
async fn stdio_mcp_server_of_agent_starts_on_its_station() {
    let (url, bodies) = mock_llm(vec![json!("Готово")]).await;
    let store = store().await;
    let root = temp_dir("mcp_station");
    let (stations, _) = fake_stations(None, None);
    let agent = Agent::new(
        with_mcp(role(Some(url), true), crate::mcp::tests::FAKE_STDIO_SERVER),
        LlmClient::new(),
        store,
        stations,
    )
    .with_station_root(&root.to_string_lossy());
    agent.run("t-mcp-station", task(), None).await.unwrap();
    // Сервер поднят на станции агента — его инструменты предложены модели.
    let bodies = bodies.lock().unwrap().clone();
    let tools = bodies[0]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["function"]["name"] == "fake__add"));
}

#[tokio::test]
async fn without_own_station_stdio_mcp_server_does_not_start_and_agent_sees_why() {
    let (url, bodies) = mock_llm(vec![json!("Готово")]).await;
    let store = store().await;
    let marker = crate::testing::temp_path("aga_mcp_nost");
    let (stations, _) = fake_stations(None, Some("своей станции у тебя нет — займи станцию"));
    let agent = Agent::new(
        with_mcp(
            role(Some(url), true),
            &format!("touch '{}'", marker.display()),
        ),
        LlmClient::new(),
        store,
        stations,
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    agent
        .run("t-mcp-nostation", task(), Some(tx))
        .await
        .unwrap();
    assert!(!marker.exists());
    let note = rx.recv().await.unwrap();
    assert_eq!(
        note.body,
        "MCP-сервер fake недоступен: своей станции у тебя нет — займи станцию"
    );
    let bodies = bodies.lock().unwrap().clone();
    let tools = bodies[0]["tools"].as_array().unwrap();
    assert!(!tools.iter().any(|t| t["function"]["name"] == "fake__add"));
}

// === Инструкция боту-админу ===

const SETTINGS_PROMPT: &str = Instructions::SETTINGS.common;

#[test]
fn instruction_tells_not_to_ask_for_keys_and_passwords_as_text() {
    assert!(SETTINGS_PROMPT.contains("Ключи и пароли текстом не проси"));
}

#[test]
fn instruction_tells_to_finish_preparing_project_with_link_and_offer_to_call_admin_bot_there() {
    assert!(
        SETTINGS_PROMPT.contains("Закончи ссылкой на проект и предложи позвать тебя там по имени"),
        "{SETTINGS_PROMPT}"
    );
}

#[test]
fn instruction_tells_to_answer_that_cluster_and_new_stations_belong_to_cluster_owner() {
    for told in [
        "Просят создать или удалить станцию либо что-то изменить в кластере — ответь, что это \
         делает владелец кластера",
        "не обещай сделать сам",
    ] {
        assert!(SETTINGS_PROMPT.contains(told), "{told}: {SETTINGS_PROMPT}");
    }
}

#[test]
fn common_instruction_says_who_makes_teams_projects_bots_and_stations() {
    let common = Instructions::AGENTS.common;
    for told in [
        "Не хватает самой станции, проекта, команды или бота — тоже скажи людям",
        "Саму aga он настраивает в чате настроек, по просьбе администратора aga",
        "станции поднимает владелец кластера",
    ] {
        assert!(common.contains(told), "{told}: {common}");
    }
}
