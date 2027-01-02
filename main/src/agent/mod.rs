//! Агент: цикл «модель → действия → результат модели» одного прогона. Про чат
//! не знает: шаги и вопросы отдаёт рантайму.
//!
//! # Инструменты агента — нативный function calling, текстовый режим — запасной
//!
//! Режим задаёт LLM-подключение (`llm_connections.native_tools`, по умолчанию
//! 1). Нативный: в запрос уходят `tools` (`actions::offered_tools`: `shell`,
//! `ask_human`, `start_thread`, инструменты станций и MCP-серверов), действия —
//! `tool_calls` ответа, результат возвращается модели сообщением `role=tool` на
//! id вызова.
//! Текстовый (для моделей без function calling): каждый блок ```` ```bash
//! ````/```` ```sh ```` — один скрипт целиком, вывод возвращается
//! user-сообщением `$ <команда>\n<вывод>`, вопрос — маркер
//! `[ASK_HUMAN]...[/ASK_HUMAN]`; блок без языка не исполняется. Ответ без
//! действий — финальный. Системный промпт = правила агента (описание + скиллы) +
//! в рантайме строка «В чате ты — @имя…» (имя пользователя, от которого пишет
//! агент: иначе маленькие модели считают `@имя` в вопросе кем-то другим и
//! пересылают вопрос людям) + `prompts/all-agents.md` + протокол режима
//! (`prompts/tools-native.md` / `tools-text.md`); в чате настроек общая инструкция
//! и протокол свои (`Instructions::SETTINGS`); файлы встраиваются в бинарь
//! (`include_str!`). Команду агента исполняет bash; какие команды ему можно,
//! решает ОС станции (`scope.rs`), а не ядро. Провал команды (код выхода ≠ 0) и
//! отказ в станции — не ошибка прогона: текст уходит модели результатом (код
//! выхода дописывается строкой `[exit code N]`).
//! Команда ограничена по времени (env `AGA_COMMAND_TIMEOUT_SECS`, 600): в
//! воркстейшне её оборачивает `timeout -s KILL` внутри станции, локальный
//! `kubectl exec` убивается с запасом 5 с (`kill_on_drop`), модель
//! получает пометку «команда прервана» (ушедшие в фон дочерние процессы
//! `timeout` не добивает). Вывод команды и MCP-инструмента модели уходит
//! обрезанным посередине (16 000 символов: начало 10 000 + конец 6 000,
//! `agent::truncate_middle`), в трассе — полностью. Исчерпан `max_iterations` —
//! в чат уходит «Лимит шагов исчерпан, задача не завершена», статус
//! `max_iterations_reached`. Ответ, оборванный на пределе длины, работу не
//! кончает и не исполняется: модель узнаёт об этом и продолжает меньшими частями,
//! а на третий раз подряд прогон кончается честным отказом (`failed`). Прогон
//! упал (ошибка LLM и т.п.) — ответ «Ошибка: …» в чат, статус `failed`; задачи,
//! оставшиеся `running` после рестарта рантайма, при старте `aga agent`
//! помечаются `interrupted` (`TraceStore::interrupt_running_tasks`).

mod actions;
mod exec;
mod mcp_session;
mod output;

pub use exec::*;
pub use output::{mask_secrets, truncate_middle};

use crate::config::RoleConfig;
use crate::llm::{LlmClient, Message};
use crate::scope;
use crate::shell::quote;
use crate::trace::TraceStore;
use crate::workstation::{BoxFuture, Placement, Reply, Stations};
use actions::{native_calls, offered_tools, Action, Call};
use mcp_session::McpSession;
use output::{for_model, format_output};
use regex::Regex;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Command;

#[cfg(test)]
mod tests;

/// Общая инструкция и протокол инструментов по режиму LLM-подключения.
#[derive(Debug, Clone, Copy)]
pub struct Instructions {
    common: &'static str,
    native: &'static str,
    text: &'static str,
    /// Что значит сообщение с `@именем` агента (`{name}`).
    addressed: &'static str,
}

/// Имя в сообщении — поручение.
const MENTION_IS_TASK: &str =
    "Сообщение с @{name} — задача тебе: выполни её сам, не пересылай и не переспрашивай.";

