//! # Настройки aga руками бота-админа
//!
//! Всё, что админ делает на страницах настроек, он может попросить в чате
//! настроек: команды, проекты, боты и их агенты, люди, подключения к LLM, каталог
//! MCP, архив чатов. Бот-админ ходит за этим в то же API ядра, что и страницы, с
//! пропуском на один вызов (`chat/passes.rs`) и правами того, кто попросил: проверки,
//! истории, оповещения и удаление файлов из хранилища — общие, второй раз их здесь
//! нет. Имена переводит в номера и собирает запросы этот модуль; читает он прямо из
//! БД.
//!
//! # Чат настроек готовит, чат проекта ставит
//!
//! В чате настроек бот-админ заводит команду и проект и выделяет ей станцию. Сам
//! проект на станции — папки, код, переменные, публикации — он ставит, когда его
//! позовут в чате этого проекта: инструментов для этого здесь нет намеренно. В чате
//! проекта из настроек ему доступны две — переменная и секрет этого проекта
//! (`PROJECT_TOOLS`); чужой проект и всё остальное отклоняет и этот модуль, и само
//! ядро, у которого пропуск оттуда открывает только их (`Pass::opens`).
//!
//! # Что требует ответа человека
//!
//! Правки выполняются сразу. Удаление ждёт «да» (`Reply::Confirm`), а ключ или пароль
//! — защищённого поля (`Reply::Secret`): значение приходит сразу в `Given`, мимо
//! модели. Инструмент тогда вызывается дважды — до ответа он только проверяет, что
//! дело выполнимо, и спрашивает. Поэтому все проверки — до вопроса: человек не должен
//! вводить ключ ради отказа.

use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};

use super::plans::{list, number, text};
use super::settings_chat::HOW_TO_AGREE;
use super::stations::{required, station_handle};
use super::{AgentRuntime, Caller, Given};
use crate::agent::BoxError;
use crate::chat::{is_common_address, Chat, ChatUser, Pass, USER_BOT, USER_HUMAN};
use crate::git_host::public_url;
use crate::platform::{
    valid_env_name, AgentDef, AgentSpec, CapabilityKind, LlmConnection, LlmConnectionSpec,
    McpServer, McpServerSpec, Project, Team,
};
use crate::workstation::{str_arg, Reply};

mod lists;
mod specs;

pub(super) use specs::{project_tool_specs, settings_tool_specs};

/// Столько живёт пропуск, если процесс упал посреди вызова.
const PASS_TTL: Duration = Duration::from_secs(300);
/// Дольше ядро не отвечает и на самое долгое — удаление чата с файлами.
const CORE_TIMEOUT: Duration = Duration::from_secs(120);
/// Шагов на задачу у нового бота: с тремя, как у агента по умолчанию, он не
/// успевает ничего сделать на станции.
const BOT_ITERATIONS: i64 = 40;

/// Чем кончается каждый вопрос о ключе или пароле.
const HOW_TO_GIVE: &str = "Введите его в поле под этим сообщением, а не в чат: aga сохранит \
                           значение сама, и ни в переписке, ни у меня его не будет.";

pub(super) const SETTINGS_TOOLS: &[&str] = &[
    "list_aga",
    "create_team",
    "change_team",
    "create_project",
    "change_project",
    "set_project_external",
    "set_variable",
    "set_secret",
    "create_bot",
    "change_bot",
    "set_agent",
    "create_person",
    "set_password",
    "set_user_active",
    "unban_user",
    "set_llm",
    "choose_llm",
    "set_mcp_server",
    "archive_chat",
    "delete_from_aga",
];

/// Какие из `SETTINGS_TOOLS` есть у бота-админа в чате проекта — только для него.
pub(super) const PROJECT_TOOLS: &[&str] = &["set_variable", "set_secret"];

/// API ядра с пропуском бота-админа.
struct Core {
    http: reqwest::Client,
    url: String,
    token: String,
    /// Кто попросил: права — его.
    asker: ChatUser,
}

impl Core {
    /// Запрос к ядру; отказ — причиной, которую оно назвало.
    async fn send(&self, method: Method, path: &str, body: Value) -> Result<Value, BoxError> {
        let request = self.http.request(method, format!("{}{path}", self.url));
        let request = request.bearer_auth(&self.token).json(&body);
        let response = request.send().await;
        let response =
            response.map_err(|e| format!("ядро aga не ответило: {}", e.without_url()))?;
        let status = response.status();
        let answer = response.text().await.unwrap_or_default();
        if status.is_success() {
            return Ok(serde_json::from_str(&answer).unwrap_or_default());
        }
        Err(match (answer.trim(), status.as_u16()) {
            ("", 403) => format!("у @{} на это нет прав", self.asker.name),
            ("", 404) => "этого уже нет".to_string(),
            ("", code) => format!("ядро aga отказало (код {code})"),
            (reason, _) => reason.to_string(),
        }
        .into())
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value, BoxError> {
        self.send(Method::POST, path, body).await
    }

    async fn patch(&self, path: &str, body: Value) -> Result<Value, BoxError> {
        self.send(Method::PATCH, path, body).await
    }

    async fn delete(&self, path: &str) -> Result<Value, BoxError> {
        self.send(Method::DELETE, path, Value::Null).await
    }

    /// Создать запись; возвращает её номер.
    async fn create(&self, path: &str, body: Value) -> Result<i64, BoxError> {
        let created = self.post(path, body).await?;
        created["id"]
            .as_i64()
            .ok_or_else(|| "ядро aga не назвало номер созданного".into())
    }
}

/// Один вызов инструмента настроек.
struct Call<'a> {
    runtime: &'a AgentRuntime,
    caller: Caller,
    /// Проект чата, где просят; None — чат настроек.
    only: Option<Project>,
    core: Core,
    args: &'a Value,
    /// Что человек ответил на вопрос; None — его ещё не спрашивали.
    given: Option<&'a Given>,
    /// Что уже сделано: вызов из нескольких шагов может сорваться посередине, и
    /// модель должна знать, чего не повторять.
    done: Vec<String>,
}

