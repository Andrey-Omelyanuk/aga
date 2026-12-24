//! Инструменты агента для модели и действия, которые она ими вызывает.

use super::mcp_session::McpSession;
use crate::llm::Message;
use crate::workstation::{external_tool_specs, station_tool_specs, EXTERNAL_TOOLS, STATION_TOOLS};

/// Описания нативных инструментов агента (OpenAI-compatible `tools`).
/// `stations` — агент работает на станциях: `shell` требует станцию.
pub fn tool_specs(stations: bool) -> Vec<serde_json::Value> {
    let shell = if stations {
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "shell",
                "description": "Выполнить команду bash на станции: доступна любая программа, которая \
                    там установлена. Агент-админ работает на любой станции от root (cwd /work); \
                    обычный агент — в выданных ему папках от своего пользователя станции, без root. \
                    Каждый вызов — новый bash: cd и переменные прошлого не сохраняются. \
                    Возвращает stdout, stderr и код выхода.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": {"type": "string", "description": "Команда или скрипт bash"},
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
pub(super) fn start_thread_spec() -> serde_json::Value {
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

/// Инструменты прогона для модели: встроенные, станций и MCP-серверов.
pub(super) fn offered_tools(mcp: &McpSession) -> Vec<serde_json::Value> {
    let mut specs = tool_specs(mcp.stations);
    if mcp.start_thread {
        specs.push(start_thread_spec());
    }
    if mcp.stations {
        specs.extend(station_tool_specs());
    }
    if mcp.external {
        specs.extend(external_tool_specs());
    }
    specs.extend(mcp.tools.iter().map(|t| t.spec.clone()));
    specs
}

/// Действие, которое модель попросила выполнить на шаге.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Action {
    /// Команда sh; `call_id` — id нативного вызова (в текстовом режиме пусто),
    /// `station` — станция из вызова (агент на станциях).
    Shell {
        call_id: String,
        command: String,
        station: Option<String>,
    },
    /// Инструмент станций (`STATION_TOOLS`) или внешнего репозитория
    /// (`EXTERNAL_TOOLS`).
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
pub(super) fn native_actions(reply: &Message, mcp: &McpSession) -> Vec<Action> {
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
                name if (mcp.stations && STATION_TOOLS.contains(&name))
                    || (mcp.external && EXTERNAL_TOOLS.contains(&name)) =>
                {
                    Action::Station {
                        call_id,
                        name: name.to_string(),
                        arguments: if args.is_object() {
                            args.clone()
                        } else {
                            serde_json::json!({})
                        },
                    }
                }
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
