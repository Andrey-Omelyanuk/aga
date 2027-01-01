//! Бот-админ в чате настроек: команды, проекты, боты, люди и подключения
//! (`settings/`), кому выделены станции, оригиналы проектов, планы и расписание.
//!
//! Команд bash и MCP-серверов здесь нет. Прав в этом чате больше, чем где-либо: пропуск
//! в API ядра открывает всё, что может админ, — а вывод программ и чужие серверы
//! приносят текст, который писал неизвестно кто. Работу на станциях он делает в чатах
//! проектов (`stations.rs`), где пропуска на настройку aga у него нет. Кластером aga не
//! управляет вовсе: станции поднимает и удаляет его владелец (`station_list.rs`).
//!
//! # Оригиналы проектов
//!
//! Инструменты внешнего репозитория — те же, что в чате проекта (`external.rs`), но для
//! любого проекта, по имени: отправляет бот-админ сам, когда считает нужным. Имена
//! проектов дают их участники, поэтому списка в заметке на прогон нет — его отдаёт
//! `external_repo` без проекта.
//!
//! # Удаление — с согласия человека
//!
//! Вызов, который удаляет (`delete_from_aga`), отвечает вопросом (`Reply::Confirm`), сам
//! ждёт в БД (`confirmations`), а выполняет его рантайм (`confirmed`) по ответу
//! суперпользователя «да». Это защита от ошибки, а не граница.

use serde_json::{json, Value};

use super::apps::place;
use super::plans::{plan_tool_specs, PLAN_TOOLS};
use super::schedule::{schedule_tool_specs, SCHEDULE_TOOLS};
use super::settings::{settings_tool_specs, team_names, SETTINGS_TOOLS};
use super::stations::{required, station_handle};
use super::{AgentRuntime, Caller, Given};
use crate::agent::{mask_secrets, BoxError};
use crate::chat::Workstation;
use crate::git_host::public_url;
use crate::platform::{Project, ProjectAction, Team};
use crate::scope;
use crate::workstation::{
    external_tool_specs, str_arg, tool, BoxFuture, Placement, Reply, Stations, EXTERNAL_TOOLS,
};

/// Чем кончается каждый вопрос об удалении.
pub(super) const HOW_TO_AGREE: &str =
    "Ответьте «да» — удалю; любой другой ответ оставит всё как есть.";

/// Почему в чате настроек нет ни команд, ни MCP-серверов.
const NO_COMMANDS: &str = "в чате настроек команд и MCP-серверов нет: на станциях ты работаешь, \
                           когда тебя зовут в чате проекта, а кластером управляет его владелец";

/// Согласие — только слово «да» целиком: «да, но сначала сделай копию» — ещё нет.
pub(super) fn agrees(answer: &str) -> bool {
    let word = answer.trim_matches(|c: char| !c.is_alphanumeric());
    matches!(word.to_lowercase().as_str(), "да" | "yes")
}

#[derive(Clone)]
pub(super) struct SettingsChat {
    pub(super) runtime: AgentRuntime,
    /// Пользователь бота-админа, от имени которого пишутся истории проектов, и чат.
    pub(super) caller: Caller,
}

impl AgentRuntime {
    pub(super) fn settings_chat(&self, caller: Caller) -> SettingsChat {
        SettingsChat {
            runtime: self.clone(),
            caller,
        }
    }
}

impl SettingsChat {
    /// Заметка на прогон: станции и команды.
    pub(super) async fn note(&self) -> String {
        let list = self.list().await.unwrap_or_else(|e| {
            tracing::warn!("runtime: список станций для бота-админа: {e}");
            "список станций не прочитан".into()
        });
        format!("Станции сейчас:\n{list}")
    }

    /// Инструмент внешнего репозитория для проекта из вызова.
    async fn external_tool(&self, tool: &str, args: &Value) -> Result<String, BoxError> {
        let projects = self.runtime.platform.get_all_projects().await?;
        let Some(name) = str_arg(args, "project") else {
            return match tool {
                "external_repo" => Ok(projects.iter().map(original).collect::<Vec<_>>().join("\n")),
                _ => Err("нужен аргумент project (имя проекта)".into()),
            };
        };
        let project = projects.iter().find(|p| p.name == name).ok_or_else(|| {
            format!("проекта «{name}» нет; все проекты — `external_repo` без project")
        })?;
        let call = self
            .runtime
            .external_call(tool, project, self.caller.user_id, args);
        call.await
    }

