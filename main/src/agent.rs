use crate::config::RoleConfig;
use crate::llm::{LlmClient, Message};
use crate::mcp::{self, McpClient};
use crate::scope;
use crate::shell::quote;
use crate::trace::TraceStore;
use crate::workstation::{station_tool_specs, Placement, Stations, STATION_TOOLS};
use regex::Regex;
use std::time::{Duration, Instant};
use tokio::process::Command;

/// Сколько символов вывода команды/инструмента уходит модели: начало и конец,
/// середина опускается (полный вывод — в трассе). Без предела один `cat`
/// большого файла переполнял бы контекст и счёт за LLM.
const MODEL_OUTPUT_MAX_CHARS: usize = 16_000;
const MODEL_OUTPUT_HEAD: usize = 10_000;
const MODEL_OUTPUT_TAIL: usize = 6_000;

/// Предел времени команды агента: env `AGA_COMMAND_TIMEOUT_SECS` (600 по
/// умолчанию). Зависшая команда (сервер, `watch`, ожидание ввода) иначе
/// держала бы прогон и очередь агента бесконечно.
pub fn command_timeout() -> Duration {
    static SECS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    Duration::from_secs(*SECS.get_or_init(|| {
        std::env::var("AGA_COMMAND_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(600)
    }))
}

/// Закрыть значения секретов в тексте `***`. Слишком короткие (меньше 4
/// символов) не закрываются — иначе пропадали бы обычные слова и числа.
pub fn mask_secrets(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    let mut sorted: Vec<&String> = secrets.iter().filter(|s| s.chars().count() >= 4).collect();
    // Длинные — раньше: секрет внутри другого секрета не оставит хвост.
    sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for secret in sorted {
        out = out.replace(secret.as_str(), "***");
    }
    out
}

/// Длинный текст: первые `head` и последние `tail` символов с пометкой `note`
/// между ними; короче `max` — как есть.
pub fn truncate_middle(text: &str, max: usize, head: usize, tail: usize, note: &str) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let first: String = text.chars().take(head).collect();
    let last: String = text.chars().skip(count - tail).collect();
    format!("{first}\n{note}\n{last}")
}

/// Вывод для модели: длинный обрезается посередине.
fn for_model(output: &str) -> String {
    truncate_middle(
        output,
        MODEL_OUTPUT_MAX_CHARS,
        MODEL_OUTPUT_HEAD,
        MODEL_OUTPUT_TAIL,
        "…(середина вывода опущена; полный вывод — в трассе задачи; сужай вывод: head/tail/grep)…",
    )
}

/// Общая инструкция агентам и протокол инструментов по режиму LLM-подключения.
const COMMON_PROMPT: &str = include_str!("../prompts/all-agents.md");
const NATIVE_TOOLS_PROMPT: &str = include_str!("../prompts/tools-native.md");
const TEXT_TOOLS_PROMPT: &str = include_str!("../prompts/tools-text.md");

/// Слова оболочки, которым не нужен список инструментов агента: встроенные
/// команды и ключевые слова sh.
const SHELL_BUILTINS: &[&str] = &[
    "cd", "pwd", "echo", "printf", "true", "false", "test", "[", "exit", "export", "read",
];
/// Ключевые слова, после которых снова идёт команда (`if make; then ...`).
const SHELL_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "while", "until", "do", "done", "{", "}", "!",
];

/// Способ исполнения команд.
#[derive(Debug, Clone, Default)]
pub enum Executor {
    /// Локальное исполнение `sh -c` (dev-режим, без воркстейшна).
    #[default]
    Sh,
    /// Исполнение внутри пода воркстейшна через `kubectl exec`.
    /// `kubectl` — путь к бинарю (`AGA_K8S_KUBECTL` кластера).
    KubectlExec {
        kubectl: String,
        namespace: String,
        pod: String,
    },
    /// Исполнение внутри контейнера воркстейшна через `docker exec` (dev).
    DockerExec { container: String },
}

/// Аргументы для `kubectl exec` в под воркстейшна.
pub fn kubectl_exec_args(namespace: &str, pod: &str, command: &str) -> Vec<String> {
    vec![
        "exec".to_string(),
        "-n".to_string(),
        namespace.to_string(),
        pod.to_string(),
        "--".to_string(),
        "sh".to_string(),
        "-c".to_string(),
        command.to_string(),
    ]
}

/// Аргументы для `docker exec` в контейнер воркстейшна. В отличие от kubectl,
/// docker exec разделитель `--` не понимает — команда идёт сразу после имени.
/// Служебные команды ядра в станции выполняются от uid/gid 1000 (владелец
/// bind-mount на хосте dev), чтобы файлы проекта принадлежали хостовому
/// пользователю, а не root. uid 1000 в образе воркстейшна — пользователь
/// `aga` с home `/home/aga` (Dockerfile).
pub fn docker_exec_args(container: &str, command: &str) -> Vec<String> {
    vec![
        "exec".to_string(),
        "-u".to_string(),
        "1000:1000".to_string(),
        container.to_string(),
        "sh".to_string(),
        "-c".to_string(),
        command.to_string(),
    ]
}

/// От чьего имени идёт команда в воркстейшне: пользователь станции (служебные
/// команды ядра) или root — участники станции (держатель и гости).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAs {
    Station,
    Root,
}

/// Процесс `command` executor'ом. `interactive` — stdin открыт (`exec -i`) для
/// долгоживущих stdio-серверов (MCP); пайпы и время жизни настраивает
/// вызывающий. В k8s `kubectl exec` и так идёт от root пода; в docker
/// пользователь задаётся явно.
pub fn exec_command(
    executor: &Executor,
    command: &str,
    interactive: bool,
    run_as: RunAs,
) -> Command {
    match executor {
        Executor::Sh => {
            let mut c = Command::new("sh");
            c.arg("-c").arg(command);
            c
        }
        Executor::KubectlExec {
            kubectl,
            namespace,
            pod,
        } => {
            let mut args = kubectl_exec_args(namespace, pod, command);
            if interactive {
                args.insert(1, "-i".to_string());
            }
            let mut c = Command::new(kubectl);
            c.args(args);
            c
        }
        Executor::DockerExec { container } => {
            let mut args = docker_exec_args(container, command);
            if run_as == RunAs::Root {
                args[2] = "0:0".to_string();
            }
            if interactive {
                args.insert(1, "-i".to_string());
            }
            let mut c = Command::new("docker");
            c.args(args);
            c
        }
    }
}

