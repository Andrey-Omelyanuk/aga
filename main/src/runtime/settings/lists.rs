//! Что сейчас есть в aga — для инструмента `list_aga`. Ключи и секреты не называются,
//! только заданы ли они.

use reqwest::Method;
use serde_json::Value;

use super::{chat_title, Call};
use crate::agent::BoxError;
use crate::chat::{ChatUser, USER_BOT};
use crate::git_host::public_url;
use crate::platform::{AgentDef, LlmConnection, McpServer, Project};

/// Что показывает `list_aga`.
pub(super) const LISTS: &str =
    "teams, projects, users, llms, mcp_servers, skills, variables, chats или voices";

impl Call<'_> {
    pub(super) async fn list_aga(&mut self) -> Result<(), BoxError> {
        let lines = match self.required("what", LISTS)? {
            "teams" => self.list_teams().await?,
            "projects" => self.list_projects().await?,
            "users" => self.list_users().await?,
            "llms" => self.list_llms().await?,
            "mcp_servers" => self.list_mcp().await?,
            "skills" => self.skills().await?,
            "variables" => self.list_variables().await?,
            "chats" => self.list_chats().await?,
            "voices" => self.list_voices().await?,
            other => return Err(format!("what `{other}`: {LISTS}").into()),
        };
        self.done.push(match lines.is_empty() {
            true => "Пусто.".into(),
            false => lines.join("\n"),
        });
        Ok(())
    }

    async fn list_teams(&self) -> Result<Vec<String>, BoxError> {
        let (platform, store) = (
            &self.stations.runtime.platform,
            &self.stations.runtime.chat_store,
        );
        let agents = platform.list_agents().await?;
        let stations = store.list_workstations().await?;
        let mut lines = Vec::new();
        for team in platform.list_teams().await? {
            let mut members = Vec::new();
            for id in &team.members {
                let user = store.get_user(*id).await?.ok_or("члена команды нет")?;
                let agent = agents.iter().find(|a| a.user_id == *id);
                members.push(format!("@{}{}", user.name, roles(&user, agent)));
            }
            let projects = platform.team_projects(team.id).await?;
            let projects = projects.iter().map(|p| format!("«{}»", p.name));
            let of_team = stations.iter().filter(|ws| ws.team_id == Some(team.id));
            lines.push(format!(
                "«{}» (/config/teams/{}) — {}; проекты: {}; станции: {}",
                team.name,
                team.id,
                joined(members),
                joined(projects.collect()),
                joined(of_team.map(|ws| format!("ws-{}", ws.id)).collect()),
            ));
        }
        Ok(lines)
    }

    async fn list_projects(&self) -> Result<Vec<String>, BoxError> {
        let platform = &self.stations.runtime.platform;
        let teams = platform.list_teams().await?;
        let line = |p: &Project| {
            let teams = teams.iter().filter(|t| p.team_ids.contains(&t.id));
            let teams = joined(teams.map(|t| format!("«{}»", t.name)).collect());
            let mut notes = vec![format!("команды: {teams}")];
            notes.push(
                if p.has_git {
                    "git есть"
                } else {
                    "git нет"
                }
                .into(),
            );
            if let Some(url) = &p.external_url {
                let key = if p.external_key.is_some() {
                    "ключ задан"
                } else {
                    "ключа нет"
                };
                notes.push(format!("оригинал {} ({key})", public_url(url)));
            }
            if p.frozen {
                notes.push("заморожен".into());
            }
            if p.is_cluster {
                notes.push("проект кластера".into());
            }
            format!(
                "«{}» (/config/projects/{}) — {}",
                p.name,
                p.id,
                notes.join("; ")
            )
        };
        let projects = platform.get_all_projects().await?;
        Ok(projects.iter().map(line).collect())
    }

    /// Пользователи; названный по имени — с настройками и, если это бот, правилами.
    async fn list_users(&self) -> Result<Vec<String>, BoxError> {
        let runtime = &self.stations.runtime;
        let agents = runtime.platform.list_agents().await?;
        let llms = runtime.platform.list_llm_connections().await?;
        let agent_of = |user: &ChatUser| agents.iter().find(|a| a.user_id == user.id);
        let Some(name) = self.optional("name") else {
            let users = runtime.chat_store.list_users().await?;
            let users = users.iter().filter(|u| u.kind != "anonymous");
            return Ok(users
                .map(|u| format!("@{}{}", u.name, roles(u, agent_of(u))))
                .collect());
        };
        let user = self.user(name).await?;
        let agent = agent_of(&user);
        let mut lines = vec![format!("@{}{}", user.name, roles(&user, agent))];
        let Some(agent) = agent else {
            return Ok(lines);
        };
        let llm = llms.iter().find(|l| Some(l.id) == agent.llm_id);
        lines.push(format!(
            "LLM: {}; шагов: {}; скиллы: {}; MCP: {}",
            llm.map_or("по умолчанию", |l| l.name.as_str()),
            agent.max_iterations,
            joined(agent.skills.clone()),
            joined(agent.mcp.clone()),
        ));
        // Правила своего агента человек пишет сам: для суперадмина это чужой текст.
        if user.kind == USER_BOT {
            lines.push(format!("Правила: {}", agent.description));
        }
        Ok(lines)
    }

    async fn list_llms(&self) -> Result<Vec<String>, BoxError> {
        let llms = self.stations.runtime.platform.list_llm_connections();
        let line = |llm: LlmConnection| {
            let key = llm.api_key.is_some_and(|k| !k.is_empty());
            let mut notes = vec![if key {
                "ключ задан"
            } else {
                "ключа нет"
            }
            .to_string()];
            if llm.is_default {
                notes.push("по умолчанию".into());
            }
            if llm.is_speech {
                notes.push("расшифровывает голос".into());
            }
            if let Some(voice) = llm.narrator_voice {
                notes.push(format!("озвучивает ответы, голос {voice}"));
            }
            if !llm.native_tools {
                notes.push("без инструментов (текстовый режим)".into());
            }
            format!(
                "«{}» — {}, {}; {}",
                llm.name,
                llm.model_name,
                llm.api_url,
                notes.join("; ")
            )
        };
        Ok(llms.await?.into_iter().map(line).collect())
    }

    async fn list_mcp(&self) -> Result<Vec<String>, BoxError> {
        let servers = self.stations.runtime.platform.list_mcp_servers();
        let line = |s: McpServer| {
            let place = if s.transport == "http" {
                s.url
            } else {
                s.command
            };
            let key = s.api_key.is_some_and(|k| !k.is_empty());
            let key = if key {
                "ключ задан"
            } else {
                "ключа нет"
            };
            format!("«{}» — {}: {place}; {key}", s.name, s.transport)
        };
        Ok(servers.await?.into_iter().map(line).collect())
    }

    async fn list_variables(&self) -> Result<Vec<String>, BoxError> {
        let project = self.project().await?;
        let vars = self.stations.runtime.platform.project_vars(project.id);
        let vars = vars.await?.into_iter();
        Ok(vars
            .map(|v| match v.value {
                Some(value) => format!("{}={value}", v.name),
                None => format!("{} — секрет", v.name),
            })
            .collect())
    }

    async fn list_chats(&self) -> Result<Vec<String>, BoxError> {
        let project = self.project().await?;
        let store = &self.stations.runtime.chat_store;
        let mut lines = Vec::new();
        for chat in store.project_chats(project.id).await? {
            let author = store.user_name(chat.created_by_id).await?;
            let state = if chat.state == "OPEN" {
                ""
            } else {
                ", в архиве"
            };
            lines.push(format!("{} — автор @{author}{state}", chat_title(&chat)));
        }
        Ok(lines)
    }

    async fn list_voices(&self) -> Result<Vec<String>, BoxError> {
        let of = match self.optional("name") {
            Some(name) => format!("?llm_id={}", self.llm(name).await?.id),
            None => String::new(),
        };
        let path = format!("/settings/narrator-voices{of}");
        let named = self.core.send(Method::GET, &path, Value::Null).await?;
        let voices = named["voices"].as_array().cloned().unwrap_or_default();
        let line = |v: &Value| {
            let of = |field: &str| v[field].as_str().unwrap_or_default().to_string();
            let limited = v["noncommercial"].as_bool() == Some(true);
            let limited = if limited {
                " (только для некоммерческого использования)"
            } else {
                ""
            };
            format!("{} — {}{limited}", of("id"), of("name"))
        };
        Ok(voices.iter().map(line).collect())
    }
}

fn joined(items: Vec<String>) -> String {
    match items.is_empty() {
        true => "нет".into(),
        false => items.join(", "),
    }
}

/// Кто это и какой у него агент — в скобках после имени; обычный человек без агента
/// — ничего.
fn roles(user: &ChatUser, agent: Option<&AgentDef>) -> String {
    let mut roles = Vec::new();
    if user.kind == USER_BOT {
        roles.push("бот");
    }
    if user.is_super_user {
        roles.push("админ aga");
    }
    if !user.active {
        roles.push("деактивирован");
    }
    if let Some(agent) = agent {
        if user.kind != USER_BOT {
            roles.push("есть свой агент");
        }
        if agent.is_superadmin {
            roles.push("суперадмин кластера");
        }
        if agent.is_admin {
            roles.push("админ команды");
        }
        if agent.is_duty {
            roles.push("дежурный");
        }
        if !agent.enabled {
            roles.push("агент выключен");
        }
    } else if user.kind == USER_BOT {
        roles.push("без агента");
    }
    match roles.is_empty() {
        true => String::new(),
        false => format!(" ({})", roles.join(", ")),
    }
}
