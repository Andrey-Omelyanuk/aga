//! Инструменты агента для модели и действия, которые она ими вызывает.

use serde_json::{json, Value};

use super::mcp_session::McpSession;
use crate::llm::{FunctionCall, Message};
use crate::workstation::{str_arg, tool};

/// Инструмент `ask_human` (OpenAI-compatible `tools`).
pub(super) fn ask_human_spec() -> Value {
    tool(
        "ask_human",
        "Задать вопрос людям в чате и остановиться до ответа — только если без решения, \
         доступа или данных человека не продолжить. Вопрос, заданный тебе, не пересылай — \
         ответь сам.",
        json!({"question": {"type": "string", "description": "Текст вопроса"}}),
        &["question"],
    )
}

/// Инструмент `start_thread`: начать нить от сообщения, на которое отвечает
/// агент. Ответы в нити придут агенту отдельными запусками.
pub(super) fn start_thread_spec() -> Value {
    tool(
        "start_thread",
        "Начать нить (отдельное обсуждение) от сообщения, на которое ты отвечаешь. Упомяни в \
         первом сообщении @участника, которого просишь. Все ответы в нити придут тебе отдельно — \
         после вызова закончи текущий ответ.",
        json!({
            "title": {"type": "string", "description": "Заголовок нити"},
            "message": {"type": "string", "description": "Первое сообщение нити"}
        }),
        &["title", "message"],
    )
}

/// Инструменты прогона для модели: встроенные, станций и MCP-серверов.
pub(super) fn offered_tools(mcp: &McpSession) -> Vec<Value> {
    let mut specs = mcp.station_tools.clone();
    specs.push(ask_human_spec());
    if mcp.start_thread {
        specs.push(start_thread_spec());
    }
    specs.extend(mcp.tools.iter().map(|t| t.spec.clone()));
    specs
}

/// Имя инструмента из его описания.
pub(super) fn spec_name(spec: &Value) -> &str {
    spec["function"]["name"].as_str().unwrap_or_default()
}

/// Вызов, который модель сделала на шаге: id нативного вызова (в текстовом
/// режиме пусто) и действие. Не разобрать — ошибка, она уходит модели
/// результатом.
pub(super) struct Call {
    pub(super) id: String,
    pub(super) action: Result<Action, String>,
}

pub(super) enum Action {
    /// Команда на станции из вызова.
    Shell {
        command: String,
        station: Option<String>,
    },
    /// Инструмент станций (`Stations::tools`, кроме `shell`).
    Station {
        name: String,
        arguments: Value,
    },
    /// Инструмент MCP-сервера: индекс инструмента в `McpSession::tools`.
    Mcp {
        tool: usize,
        arguments: Value,
    },
    AskHuman(String),
    StartThread {
        title: String,
        message: String,
    },
}

/// Нативные вызовы инструментов из ответа модели.
pub(super) fn native_calls(reply: &Message, mcp: &McpSession) -> Vec<Call> {
    let call = |call: &crate::llm::ToolCall| Call {
        id: call.id.clone(),
        action: native_action(&call.function, mcp),
    };
    reply.tool_calls.iter().map(call).collect()
}

fn native_action(call: &FunctionCall, mcp: &McpSession) -> Result<Action, String> {
    let arguments = serde_json::from_str(&call.arguments)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let arg = |name: &str| str_arg(&arguments, name).map(str::to_string);
    let name = call.name.as_str();
    match name {
        "shell" => Ok(Action::Shell {
            command: arg("command").ok_or("Ошибка: у shell нет аргумента command")?,
            station: arg("station"),
        }),
        "ask_human" => Ok(Action::AskHuman(
            arg("question").ok_or("Ошибка: у ask_human нет аргумента question")?,
        )),
        "start_thread" if mcp.start_thread => match (arg("title"), arg("message")) {
            (Some(title), Some(message)) => Ok(Action::StartThread { title, message }),
            _ => Err("Ошибка: у start_thread нужны title и message".to_string()),
        },
        _ if mcp.station_tools.iter().any(|t| spec_name(t) == name) => Ok(Action::Station {
            name: name.to_string(),
            arguments,
        }),
        _ => match mcp.tools.iter().position(|t| t.llm_name == name) {
            Some(tool) => Ok(Action::Mcp { tool, arguments }),
            None => Err(format!("Ошибка: неизвестный инструмент `{name}`")),
        },
    }
}