/// Исполнить `command` выбранным executor'ом и вернуть stdout строкой.
/// Общий путь для служебных команд ядра (просмотр файлов, git, ws_ops):
/// ненулевой код выхода — ошибка.
pub async fn execute_via_executor(
    executor: &Executor,
    command: &str,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    collect_output(run_via_executor(executor, command).await?)
}

/// Исполнить `command` и вернуть процесс целиком (код выхода, stdout, stderr).
/// Ошибка — только если не удалось запустить сам executor.
pub async fn run_via_executor(
    executor: &Executor,
    command: &str,
) -> Result<std::process::Output, Box<dyn std::error::Error + Send + Sync>> {
    run_as(executor, command, RunAs::Station).await
}

/// То же от выбранного пользователя.
pub async fn run_as(
    executor: &Executor,
    command: &str,
    run_as: RunAs,
) -> Result<std::process::Output, Box<dyn std::error::Error + Send + Sync>> {
    Ok(exec_command(executor, command, false, run_as)
        .output()
        .await?)
}

fn collect_output(
    output: std::process::Output,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!("Command failed: {}\n{}", stderr, stdout).into())
    }
}

/// Вывод команды агента для модели: stdout, затем stderr; ненулевой код выхода
/// дописывается строкой — модель видит провал и может исправиться.
fn format_output(output: &std::process::Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&stderr);
    }
    if !output.status.success() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let code = output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string());
        text.push_str(&format!("[exit code {code}]"));
    }
    text
}

/// Описания нативных инструментов агента (OpenAI-compatible `tools`).
/// `stations` — агент работает на станциях: `shell` требует станцию.
pub fn tool_specs(stations: bool) -> Vec<serde_json::Value> {
    let shell = if stations {
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "shell",
                "description": "Выполнить команду POSIX sh на станции, где ты держатель или гость. \
                    Своей станции нет — сначала займи свободную (take_station), иначе команда \
                    не выполнится. Держатель — хозяин станции: команда от root, cwd /work. Гость \
                    пишет только в свою папку (она же cwd), остальное читает. Пайпы, \
                    перенаправления и heredoc разрешены. Возвращает stdout, stderr и код выхода.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": {"type": "string", "description": "Команда или скрипт sh"},
                        "station": {"type": "string", "description": "Станция: ws-<номер>"}
                    },
                    "required": ["command", "station"]
                }
            }
        })
    } else {
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "shell",
                "description": "Выполнить команду POSIX sh. Пайпы, перенаправления и heredoc \
                    разрешены. Возвращает stdout, stderr и код выхода.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": {"type": "string", "description": "Команда или скрипт sh"}
                    },
                    "required": ["command"]
                }
            }
        })
    };
    vec![
        shell,
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "ask_human",
                "description": "Задать вопрос людям в чате и остановиться до ответа — только \
                    если без решения, доступа или данных человека не продолжить. Вопрос, \
                    заданный тебе, не пересылай — ответь сам.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "question": {"type": "string", "description": "Текст вопроса"}
                    },
                    "required": ["question"]
                }
            }
        }),
    ]
}

/// Инструмент `start_thread`: начать нить от сообщения, на которое отвечает
/// агент. Ответы в нити придут агенту отдельными запусками.
fn start_thread_spec() -> serde_json::Value {
    serde_json::json!({
        "type": "function",
        "function": {
            "name": "start_thread",
            "description": "Начать нить (отдельное обсуждение) от сообщения, на которое ты отвечаешь. \
                Упомяни в первом сообщении @участника, которого просишь. Все ответы в нити придут \
                тебе отдельно — после вызова закончи текущий ответ.",
            "parameters": {
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "Заголовок нити"},
                    "message": {"type": "string", "description": "Первое сообщение нити"}
                },
                "required": ["title", "message"]
            }
        }
    })
}

/// Действие, которое модель попросила выполнить на шаге.
#[derive(Debug, Clone, PartialEq)]
enum Action {
    /// Команда sh; `call_id` — id нативного вызова (в текстовом режиме пусто),
    /// `station` — станция из вызова (агент на станциях).
    Shell {
        call_id: String,
        command: String,
        station: Option<String>,
    },
    /// Инструмент управления станциями (`STATION_TOOLS`).
    Station {
        call_id: String,
        name: String,
        arguments: serde_json::Value,
    },
    /// Инструмент MCP-сервера: индекс инструмента в `McpSession::tools`.
    Mcp {
        call_id: String,
        tool: usize,
        arguments: serde_json::Value,
    },
    AskHuman(String),
    StartThread {
        call_id: String,
        title: String,
        message: String,
    },
    /// Нативный вызов, который не разобрать: ошибка уходит модели результатом.
    Invalid {
        call_id: String,
        error: String,
    },
}

/// Действия из нативных вызовов инструментов.
fn native_actions(reply: &Message, mcp: &McpSession) -> Vec<Action> {
    reply
        .tool_calls
        .iter()
        .map(|call| {
            let args: serde_json::Value =
                serde_json::from_str(&call.function.arguments).unwrap_or_default();
            let arg = |name: &str| {
                args.get(name)
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
            };
            let call_id = call.id.clone();
            match call.function.name.as_str() {
                "shell" => match arg("command") {
                    Some(command) => Action::Shell {
                        call_id,
                        command,
                        station: arg("station"),
                    },
                    None => Action::Invalid {
                        call_id,
                        error: "Ошибка: у shell нет аргумента command".to_string(),
                    },
                },
                "start_thread" if mcp.start_thread => match (arg("title"), arg("message")) {
                    (Some(title), Some(message)) => Action::StartThread {
                        call_id,
                        title,
                        message,
                    },
                    _ => Action::Invalid {
                        call_id,
                        error: "Ошибка: у start_thread нужны title и message".to_string(),
                    },
                },
                name if mcp.stations && STATION_TOOLS.contains(&name) => Action::Station {
                    call_id,
                    name: name.to_string(),
                    arguments: if args.is_object() {
                        args.clone()
                    } else {
                        serde_json::json!({})
                    },
                },
                "ask_human" => match arg("question") {
                    Some(q) => Action::AskHuman(q),
                    None => Action::Invalid {
                        call_id,
                        error: "Ошибка: у ask_human нет аргумента question".to_string(),
                    },
                },
                other => match mcp.tools.iter().position(|t| t.llm_name == other) {
                    Some(tool) => Action::Mcp {
                        call_id,
                        tool,
                        arguments: if args.is_object() {
                            args.clone()
                        } else {
                            serde_json::json!({})
                        },
                    },
                    None => Action::Invalid {
                        call_id,
                        error: format!("Ошибка: неизвестный инструмент `{other}`"),
                    },
                },
            }
        })
        .collect()
}