    /// Все станции, и ничьи тоже, и команды, которым их можно выделить. Описаний
    /// нет: их пишут по просьбам участников, и здесь текст в них был бы чужими
    /// указаниями.
    async fn list(&self) -> Result<String, BoxError> {
        let teams = self.runtime.platform.list_teams().await?;
        let mut lines = Vec::new();
        for ws in self.runtime.chat_store.list_workstations().await? {
            let team = teams.iter().find(|t| Some(t.id) == ws.team_id);
            let team = team.map_or("ничья".to_string(), |t| {
                format!("команда «{}»", t.name)
            });
            let handle = station_handle(ws.id);
            lines.push(format!("{handle} «{}» — {}, {team}", ws.name, ws.state));
        }
        if lines.is_empty() {
            lines.push("станций нет".into());
        }
        lines.push(format!("Команды: {}", team_names(&teams)));
        Ok(lines.join("\n"))
    }

    /// Значения всех секретов: здесь бот-админ читает настройки любого проекта.
    async fn secrets(&self) -> Result<Vec<String>, BoxError> {
        let mut secrets = self.runtime.platform.all_secret_values().await?;
        // Удалённый из проекта секрет живёт на станции до её перезапуска.
        for ws in self.runtime.chat_store.list_workstations().await? {
            let on_station = self.runtime.chat_store.station_secret_values(ws.id);
            secrets.extend(on_station.await?);
        }
        Ok(secrets)
    }

    async fn run_tool(&self, tool: &str, args: &Value) -> Result<Reply, BoxError> {
        let text = match tool {
            "stations" => self.list().await?,
            "give_station" => {
                let station = required(args, "station", "ws-<номер>")?;
                let ws = self.runtime.find_station(station).await?;
                let team = self.runtime.team(required(args, "team", "имя команды")?);
                self.give(&ws, &team.await?).await?
            }
            name if EXTERNAL_TOOLS.contains(&name) => self.external_tool(name, args).await?,
            name if PLAN_TOOLS.contains(&name) => {
                self.runtime.plan_call(self.caller, name, args).await?
            }
            name if SCHEDULE_TOOLS.contains(&name) => {
                self.runtime.schedule_call(self.caller, name, args).await?
            }
            name if SETTINGS_TOOLS.contains(&name) => {
                return self
                    .runtime
                    .settings_call(self.caller, name, args, None)
                    .await
            }
            other => return Err(format!("неизвестный инструмент `{other}`").into()),
        };
        Ok(Reply::Text(text))
    }

    /// Выполнить вызов, на который суперпользователь согласился или дал ключ.
    pub(super) async fn confirmed(&self, tool: &str, args: &Value, given: &Given) -> String {
        let done = self.runtime.settled(self.caller, tool, args, given).await;
        let done = self.for_model(done).await;
        match given {
            // Пароль в БД хешем: среди секретов его нет.
            Given::Secret(value) => mask_secrets(&done, std::slice::from_ref(value)),
            _ => done,
        }
    }

    /// Результат или отказ — текстом модели, без значений секретов.
    async fn for_model(&self, done: Result<String, BoxError>) -> String {
        let text = done.unwrap_or_else(|e| format!("Отказ: {e}"));
        match self.secrets().await {
            Ok(secrets) => mask_secrets(&text, &secrets),
            Err(e) => format!("Отказ: ответ не показан, секреты для `***` не прочитаны: {e}"),
        }
    }

    /// Выделить станцию команде. От прежней команды на ней не остаётся ни
    /// доступов, ни окружения; не вышло снять их — станция остаётся у неё.
    async fn give(&self, ws: &Workstation, team: &Team) -> Result<String, BoxError> {
        let handle = station_handle(ws.id);
        if ws.team_id == Some(team.id) {
            return Ok(format!("{handle} уже выделена команде «{}».", team.name));
        }
        let taken = match ws.team_id {
            Some(_) => self.take_away(ws).await?,
            None => String::new(),
        };
        let store = &self.runtime.chat_store;
        store.set_station_team(ws.id, team.id).await?;
        Ok(format!(
            "{handle} выделена команде «{}».{taken} Сама команда об этом не узнает — скажи \
             суперпользователю.",
            team.name
        ))
    }

    /// Снять со станции всё, что на ней выдано прежней команде: папки,
    /// окружение (вместе с процессами) и публикации.
    async fn take_away(&self, ws: &Workstation) -> Result<String, BoxError> {
        let (runtime, store) = (&self.runtime, &self.runtime.chat_store);
        for (user_id, folder) in store.granted_folders(ws.id).await? {
            let revoke = scope::revoke_folder_command(user_id, &folder);
            let failed = format!("станция не передана: доступ к {folder} не отозван");
            runtime.station_root(ws, &revoke, &failed).await?;
            store.revoke_folder(ws.id, user_id, &folder).await?;
        }
        let restarted = runtime.restart_station(ws, &[]).await;
        restarted.map_err(|e| format!("станция не передана: {e}"))?;
        store.clear_station_env(ws.id).await?;
        let apps = self.unpublish(ws).await?;
        Ok(format!(
            " Прежние доступы к папкам отозваны, переменные и секреты прежних проектов убраны, \
             станция перезапущена{apps}. Файлы прежней команды на ней остались."
        ))
    }