impl Instructions {
    /// Агенты чатов проектов.
    pub const AGENTS: Self = Self {
        common: include_str!("../../prompts/all-agents.md"),
        native: include_str!("../../prompts/tools-native.md"),
        text: include_str!("../../prompts/tools-text.md"),
        addressed: MENTION_IS_TASK,
    };
    /// Бот-админ в чате проекта: даёт ресурсы, разработкой не занимается. Имя его здесь
    /// часто пишут мимоходом, поэтому поручением оно само по себе не считается.
    pub const PROJECT_ADMIN: Self = Self {
        common: include_str!("../../prompts/project-admin.md"),
        native: include_str!("../../prompts/project-admin-tools.md"),
        text: include_str!("../../prompts/project-admin-text.md"),
        addressed: "Сообщение с @{name} — ещё не просьба: сначала пойми, просят ли у тебя ресурс.",
    };
    /// Бот-админ в чате настроек: команд bash там нет, настраивает он саму aga.
    pub const SETTINGS: Self = Self {
        common: include_str!("../../prompts/settings.md"),
        native: include_str!("../../prompts/settings-tools.md"),
        text: include_str!("../../prompts/settings-text.md"),
        addressed: MENTION_IS_TASK,
    };
}

/// Сколько раз подряд ответ модели может оборваться на пределе длины.
const MAX_CUT_REPLIES: u32 = 3;
/// Что модель узнаёт об оборванном ответе.
const CUT_REPLY: &str = "[aga] Твой ответ оборвался: он длиннее предела модели. Ничего из него не \
    выполнено и в чат не ушло. Продолжай меньшими частями: рассуждай короче, большой файл пиши \
    несколькими командами. Если это был ответ в чат — напиши его заново, короче.";

pub struct Agent {
    role_config: RoleConfig,
    llm_client: LlmClient,
    trace_store: TraceStore,
    command_regex: Regex,
    ask_human_regex: Regex,
    /// Станции агента: команды идут на станцию из вызова по его доступу.
    stations: Arc<dyn Stations>,
    /// Рабочая область станции (`/work`; тесты — временный каталог).
    station_root: String,
    /// Инструмент `start_thread` (только при заданном — в чате рантайма).
    thread_starter: Option<ThreadStarter>,
    /// Предел времени одной команды (`command_timeout`; тесты укорачивают).
    command_timeout: Duration,
    /// Имя пользователя, от которого агент пишет в чате (без `@`): упоминание
    /// этого имени — обращение к самому агенту.
    chat_name: Option<String>,
    instructions: Instructions,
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
        /// Вызов инструмента, который ждёт ответа (`Reply::Confirm`,
        /// `Reply::Secret`): `{"name", "arguments"}`. None — обычный вопрос.
        call: Option<serde_json::Value>,
        /// Вызову нужно не согласие, а ключ или пароль.
        secret: bool,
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
pub type KeepGoing = Arc<dyn Fn() -> BoxFuture<bool> + Send + Sync>;

/// Начать нить от сообщения, на которое отвечает агент: (заголовок, первое
/// сообщение) → текст результата для модели. Даёт рантайм — агент про чат не
/// знает.
pub type ThreadStarter =
    Arc<dyn Fn(String, String) -> BoxFuture<Result<String, String>> + Send + Sync>;

/// Шаг прогона: куда идут записи трассы и ход работы.
struct Turn<'a> {
    trace: &'a TraceStore,
    task_id: &'a str,
    /// Номер шага; 0 — до первого запроса к модели.
    step: i32,
    steps: Option<&'a StepSender>,
}

impl Turn<'_> {
    /// Запись в трассу.
    async fn log(&self, entry_type: &str, content: &str) -> Result<(), sqlx::Error> {
        self.trace
            .add_entry(self.task_id, self.step, entry_type, content, None)
            .await
    }

    /// Шаг работы — наблюдателю (в чат).
    fn show(&self, step: Step) {
        if let Some(steps) = self.steps {
            let _ = steps.send(step);
        }
    }
}

/// Чем кончилось действие модели.
enum Acted {
    /// Результат — модели.
    Output(String),
    /// Вопрос человеку: он завершает прогон.
    Ask(Question),
}

/// Вопрос человеку и вызов инструмента, который ждёт ответа
/// (`AgentOutcome::Question`).
struct Question {
    text: String,
    call: Option<serde_json::Value>,
    secret: bool,
}