/// MCP-инструмент прогона: клиент сервера, имя у сервера и имя для LLM.
struct McpTool {
    client: usize,
    name: String,
    llm_name: String,
    spec: serde_json::Value,
}

/// Подключённые на прогон MCP-серверы и их инструменты. Клиенты закрываются
/// вместе с сессией (stdio-процесс получает EOF и завершается).
#[derive(Default)]
struct McpSession {
    clients: Vec<McpClient>,
    tools: Vec<McpTool>,
    /// Доступен ли встроенный `start_thread` (агент запущен из чата).
    start_thread: bool,
    /// Доступны ли инструменты станций (агент работает на станциях).
    stations: bool,
}

/// Первое слово каждой простой команды скрипта sh на верхнем уровне:
/// пайпы, `&&`/`||`/`;`/`&`, подоболочки и `$(...)`/обратные кавычки
/// вне двойных кавычек. Пропускаются присваивания `X=y`, цели
/// перенаправлений, тела heredoc и комментарии. Это защита от ошибок модели,
/// а не граница безопасности: граница — изолированный воркстейшн и проверка
/// территории по факту.
fn command_words(script: &str) -> Vec<String> {
    #[derive(Debug)]
    enum Tok {
        Word(String),
        /// Разделитель команд (`|`, `&&`, `;`, перевод строки, `(`...).
        Sep,
        /// Перенаправление: следующее слово — цель, не команда.
        Redir,
        /// Начало подстановки `$(` / обратной кавычки и её конец.
        Open,
        Close,
    }
    let chars: Vec<char> = script.chars().collect();
    let n = chars.len();
    let mut toks: Vec<Tok> = Vec::new();
    let mut cur = String::new();
    let mut has_word = false;
    let mut heredocs: Vec<String> = Vec::new();
    let mut in_backtick = false;
    let mut subst_depth: Vec<bool> = Vec::new(); // true — `$(`, false — `(`
    let flush = |toks: &mut Vec<Tok>, cur: &mut String, has_word: &mut bool| {
        if *has_word {
            toks.push(Tok::Word(std::mem::take(cur)));
            *has_word = false;
        }
    };
    let mut i = 0;
    while i < n {
        let c = chars[i];
        match c {
            '\'' => {
                has_word = true;
                i += 1;
                while i < n && chars[i] != '\'' {
                    cur.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                has_word = true;
                i += 1;
                while i < n && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < n {
                        i += 1;
                    }
                    cur.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            '\\' => {
                // `\<перевод строки>` — продолжение строки.
                if i + 1 < n && chars[i + 1] != '\n' {
                    cur.push(chars[i + 1]);
                    has_word = true;
                }
                i += 2;
            }
            '#' if !has_word => {
                while i < n && chars[i] != '\n' {
                    i += 1;
                }
            }
            ' ' | '\t' => {
                flush(&mut toks, &mut cur, &mut has_word);
                i += 1;
            }
            '\n' => {
                flush(&mut toks, &mut cur, &mut has_word);
                toks.push(Tok::Sep);
                i += 1;
                // Тела heredoc — данные, не команды: пропускаем до разделителя.
                for delim in std::mem::take(&mut heredocs) {
                    while i < n {
                        let end = (i..n).find(|&j| chars[j] == '\n').unwrap_or(n);
                        let line: String = chars[i..end].iter().collect();
                        i = (end + 1).min(n);
                        if line.trim_start_matches('\t') == delim {
                            break;
                        }
                    }
                }
            }
            '`' => {
                flush(&mut toks, &mut cur, &mut has_word);
                toks.push(if in_backtick { Tok::Close } else { Tok::Open });
                in_backtick = !in_backtick;
                i += 1;
            }
            '(' => {
                let subst = cur.ends_with('$');
                if subst {
                    cur.pop();
                }
                flush(&mut toks, &mut cur, &mut has_word);
                subst_depth.push(subst);
                toks.push(if subst { Tok::Open } else { Tok::Sep });
                i += 1;
            }
            ')' => {
                flush(&mut toks, &mut cur, &mut has_word);
                toks.push(if subst_depth.pop().unwrap_or(false) {
                    Tok::Close
                } else {
                    Tok::Sep
                });
                i += 1;
            }
            '|' | '&' | ';' => {
                flush(&mut toks, &mut cur, &mut has_word);
                toks.push(Tok::Sep);
                i += 1;
                while i < n && matches!(chars[i], '|' | '&' | ';') {
                    i += 1;
                }
            }
            '<' if i + 1 < n && chars[i + 1] == '<' => {
                // heredoc: `<<EOF`, `<<-EOF`, `<< 'EOF'`.
                if !cur.is_empty() && cur.chars().all(|d| d.is_ascii_digit()) {
                    cur.clear();
                    has_word = false;
                }
                flush(&mut toks, &mut cur, &mut has_word);
                i += 2;
                if i < n && chars[i] == '-' {
                    i += 1;
                }
                while i < n && matches!(chars[i], ' ' | '\t') {
                    i += 1;
                }
                let mut delim = String::new();
                while i < n && !matches!(chars[i], ' ' | '\t' | '\n' | ';' | '|' | '&' | ')') {
                    if !matches!(chars[i], '\'' | '"' | '\\') {
                        delim.push(chars[i]);
                    }
                    i += 1;
                }
                toks.push(Tok::Redir);
                toks.push(Tok::Word(delim.clone()));
                heredocs.push(delim);
            }
            '>' | '<' => {
                // Номер дескриптора (`2>`) — часть перенаправления.
                if !cur.is_empty() && cur.chars().all(|d| d.is_ascii_digit()) {
                    cur.clear();
                    has_word = false;
                }
                flush(&mut toks, &mut cur, &mut has_word);
                i += 1;
                while i < n && matches!(chars[i], '>' | '&' | '|') {
                    i += 1;
                }
                // `2>&1`, `>&2`: цель — номер дескриптора сразу за `&`.
                toks.push(Tok::Redir);
            }
            _ => {
                cur.push(c);
                has_word = true;
                i += 1;
            }
        }
    }
    flush(&mut toks, &mut cur, &mut has_word);

    let mut words = Vec::new();
    let mut at_start = true;
    let mut skip_next = false;
    let mut saved: Vec<bool> = Vec::new();
    for tok in toks {
        match tok {
            Tok::Sep => at_start = true,
            Tok::Redir => skip_next = true,
            Tok::Open => {
                saved.push(at_start);
                at_start = true;
            }
            Tok::Close => at_start = saved.pop().unwrap_or(false),
            Tok::Word(w) => {
                if skip_next {
                    skip_next = false;
                    continue;
                }
                if !at_start {
                    continue;
                }
                let is_assignment = w.split_once('=').is_some_and(|(name, _)| {
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                });
                if is_assignment {
                    continue;
                }
                if SHELL_KEYWORDS.contains(&w.as_str()) {
                    continue;
                }
                at_start = false;
                words.push(w);
            }
        }
    }
    words
}

/// Разрешена ли команда списком инструментов агента: каждая простая команда
/// скрипта — встроенная команда sh или инструмент из списка (с подкомандами
/// вида `docker-compose` для `docker`). Err — первое неразрешённое слово.
fn command_allowed(tools: &[String], script: &str) -> Result<(), String> {
    for word in command_words(script) {
        let ok = SHELL_BUILTINS.contains(&word.as_str())
            || tools
                .iter()
                .any(|t| word == *t || word.starts_with(&format!("{t}-")));
        if !ok {
            return Err(word);
        }
    }
    Ok(())
}

pub struct Agent {
    role_config: RoleConfig,
    llm_client: LlmClient,
    trace_store: TraceStore,
    command_regex: Regex,
    ask_human_regex: Regex,
    /// Способ исполнения без станций (локальный `sh -c` и тесты).
    executor: Executor,
    /// Станции агента: команды идут на станцию из вызова, там агент
    /// держатель или гость. None — агент без станций (фиксированный executor).
    stations: Option<std::sync::Arc<dyn Stations>>,
    /// Рабочая область станции (`/work`; тесты — временный каталог).
    station_root: String,
    /// Инструмент `start_thread` (только при заданном — в чате рантайма).
    thread_starter: Option<ThreadStarter>,
    /// Предел времени одной команды (`command_timeout`; тесты укорачивают).
    command_timeout: Duration,
    /// Имя пользователя, от которого агент пишет в чате (без `@`): упоминание
    /// этого имени — обращение к самому агенту.
    chat_name: Option<String>,
    /// Заметка рантайма в системный промпт (проект чата и его git).
    note: Option<String>,
    /// Можно ли начинать следующий шаг (рантайм: пользователь агента всё ещё
    /// активен). None — всегда можно.
    keep_going: Option<KeepGoing>,
}

/// Итог прогона агента: финальный ответ или вопрос человеку (задача ставится
/// на `waiting_human`, ответ приходит в чат «ответом на сообщение-вопрос»).
#[derive(Debug, Clone)]
pub enum AgentOutcome {
    Answer(String),
    Question {
        request_id: String,
        question: String,
    },
    /// Прогон остановлен до следующего шага (`keep_going` ответил «нет»):
    /// текущий шаг доделан, нового нет, ответа в чат нет — задача `stopped`.
    Stopped,
}

/// Шаг работы для чата: вызов инструмента (тело — команда, скрытая часть —
/// вывод, `tool_call` — вызов `{"name", "arguments"}`) либо пояснение модели
/// между вызовами (`tool_call` нет, скрытая часть пустая).
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub body: String,
    pub hidden: String,
    pub tool_call: Option<serde_json::Value>,
}

impl Step {
    fn note(text: String) -> Self {
        Self {
            body: text,
            hidden: String::new(),
            tool_call: None,
        }
    }

    fn call(body: String, hidden: String, name: &str, arguments: serde_json::Value) -> Self {
        Self {
            body,
            hidden,
            tool_call: Some(serde_json::json!({"name": name, "arguments": arguments})),
        }
    }
}

/// Наблюдатель шагов работы (рантайм публикует их в чат).
pub type StepSender = tokio::sync::mpsc::UnboundedSender<Step>;

/// Проверка перед каждым шагом прогона: false — новый шаг не начинается.
pub type KeepGoing = std::sync::Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>> + Send + Sync,
>;

/// Начать нить от сообщения, на которое отвечает агент: (заголовок, первое
/// сообщение) → текст результата для модели. Даёт рантайм — агент про чат не
/// знает.
pub type ThreadStarter = std::sync::Arc<
    dyn Fn(
            String,
            String,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send>>
        + Send
        + Sync,
>;

impl Agent {
    /// Агент без станций: команды — фиксированным executor'ом как есть.
    pub fn with_executor(
        role_config: RoleConfig,
        llm_client: LlmClient,
        trace_store: TraceStore,
        executor: Executor,
    ) -> Self {
        // Блок ```sh ws-3 — команда на станции ws-3 (имя после языка).
        let command_regex =
            Regex::new(r"(?s)```(?:bash|sh|shell)[ \t]*([^\n`]*?)[ \t]*\n(.*?)\n?```").unwrap();
        let ask_human_regex = Regex::new(r"(?s)\[ASK_HUMAN\](.*?)\[/ASK_HUMAN\]").unwrap();

        Self {
            role_config,
            llm_client,
            trace_store,
            command_regex,
            ask_human_regex,
            executor,
            stations: None,
            station_root: scope::STATION_ROOT.to_string(),
            thread_starter: None,
            command_timeout: command_timeout(),
            chat_name: None,
            note: None,
            keep_going: None,
        }
    }

    /// Агент на станциях: команды и stdio MCP-серверы — на станциях, где он
    /// держатель или гость; инструменты управления станциями.
    pub fn with_stations(
        role_config: RoleConfig,
        llm_client: LlmClient,
        trace_store: TraceStore,
        stations: std::sync::Arc<dyn Stations>,
    ) -> Self {
        let mut agent = Self::with_executor(role_config, llm_client, trace_store, Executor::Sh);
        agent.stations = Some(stations);
        agent
    }

    /// Другая рабочая область станции (тесты: временный каталог).
    #[cfg(test)]
    pub fn with_station_root(mut self, root: &str) -> Self {
        self.station_root = root.to_string();
        self
    }

    /// Другой предел времени команды (тесты).
    #[cfg(test)]
    pub fn with_command_timeout(mut self, timeout: Duration) -> Self {
        self.command_timeout = timeout;
        self
    }

    /// Дать агенту инструмент `start_thread`.
    pub fn with_thread_starter(mut self, starter: ThreadStarter) -> Self {
        self.thread_starter = Some(starter);
        self
    }

    /// Имя, от которого агент пишет в чате: без него маленькие модели считают
    /// `@имя` в вопросе кем-то другим и пересылают вопрос людям (`ask_human`).
    pub fn with_chat_name(mut self, name: &str) -> Self {
        self.chat_name = Some(name.trim_start_matches('@').to_string());
        self
    }

    /// Заметка рантайма в системный промпт (например, где git-репозиторий
    /// проекта чата). None — без заметки.
    pub fn with_note(mut self, note: Option<String>) -> Self {
        self.note = note;
        self
    }

    /// Проверка перед каждым шагом: ответила «нет» — агент доделывает
    /// текущий шаг и новый не начинает (`AgentOutcome::Stopped`).
    pub fn with_keep_going(mut self, keep_going: KeepGoing) -> Self {
        self.keep_going = Some(keep_going);
        self
    }

    /// Системный промпт: правила агента (описание + скиллы), общая инструкция,
    /// протокол инструментов по режиму и список разрешённых инструментов.
    fn system_prompt(&self) -> String {
        let protocol = if self.role_config.llm.native_tools {
            NATIVE_TOOLS_PROMPT
        } else {
            TEXT_TOOLS_PROMPT
        };
        let tools = if self.role_config.tools.is_empty() {
            "нет (только встроенные команды sh)".to_string()
        } else {
            self.role_config.tools.join(", ")
        };
        let identity = match &self.chat_name {
            Some(name) => format!(
                "В чате ты — @{name}. Сообщение с @{name} — задача тебе: выполни её сам, \
                 не пересылай и не переспрашивай.\n"
            ),
            None => String::new(),
        };
        let identity = match &self.note {
            Some(note) => format!("{identity}{note}\n"),
            None => identity,
        };
        format!(
            "{}\n\n{identity}{}\n{}\nРазрешённые инструменты: {tools}.",
            self.role_config.prompt.trim(),
            COMMON_PROMPT.trim(),
            protocol.trim()
        )
    }

    /// Прогон цикла. `steps` — канал наблюдателя: после каждой выполненной
    /// команды уходит `(команда, вывод)`, а пояснение модели между вызовами —
    /// `(текст, "")`, чтобы рантайм публиковал ход работы в чат. Агент про чат
    /// ничего не знает.
    ///
    /// Режим берётся из LLM-подключения: нативный function calling (инструменты
    /// `shell`/`ask_human`) или запасной текстовый (блоки ```bash и маркер
    /// `[ASK_HUMAN]`). Ответ без действий — финальный.
    pub async fn run(
        &self,
        task_id: &str,
        context: Vec<Message>,
        steps: Option<StepSender>,
    ) -> Result<AgentOutcome, Box<dyn std::error::Error + Send + Sync>> {
        self.trace_store
            .create_task(
                task_id,
                self.role_config
                    .prompt
                    .split_whitespace()
                    .next()
                    .unwrap_or("unknown"),
            )
            .await?;

        let native = self.role_config.llm.native_tools;
        // MCP — только в нативном режиме: в текстовом вызывать их нечем.
        let mut mcp = if native {
            self.connect_mcp(task_id, steps.as_ref()).await?
        } else {
            McpSession::default()
        };
        mcp.start_thread = native && self.thread_starter.is_some();
        mcp.stations = native && self.stations.is_some();
        let tools = if native {
            let mut specs = tool_specs(mcp.stations);
            if mcp.start_thread {
                specs.push(start_thread_spec());
            }
            if mcp.stations {
                specs.extend(station_tool_specs());
            }
            specs.extend(mcp.tools.iter().map(|t| t.spec.clone()));
            specs
        } else {
            Vec::new()
        };
        let mut messages = vec![Message::system(&self.system_prompt())];
        messages.extend(context);
        let max_steps = self.role_config.max_iterations as i32;
        let mut answer: Option<String> = None;

        for step in 1..=max_steps {
            // Шаг — запрос к модели и все действия её ответа: начатый
            // доделывается целиком, следующий не начинается.
            if let Some(keep_going) = &self.keep_going {
                if !keep_going().await {
                    self.trace_store
                        .add_entry(task_id, step, "stopped", "шаг не начат", None)
                        .await?;
                    self.trace_store.complete_task(task_id, "stopped").await?;
                    return Ok(AgentOutcome::Stopped);
                }
            }
            let llm_reply = self
                .llm_client
                .chat(&self.role_config.llm, &messages, &tools)
                .await?;
            if let Some(usage) = llm_reply.usage {
                self.trace_store
                    .add_task_usage(task_id, usage.prompt_tokens, usage.completion_tokens)
                    .await?;
                self.trace_store
                    .add_entry(
                        task_id,
                        step,
                        "llm_usage",
                        &serde_json::to_string(&usage).unwrap_or_default(),
                        None,
                    )
                    .await?;
            }
            let mut reply = llm_reply.message;
            // id вызова обязателен для ответа на него; часть серверов его не даёт.
            for (i, call) in reply.tool_calls.iter_mut().enumerate() {
                if call.id.is_empty() {
                    call.id = format!("call_{step}_{i}");
                }
            }
            let mut logged = reply.content.clone();
            if !reply.tool_calls.is_empty() {
                logged.push_str(&format!(
                    "\n[tool_calls] {}",
                    serde_json::to_string(&reply.tool_calls).unwrap_or_default()
                ));
            }
            self.trace_store
                .add_entry(task_id, step, "llm_response", &logged, None)
                .await?;

            let (actions, note) = if native {
                (
                    native_actions(&reply, &mcp),
                    reply.content.trim().to_string(),
                )
            } else {
                self.text_actions(&reply.content)
            };
            if actions.is_empty() {
                answer = Some(reply.content.trim().to_string());
                break;
            }
            if !note.is_empty() {
                if let Some(tx) = &steps {
                    let _ = tx.send(Step::note(note));
                }
            }
            messages.push(if native {
                reply.clone()
            } else {
                Message::assistant(&reply.content)
            });

            let mut text_results: Vec<String> = Vec::new();
            for action in actions {
                match action {
                    Action::StartThread {
                        call_id,
                        title,
                        message,
                    } => {
                        self.trace_store
                            .add_entry(
                                task_id,
                                step,
                                "command",
                                &format!("start_thread «{title}»: {message}"),
                                None,
                            )
                            .await?;
                        let result = match &self.thread_starter {
                            Some(start) => match start(title, message).await {
                                Ok(text) => text,
                                Err(e) => format!("Ошибка: {e}"),
                            },
                            None => "Ошибка: нити здесь недоступны".to_string(),
                        };
                        self.trace_store
                            .add_entry(task_id, step, "command_output", &result, None)
                            .await?;
                        messages.push(Message::tool(&call_id, &result));
                    }
                    Action::AskHuman(question) => {
                        return self.ask_human(task_id, step, &question).await;
                    }
                    Action::Station {
                        call_id,
                        name,
                        arguments,
                    } => {
                        let output = self
                            .station_tool(task_id, step, &name, arguments, steps.as_ref())
                            .await?;
                        messages.push(Message::tool(&call_id, &output));
                    }
                    Action::Shell {
                        call_id,
                        command,
                        station,
                    } => {
                        let output = self
                            .shell(task_id, step, &command, station, steps.as_ref())
                            .await?;
                        if native {
                            messages.push(Message::tool(&call_id, &output));
                        } else {
                            text_results.push(format!("$ {command}\n{output}"));
                        }
                    }
                    Action::Mcp {
                        call_id,
                        tool,
                        arguments,
                    } => {
                        let output = self
                            .mcp_call(task_id, step, &mut mcp, tool, arguments, steps.as_ref())
                            .await?;
                        messages.push(Message::tool(&call_id, &output));
                    }
                    Action::Invalid { call_id, error } => {
                        self.trace_store
                            .add_entry(task_id, step, "error", &error, None)
                            .await?;
                        messages.push(Message::tool(&call_id, &error));
                    }
                }
            }
            if !text_results.is_empty() {
                messages.push(Message::user(&text_results.join("\n\n")));
            }
        }

        let (status, text) = match answer {
            Some(text) if !text.is_empty() => ("completed", text),
            Some(_) => (
                "completed",
                "Готово (агент закончил без текста ответа).".to_string(),
            ),
            None => (
                "max_iterations_reached",
                format!(
                    "Лимит шагов ({max_steps}) исчерпан, задача не завершена. \
                     Ход работы — в чате и трассе."
                ),
            ),
        };
        self.trace_store.complete_task(task_id, status).await?;
        Ok(AgentOutcome::Answer(text))
    }

    /// Подключить MCP-серверы агента и собрать их инструменты. Недоступный
    /// сервер не валит прогон: ошибка — в трассу и пояснением в чат, агент
    /// работает без его инструментов.
    async fn connect_mcp(
        &self,
        task_id: &str,
        steps: Option<&StepSender>,
    ) -> Result<McpSession, Box<dyn std::error::Error + Send + Sync>> {
        let mut session = McpSession::default();
        let builtin: Vec<String> = tool_specs(true)
            .into_iter()
            .chain(std::iter::once(start_thread_spec()))
            .chain(station_tool_specs())
            .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
            .collect();
        // stdio-серверы агента на станциях живут на его станции (первой по
        // номеру), как хозяйские команды; своей станции нет — запускать негде.
        let has_stdio = self
            .role_config
            .mcp_servers
            .iter()
            .any(|s| s.transport == "stdio");
        let stdio_place = match &self.stations {
            Some(stations) if has_stdio => Some(stations.mcp_place().await),
            _ => None,
        };
        for server in &self.role_config.mcp_servers {
            let place = match (&stdio_place, server.transport.as_str()) {
                (Some(Err(reason)), "stdio") => Err(reason.clone()),
                (Some(Ok(place)), "stdio") => Ok(Some(place)),
                _ => Ok(None),
            };
            let connected = match place {
                Err(reason) => Err(reason),
                Ok(place) => {
                    let launch = |cmd: &str| self.process(cmd, true, place);
                    McpClient::connect(server, launch).await
                }
            };
            let connected = match connected {
                Ok(mut client) => client.list_tools().await.map(|tools| (client, tools)),
                Err(e) => Err(e),
            };
            let (client, tools) = match connected {
                Ok(pair) => pair,
                Err(e) => {
                    let error = format!("MCP-сервер {} недоступен: {e}", server.name);
                    self.trace_store
                        .add_entry(task_id, 0, "error", &error, None)
                        .await?;
                    if let Some(tx) = steps {
                        let _ = tx.send(Step::note(error));
                    }
                    continue;
                }
            };
            let idx = session.clients.len();
            session.clients.push(client);
            for tool in tools {
                let llm_name = mcp::llm_tool_name(&server.name, &tool.name);
                if builtin.contains(&llm_name)
                    || session.tools.iter().any(|t| t.llm_name == llm_name)
                {
                    continue;
                }
                let description = format!("[MCP {}] {}", server.name, tool.description);
                session.tools.push(McpTool {
                    client: idx,
                    spec: serde_json::json!({
                        "type": "function",
                        "function": {
                            "name": llm_name,
                            "description": description.trim(),
                            "parameters": tool.input_schema,
                        }
                    }),
                    name: tool.name,
                    llm_name,
                });
            }
        }
        Ok(session)
    }

    /// Вызов инструмента MCP: трасса, шаг в чат (тело — `mcp <сервер>.<инструмент>
    /// <аргументы>`, скрытая часть — результат). Ошибка инструмента или
    /// транспорта уходит модели текстом.
    async fn mcp_call(
        &self,
        task_id: &str,
        step: i32,
        mcp: &mut McpSession,
        tool: usize,
        arguments: serde_json::Value,
        steps: Option<&StepSender>,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let (client, name, llm_name) = (
            mcp.tools[tool].client,
            mcp.tools[tool].name.clone(),
            mcp.tools[tool].llm_name.clone(),
        );
        let mcp_client = &mut mcp.clients[client];
        let label = format!("mcp {}.{name} {arguments}", mcp_client.name);
        self.trace_store
            .add_entry(task_id, step, "command", &label, None)
            .await?;
        let output = match mcp_client.call_tool(&name, arguments.clone()).await {
            Ok((text, false)) => text,
            Ok((text, true)) => format!("Ошибка инструмента: {text}"),
            Err(e) => format!("Ошибка MCP: {e}"),
        };
        self.trace_store
            .add_entry(task_id, step, "command_output", &output, None)
            .await?;
        if let Some(tx) = steps {
            let _ = tx.send(Step::call(label, output.clone(), &llm_name, arguments));
        }
        Ok(for_model(&output))
    }

    /// Действия текстового режима и пояснение (текст ответа без блоков команд).
    /// Вопрос человеку важнее команд того же ответа.
    fn text_actions(&self, text: &str) -> (Vec<Action>, String) {
        if let Some(q) = self
            .ask_human_regex
            .captures(text)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
            .filter(|q| !q.is_empty())
        {
            return (vec![Action::AskHuman(q)], String::new());
        }
        let actions: Vec<Action> = self
            .command_regex
            .captures_iter(text)
            .filter_map(|c| {
                let station = c
                    .get(1)
                    .map(|m| m.as_str().trim().to_string())
                    .filter(|s| !s.is_empty());
                let command = c.get(2)?.as_str().trim().to_string();
                (!command.is_empty()).then_some(Action::Shell {
                    call_id: String::new(),
                    command,
                    station,
                })
            })
            .collect();
        let note = self.command_regex.replace_all(text, "").trim().to_string();
        (actions, note)
    }

    /// Вопрос человеку: запрос в БД, задача — `waiting_human`.
    async fn ask_human(
        &self,
        task_id: &str,
        step: i32,
        question: &str,
    ) -> Result<AgentOutcome, Box<dyn std::error::Error + Send + Sync>> {
        let request_id = self
            .trace_store
            .create_human_request(task_id, question)
            .await?;
        self.trace_store
            .add_entry(task_id, step, "human_request", question, Some(&request_id))
            .await?;
        self.trace_store.wait_human_task(task_id).await?;
        Ok(AgentOutcome::Question {
            request_id,
            question: question.to_string(),
        })
    }

    /// Инструмент `shell`: проверка списка инструментов, место команды
    /// (станция из вызова), исполнение, трасса и шаг в чат. Отказ и провал
    /// команды — не ошибка прогона: текст уходит модели результатом, она может
    /// исправиться.
    async fn shell(
        &self,
        task_id: &str,
        step: i32,
        command: &str,
        station: Option<String>,
        steps: Option<&StepSender>,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let placed = match command_allowed(&self.role_config.tools, command) {
            Err(word) => Err(format!(
                "Команда отклонена: `{word}` нет в списке разрешённых инструментов ({}).",
                self.role_config.tools.join(", ")
            )),
            Ok(()) => self
                .placement(station.clone())
                .await
                .map_err(|reason| format!("Команда не выполнена: {reason}")),
        };
        let output = match placed {
            Err(error) => {
                self.trace_store
                    .add_entry(task_id, step, "error", &error, None)
                    .await?;
                error
            }
            Ok(place) => {
                self.trace_store
                    .add_entry(task_id, step, "command", command, None)
                    .await?;
                let output = self.execute_command(command, place.as_ref()).await?;
                // Секреты проекта станции — `***` и в трассе, и в чате, и для
                // модели. Это защита от случайной утечки, не граница.
                let output = match &place {
                    Some(place) => mask_secrets(&output, &place.secrets),
                    None => output,
                };
                self.trace_store
                    .add_entry(task_id, step, "command_output", &output, None)
                    .await?;
                output
            }
        };
        if let Some(tx) = steps {
            // В чате видно, на какой станции шла команда.
            let (body, arguments) = match &station {
                Some(st) => (
                    format!("{st}$ {command}"),
                    serde_json::json!({"command": command, "station": st}),
                ),
                None => (command.to_string(), serde_json::json!({"command": command})),
            };
            let _ = tx.send(Step::call(body, output.clone(), "shell", arguments));
        }
        Ok(for_model(&output))
    }

    /// Место команды: у агента на станциях — станция из вызова, где он
    /// держатель или гость; без станций — фиксированный executor (None).
    async fn placement(&self, station: Option<String>) -> Result<Option<Placement>, String> {
        let Some(stations) = &self.stations else {
            return Ok(None);
        };
        let Some(station) = station else {
            return Err(
                "укажи станцию (station: ws-<номер>) — свою или ту, где ты гость; \
                 список — инструмент stations"
                    .to_string(),
            );
        };
        stations.place(station).await.map(Some)
    }

    /// Инструмент управления станциями: трасса, вызов рантайма, шаг в чат.
    async fn station_tool(
        &self,
        task_id: &str,
        step: i32,
        name: &str,
        arguments: serde_json::Value,
        steps: Option<&StepSender>,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let label = format!("{name} {arguments}");
        self.trace_store
            .add_entry(task_id, step, "command", &label, None)
            .await?;
        let output = match &self.stations {
            Some(stations) => stations.call(name.to_string(), arguments.clone()).await,
            None => "Ошибка: станции здесь недоступны".to_string(),
        };
        self.trace_store
            .add_entry(task_id, step, "command_output", &output, None)
            .await?;
        if let Some(tx) = steps {
            let _ = tx.send(Step::call(label, output.clone(), name, arguments));
        }
        Ok(output)
    }

    /// Процесс команды агента: на станции — от root как есть (держатель и
    /// гость равны, cwd — рабочая область станции); без станций —
    /// фиксированным executor'ом как есть.
    fn process(&self, command: &str, interactive: bool, place: Option<&Placement>) -> Command {
        match place {
            Some(place) => {
                let wrapped = scope::station_command(
                    &place.access,
                    &self.station_root,
                    place.core.as_ref(),
                    command,
                );
                exec_command(&place.executor, &wrapped, interactive, RunAs::Root)
            }
            None => exec_command(&self.executor, command, interactive, RunAs::Station),
        }
    }

    /// Исполнить команду агента и вернуть её вывод. Время ограничено
    /// `command_timeout`: на станции команду дополнительно оборачивает
    /// `timeout -s KILL` внутри станции — убийство локального `kubectl exec`/
    /// `docker exec` процесс в контейнере не останавливает (дочерние процессы,
    /// ушедшие в фон, `timeout` не добивает). Локальный клиент убивается при
    /// выходе за предел с запасом (`kill_on_drop`), модель получает пометку.
    async fn execute_command(
        &self,
        command: &str,
        place: Option<&Placement>,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let secs = self.command_timeout.as_secs().max(1);
        let command = match place {
            Some(_) => format!("exec timeout -s KILL {secs} sh -c {}", quote(command)),
            None => command.to_string(),
        };
        let mut process = self.process(&command, false, place);
        process.kill_on_drop(true);
        let started = Instant::now();
        let grace = Duration::from_secs(5);
        let note = format!(
            "[команда прервана: дольше {secs} с. Долгие процессы (серверы, watch) \
             запускай в фоне с выводом в файл]"
        );
        match tokio::time::timeout(self.command_timeout + grace, process.output()).await {
            Ok(output) => {
                let mut text = format_output(&output?);
                if started.elapsed() >= self.command_timeout {
                    text.push('\n');
                    text.push_str(&note);
                }
                Ok(text)
            }
            Err(_) => Ok(note),
        }
    }
}

#[cfg(test)]
mod tests {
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
        let file = std::env::temp_dir().join(format!("aga_agent_test_{}.db", uuid::Uuid::new_v4()));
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
            kubectl_exec_args("aga", "ws-7", "ls -la"),
            vec!["exec", "-n", "aga", "ws-7", "--", "sh", "-c", "ls -la"]
        );
    }

    #[test]
    fn agent_commands_run_in_workstation_container() {
        assert_eq!(
            docker_exec_args("ws-7", "ls -la"),
            vec!["exec", "-u", "1000:1000", "ws-7", "sh", "-c", "ls -la"]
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
        let dir = std::env::temp_dir().join(format!("aga_mcp_agent_{}", uuid::Uuid::new_v4()));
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
        let marker = std::env::temp_dir().join(format!("aga_mcp_text_{}", uuid::Uuid::new_v4()));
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

    /// Станции-заглушка: запоминает, какие станции просили; держатель на
    /// любой станции (команда — локальный `sh -c` в `root`), либо отказ.
    struct FakeStations {
        asked: Arc<std::sync::Mutex<Vec<String>>>,
        refuse: Option<String>,
        mcp_refuse: Option<String>,
        /// Секреты проекта станции (закрываются в выводе).
        secrets: Vec<String>,
    }

    impl Stations for FakeStations {
        fn place(
            &self,
            station: String,
        ) -> crate::workstation::BoxFuture<Result<Placement, String>> {
            self.asked.lock().unwrap().push(station);
            let refuse = self.refuse.clone();
            let secrets = self.secrets.clone();
            Box::pin(async move {
                match refuse {
                    Some(reason) => Err(reason),
                    None => Ok(Placement {
                        executor: Executor::Sh,
                        access: StationAccess::Holder,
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
                        access: StationAccess::Holder,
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
        assert!(
            !bodies[1]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "tool"
                    && m["content"].as_str().unwrap_or("").contains("s3cr3t"))
        );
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
    fn common_prompt_tells_holder_to_warn_guests_and_wait_before_restart() {
        let prompt = COMMON_PROMPT;
        assert!(prompt.contains("restart_station"), "{prompt}");
        assert!(
            prompt.contains("Перед перезапуском предупреди гостей станции в чате"),
            "{prompt}"
        );
        assert!(
            prompt.contains("если кому-то нужно срочно закончить, дождись их"),
            "{prompt}"
        );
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
        let dir = std::env::temp_dir().join(format!("aga_{tag}_{}", uuid::Uuid::new_v4()));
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
        // Станцию взяли из вызова; держатель работает в рабочей области станции.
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
            .any(|t| t["function"]["name"] == "take_station"));
        let _ = std::fs::remove_dir_all(&root);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn command_on_station_not_held_or_guested_is_refused_with_reason() {
        let root = temp_dir("station_refused");
        let marker = root.join("ran");
        let (url, llm, bodies) = mock_llm_seq(vec![
            station_shell_call("c1", &format!("touch '{}'", marker.display()), Some("ws-3")),
            serde_json::json!("Понял"),
        ])
        .await;
        let (store, file) = store().await;
        let (stations, _) = fake_stations(
            Some("ws-3: на этой станции ты не держатель и не гость"),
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
            "Команда не выполнена: ws-3: на этой станции ты не держатель и не гость"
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
        let marker = std::env::temp_dir().join(format!("aga_mcp_nost_{}", uuid::Uuid::new_v4()));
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
}