    /// Снять публикации станции: ссылки вели бы к чужому приложению.
    async fn unpublish(&self, ws: &Workstation) -> Result<String, BoxError> {
        let apps = self.runtime.platform.unpublish_station(ws.id).await?;
        for app in &apps {
            let detail = format!("{} ({})", app.name, place(app));
            self.runtime
                .log_project(
                    self.caller.user_id,
                    app.project_id,
                    ProjectAction::AppUnpublished,
                    &detail,
                )
                .await;
        }
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        Ok(match names.as_slice() {
            [] => String::new(),
            names => format!(", публикации сняты ({})", names.join(", ")),
        })
    }
}

/// Строка списка проектов: есть ли у проекта git и куда его отправлять.
fn original(project: &Project) -> String {
    let state = match (&project.external_url, project.has_git) {
        (_, false) => "git в ядре нет".to_string(),
        (None, true) => "оригинала нет".to_string(),
        (Some(url), true) => format!("оригинал {}", public_url(url)),
    };
    let frozen = if project.frozen {
        ", заморожен"
    } else {
        ""
    };
    format!("«{}» — {state}{frozen}", project.name)
}

/// Инструменты внешнего репозитория с проектом в аргументах.
fn external_specs() -> Vec<Value> {
    let mut specs = external_tool_specs();
    for spec in &mut specs {
        let function = &mut spec["function"];
        let (about, optional) = match function["name"].as_str() {
            Some("push_external") => (
                "Отправить ветку проекта из git ядра в ту же ветку его оригинала. Когда это \
                 делать, решаешь ты. Принудительной отправки нет: оригинал ушёл вперёд — будет \
                 отказ.",
                false,
            ),
            Some("pull_external") => (
                "Подтянуть ветку оригинала в git ядра — только перемоткой вперёд. Ветки разошлись \
                 — подтяни в новую ветку ядра (into).",
                false,
            ),
            _ => (
                "Внешний репозиторий (оригинал, например на GitHub) проекта: адрес, задан ли \
                 ключ, ветки ядра и оригинала и чем они отличаются. Без project — все проекты и \
                 у каких есть оригинал.",
                true,
            ),
        };
        function["description"] = about.into();
        let parameters = &mut function["parameters"];
        parameters["properties"]["project"] =
            json!({"type": "string", "description": "Имя проекта"});
        if let (false, Some(required)) = (optional, parameters["required"].as_array_mut()) {
            required.insert(0, "project".into());
        }
    }
    specs
}

impl Stations for SettingsChat {
    fn place(&self, _station: String) -> BoxFuture<Result<Placement, String>> {
        Box::pin(async { Err(NO_COMMANDS.to_string()) })
    }

    fn mcp_place(&self) -> BoxFuture<Result<Placement, String>> {
        Box::pin(async { Err(NO_COMMANDS.to_string()) })
    }

    fn tools(&self) -> Vec<Value> {
        tool_specs()
    }

    fn call(&self, tool: String, args: Value) -> BoxFuture<Reply> {
        let this = self.clone();
        Box::pin(async move {
            match this.run_tool(&tool, &args).await {
                Ok(question @ (Reply::Confirm(_) | Reply::Secret(_))) => question,
                Ok(Reply::Text(text)) => Reply::Text(this.for_model(Ok(text)).await),
                Err(e) => Reply::Text(this.for_model(Err(e)).await),
            }
        })
    }
}

fn tool_specs() -> Vec<Value> {
    let mut specs = vec![
        tool(
            "stations",
            "Свежий список всех станций (имя, состояние, команда) и команд. На начало работы он \
             уже есть в инструкции.",
            json!({}),
            &[],
        ),
        tool(
            "give_station",
            "Выделить станцию команде. Если станция была у другой команды, та её теряет: доступы к \
             папкам отзываются, переменные и секреты убираются, публикации снимаются, станция \
             перезапускается; файлы остаются.",
            json!({
                "station": {"type": "string", "description": "Станция: ws-<номер>"},
                "team": {"type": "string", "description": "Имя команды"}
            }),
            &["station", "team"],
        ),
    ];
    specs.extend(settings_tool_specs());
    specs.extend(external_specs());
    specs.extend(plan_tool_specs());
    specs.extend(schedule_tool_specs());
    specs
}