impl Agent {
    /// Команды и stdio MCP-серверы агента — на `stations` по его доступу
    /// (админ — root, обычный — выданные папки).
    pub fn new(
        role_config: RoleConfig,
        llm_client: LlmClient,
        trace_store: TraceStore,
        stations: Arc<dyn Stations>,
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
            stations,
            station_root: scope::STATION_ROOT.to_string(),
            thread_starter: None,
            command_timeout: command_timeout(),
            chat_name: None,
            instructions: Instructions::AGENTS,
            note: None,
            keep_going: None,
        }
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

    /// Инструкции другого вида агента.
    pub fn with_instructions(mut self, instructions: Instructions) -> Self {
        self.instructions = instructions;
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

    /// Системный промпт: правила агента (описание + скиллы), общая инструкция и
    /// протокол инструментов по режиму.
    fn system_prompt(&self) -> String {
        let protocol = if self.role_config.llm.native_tools {
            self.instructions.native
        } else {
            self.instructions.text
        };
        let identity = match &self.chat_name {
            Some(name) => {
                let addressed = self.instructions.addressed.replace("{name}", name);
                format!("В чате ты — @{name}. {addressed}\n")
            }
            None => String::new(),
        };
        let identity = match &self.note {
            Some(note) => format!("{identity}{note}\n"),
            None => identity,
        };
        format!(
            "{}\n\n{identity}{}\n{}",
            self.role_config.prompt.trim(),
            self.instructions.common.trim(),
            protocol.trim()
        )
    }

    /// Прогон цикла. `steps` — наблюдатель хода работы (рантайм публикует его в
    /// чат).
    ///
    /// Режим берётся из LLM-подключения: нативный function calling (инструменты
    /// `shell`/`ask_human`) или запасной текстовый (блоки ```bash и маркер
    /// `[ASK_HUMAN]`). Ответ без действий — финальный.
    pub async fn run(
        &self,
        task_id: &str,
        context: Vec<Message>,
        steps: Option<StepSender>,
    ) -> Result<AgentOutcome, BoxError> {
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

        let turn = |step| Turn {
            trace: &self.trace_store,
            task_id,
            step,
            steps: steps.as_ref(),
        };
        let native = self.role_config.llm.native_tools;
        // MCP — только в нативном режиме: в текстовом вызывать их нечем.
        let mut mcp = McpSession::default();
        let mut tools = Vec::new();
        if native {
            mcp = self.connect_mcp(&turn(0)).await?;
            tools = offered_tools(&mcp);
        }
        let mut messages = vec![Message::system(&self.system_prompt())];
        messages.extend(context);
        let max_steps = self.role_config.max_iterations as i32;
        let mut answer: Option<String> = None;
        let mut cut_replies = 0;

        for step in 1..=max_steps {
            let turn = turn(step);
            // Шаг — запрос к модели и все действия её ответа: начатый
            // доделывается целиком, следующий не начинается.
            if let Some(keep_going) = &self.keep_going {
                if !keep_going().await {
                    turn.log("stopped", "шаг не начат").await?;
                    self.trace_store.complete_task(task_id, "stopped").await?;
                    return Ok(AgentOutcome::Stopped);
                }
            }
            let (reply, cut) = self.ask_model(&turn, &messages, &tools).await?;
            if cut {
                // Вызовы не исполняются: у последнего аргументы обрезаны, и
                // половина команды хуже, чем никакой.
                turn.log(
                    "error",
                    "Ответ оборван на пределе длины, из него ничего не выполнено",
                )
                .await?;
                cut_replies += 1;
                if cut_replies == MAX_CUT_REPLIES {
                    break;
                }
                let text = reply.content.trim();
                if !text.is_empty() {
                    messages.push(Message::assistant(text));
                }
                messages.push(Message::user(CUT_REPLY));
                continue;
            }
            cut_replies = 0;
            let (calls, note) = if native {
                (native_calls(&reply, &mcp), reply.content.trim().to_string())
            } else {
                self.text_calls(&reply.content)
            };
            if calls.is_empty() {
                answer = Some(reply.content.trim().to_string());
                break;
            }
            if !note.is_empty() {
                turn.show(Step::note(note));
            }
            messages.push(if native {
                reply
            } else {
                Message::assistant(&reply.content)
            });

            let mut text_results: Vec<String> = Vec::new();
            for call in calls {
                let output = match call.action {
                    Ok(action) => match self.act(&turn, action, &mut mcp).await? {
                        Acted::Output(output) => output,
                        Acted::Ask(question) => return self.ask_human(&turn, question).await,
                    },
                    Err(error) => {
                        turn.log("error", &error).await?;
                        error
                    }
                };
                if native {
                    messages.push(Message::tool(&call.id, &output));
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
            None if cut_replies == MAX_CUT_REPLIES => (
                "failed",
                format!(
                    "Ответ модели {MAX_CUT_REPLIES} раза подряд оборвался на пределе длины, \
                     задача не завершена. Попросите сделать её частями. Ход работы — в чате и \
                     трассе."
                ),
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

    /// Запрос к модели: ответ с токенами и вызовами — в трассу. Второе значение —
    /// оборван ли ответ на пределе длины.
    async fn ask_model(
        &self,
        turn: &Turn<'_>,
        messages: &[Message],
        tools: &[serde_json::Value],
    ) -> Result<(Message, bool), BoxError> {
        let llm_reply = self
            .llm_client
            .chat(&self.role_config.llm, messages, tools)
            .await?;
        if let Some(usage) = llm_reply.usage {
            self.trace_store
                .add_task_usage(turn.task_id, usage.prompt_tokens, usage.completion_tokens)
                .await?;
            let usage = serde_json::to_string(&usage).unwrap_or_default();
            turn.log("llm_usage", &usage).await?;
        }
        let mut reply = llm_reply.message;
        // id вызова обязателен для ответа на него; часть серверов его не даёт.
        for (i, call) in reply.tool_calls.iter_mut().enumerate() {
            if call.id.is_empty() {
                call.id = format!("call_{}_{i}", turn.step);
            }
        }
        let mut logged = reply.content.clone();
        if !reply.tool_calls.is_empty() {
            logged.push_str(&format!(
                "\n[tool_calls] {}",
                serde_json::to_string(&reply.tool_calls).unwrap_or_default()
            ));
        }
        turn.log("llm_response", &logged).await?;
        Ok((reply, llm_reply.cut))
    }

    /// Выполнить действие. Отказ и провал — тоже результат модели; ошибка
    /// прогона — только сбой трассы.
    async fn act(
        &self,
        turn: &Turn<'_>,
        action: Action,
        mcp: &mut McpSession,
    ) -> Result<Acted, BoxError> {
        let output = match action {
            Action::Shell { command, station } => {
                let output = self.shell(turn, &command, station).await?;
                if self.role_config.llm.native_tools {
                    output
                } else {
                    format!("$ {command}\n{output}")
                }
            }
            Action::Station { name, arguments } => {
                let (text, secret) = match self.station_tool(turn, &name, &arguments).await? {
                    Reply::Text(output) => return Ok(Acted::Output(output)),
                    Reply::Confirm(question) => (question, false),
                    Reply::Secret(question) => (question, true),
                };
                let call = Some(serde_json::json!({"name": name, "arguments": arguments}));
                return Ok(Acted::Ask(Question { text, call, secret }));
            }
            Action::Mcp { tool, arguments } => self.mcp_call(turn, mcp, tool, arguments).await?,
            Action::StartThread { title, message } => {
                self.start_thread(turn, title, message).await?
            }
            Action::AskHuman(text) => {
                return Ok(Acted::Ask(Question {
                    text,
                    call: None,
                    secret: false,
                }))
            }
        };
        Ok(Acted::Output(output))
    }

    /// Инструмент `start_thread`: трасса и вызов рантайма.
    async fn start_thread(
        &self,
        turn: &Turn<'_>,
        title: String,
        message: String,
    ) -> Result<String, BoxError> {
        turn.log("command", &format!("start_thread «{title}»: {message}"))
            .await?;
        let result = match &self.thread_starter {
            Some(start) => start(title, message)
                .await
                .unwrap_or_else(|e| format!("Ошибка: {e}")),
            None => "Ошибка: нити здесь недоступны".to_string(),
        };
        turn.log("command_output", &result).await?;
        Ok(result)
    }

    /// Вызовы текстового режима и пояснение (текст ответа без блоков команд).
    /// Вопрос человеку важнее команд того же ответа.
    fn text_calls(&self, text: &str) -> (Vec<Call>, String) {
        let call = |action| Call {
            id: String::new(),
            action: Ok(action),
        };
        let group = |c: &regex::Captures, i: usize| {
            c.get(i)
                .map(|m| m.as_str().trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let question = self.ask_human_regex.captures(text);
        if let Some(question) = question.and_then(|c| group(&c, 1)) {
            return (vec![call(Action::AskHuman(question))], String::new());
        }
        let calls = self
            .command_regex
            .captures_iter(text)
            .filter_map(|c| {
                Some(call(Action::Shell {
                    command: group(&c, 2)?,
                    station: group(&c, 1),
                }))
            })
            .collect();
        let note = self.command_regex.replace_all(text, "").trim().to_string();
        (calls, note)
    }

    /// Вопрос человеку: запрос в БД, задача — `waiting_human`.
    async fn ask_human(
        &self,
        turn: &Turn<'_>,
        question: Question,
    ) -> Result<AgentOutcome, BoxError> {
        let Question { text, call, secret } = question;
        let question = text;
        let (trace, task_id) = (turn.trace, turn.task_id);
        let request_id = trace.create_human_request(task_id, &question).await?;
        trace
            .add_entry(
                task_id,
                turn.step,
                "human_request",
                &question,
                Some(&request_id),
            )
            .await?;
        trace.wait_human_task(task_id).await?;
        Ok(AgentOutcome::Question {
            request_id,
            question,
            call,
            secret,
        })
    }

    /// Инструмент `shell`: место команды (станция из вызова), исполнение,
    /// трасса и шаг в чат. Отказ и провал команды — не ошибка прогона: текст
    /// уходит модели результатом, она может исправиться.
    async fn shell(
        &self,
        turn: &Turn<'_>,
        command: &str,
        station: Option<String>,
    ) -> Result<String, BoxError> {
        let place = match &station {
            Some(station) => self.stations.place(station.clone()).await,
            None => Err("укажи станцию (station: ws-<номер>) — где у тебя доступ; \
                 список — инструмент stations"
                .to_string()),
        };
        let output = match place {
            Err(reason) => {
                let error = format!("Команда не выполнена: {reason}");
                turn.log("error", &error).await?;
                error
            }
            Ok(place) => {
                turn.log("command", command).await?;
                let output = self.execute_command(command, &place).await?;
                // Секреты проекта станции — `***` и в трассе, и в чате, и для
                // модели. Это защита от случайной утечки, не граница.
                let output = mask_secrets(&output, &place.secrets);
                turn.log("command_output", &output).await?;
                output
            }
        };
        // В чате видно, на какой станции шла команда.
        let (body, arguments) = match &station {
            Some(st) => (
                format!("{st}$ {command}"),
                serde_json::json!({"command": command, "station": st}),
            ),
            None => (command.to_string(), serde_json::json!({"command": command})),
        };
        turn.show(Step::call(body, output.clone(), "shell", arguments));
        Ok(for_model(&output))
    }

    /// Инструмент управления станциями: трасса, вызов рантайма, шаг в чат. Ждёт
    /// согласия — шага нет: в чат уйдёт вопрос.
    async fn station_tool(
        &self,
        turn: &Turn<'_>,
        name: &str,
        arguments: &serde_json::Value,
    ) -> Result<Reply, BoxError> {
        let label = format!("{name} {arguments}");
        turn.log("command", &label).await?;
        let reply = self
            .stations
            .call(name.to_string(), arguments.clone())
            .await;
        if let Reply::Text(output) = &reply {
            turn.log("command_output", output).await?;
            turn.show(Step::call(label, output.clone(), name, arguments.clone()));
        }
        Ok(reply)
    }

    /// Процесс команды агента на станции — по его доступу: админ — root,
    /// обычный — песочница выданных папок.
    fn process(&self, command: &str, interactive: bool, place: &Placement) -> Command {
        let core = place.core.as_ref();
        let wrapped = scope::station_command(&place.access, &self.station_root, core, command);
        exec_command(&place.executor, &wrapped, interactive, RunAs::Root)
    }

    /// Исполнить команду агента и вернуть её вывод. Время ограничено
    /// `command_timeout`: команду оборачивает `timeout -s KILL` внутри станции —
    /// убийство локального `kubectl exec` процесс в поде не останавливает
    /// (дочерние процессы, ушедшие в фон, `timeout` не добивает). Локальный
    /// клиент убивается при выходе за предел с запасом (`kill_on_drop`), модель
    /// получает пометку.
    async fn execute_command(&self, command: &str, place: &Placement) -> Result<String, BoxError> {
        let secs = self.command_timeout.as_secs().max(1);
        let command = format!("exec timeout -s KILL {secs} bash -c {}", quote(command));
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
