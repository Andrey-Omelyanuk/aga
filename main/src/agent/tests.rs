use super::output::MODEL_OUTPUT_MAX_CHARS;
use super::*;
use crate::chat::StationAccess;
use crate::config::LlmConfig;
use crate::trace::TraceStore;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn role(tools: &[&str], api_url: Option<String>, native: bool) -> RoleConfig {
    RoleConfig {
        prompt: "промпт".to_string(),
        tools: tools.iter().map(|s| s.to_string()).collect(),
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

async fn store() -> (TraceStore, std::path::PathBuf) {
    let file =
        crate::testing::temp_dir().join(format!("aga_agent_test_{}.db", uuid::Uuid::new_v4()));
    let store = TraceStore::new(&file.to_string_lossy()).await.unwrap();
    (store, file)
}

/// Мок LLM с последовательностью ответов (после исчерпания — последний).
/// Строка — ответ текстом, объект — сообщение ассистента целиком (с
/// tool_calls). Тела запросов записываются.
type Bodies = Arc<std::sync::Mutex<Vec<serde_json::Value>>>;
async fn mock_llm_seq(
    answers: Vec<serde_json::Value>,
) -> (String, tokio::task::JoinHandle<()>, Bodies) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let idx = Arc::new(AtomicUsize::new(0));
    let bodies: Bodies = Arc::default();
    let bodies2 = bodies.clone();
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<serde_json::Value>| {
            let answers = answers.clone();
            let idx = Arc::clone(&idx);
            bodies2.lock().unwrap().push(body);
            async move {
                let i = idx.fetch_add(1, Ordering::SeqCst).min(answers.len() - 1);
                let message = match &answers[i] {
                    serde_json::Value::String(text) => {
                        serde_json::json!({"role": "assistant", "content": text})
                    }
                    other => other.clone(),
                };
                axum::Json(serde_json::json!({ "choices": [{ "message": message }] }))
            }
        }),
    );
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/v1"), handle, bodies)
}

fn task() -> Vec<Message> {
    vec![Message::user("задача")]
}

fn shell_call(id: &str, command: &str) -> serde_json::Value {
    serde_json::json!({
        "role": "assistant",
        "content": "",
        "tool_calls": [{"id": id, "type": "function",
            "function": {"name": "shell", "arguments": serde_json::json!({"command": command}).to_string()}}]
    })
}

