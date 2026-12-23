//! Агент: цикл «модель → действия → результат модели» одного прогона. Про чат
//! не знает: шаги и вопросы отдаёт рантайму.
//!
//! # Инструменты агента — нативный function calling, текстовый режим — запасной
//!
//! Режим задаёт LLM-подключение (`llm_connections.native_tools`, по умолчанию
//! 1). Нативный: в запрос уходят `tools` (`agent::tool_specs`:
//! `shell(command)`, `ask_human(question)`), действия — `tool_calls` ответа,
//! результат команды возвращается модели сообщением `role=tool` на id вызова.
//! Текстовый (для моделей без function calling): каждый блок ```` ```bash
//! ````/```` ```sh ```` — один скрипт целиком, вывод возвращается
//! user-сообщением `$ <команда>\n<вывод>`, вопрос — маркер
//! `[ASK_HUMAN]...[/ASK_HUMAN]`; блок без языка не исполняется. Ответ без
//! действий — финальный. Системный промпт = правила агента (описание + скиллы) +
//! в рантайме строка «В чате ты — @имя…» (имя пользователя, от которого пишет
//! агент: иначе маленькие модели считают `@имя` в вопросе кем-то другим и
//! пересылают вопрос людям) + `prompts/all-agents.md` + протокол режима
//! (`prompts/tools-native.md` / `tools-text.md`) + список разрешённых
//! инструментов; файлы встраиваются в бинарь (`include_str!`). Провал команды
//! (код выхода ≠ 0) и отказ по списку инструментов — не ошибка прогона: текст
//! уходит модели результатом (код выхода дописывается строкой `[exit code N]`).
//! Команда ограничена по времени (env `AGA_COMMAND_TIMEOUT_SECS`, 600): в
//! воркстейшне её оборачивает `timeout -s KILL` внутри станции, локальный
//! `kubectl/docker exec` убивается с запасом 5 с (`kill_on_drop`), модель
//! получает пометку «команда прервана» (ушедшие в фон дочерние процессы
//! `timeout` не добивает). Вывод команды и MCP-инструмента модели уходит
//! обрезанным посередине (16 000 символов: начало 10 000 + конец 6 000,
//! `agent::truncate_middle`), в трассе — полностью. Исчерпан `max_iterations` —
//! в чат уходит «Лимит шагов исчерпан, задача не завершена», статус
//! `max_iterations_reached`. Прогон упал (ошибка LLM и т.п.) — ответ «Ошибка:
//! …» в чат, статус `failed`; задачи, оставшиеся `running` после рестарта
//! рантайма, при старте `aga agent` помечаются `interrupted`
//! (`TraceStore::interrupt_running_tasks`). MCP-инструменты добавляются к
//! `tool_specs` на прогон (см. ниже).

mod actions;
mod allowlist;
mod exec;
mod mcp_session;
mod output;

#[cfg(test)]
pub use actions::tool_specs;
pub use exec::*;
pub use output::{mask_secrets, truncate_middle};

use crate::config::RoleConfig;
use crate::llm::{LlmClient, Message};
use crate::scope;
use crate::shell::quote;
use crate::trace::TraceStore;
use crate::workstation::{Placement, Stations};
use actions::{native_actions, offered_tools, Action};
use allowlist::command_allowed;
use mcp_session::McpSession;
use output::{for_model, format_output};
use regex::Regex;
use std::time::{Duration, Instant};
use tokio::process::Command;

#[cfg(test)]
mod tests;

/// Общая инструкция агентам и протокол инструментов по режиму LLM-подключения.
const COMMON_PROMPT: &str = include_str!("../../prompts/all-agents.md");
const NATIVE_TOOLS_PROMPT: &str = include_str!("../../prompts/tools-native.md");
const TEXT_TOOLS_PROMPT: &str = include_str!("../../prompts/tools-text.md");

pub struct Agent {
    role_config: RoleConfig,
    llm_client: LlmClient,
    trace_store: TraceStore,
    command_regex: Regex,
    ask_human_regex: Regex,
    /// Способ исполнения без станций (локальный `sh -c` и тесты).
    executor: Executor,
    /// Станции агента: команды идут на станцию из вызова по его доступу.
    /// None — агент без станций (фиксированный executor).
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

    /// Агент на станциях: команды и stdio MCP-серверы — на станциях по его
    /// доступу (админ — root, обычный — выданные папки).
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
            offered_tools(&mcp)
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
            let reply = self.ask_model(task_id, step, &messages, &tools).await?;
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
                if let Action::AskHuman(question) = &action {
                    return self.ask_human(task_id, step, question).await;
                }
                let (call_id, output) = self
                    .act(task_id, step, action, &mut mcp, steps.as_ref())
                    .await?;
                if native {
                    messages.push(Message::tool(&call_id, &output));
                } else {
                    text_results.push(output);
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

    /// Запрос к модели: ответ с токенами и вызовами — в трассу.
    async fn ask_model(
        &self,
        task_id: &str,
        step: i32,
        messages: &[Message],
        tools: &[serde_json::Value],
    ) -> Result<Message, Box<dyn std::error::Error + Send + Sync>> {
        let llm_reply = self
            .llm_client
            .chat(&self.role_config.llm, messages, tools)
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
        Ok(reply)
    }

    /// Выполнить действие: id вызова и результат для модели. Отказ и провал —
    /// тоже результат; ошибка прогона — только сбой трассы.
    async fn act(
        &self,
        task_id: &str,
        step: i32,
        action: Action,
        mcp: &mut McpSession,
        steps: Option<&StepSender>,
    ) -> Result<(String, String), Box<dyn std::error::Error + Send + Sync>> {
        Ok(match action {
            Action::Shell {
                call_id,
                command,
                station,
            } => {
                let output = self.shell(task_id, step, &command, station, steps).await?;
                if self.role_config.llm.native_tools {
                    (call_id, output)
                } else {
                    (call_id, format!("$ {command}\n{output}"))
                }
            }
            Action::Station {
                call_id,
                name,
                arguments,
            } => {
                let output = self
                    .station_tool(task_id, step, &name, arguments, steps)
                    .await?;
                (call_id, output)
            }
            Action::Mcp {
                call_id,
                tool,
                arguments,
            } => {
                let output = self
                    .mcp_call(task_id, step, mcp, tool, arguments, steps)
                    .await?;
                (call_id, output)
            }
            Action::StartThread {
                call_id,
                title,
                message,
            } => {
                let output = self.start_thread(task_id, step, title, message).await?;
                (call_id, output)
            }
            Action::Invalid { call_id, error } => {
                self.trace_store
                    .add_entry(task_id, step, "error", &error, None)
                    .await?;
                (call_id, error)
            }
            // Вопрос завершает прогон — его обрабатывает `run`.
            Action::AskHuman(question) => (String::new(), question),
        })
    }

    /// Инструмент `start_thread`: трасса и вызов рантайма.
    async fn start_thread(
        &self,
        task_id: &str,
        step: i32,
        title: String,
        message: String,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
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
        Ok(result)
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

    /// Место команды: у агента на станциях — станция из вызова по его
    /// доступу; без станций — фиксированный executor (None).
    async fn placement(&self, station: Option<String>) -> Result<Option<Placement>, String> {
        let Some(stations) = &self.stations else {
            return Ok(None);
        };
        let Some(station) = station else {
            return Err("укажи станцию (station: ws-<номер>) — где у тебя доступ; \
                 список — инструмент stations"
                .to_string());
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

    /// Процесс команды агента: на станции — по его доступу (админ — root,
    /// обычный — песочница выданных папок); без станций — фиксированным
    /// executor'ом как есть.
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
