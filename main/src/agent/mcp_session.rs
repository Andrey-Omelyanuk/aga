//! MCP-серверы на прогон агента: подключение, их инструменты и вызовы.

use super::actions::{start_thread_spec, tool_specs};
use super::output::for_model;
use super::{Agent, Step, StepSender};
use crate::mcp::{self, McpClient};
use crate::workstation::{external_tool_specs, station_tool_specs};

/// MCP-инструмент прогона: клиент сервера, имя у сервера и имя для LLM.
pub(super) struct McpTool {
    pub(super) client: usize,
    pub(super) name: String,
    pub(super) llm_name: String,
    pub(super) spec: serde_json::Value,
}

/// Подключённые на прогон MCP-серверы и их инструменты. Клиенты закрываются
/// вместе с сессией (stdio-процесс получает EOF и завершается).
#[derive(Default)]
pub(super) struct McpSession {
    pub(super) clients: Vec<McpClient>,
    pub(super) tools: Vec<McpTool>,
    /// Доступен ли встроенный `start_thread` (агент запущен из чата).
    pub(super) start_thread: bool,
    /// Доступны ли инструменты станций (агент работает на станциях).
    pub(super) stations: bool,
    /// Доступны ли инструменты внешнего репозитория (агент-админ).
    pub(super) external: bool,
}

impl Agent {
    /// Подключить MCP-серверы агента и собрать их инструменты. Недоступный
    /// сервер не валит прогон: ошибка — в трассу и пояснением в чат, агент
    /// работает без его инструментов.
    pub(super) async fn connect_mcp(
        &self,
        task_id: &str,
        steps: Option<&StepSender>,
    ) -> Result<McpSession, Box<dyn std::error::Error + Send + Sync>> {
        let mut session = McpSession::default();
        let builtin: Vec<String> = tool_specs(true)
            .into_iter()
            .chain(std::iter::once(start_thread_spec()))
            .chain(station_tool_specs())
            .chain(external_tool_specs())
            .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
            .collect();
        // stdio-серверы агента живут на первой по номеру станции, где у него
        // есть доступ; такой нет — запускать негде.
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
    pub(super) async fn mcp_call(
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
}