async fn cleanup(file: &std::path::PathBuf) {
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(format!("{}-wal", file.display()));
    let _ = std::fs::remove_file(format!("{}-shm", file.display()));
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

#[test]
fn agent_executes_only_tools_from_its_list() {
    let tools: Vec<String> = ["git", "make", "docker"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    // Инструменты списка — можно, с подкомандами тоже.
    assert!(command_allowed(&tools, "git status").is_ok());
    assert!(command_allowed(&tools, "make build").is_ok());
    assert!(command_allowed(&tools, "docker-compose up -d").is_ok());
    // Всё остальное — нельзя.
    assert_eq!(command_allowed(&tools, "rm -rf src"), Err("rm".into()));
    assert_eq!(command_allowed(&tools, "cargo test"), Err("cargo".into()));
}

#[test]
fn every_command_of_pipeline_and_chain_is_checked() {
    let tools: Vec<String> = ["git", "head", "make", "cat", "grep", "ls"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    // Пайпы, цепочки и перенаправления разрешены — проверяется каждая команда.
    assert!(command_allowed(&tools, "git log | head -5").is_ok());
    assert!(command_allowed(&tools, "cd src && make build; ls 2>/dev/null").is_ok());
    assert!(command_allowed(&tools, "FOO=1 make test > out.txt 2>&1").is_ok());
    assert!(command_allowed(&tools, "if test -f x; then make; fi").is_ok());
    assert_eq!(command_allowed(&tools, "git log | wc -l"), Err("wc".into()));
    assert_eq!(command_allowed(&tools, "ls && rm x"), Err("rm".into()));
    // Подстановка команды тоже проверяется, её аргументы — нет.
    assert_eq!(command_allowed(&tools, "ls $(rm x) foo"), Err("rm".into()));
    assert!(command_allowed(&tools, "ls $(git ls-files) foo").is_ok());
    // Операторы внутри кавычек — не разделители.
    assert!(command_allowed(&tools, "grep 'a|b; rm' file").is_ok());
    assert!(command_allowed(&tools, "git commit -m \"fix && rm\"").is_ok());
    // Тело heredoc — данные, не команды; комментарии пропускаются.
    assert!(command_allowed(
        &tools,
        "cat > f.rs <<'EOF'\nfn main() {}\nrm all\nEOF\nls # rm"
    )
    .is_ok());
    assert_eq!(
        command_allowed(&tools, "cat > f <<EOF\nx\nEOF\nrm f"),
        Err("rm".into())
    );
}

#[test]
fn substitution_inside_double_quotes_is_checked() {
    let tools: Vec<String> = ["git", "cat", "ls", "date"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let rm = || Err("rm".to_string());
    assert_eq!(command_allowed(&tools, r#"echo "$(rm x)""#), rm());
    assert_eq!(command_allowed(&tools, r#"echo "a `rm x` b""#), rm());
    assert_eq!(
        command_allowed(&tools, r#"echo "$(git log "$(rm x)")""#),
        rm()
    );
    assert_eq!(command_allowed(&tools, r#"echo "${A:-$(rm x)}""#), rm());
    assert_eq!(command_allowed(&tools, r#"X="$(rm x)" ls"#), rm());
    assert_eq!(command_allowed(&tools, r#"echo "$( (ls) && rm x)""#), rm());
    assert_eq!(command_allowed(&tools, r#"ls > "$(rm x)""#), rm());
    assert_eq!(command_allowed(&tools, r#"echo "$(date)"; rm x"#), rm());
    // Разрешённые команды в подстановке — можно, текст вокруг — не команды.
    assert!(command_allowed(&tools, r#"echo "rm: $(date) (rm)" rm"#).is_ok());
    assert!(command_allowed(&tools, r#"X="$(git rev-parse HEAD)/rm" ls"#).is_ok());
    // Экранированное, в одинарных кавычках и арифметика — не подстановка.
    assert!(command_allowed(&tools, r#"echo "\$(rm x) \`rm\`" '$(rm x)'"#).is_ok());
    assert!(command_allowed(&tools, r#"echo "$((1 + 2))""#).is_ok());
    // Частый приём моделей: сообщение коммита из heredoc с кавычками и скобками.
    let commit = "git commit -m \"$(cat <<'EOF'\nfix: don't rm (a) :)\nrm x\nEOF\n)\" && ls";
    assert!(command_allowed(&tools, commit).is_ok());
    assert_eq!(command_allowed(&tools, &format!("{commit}; rm x")), rm());
    // Имя команды из подстановки не проверить — отказ.
    assert!(command_allowed(&tools, "$(git config x) y").is_err());
    assert!(command_allowed(&tools, r#""$(git config x)" y"#).is_err());
    assert!(command_allowed(&tools, &"(".repeat(1_000_000)).is_err());
    // Незакрытые кавычки и подстановки не зацикливают разбор.
    assert!(command_allowed(&tools, r#"echo "$(ls"#).is_ok());
}

#[tokio::test]
async fn chat_name_tells_the_model_who_it_is() {
    let (url, llm, bodies) = mock_llm_seq(vec![serde_json::json!("Готово")]).await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        role(&["echo"], Some(url), true),
        LlmClient::new(),
        store,
        Executor::Sh,
    )
    .with_chat_name("@alice");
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
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn native_tool_call_runs_command_and_returns_output_to_model() {
    let (url, llm, bodies) = mock_llm_seq(vec![
        shell_call("c1", "echo hi | cat"),
        serde_json::json!("Готово"),
    ])
    .await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        role(&["echo", "cat"], Some(url), true),
        LlmClient::new(),
        store,
        Executor::Sh,
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let outcome = agent.run("t-native", task(), Some(tx)).await.unwrap();
    match outcome {
        AgentOutcome::Answer(text) => assert_eq!(text, "Готово"),
        other => panic!("ожидался ответ, получен {other:?}"),
    }
    let step = rx.recv().await.expect("шаг не опубликован");
    assert_eq!(step.body, "echo hi | cat");
    assert_eq!(step.hidden, "hi\n");
    // Вызов JSON-ом — по нему следующий запуск восстановит этот шаг.
    assert_eq!(
        step.tool_call,
        Some(serde_json::json!({"name": "shell", "arguments": {"command": "echo hi | cat"}}))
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
    llm.abort();
    cleanup(&file).await;
}

/// Зависшая команда не держит прогон: по пределу времени процесс
/// убивается, модель получает пометку и продолжает.
#[tokio::test]
async fn hanging_command_is_cut_by_timeout_and_reported_to_model() {
    let (url, llm, bodies) = mock_llm_seq(vec![
        shell_call("c1", "sleep 30"),
        serde_json::json!("Готово"),
    ])
    .await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        role(&["sleep"], Some(url), true),
        LlmClient::new(),
        store,
        Executor::Sh,
    )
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
    llm.abort();
    cleanup(&file).await;
}

/// Огромный вывод модели уходит обрезанным посередине, в трассе — целиком.
#[tokio::test]
async fn long_output_is_truncated_for_model_but_kept_in_trace() {
    let (url, llm, bodies) = mock_llm_seq(vec![
        shell_call("c1", "seq 1 20000"),
        serde_json::json!("Готово"),
    ])
    .await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        role(&["seq"], Some(url), true),
        LlmClient::new(),
        store.clone(),
        Executor::Sh,
    );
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
    llm.abort();
    cleanup(&file).await;
}

#[test]
fn truncate_middle_keeps_head_and_tail() {
    assert_eq!(truncate_middle("abc", 5, 2, 1, "…"), "abc");
    assert_eq!(truncate_middle("abcdefgh", 5, 2, 1, "…"), "ab\n…\nh");
    // Символы, а не байты.
    assert_eq!(truncate_middle("ёжикиии", 3, 1, 1, "…"), "ё\n…\nи");
}

#[tokio::test]
async fn rejected_and_failed_commands_go_back_to_model() {
    let (url, llm, bodies) = mock_llm_seq(vec![
        shell_call("c1", "rm -rf /"),
        shell_call("c2", "ls /definitely-missing"),
        serde_json::json!("Понял"),
    ])
    .await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        role(&["ls"], Some(url), true),
        LlmClient::new(),
        store,
        Executor::Sh,
    );
    let outcome = agent.run("t-reject", task(), None).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t == "Понял"));
    let bodies = bodies.lock().unwrap().clone();
    let rejected = bodies[1]["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(rejected.contains("`rm` нет в списке"), "{rejected}");
    let failed = bodies[2]["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(failed.contains("[exit code"), "{failed}");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn native_ask_human_returns_question_and_parks_task() {
    let (url, llm, _) = mock_llm_seq(vec![serde_json::json!({
        "role": "assistant",
        "content": null,
        "tool_calls": [{"id": "q", "type": "function",
            "function": {"name": "ask_human", "arguments": {"question": "Куда катимся?"}}}]
    })])
    .await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        role(&[], Some(url), true),
        LlmClient::new(),
        store,
        Executor::Sh,
    );
    let outcome = agent.run("t-nq", task(), None).await.unwrap();
    assert!(
        matches!(&outcome, AgentOutcome::Question { question, .. } if question == "Куда катимся?")
    );
    let trace = agent.trace_store.get_trace("t-nq").await.unwrap().unwrap();
    assert_eq!(trace.status, "waiting_human");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn text_mode_runs_whole_bash_block_and_publishes_note() {
    let (url, llm, bodies) = mock_llm_seq(vec![
        serde_json::json!("Смотрю.\n```bash\necho a\necho b | cat\n```"),
        serde_json::json!("Готово"),
    ])
    .await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        role(&["echo", "cat"], Some(url), false),
        LlmClient::new(),
        store,
        Executor::Sh,
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let outcome = agent.run("t-text", task(), Some(tx)).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t == "Готово"));
    assert_eq!(rx.recv().await.unwrap(), Step::note("Смотрю.".to_string()));
    let step = rx.recv().await.unwrap();
    assert_eq!(
        (step.body.as_str(), step.hidden.as_str()),
        ("echo a\necho b | cat", "a\nb\n")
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
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn text_mode_ask_human_returns_question_and_parks_task() {
    let (url, llm, _) = mock_llm_seq(vec![serde_json::json!(
        "[ASK_HUMAN] Куда\nкатимся?[/ASK_HUMAN]"
    )])
    .await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        role(&[], Some(url), false),
        LlmClient::new(),
        store,
        Executor::Sh,
    );
    let outcome = agent.run("t-question", task(), None).await.unwrap();
    let request_id = match outcome {
        AgentOutcome::Question {
            request_id,
            question,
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
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn exhausted_steps_report_unfinished_task() {
    let (url, llm, _) = mock_llm_seq(vec![shell_call("c", "echo again")]).await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        role(&["echo"], Some(url), true),
        LlmClient::new(),
        store,
        Executor::Sh,
    );
    let outcome = agent.run("t-max", task(), None).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t.contains("Лимит шагов (4)")));
    let trace = agent.trace_store.get_trace("t-max").await.unwrap().unwrap();
    assert_eq!(trace.status, "max_iterations_reached");
    llm.abort();
    cleanup(&file).await;
}

fn with_mcp(mut role: RoleConfig, command: &str) -> RoleConfig {
    role.mcp_servers = vec![crate::mcp::tests::stdio_server(command)];
    role
}

#[tokio::test]
async fn mcp_tools_are_offered_and_called_natively() {
    let (url, llm, bodies) = mock_llm_seq(vec![
        serde_json::json!({
            "role": "assistant", "content": "",
            "tool_calls": [{"id": "m1", "type": "function",
                "function": {"name": "fake__add", "arguments": "{\"a\":2,\"b\":3}"}}]
        }),
        serde_json::json!("Пять"),
    ])
    .await;
    let (store, file) = store().await;
    let dir = crate::testing::temp_dir().join(format!("aga_mcp_agent_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let cmd = format!(
        "cd '{}' && {}",
        dir.display(),
        crate::mcp::tests::FAKE_STDIO_SERVER
    );
    let agent = Agent::with_executor(
        with_mcp(role(&[], Some(url), true), &cmd),
        LlmClient::new(),
        store,
        Executor::Sh,
    );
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
    llm.abort();
    cleanup(&file).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn unavailable_mcp_server_is_reported_and_run_continues() {
    let (url, llm, bodies) = mock_llm_seq(vec![serde_json::json!("ok")]).await;
    let (store, file) = store().await;
    let agent = Agent::with_executor(
        with_mcp(role(&[], Some(url), true), "exit 1"),
        LlmClient::new(),
        store,
        Executor::Sh,
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let outcome = agent.run("t-mcp-down", task(), Some(tx)).await.unwrap();
    assert!(matches!(outcome, AgentOutcome::Answer(t) if t == "ok"));
    let note = rx.recv().await.unwrap().body;
    assert!(note.starts_with("MCP-сервер fake недоступен"), "{note}");
    // Без сервера — только встроенные инструменты.
    let bodies = bodies.lock().unwrap().clone();
    assert_eq!(bodies[0]["tools"].as_array().unwrap().len(), 2);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn text_mode_does_not_start_mcp_servers() {
    let (url, llm, _) = mock_llm_seq(vec![serde_json::json!("ok")]).await;
    let (store, file) = store().await;
    let marker = crate::testing::temp_dir().join(format!("aga_mcp_text_{}", uuid::Uuid::new_v4()));
    let agent = Agent::with_executor(
        with_mcp(
            role(&[], Some(url), false),
            &format!("touch '{}'", marker.display()),
        ),
        LlmClient::new(),
        store,
        Executor::Sh,
    );
    agent.run("t-mcp-text", task(), None).await.unwrap();
    assert!(!marker.exists());
    llm.abort();
    cleanup(&file).await;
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

    fn call(
        &self,
        _tool: String,
        _args: serde_json::Value,
    ) -> crate::workstation::BoxFuture<String> {
        Box::pin(async { "ok".to_string() })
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

/// Прогон с командой `echo <секрет>` на станции, где у проекта есть этот
/// секрет: (шаг в чат, запросы к модели, трасса).
async fn run_printing_secret() -> (Step, Vec<serde_json::Value>, String) {
    let secret = "s3cr3t-token-42";
    let (url, llm, bodies) = mock_llm_seq(vec![
        station_shell_call("c1", &format!("echo key={secret}"), Some("ws-1")),
        serde_json::json!("Готово"),
    ])
    .await;
    let (store, file) = store().await;
    let root = temp_dir("station_secret");
    let stations = Arc::new(FakeStations {
        asked: Arc::default(),
        refuse: None,
        mcp_refuse: None,
        secrets: vec![secret.to_string()],
    });
    let agent = Agent::with_stations(
        role(&["echo"], Some(url), true),
        LlmClient::new(),
        store.clone(),
        stations,
    )
    .with_station_root(&root.to_string_lossy());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    agent.run("t-secret", task(), Some(tx)).await.unwrap();
    let step = rx.recv().await.unwrap();
    let trace = serde_json::to_string(&store.get_trace("t-secret").await.unwrap()).unwrap();
    let bodies = bodies.lock().unwrap().clone();
    let _ = std::fs::remove_dir_all(&root);
    llm.abort();
    cleanup(&file).await;
    (step, bodies, trace)
}

#[tokio::test]
async fn secret_value_is_replaced_with_stars_in_agent_step_in_chat() {
    let (step, _, _) = run_printing_secret().await;
    assert_eq!(step.hidden.trim(), "key=***");
}

#[tokio::test]
async fn secret_value_is_replaced_with_stars_in_command_output_given_to_model() {
    let (_, bodies, _) = run_printing_secret().await;
    let second = serde_json::to_string(&bodies[1]).unwrap();
    assert!(second.contains("key=***"), "{second}");
    assert!(!second.contains("s3cr3t-token-42\\n"), "{second}");
    assert!(!bodies[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["role"] == "tool" && m["content"].as_str().unwrap_or("").contains("s3cr3t")));
}

#[tokio::test]
async fn secret_value_is_replaced_with_stars_in_trace() {
    let (_, _, trace) = run_printing_secret().await;
    let trace: serde_json::Value = serde_json::from_str(&trace).unwrap();
    let outputs: Vec<&str> = trace["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["entry_type"] == "command_output")
        .map(|e| e["content"].as_str().unwrap())
        .collect();
    // Вывод команды — со `***`; секрет остаётся только в самой команде
    // агента (её написала модель — значение ей и так известно).
    assert_eq!(outputs, vec!["key=***\n"]);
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
fn common_prompt_describes_admin_agents_and_folders() {
    let prompt = COMMON_PROMPT;
    assert!(prompt.contains("Агент-админ"), "{prompt}");
    assert!(prompt.contains("держателя и гостей нет"), "{prompt}");
    assert!(prompt.contains("apply_station_secret"), "{prompt}");
    assert!(
        prompt.contains("значение модели не показывается"),
        "{prompt}"
    );
}

#[test]
fn common_prompt_tells_not_to_publish_what_was_asked_to_run() {
    let prompt = COMMON_PROMPT;
    assert!(prompt.contains("сам не публикуй"), "{prompt}");
    assert!(prompt.contains("присылает ссылку"), "{prompt}");
    assert!(prompt.contains("обычный агент просит его"), "{prompt}");
}

/// Имя без просьбы выбирает модель: инструмент его требует и объясняет, каким
/// оно должно быть.
#[test]
fn without_name_in_request_admin_agent_chooses_it_himself() {
    let specs = crate::workstation::station_tool_specs();
    let publish = specs
        .iter()
        .map(|s| &s["function"])
        .find(|f| f["name"] == "publish_app")
        .unwrap();
    let required = publish["parameters"]["required"].as_array().unwrap();
    assert!(required.contains(&serde_json::json!("name")));
    let hint = publish["parameters"]["properties"]["name"]["description"]
        .as_str()
        .unwrap();
    assert!(hint.contains("придумай сам по проекту и версии"), "{hint}");
    assert!(COMMON_PROMPT.contains("не назвали — придумай сам"));
}

fn station_shell_call(id: &str, command: &str, station: Option<&str>) -> serde_json::Value {
    let mut args = serde_json::json!({"command": command});
    if let Some(st) = station {
        args["station"] = serde_json::json!(st);
    }
    serde_json::json!({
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
    let (url, llm, bodies) = mock_llm_seq(vec![
        station_shell_call("c1", "pwd", Some("ws-2")),
        serde_json::json!("Готово"),
    ])
    .await;
    let (store, file) = store().await;
    let root = temp_dir("station_root");
    let (stations, asked) = fake_stations(None, None);
    let agent = Agent::with_stations(
        role(&["pwd"], Some(url), true),
        LlmClient::new(),
        store,
        stations,
    )
    .with_station_root(&root.to_string_lossy());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    agent.run("t-station", task(), Some(tx)).await.unwrap();
    // Станция взята из вызова; агент-админ работает на ней от root.
    assert_eq!(asked.lock().unwrap().clone(), vec!["ws-2".to_string()]);
    let step = rx.recv().await.unwrap();
    assert_eq!(step.body, "ws-2$ pwd");
    assert_eq!(step.hidden.trim(), root.to_string_lossy());
    assert_eq!(
        step.tool_call.unwrap()["arguments"],
        serde_json::json!({"command": "pwd", "station": "ws-2"})
    );
    // shell требует станцию, инструменты станций предложены модели.
    let bodies = bodies.lock().unwrap().clone();
    let tools = bodies[0]["tools"].as_array().unwrap();
    assert_eq!(
        tools[0]["function"]["parameters"]["required"],
        serde_json::json!(["command", "station"])
    );
    assert!(tools
        .iter()
        .any(|t| t["function"]["name"] == "grant_station_folder"));
    let _ = std::fs::remove_dir_all(&root);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_without_station_folder_access_is_refused_with_reason() {
    let root = temp_dir("station_refused");
    let marker = root.join("ran");
    let (url, llm, bodies) = mock_llm_seq(vec![
        station_shell_call("c1", &format!("touch '{}'", marker.display()), Some("ws-3")),
        serde_json::json!("Понял"),
    ])
    .await;
    let (store, file) = store().await;
    let (stations, _) = fake_stations(
        Some("ws-3: нет доступа к папкам станции — попроси агента-админа"),
        None,
    );
    let agent = Agent::with_stations(
        role(&["touch"], Some(url), true),
        LlmClient::new(),
        store,
        stations,
    )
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
        "Команда не выполнена: ws-3: нет доступа к папкам станции — попроси агента-админа"
    );
    let _ = std::fs::remove_dir_all(&root);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn command_without_station_is_refused_and_agent_sees_station_is_needed() {
    let (url, llm, bodies) = mock_llm_seq(vec![
        station_shell_call("c1", "pwd", None),
        serde_json::json!("Понял"),
    ])
    .await;
    let (store, file) = store().await;
    let (stations, asked) = fake_stations(None, None);
    let agent = Agent::with_stations(
        role(&["pwd"], Some(url), true),
        LlmClient::new(),
        store,
        stations,
    );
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
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn text_mode_command_goes_to_station_named_in_sh_block() {
    let (url, llm, _) = mock_llm_seq(vec![
        serde_json::json!("Смотрю:\n```sh ws-7\npwd\n```"),
        serde_json::json!("Готово"),
    ])
    .await;
    let (store, file) = store().await;
    let root = temp_dir("station_text");
    let (stations, asked) = fake_stations(None, None);
    let agent = Agent::with_stations(
        role(&["pwd"], Some(url), false),
        LlmClient::new(),
        store,
        stations,
    )
    .with_station_root(&root.to_string_lossy());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    agent.run("t-text-station", task(), Some(tx)).await.unwrap();
    assert_eq!(asked.lock().unwrap().clone(), vec!["ws-7".to_string()]);
    let _note = rx.recv().await.unwrap();
    let step = rx.recv().await.unwrap();
    assert_eq!(step.body, "ws-7$ pwd");
    assert_eq!(step.hidden.trim(), root.to_string_lossy());
    let _ = std::fs::remove_dir_all(&root);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn stdio_mcp_server_of_agent_starts_on_its_station() {
    let (url, llm, bodies) = mock_llm_seq(vec![serde_json::json!("Готово")]).await;
    let (store, file) = store().await;
    let root = temp_dir("mcp_station");
    let (stations, _) = fake_stations(None, None);
    let agent = Agent::with_stations(
        with_mcp(
            role(&[], Some(url), true),
            crate::mcp::tests::FAKE_STDIO_SERVER,
        ),
        LlmClient::new(),
        store,
        stations,
    )
    .with_station_root(&root.to_string_lossy());
    agent.run("t-mcp-station", task(), None).await.unwrap();
    let _ = std::fs::remove_dir_all(&root);
    // Сервер поднят на станции агента — его инструменты предложены модели.
    let bodies = bodies.lock().unwrap().clone();
    let tools = bodies[0]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["function"]["name"] == "fake__add"));
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn without_own_station_stdio_mcp_server_does_not_start_and_agent_sees_why() {
    let (url, llm, bodies) = mock_llm_seq(vec![serde_json::json!("Готово")]).await;
    let (store, file) = store().await;
    let marker = crate::testing::temp_dir().join(format!("aga_mcp_nost_{}", uuid::Uuid::new_v4()));
    let (stations, _) = fake_stations(None, Some("своей станции у тебя нет — займи станцию"));
    let agent = Agent::with_stations(
        with_mcp(
            role(&[], Some(url), true),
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
    llm.abort();
    cleanup(&file).await;
}