impl AgentRuntime {
    /// Инструмент из `SETTINGS_TOOLS`; `given` — ответ человека, если вызов его ждал.
    /// Что можно, решает чат вызова: в чате проекта — только `PROJECT_TOOLS`.
    pub(super) async fn settings_call(
        &self,
        caller: Caller,
        tool: &str,
        args: &Value,
        given: Option<&Given>,
    ) -> Result<Reply, BoxError> {
        let only = match self.chat_store.is_private(caller.chat_id).await {
            true => None,
            false if PROJECT_TOOLS.contains(&tool) => {
                Some(self.chat_project(caller.chat_id).await?)
            }
            false => {
                let reason = "саму aga настраивают в чате настроек: пусть админ попросит там";
                return Err(reason.into());
            }
        };
        let core = self.core(caller, only.as_ref()).await?;
        let token = core.token.clone();
        let mut call = Call {
            runtime: self,
            caller,
            only,
            core,
            args,
            given,
            done: Vec::new(),
        };
        let asked = call.run(tool).await;
        if let Err(e) = self.chat_store.revoke_pass(&token).await {
            tracing::warn!("runtime: пропуск в API ядра не отозван: {e}");
        }
        match asked {
            Ok(Some(question)) => Ok(question),
            Ok(None) => Ok(Reply::Text(call.done.join("\n"))),
            Err(e) if call.done.is_empty() => Err(e),
            Err(e) => Err(format!("{e}. До этого сделано: {}", call.done.join(" ")).into()),
        }
    }

    /// Выполнить вызов, на который человек ответил согласием или значением.
    pub(super) async fn settled(
        &self,
        caller: Caller,
        tool: &str,
        args: &Value,
        given: &Given,
    ) -> Result<String, BoxError> {
        if !SETTINGS_TOOLS.contains(&tool) {
            return Err(format!("инструмент `{tool}` ответа человека не ждёт").into());
        }
        let done = self.settings_call(caller, tool, args, Some(given)).await?;
        let (Reply::Text(text) | Reply::Confirm(text) | Reply::Secret(text)) = done;
        Ok(text)
    }

    /// Пропуск в API ядра с правами того, чья просьба вызвала бота-админа.
    async fn core(&self, caller: Caller, only: Option<&Project>) -> Result<Core, BoxError> {
        let url = self.station_core_url.clone();
        let url = url.ok_or("адрес ядра aga не задан (AGA_STATION_CORE_URL)")?;
        let store = &self.chat_store;
        let request = store.request_of(caller.trigger_id).await?;
        let request = request.ok_or("не видно, кто из людей об этом попросил")?;
        let asker = store.get_user(request.author_id).await?;
        let asker = asker.ok_or("того, кто попросил, в aga уже нет")?;
        let pass = Pass {
            asker_id: asker.id,
            admin_id: caller.user_id,
            project_id: only.map(|project| project.id),
        };
        Ok(Core {
            http: reqwest::Client::builder().timeout(CORE_TIMEOUT).build()?,
            token: store.issue_pass(pass, PASS_TTL).await?,
            url,
            asker,
        })
    }

    pub(super) async fn team(&self, name: &str) -> Result<Team, BoxError> {
        let teams = self.platform.list_teams().await?;
        let found = teams.iter().find(|t| t.name == name).cloned();
        found.ok_or_else(|| format!("команды «{name}» нет; есть: {}", team_names(&teams)).into())
    }
}

/// Имена команд через запятую.
pub(super) fn team_names(teams: &[Team]) -> String {
    let names: Vec<&str> = teams.iter().map(|t| t.name.as_str()).collect();
    names.join(", ")
}

/// Вопрос человеку вместо результата; None — дело сделано.
type Asked = Result<Option<Reply>, BoxError>;

