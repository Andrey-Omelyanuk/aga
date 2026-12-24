//! MCP-серверы на прогон агента: подключение, их инструменты и вызовы.

use serde_json::{json, Value};

use super::actions::{start_thread_spec, tool_specs};
use super::output::for_model;
use super::{Agent, BoxError, Step, Turn};
use crate::mcp::{self, McpClient};
use crate::workstation::{external_tool_specs, station_tool_specs};

/// MCP-инструмент прогона: клиент сервера, имя у сервера и имя для LLM.
pub(super) struct McpTool {
    pub(super) client: usize,
    pub(super) name: String,
    pub(super) llm_name: String,
    pub(super) spec: Value,
}

/// Подключённые на прогон MCP-серверы и их инструменты. Клиенты закрываются
/// вместе с сессией (stdio-процесс получает EOF и завершается).
#[derive(Default)]
pub(super) struct McpSession {
    pub(super) clients: Vec<McpClient>,
    pub(super) tools: Vec<McpTool>,
    /// Доступен ли встроенный `start_thread` (агент запущен из чата).
    pub(super) start_thread: bool,
    /// Доступны ли инструменты внешнего репозитория (агент-админ).
    pub(super) external: bool,
}

impl Agent {
    /// Подключить MCP-серверы агента и собрать их инструменты. Недоступный
    /// сервер не валит прогон: ошибка — в трассу и пояснением в чат, агент
    /// работает без его инструментов.
    pub(super) async fn connect_mcp(&self, turn: &Turn<'_>) -> Result<McpSession, BoxError> {
        let mut session = McpSession::default();
        let builtin: Vec<String> = tool_specs()
            .into_iter()
            .chain(std::iter::once(start_thread_spec()))
            .chain(station_tool_specs())
            .chain(external_tool_specs())
            .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
            .collect();
        let servers = &self.role_config.mcp_servers;
        // stdio-серверы агента живут на первой по номеру станции, где у него
        // есть доступ; такой нет — запускать негде.
        let stdio_place = if servers.iter().any(|s| s.transport == "stdio") {
            Some(self.stations.mcp_place().await)
        } else {
            None
        };
        for server in servers {
            let connected = async {
                let process = match &stdio_place {
                    Some(place) if server.transport == "stdio" => {
                        Some(self.process(&server.command, true, place.as_ref()?))
                    }
                    _ => None,
                };
                let mut client = McpClient::connect(server, process).await?;
                let tools = client.list_tools().await?;
                Ok::<_, String>((client, tools))
            };
            let (client, tools) = match connected.await {
                Ok(pair) => pair,
                Err(e) => {
                    let error = format!("MCP-сервер {} недоступен: {e}", server.name);
                    turn.log("error", &error).await?;
                    turn.show(Step::note(error));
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
                    spec: json!({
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
    pub(super) async fn mcp_call(
        &self,
        turn: &Turn<'_>,
        mcp: &mut McpSession,
        tool: usize,
        arguments: Value,
    ) -> Result<String, BoxError> {
        let tool = &mcp.tools[tool];
        let client = &mut mcp.clients[tool.client];
        let label = format!("mcp {}.{} {arguments}", client.name, tool.name);
        turn.log("command", &label).await?;
        let output = match client.call_tool(&tool.name, arguments.clone()).await {
            Ok((text, false)) => text,
            Ok((text, true)) => format!("Ошибка инструмента: {text}"),
            Err(e) => format!("Ошибка MCP: {e}"),
        };
        turn.log("command_output", &output).await?;
        turn.show(Step::call(label, output.clone(), &tool.llm_name, arguments));
        Ok(for_model(&output))
    }
}