impl Call<'_> {
    async fn run(&mut self, tool: &str) -> Asked {
        match tool {
            "list_aga" => self.list_aga().await?,
            "create_team" => self.create_team().await?,
            "change_team" => self.change_team().await?,
            "create_project" => self.create_project().await?,
            "change_project" => self.change_project().await?,
            "set_project_external" => return self.set_project_external().await,
            "set_variable" => self.set_variable().await?,
            "set_secret" => return self.set_secret().await,
            "create_bot" => self.create_bot().await?,
            "change_bot" => self.change_bot().await?,
            "set_agent" => self.set_agent().await?,
            "create_person" => return self.create_person().await,
            "set_password" => return self.set_password().await,
            "set_user_active" => self.set_user_active().await?,
            "unban_user" => self.unban_user().await?,
            "set_llm" => return self.set_llm().await,
            "choose_llm" => self.choose_llm().await?,
            "set_mcp_server" => return self.set_mcp_server().await,
            "archive_chat" => self.archive_chat().await?,
            "delete_from_aga" => return self.delete_from_aga().await,
            other => return Err(format!("неизвестный инструмент `{other}`").into()),
        }
        Ok(None)
    }

    // === Аргументы вызова ===

    fn required(&self, name: &str, hint: &str) -> Result<&str, String> {
        required(self.args, name, hint)
    }

    fn optional(&self, name: &str) -> Option<&str> {
        str_arg(self.args, name)
    }

    /// Флаг: модель пишет его и строкой.
    fn flag(&self, name: &str) -> Option<bool> {
        let value = &self.args[name];
        value.as_bool().or_else(|| match value.as_str()?.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        })
    }

    /// Имена списком; None — аргумента нет, и то, что было, не меняется.
    fn names(&self, name: &str) -> Result<Option<Vec<String>>, String> {
        match &self.args[name] {
            Value::Null => Ok(None),
            _ => list(self.args, name, "имена", text).map(Some),
        }
    }

    // === Что уже есть в aga ===

    /// Проект из вызова; в чате проекта — только он сам, называть его не нужно.
    async fn project(&self) -> Result<Project, BoxError> {
        if let Some(here) = &self.only {
            return match self.optional("project").filter(|name| *name != here.name) {
                None => Ok(here.clone()),
                Some(other) => Err(format!(
                    "это чат проекта «{}», а переменные и секреты «{other}» меняют в его чате \
                     или в чате настроек",
                    here.name
                )
                .into()),
            };
        }
        let name = self.required("project", "имя проекта")?;
        let projects = self.runtime.platform.get_all_projects().await?;
        let found = projects.into_iter().find(|p| p.name == name);
        found.ok_or_else(|| {
            format!("проекта «{name}» нет (список — `list_aga`, what: projects)").into()
        })
    }

    async fn user(&self, name: &str) -> Result<ChatUser, BoxError> {
        let name = name.trim_start_matches('@');
        let store = &self.runtime.chat_store;
        let found = store.find_user_by_name(name).await?;
        found.ok_or_else(|| {
            format!("пользователя @{name} нет (список — `list_aga`, what: users)").into()
        })
    }

    async fn users(&self, names: Vec<String>) -> Result<Vec<ChatUser>, BoxError> {
        let mut users = Vec::new();
        for name in names {
            users.push(self.user(&name).await?);
        }
        Ok(users)
    }

    async fn agent_of(&self, user: &ChatUser) -> Result<AgentDef, BoxError> {
        let agent = self.runtime.platform.agent_for_user(user.id);
        let agent = agent.await?;
        agent.ok_or_else(|| format!("у @{} агента нет", user.name).into())
    }

    async fn find_llm(&self, name: &str) -> Result<Option<LlmConnection>, BoxError> {
        let all = self.runtime.platform.list_llm_connections();
        Ok(all.await?.into_iter().find(|c| c.name == name))
    }

    async fn llm(&self, name: &str) -> Result<LlmConnection, BoxError> {
        self.find_llm(name).await?.ok_or_else(|| {
            format!("подключения «{name}» нет (список — `list_aga`, what: llms)").into()
        })
    }

    async fn find_mcp(&self, name: &str) -> Result<Option<McpServer>, BoxError> {
        let all = self.runtime.platform.list_mcp_servers().await?;
        Ok(all.into_iter().find(|s| s.name == name))
    }

    /// Чат по номеру или ссылке; нить — её корневой чат.
    async fn chat(&self) -> Result<Chat, BoxError> {
        let named = self.args["chat"].as_str().unwrap_or_default();
        let id = match named.split_once("/chat/") {
            Some((_, rest)) => rest
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|id| id.parse().ok()),
            None => number(&self.args["chat"]),
        };
        let id = id.ok_or("нужен аргумент chat (номер чата или ссылка на него)")?;
        let store = &self.runtime.chat_store;
        let missing = || format!("чата {id} нет");
        let chat = store.get_chat(id).await?.ok_or_else(missing)?;
        let root = store.get_chat(chat.root_id).await?.ok_or_else(missing)?;
        // Бот-админ остался бы без чата посреди ответа.
        let here = store.get_chat(self.caller.chat_id).await?;
        if here.is_some_and(|here| here.root_id == root.id) {
            return Err("это чат, в котором тебя просят: его убирает сам человек".into());
        }
        Ok(root)
    }

    // === Вопросы человеку ===

    /// Ключ или пароль, который человек уже ввёл.
    fn secret(&self) -> Option<String> {
        match self.given {
            Some(Given::Secret(value)) => Some(value.clone()),
            _ => None,
        }
    }

    fn agreed(&self) -> bool {
        matches!(self.given, Some(Given::Agreed))
    }

    // === Команды ===

    async fn create_team(&mut self) -> Result<(), BoxError> {
        let name = self.required("name", "имя команды")?.to_string();
        let members = self.names("members")?.unwrap_or_default();
        let members = self.users(members).await?;
        let team = self.core.create("/teams", json!({ "name": name })).await?;
        let asker = self.core.asker.clone();
        self.done.push(format!(
            "Команда «{name}» создана (/config/teams/{team}), в ней @{}.",
            asker.name
        ));
        let others = members.into_iter().filter(|m| m.id != asker.id).collect();
        self.join(team, &name, others).await
    }

    async fn change_team(&mut self) -> Result<(), BoxError> {
        let team = self.runtime.team(self.required("team", "имя команды")?);
        let team = team.await?;
        let add = self.users(self.names("add")?.unwrap_or_default()).await?;
        let remove = self.users(self.names("remove")?.unwrap_or_default());
        let remove = remove.await?;
        let mut name = team.name.clone();
        if let Some(new) = self.optional("name").map(str::to_string) {
            let path = format!("/teams/{}", team.id);
            self.core.patch(&path, json!({ "name": new })).await?;
            let renamed = format!("Команда «{name}» теперь называется «{new}».");
            self.done.push(renamed);
            name = new;
        }
        self.join(team.id, &name, add).await?;
        for user in remove {
            let path = format!("/teams/{}/members/{}", team.id, user.id);
            let removed = self.core.delete(&path).await;
            removed.map_err(|e| format!("@{} не убран: {e}", user.name))?;
            let removed = format!("@{} больше не в команде «{name}».", user.name);
            self.done.push(removed);
        }
        self.something_done()
    }

    async fn join(&mut self, team: i64, name: &str, users: Vec<ChatUser>) -> Result<(), BoxError> {
        for user in users {
            let path = format!("/teams/{team}/members");
            let added = self.core.post(&path, json!({ "user_id": user.id })).await;
            added.map_err(|e| format!("@{} не добавлен: {e}", user.name))?;
            let added = format!("@{} добавлен в команду «{name}».", user.name);
            self.done.push(added);
        }
        Ok(())
    }

    /// Вызов без единой правки — ошибка модели, а не успех.
    fn something_done(&self) -> Result<(), BoxError> {
        match self.done.is_empty() {
            true => Err("в вызове нечего менять: назови, что изменить".into()),
            false => Ok(()),
        }
    }

    // === Проекты ===

    async fn create_project(&mut self) -> Result<(), BoxError> {
        let name = self.required("name", "имя проекта")?.to_string();
        let team = self.runtime.team(self.required("team", "имя команды")?);
        let team = team.await?;
        let project = json!({ "name": name, "team_id": team.id });
        let id = self.core.create("/projects", project).await?;
        self.done.push(format!(
            "Проект «{name}» создан, ведёт его команда «{}»; страница — \
             [{name}](/config/projects/{id}).",
            team.name
        ));
        if self.flag("git") == Some(true) {
            self.create_git(id).await?;
        }
        let ready = self.readiness(&team).await?;
        self.done.push(ready);
        Ok(())
    }

    /// Чего команде не хватает для работы в новом проекте.
    async fn readiness(&self, team: &Team) -> Result<String, BoxError> {
        let stations = self.runtime.chat_store.list_workstations().await?;
        let ours = stations.iter().filter(|ws| ws.team_id == Some(team.id));
        let ours: Vec<String> = ours.map(|ws| station_handle(ws.id)).collect();
        Ok(match ours.is_empty() {
            true => format!(
                "Станции у команды «{}» нет: выдели ей ничью (`give_station`), а нет такой — \
                 новую поднимает владелец кластера.",
                team.name
            ),
            false => format!("Станции команды: {}.", ours.join(", ")),
        })
    }

    async fn create_git(&mut self, project: i64) -> Result<(), BoxError> {
        let path = format!("/projects/{project}/git");
        self.core.post(&path, Value::Null).await?;
        self.done.push("Git проекта заведён.".into());
        Ok(())
    }

    async fn change_project(&mut self) -> Result<(), BoxError> {
        let project = self.project().await?;
        let (id, old) = (project.id, project.name);
        let (mut add, mut remove) = (Vec::new(), Vec::new());
        for (name, teams) in [("add_teams", &mut add), ("remove_teams", &mut remove)] {
            for team in self.names(name)?.unwrap_or_default() {
                teams.push(self.runtime.team(&team).await?);
            }
        }
        let frozen = self.flag("frozen");
        // Разморозка — раньше остальных правок, заморозка — после них.
        if frozen == Some(false) {
            self.freeze(id, &old, false).await?;
        }
        if let Some(name) = self.optional("name").map(str::to_string) {
            let path = format!("/projects/{id}");
            self.core.patch(&path, json!({ "name": name })).await?;
            let renamed = format!("Проект «{old}» теперь называется «{name}».");
            self.done.push(renamed);
        }
        for team in add {
            let path = format!("/projects/{id}/teams");
            let body = json!({ "team_id": team.id });
            self.core.post(&path, body).await?;
            let added = format!("Команда «{}» добавлена проекту.", team.name);
            self.done.push(added);
        }
        for team in remove {
            let path = format!("/projects/{id}/teams/{}", team.id);
            let removed = self.core.delete(&path).await;
            removed.map_err(|e| format!("команда «{}» не убрана: {e}", team.name))?;
            let removed = format!("Команда «{}» убрана у проекта.", team.name);
            self.done.push(removed);
        }
        if self.flag("git") == Some(true) {
            self.create_git(id).await?;
        }
        if frozen == Some(true) {
            self.freeze(id, &old, true).await?;
        }
        self.something_done()
    }

    async fn freeze(&mut self, id: i64, name: &str, frozen: bool) -> Result<(), BoxError> {
        let path = format!("/projects/{id}/frozen");
        self.core.post(&path, json!({ "frozen": frozen })).await?;
        self.done.push(match frozen {
            true => format!("Проект «{name}» заморожен: его только читают."),
            false => format!("Проект «{name}» разморожен."),
        });
        Ok(())
    }

    async fn set_project_external(&mut self) -> Asked {
        let project = self.project().await?;
        changeable(&project)?;
        let url = self.optional("url").map(str::to_string);
        if let Some(url) = &url {
            crate::ws_ops::validate_git_url(url)?;
            if public_url(url) != *url {
                let reason = "в адресе пароль или токен, а адрес видят все: убери его оттуда и \
                              вызови с key: true";
                return Err(reason.into());
            }
        }
        let wants_key = self.flag("key") == Some(true);
        let target = url.clone().or(project.external_url.clone());
        let target = target.ok_or("у проекта ещё нет оригинала: назови его url")?;
        if url.is_none() && !wants_key {
            return Err("назови url или key: true".into());
        }
        let key = self.secret();
        if wants_key && key.is_none() {
            return ask_secret(format!(
                "Нужен ключ к оригиналу проекта «{}» ({}).",
                project.name,
                public_url(&target)
            ));
        }
        let path = format!("/projects/{}/external", project.id);
        let body = json!({ "url": url, "key": key });
        let saved = self.core.patch(&path, body).await?;
        let key = match saved["has_external_key"].as_bool() {
            Some(true) => "ключ задан",
            _ => "ключа нет",
        };
        self.done.push(format!(
            "Оригинал проекта «{}» — {}, {key}.",
            project.name,
            public_url(&target)
        ));
        Ok(None)
    }

    // === Переменные и секреты ===

    async fn set_variable(&mut self) -> Result<(), BoxError> {
        let project = self.project().await?;
        let name = self.required("name", "имя переменной")?.to_string();
        check_env_name(&name)?;
        let value = match &self.args["value"] {
            Value::String(value) => value.clone(),
            Value::Null => return Err("нужен аргумент value (значение)".into()),
            other => other.to_string(),
        };
        self.set_env(&project, "env", &name, &value).await
    }

    async fn set_secret(&mut self) -> Asked {
        let project = self.project().await?;
        changeable(&project)?;
        let name = self.required("name", "имя секрета")?.to_string();
        check_env_name(&name)?;
        // Участнику ядро всё равно откажет — но уже после того, как под вопросом
        // откроется поле.
        if !self.core.asker.is_super_user {
            return Err(format!(
                "секрет задаёт только админ, а просит @{}: пусть об этом попросит админ или \
                 задаст его сам на странице проекта",
                self.core.asker.name
            )
            .into());
        }
        let platform = &self.runtime.platform;
        let existing = platform.project_var_value(project.id, &name).await?;
        if matches!(existing, Some((_, false))) {
            let reason = "обычная переменная проекта: сначала удали её или возьми другое имя";
            return Err(format!("{name} — {reason}").into());
        }
        let Some(value) = self.secret() else {
            return ask_secret(format!(
                "Нужно значение секрета {name} проекта «{}».",
                project.name
            ));
        };
        self.set_env(&project, "secrets", &name, &value).await?;
        Ok(None)
    }

    async fn set_env(
        &mut self,
        project: &Project,
        kind: &str,
        name: &str,
        value: &str,
    ) -> Result<(), BoxError> {
        let path = format!("/projects/{}/{kind}/{name}", project.id);
        let body = json!({ "value": value });
        let saved = self.core.send(Method::PUT, &path, body).await?;
        let notice = self.notice(&saved);
        let saved = match kind {
            "env" => format!(
                "Переменная {name} проекта «{}» задана. {notice}",
                project.name
            ),
            _ => format!("Секрет {name} проекта «{}» задан. {notice}", project.name),
        };
        self.done.push(saved);
        Ok(())
    }

    /// Что дальше с новым значением: до станций оно само не доходит.
    fn notice(&self, saved: &Value) -> String {
        let asker = &self.core.asker.name;
        match saved["notice"].as_str() {
            Some("by_admin_bot") => "На станциях его ещё нет: передай его \
                                     (`apply_station_variable` или `apply_station_secret`) и \
                                     перезапусти их (`restart_station`)."
                .to_string(),
            Some("sent") => format!(
                "В чат проекта об этом написано от имени @{asker}: там ты и передашь новое на \
                 станции."
            ),
            Some("no_chat") => format!(
                "Но до станций новое не дойдёт: у проекта нет чата, куда @{asker} может \
                 писать, — скажи, что тебя нужно позвать в чате проекта."
            ),
            _ => "Но до станций новое само не дойдёт — скажи об этом человеку.".to_string(),
        }
    }

    // === Боты и агенты ===

    async fn create_bot(&mut self) -> Result<(), BoxError> {
        let name = self.required("name", "имя бота")?;
        let name = name.trim_start_matches('@').to_string();
        let mut teams = Vec::new();
        for team in self.names("teams")?.unwrap_or_default() {
            teams.push(self.runtime.team(&team).await?);
        }
        let mut spec = AgentSpec {
            user_id: 0,
            description: self.required("rules", "правила бота")?.to_string(),
            max_iterations: BOT_ITERATIONS as u32,
            llm_id: None,
            skills: Vec::new(),
            mcp: Vec::new(),
            enabled: true,
        };
        self.apply(&mut spec).await?;
        spec.user_id = self.core.create("/users", json!({ "name": name })).await?;
        self.done.push(format!(
            "Бот @{name} заведён (/config/users/{}).",
            spec.user_id
        ));
        let agent = self.core.create("/agents", json!(spec)).await?;
        self.done.push("Его агент настроен.".into());
        self.duty(agent, &name).await?;
        for team in teams {
            let path = format!("/teams/{}/members", team.id);
            let body = json!({ "user_id": spec.user_id });
            self.core.post(&path, body).await?;
            let added = format!("@{name} добавлен в команду «{}».", team.name);
            self.done.push(added);
        }
        Ok(())
    }

    async fn change_bot(&mut self) -> Result<(), BoxError> {
        let user = self.user(self.required("bot", "имя бота")?).await?;
        if user.kind != USER_BOT {
            let reason = "человек: своего агента он настраивает сам";
            return Err(format!("@{} — {reason}", user.name).into());
        }
        let agent = self.agent_of(&user).await?;
        let mut spec = AgentSpec {
            user_id: user.id,
            description: agent.description,
            max_iterations: agent.max_iterations,
            llm_id: agent.llm_id,
            skills: agent.skills,
            mcp: agent.mcp,
            enabled: agent.enabled,
        };
        let before = json!(spec);
        self.apply(&mut spec).await?;
        let spec = json!(spec);
        if spec == before {
            return Err("в вызове нечего менять: назови, что изменить".into());
        }
        let path = format!("/agents/{}", agent.id);
        self.core.patch(&path, spec).await?;
        let changed = format!("Настройки @{} изменены.", user.name);
        self.done.push(changed);
        Ok(())
    }

    /// Настройки агента из вызова. Имена проверяются здесь: хранилище неизвестные
    /// пропускает молча.
    async fn apply(&self, spec: &mut AgentSpec) -> Result<(), BoxError> {
        if let Some(rules) = self.optional("rules") {
            spec.description = rules.to_string();
        }
        if let Some(steps) = number(&self.args["max_iterations"]) {
            let limit = "max_iterations — от 1 до 1000";
            spec.max_iterations = u32::try_from(steps)
                .ok()
                .filter(|steps| (1..=1000).contains(steps))
                .ok_or(limit)?;
        }
        if let Some(llm) = self.args["llm"].as_str().map(str::trim) {
            spec.llm_id = match llm {
                "" => None,
                name => Some(self.llm(name).await?.id),
            };
        }
        if let Some(skills) = self.names("skills")? {
            let known = self.skills().await?;
            if let Some(unknown) = skills.iter().find(|s| !known.contains(s)) {
                let known = known.join(", ");
                return Err(format!("скилла «{unknown}» в каталоге нет; есть: {known}").into());
            }
            spec.skills = skills;
        }
        if let Some(servers) = self.names("mcp_servers")? {
            for name in &servers {
                if self.find_mcp(name).await?.is_none() {
                    return Err(format!("MCP-сервера «{name}» в каталоге нет").into());
                }
            }
            spec.mcp = servers;
        }
        Ok(())
    }

    /// Скиллы каталога — только имена: текст скилла правит любой участник, и для
    /// бота-админа он был бы чужим указанием.
    async fn skills(&self) -> Result<Vec<String>, BoxError> {
        let platform = &self.runtime.platform;
        let skills = platform.list_capabilities(CapabilityKind::Skill, false);
        Ok(skills.await?.into_iter().map(|s| s.name).collect())
    }

    async fn set_agent(&mut self) -> Result<(), BoxError> {
        let user = self.user(self.required("user", "имя пользователя")?);
        let user = user.await?;
        let agent = self.agent_of(&user).await?;
        if let Some(enabled) = self.flag("enabled") {
            let path = format!("/agents/{}/enabled", agent.id);
            self.core.post(&path, json!({ "enabled": enabled })).await?;
            let state = if enabled {
                "включён"
            } else {
                "выключен"
            };
            self.done.push(format!("Агент @{} {state}.", user.name));
        }
        self.duty(agent.id, &user.name).await?;
        self.something_done()
    }

    /// Дежурство агента из вызова. Ботом-админом назначает только человек: правку этой
    /// роли ядро от самого бота-админа не принимает (`server/agents.rs`).
    async fn duty(&mut self, agent: i64, name: &str) -> Result<(), BoxError> {
        let Some(on) = self.flag("duty") else {
            return Ok(());
        };
        let path = format!("/agents/{agent}/duty");
        self.core.post(&path, json!({ "duty": on })).await?;
        let now = if on {
            "теперь"
        } else {
            "больше не"
        };
        self.done.push(format!("@{name} {now} дежурный."));
        Ok(())
    }

    // === Люди ===

    async fn create_person(&mut self) -> Asked {
        let name = self.required("name", "логин")?;
        let name = name.trim_start_matches('@').to_string();
        if name.contains(char::is_whitespace) {
            return Err("в логине не должно быть пробелов".into());
        }
        let store = &self.runtime.chat_store;
        if is_common_address(&name) || store.find_user_by_name(&name).await?.is_some() {
            return Err(format!("имя «{name}» занято другим пользователем").into());
        }
        let admin = self.flag("admin") == Some(true);
        let whom = if admin {
            "админа"
        } else {
            "пользователя"
        };
        let Some(password) = self.secret() else {
            return ask_secret(format!("Нужен пароль для нового {whom} @{name}."));
        };
        let body = json!({ "name": name, "password": password, "is_super_user": admin });
        let id = self.core.create("/users/local", body).await?;
        let role = if admin {
            "админ"
        } else {
            "участник"
        };
        self.done.push(format!(
            "@{name} заведён ({role}, /config/users/{id}) и может войти с этим паролем."
        ));
        Ok(None)
    }

    async fn set_password(&mut self) -> Asked {
        let user = self.user(self.required("user", "имя человека")?).await?;
        if user.kind != USER_HUMAN {
            return Err(format!("@{} — не человек: пароля у него нет", user.name).into());
        }
        let Some(password) = self.secret() else {
            return ask_secret(format!("Нужен новый пароль для @{}.", user.name));
        };
        let path = format!("/users/{}/password", user.id);
        self.core
            .post(&path, json!({ "password": password }))
            .await?;
        self.done.push(format!("Пароль @{} изменён.", user.name));
        Ok(None)
    }

    async fn set_user_active(&mut self) -> Result<(), BoxError> {
        let user = self.user(self.required("user", "имя пользователя")?);
        let user = user.await?;
        let active = self.flag("active").ok_or("нужен аргумент active")?;
        let path = format!("/users/{}/active", user.id);
        self.core.post(&path, json!({ "active": active })).await?;
        self.done.push(match active {
            true => format!("@{} снова активен.", user.name),
            false => format!(
                "@{} деактивирован: входит и читает, но не пишет, и его агент молчит.",
                user.name
            ),
        });
        Ok(())
    }

    async fn unban_user(&mut self) -> Result<(), BoxError> {
        let user = self.user(self.required("user", "имя человека")?).await?;
        if !user.banned {
            return Err(format!("@{} не забанен", user.name).into());
        }
        let path = format!("/users/{}/unban", user.id);
        self.core.post(&path, json!({})).await?;
        let done = format!("Бан снят: @{} может войти с прежним паролем.", user.name);
        self.done.push(done);
        Ok(())
    }

    // === Подключения к LLM и MCP ===

    async fn set_llm(&mut self) -> Asked {
        let name = self.required("name", "имя подключения")?.to_string();
        let existing = self.find_llm(&name).await?;
        let missing = |what: &str| format!("подключения «{name}» ещё нет: для нового нужен {what}");
        let mut spec = match &existing {
            Some(llm) => LlmConnectionSpec {
                name: llm.name.clone(),
                api_url: llm.api_url.clone(),
                api_key: None,
                model_name: llm.model_name.clone(),
                native_tools: llm.native_tools,
                max_tokens: llm.max_tokens,
                temperature: llm.temperature,
            },
            None => LlmConnectionSpec {
                name: name.clone(),
                api_url: self.optional("url").ok_or_else(|| missing("url"))?.into(),
                api_key: None,
                model_name: self
                    .optional("model")
                    .ok_or_else(|| missing("model"))?
                    .into(),
                native_tools: true,
                max_tokens: None,
                temperature: None,
            },
        };
        if let Some(new) = self.optional("new_name").filter(|new| *new != name) {
            if self.find_llm(new).await?.is_some() {
                return Err(format!("имя «{new}» уже занято другим подключением").into());
            }
            spec.name = new.into();
        }
        if let Some(url) = self.optional("url") {
            spec.api_url = url.into();
        }
        if let Some(model) = self.optional("model") {
            spec.model_name = model.into();
        }
        if let Some(native) = self.flag("native_tools") {
            spec.native_tools = native;
        }
        spec.max_tokens = number(&self.args["max_tokens"]).or(spec.max_tokens);
        spec.temperature = self.args["temperature"].as_f64().or(spec.temperature);
        spec.validate()?;
        if self.flag("key") == Some(true) {
            let Some(key) = self.secret() else {
                return ask_secret(format!(
                    "Нужен ключ к подключению «{}» ({}).",
                    spec.name, spec.api_url
                ));
            };
            spec.api_key = Some(key);
        }
        self.save("/llms", existing.map(|llm| llm.id), json!(spec))
            .await?;
        let LlmConnectionSpec {
            name,
            api_url,
            model_name,
            ..
        } = spec;
        self.done.push(format!(
            "Подключение «{name}» сохранено: {model_name}, {api_url}."
        ));
        Ok(None)
    }

    /// Записать новое или поверх прежнего `id`.
    async fn save(&self, path: &str, id: Option<i64>, spec: Value) -> Result<(), BoxError> {
        match id {
            Some(id) => self.core.patch(&format!("{path}/{id}"), spec).await?,
            None => self.core.post(path, spec).await?,
        };
        Ok(())
    }

    async fn choose_llm(&mut self) -> Result<(), BoxError> {
        let llm = match self.optional("llm") {
            Some(name) => Some(self.llm(name).await?),
            None => None,
        };
        let voice = self.optional("voice").unwrap_or_default().to_string();
        let mut body = json!({ "llm_id": llm.as_ref().map(|llm| llm.id) });
        let purpose = self.required("purpose", "default, speech или narrator")?;
        let (route, what, without) = match purpose {
            "default" => ("default", "По умолчанию", "ничего не выбрано"),
            "speech" => ("speech", "Голос расшифровывает", "локальное распознавание"),
            "narrator" => ("narrator", "Ответы озвучивает", "локальный голос"),
            other => return Err(format!("purpose `{other}`: default, speech или narrator").into()),
        };
        if purpose == "narrator" {
            body["voice"] = voice.as_str().into();
        }
        let path = format!("/settings/llm-{route}");
        self.core.post(&path, body).await?;
        let chosen = llm.map_or(without.to_string(), |llm| format!("«{}»", llm.name));
        let voice = match (purpose, voice.as_str()) {
            (_, "") | ("default" | "speech", _) => String::new(),
            (_, voice) => format!(", голос {voice}"),
        };
        self.done.push(format!("{what}: {chosen}{voice}."));
        Ok(())
    }

    async fn set_mcp_server(&mut self) -> Asked {
        let name = self.required("name", "имя MCP-сервера")?.to_string();
        let existing = self.find_mcp(&name).await?;
        let mut spec = McpServerSpec {
            name: name.clone(),
            transport: "http".into(),
            url: String::new(),
            command: String::new(),
            api_key: None,
        };
        if let Some(server) = &existing {
            spec.transport = server.transport.clone();
            spec.url = server.url.clone();
            spec.command = server.command.clone();
        }
        match (self.optional("url"), self.optional("command")) {
            (Some(_), Some(_)) => return Err("у сервера либо url, либо command".into()),
            (Some(url), None) => {
                spec.transport = "http".into();
                spec.url = url.into();
                spec.command = String::new();
            }
            (None, Some(command)) => {
                spec.transport = "stdio".into();
                spec.command = command.into();
                spec.url = String::new();
            }
            (None, None) if existing.is_none() => {
                return Err(format!("сервера «{name}» ещё нет: нужен url или command").into())
            }
            (None, None) => {}
        }
        if let Some(new) = self.optional("new_name").filter(|new| *new != name) {
            if self.find_mcp(new).await?.is_some() {
                return Err(format!("имя «{new}» уже занято другим сервером").into());
            }
            spec.name = new.into();
        }
        spec.validate()?;
        if self.flag("key") == Some(true) {
            let Some(key) = self.secret() else {
                return ask_secret(format!("Нужен ключ к MCP-серверу «{}».", spec.name));
            };
            spec.api_key = Some(key);
        }
        self.save("/mcp-servers", existing.map(|s| s.id), json!(spec))
            .await?;
        let place = match spec.transport.as_str() {
            "http" => spec.url,
            _ => spec.command,
        };
        let saved = format!("MCP-сервер «{}» сохранён: {place}.", spec.name);
        self.done.push(saved);
        Ok(None)
    }

    // === Чаты ===

    async fn archive_chat(&mut self) -> Result<(), BoxError> {
        let chat = self.chat().await?;
        let archived = self.flag("archived").unwrap_or(true);
        let (route, state) = match archived {
            true => ("archive", "в архиве: его только читают"),
            false => ("restore", "снова открыт"),
        };
        let path = format!("/chats/{}/{route}", chat.id);
        self.core.post(&path, Value::Null).await?;
        let title = chat_title(&chat);
        self.done.push(format!("Чат {title} {state}."));
        Ok(())
    }

    // === Удаление ===

    async fn delete_from_aga(&mut self) -> Asked {
        let kind = self.required("kind", "что удалить")?.to_string();
        let (what, consequence, path) = match kind.as_str() {
            "variable" | "secret" => self.deleted_env(kind == "secret").await?,
            "external_repo" => {
                let project = self.project().await?;
                changeable(&project)?;
                let url = project.external_url.as_deref().map(public_url);
                let url = url.ok_or("оригинала у проекта нет")?;
                (
                    format!("адрес и ключ оригинала проекта «{}» ({url})", project.name),
                    "Отправлять туда git станет некуда; сам оригинал не изменится.",
                    format!("/projects/{}/external", project.id),
                )
            }
            "llm" => {
                let llm = self.llm(self.required("name", "имя подключения")?);
                let llm = llm.await?;
                (
                    format!("подключение к LLM «{}» вместе с ключом", llm.name),
                    "Агенты, которые через него работали, перейдут на подключение по умолчанию.",
                    format!("/llms/{}", llm.id),
                )
            }
            "mcp_server" => {
                let name = self.required("name", "имя MCP-сервера")?;
                let server = self.find_mcp(name).await?;
                let server = server.ok_or_else(|| format!("MCP-сервера «{name}» нет"))?;
                (
                    format!("MCP-сервер «{name}» вместе с ключом"),
                    "Агенты потеряют его инструменты.",
                    format!("/mcp-servers/{}", server.id),
                )
            }
            "chat" => {
                let chat = self.chat().await?;
                if self.agreed() && chat.state == "OPEN" {
                    // Ядро удаляет только из архива.
                    let path = format!("/chats/{}/archive", chat.id);
                    self.core.post(&path, Value::Null).await?;
                }
                (
                    format!("чат {}", chat_title(&chat)),
                    "Пропадут и его нити, сообщения, файлы и трасса.",
                    format!("/chats/{}", chat.id),
                )
            }
            other => {
                let kinds = "variable, secret, external_repo, llm, mcp_server или chat";
                return Err(format!("kind `{other}`: {kinds}").into());
            }
        };
        if !self.agreed() {
            return Ok(Some(Reply::Confirm(format!(
                "Удалить {what}? {consequence} Вернуть будет нельзя. {HOW_TO_AGREE}"
            ))));
        }
        let deleted = match kind.as_str() {
            "external_repo" => {
                let nothing = json!({ "url": "", "key": "" });
                self.core.patch(&path, nothing).await?
            }
            _ => self.core.delete(&path).await?,
        };
        let notice = match kind.as_str() {
            "variable" | "secret" => format!(" {}", self.notice(&deleted)),
            _ => String::new(),
        };
        self.done.push(format!("Удалено: {what}.{notice}"));
        Ok(None)
    }

    async fn deleted_env(
        &self,
        is_secret: bool,
    ) -> Result<(String, &'static str, String), BoxError> {
        let project = self.project().await?;
        changeable(&project)?;
        let name = self.required("name", "имя переменной или секрета")?;
        let (word, route) = match is_secret {
            true => ("секрет", "secrets"),
            false => ("переменную", "env"),
        };
        let platform = &self.runtime.platform;
        let existing = platform.project_var_value(project.id, name).await?;
        match existing {
            Some((_, secret)) if secret == is_secret => {}
            Some(_) => {
                let other = if is_secret {
                    "переменная"
                } else {
                    "секрет"
                };
                return Err(format!("{name} — {other}: укажи верный kind").into());
            }
            None => return Err(format!("у проекта «{}» нет {name}", project.name).into()),
        }
        Ok((
            format!("{word} {name} проекта «{}»", project.name),
            "На станциях прежнее значение живёт до их перезапуска.",
            format!("/projects/{}/{route}/{name}", project.id),
        ))
    }
}

fn ask_secret(what: String) -> Asked {
    Ok(Some(Reply::Secret(format!("{what} {HOW_TO_GIVE}"))))
}

fn changeable(project: &Project) -> Result<(), BoxError> {
    match project.frozen {
        true => Err(format!("проект «{}» заморожен: его только читают", project.name).into()),
        false => Ok(()),
    }
}

/// Имя переменной уходит в адрес запроса — проверяем до него.
fn check_env_name(name: &str) -> Result<(), BoxError> {
    match valid_env_name(name) {
        true => Ok(()),
        false => Err(format!(
            "недопустимое имя {name}: латиница, цифры и `_`, не с цифры, не AGA_/GIT_CONFIG_"
        )
        .into()),
    }
}

fn chat_title(chat: &Chat) -> String {
    let title = chat.title.as_deref().unwrap_or("без названия");
    format!("«{title}» (/chat/{})", chat.id)
}
