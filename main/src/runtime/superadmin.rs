//! Инструменты суперадмина кластера: оболочка, станции, оригиналы проектов и
//! удаление данных. Команды, проекты, ботов и прочие настройки aga он ведёт
//! инструментами из `settings/`.
//!
//! Команды идут в `shell`: `cluster` — под-оболочка `aga-cluster` с kubectl и
//! правами на кластер, `ws-<id>` — root на любой станции, в том числе ничьей.
//! Доступ к ядру (`CoreAccess`) получают только команды в `cluster`: им суперадмин
//! клонирует и пушит репозиторий кластера (`cluster_project.rs`). На станции
//! доступа нет: его забрал бы root админа команды — и прочитал закрытый чат.
//!
//! # Оригиналы проектов
//!
//! Инструменты внешнего репозитория — те же, что у агента-админа
//! (`external.rs`), но для любого проекта, по имени: отправляет суперадмин сам,
//! когда считает нужным. Имена проектов дают их участники, поэтому списка в
//! заметке на прогон нет — его отдаёт `external_repo` без проекта, как любой
//! вывод команд.
//!
//! # Удаление данных — с согласия человека
//!
//! Из оболочки данные не удалить: её учётке кластер запрещает `delete` для
//! томов, StatefulSet, секретов и namespace (`infra/k8s/core/12-rbac-superadmin.yaml`).
//! Держит это API кластера, а не разбор текста команд — тот обходится через
//! `sh -c`. Удаляют `delete_station` и `delete_resource`: вызов отвечает
//! вопросом (`Reply::Confirm`), сам вызов ждёт в БД (`confirmations`), а
//! выполняет его рантайм (`confirmed`) по ответу суперпользователя «да». Это
//! защита от ошибки, а не граница: стереть файлы внутри пода оболочка может.

use serde_json::{json, Value};

use super::apps::place;
use super::plans::{plan_tool_specs, PLAN_TOOLS};
use super::schedule::{schedule_tool_specs, SCHEDULE_TOOLS};
use super::settings::{settings_tool_specs, SETTINGS_TOOLS};
use super::stations::{required, station_handle};
use super::{AgentRuntime, Caller, Given};
use crate::agent::{mask_secrets, BoxError};
use crate::chat::{StationAccess, Workstation};
use crate::cluster::{station_set, SHELL_POD, STAND_STATIONS};
use crate::git_host::{public_url, GitHost};
use crate::platform::{Project, ProjectAction, Team};
use crate::scope;
use crate::workstation::{
    executor_for_pod, external_tool_specs, shell_spec, str_arg, tool, BoxFuture, Placement, Reply,
    Stations, EXTERNAL_TOOLS,
};

/// Как в `shell` называется оболочка кластера.
const CLUSTER: &str = "cluster";

/// Чем кончается каждый вопрос об удалении.
pub(super) const HOW_TO_AGREE: &str =
    "Ответьте «да» — удалю; любой другой ответ оставит всё как есть.";

/// Согласие — только слово «да» целиком: «да, но сначала сделай копию» — ещё нет.
pub(super) fn agrees(answer: &str) -> bool {
    let word = answer.trim_matches(|c: char| !c.is_alphanumeric());
    matches!(word.to_lowercase().as_str(), "да" | "yes")
}

/// Имя, вид или namespace ресурса: флагом (`--all`) и списком (`a,b`) он для
/// kubectl не станет.
fn resource_word<'a>(value: &'a str, arg: &str) -> Result<&'a str, String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-._:".contains(c);
    if value.starts_with('-') || !value.chars().all(plain) {
        return Err(format!("{arg} `{value}`: нужно одно точное имя"));
    }
    Ok(value)
}

/// Набор станции, созданной суперадмином; None — станция самого стенда.
fn own_set(ws: &Workstation) -> Option<String> {
    let handle = station_handle(ws.id);
    (ws.pod != handle).then_some(handle)
}

#[derive(Clone)]
pub(super) struct SuperadminStations {
    pub(super) runtime: AgentRuntime,
    /// Пользователь суперадмина, от имени которого пишутся истории проектов, и
    /// закрытый чат прогона: с ним выдаётся доступ команд к ядру.
    pub(super) caller: Caller,
}

impl AgentRuntime {
    pub(super) fn superadmin_stations(&self, caller: Caller) -> SuperadminStations {
        SuperadminStations {
            runtime: self.clone(),
            caller,
        }
    }
}

impl SuperadminStations {
    /// Заметка на прогон: докуда достаёт доступ, репозиторий кластера, станции и
    /// команды.
    pub(super) async fn note(&self) -> String {
        let namespace = &self.runtime.cluster.namespace;
        let reach = if self.runtime.whole_cluster {
            format!(
                "Тебе открыт весь кластер. Твоя aga живёт в namespace {namespace}; в соседних \
                 могут быть чужие стенды и сервисы — не трогай их, если об этом не просили."
            )
        } else {
            format!(
                "Тебе открыт только namespace {namespace} — стенд этой aga: соседние стенды и \
                 ресурсы всего кластера (узлы, namespace, классы томов) закрыты."
            )
        };
        let list = self.list().await.unwrap_or_else(|e| {
            tracing::warn!("runtime: список станций для суперадмина: {e}");
            "список станций не прочитан".into()
        });
        let repo = self.cluster_repo().await.unwrap_or_default();
        format!("{reach}\n{repo}Станции сейчас:\n{list}")
    }

    /// Где репозиторий кластера; None — проекта ещё нет или адрес ядра не задан.
    async fn cluster_repo(&self) -> Option<String> {
        self.runtime.station_core_url.as_ref()?;
        let platform = &self.runtime.platform;
        let id = platform.cluster_project().await.ok()??;
        let project = platform.get_project(id).await.ok()??;
        Some(format!(
            "Репозиторий кластера — проект «{}» (этого чата): $AGA_URL/git/{}. Адрес и доступ \
             заданы только командам в `{CLUSTER}`.\n",
            project.name,
            GitHost::repo_name(id)
        ))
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
    /// нет: их пишут агенты команд, и текст в них был бы для суперадмина
    /// чужими указаниями.
    async fn list(&self) -> Result<String, BoxError> {
        let teams = self.runtime.platform.list_teams().await?;
        let mut lines = Vec::new();
        for ws in self.runtime.chat_store.list_workstations().await? {
            let team = teams.iter().find(|t| Some(t.id) == ws.team_id);
            let team = team.map_or("ничья".to_string(), |t| {
                format!("команда «{}»", t.name)
            });
            lines.push(format!(
                "{} «{}» — {}, {team}, под {}",
                station_handle(ws.id),
                ws.name,
                ws.state,
                ws.pod
            ));
        }
        if lines.is_empty() {
            lines.push("станций нет".into());
        }
        lines.push(format!("Команды: {}", names(&teams)));
        Ok(lines.join("\n"))
    }

    pub(super) async fn team(&self, name: &str) -> Result<Team, BoxError> {
        let teams = self.runtime.platform.list_teams().await?;
        let found = teams.iter().find(|t| t.name == name).cloned();
        found.ok_or_else(|| format!("команды «{name}» нет; есть: {}", names(&teams)).into())
    }

    /// Значения всех секретов: суперадмин достаёт до любой станции и любого пода.
    async fn secrets(&self) -> Result<Vec<String>, BoxError> {
        let mut secrets = self.runtime.platform.all_secret_values().await?;
        // Удалённый из проекта секрет живёт на станции до её перезапуска.
        for ws in self.runtime.chat_store.list_workstations().await? {
            let on_station = self.runtime.chat_store.station_secret_values(ws.id);
            secrets.extend(on_station.await?);
        }
        Ok(secrets)
    }

    async fn station_or_cluster(&self, handle: &str) -> Result<Placement, BoxError> {
        let (pod, (core, revoke)) = match handle.trim() {
            CLUSTER => {
                let access = self
                    .runtime
                    .core_access(self.caller.user_id, self.caller.chat_id);
                (SHELL_POD.to_string(), access.await?)
            }
            handle => (self.runtime.find_station(handle).await?.pod, (None, None)),
        };
        Ok(Placement {
            executor: executor_for_pod(&pod, &self.runtime.cluster),
            access: StationAccess::Admin,
            core,
            revoke,
            secrets: self.secrets().await?,
        })
    }

    async fn run_tool(&self, tool: &str, args: &Value) -> Result<Reply, BoxError> {
        let station = || required(args, "station", "ws-<номер>");
        let text = match tool {
            "stations" => self.list().await?,
            "create_station" => self.create_station(args).await?,
            "give_station" => {
                let ws = self.runtime.find_station(station()?).await?;
                let team = self.team(required(args, "team", "имя команды")?).await?;
                self.give(&ws, &team).await?
            }
            "delete_station" => {
                let ws = self.runtime.find_station(station()?).await?;
                return Ok(Reply::Confirm(self.ask_delete_station(&ws).await?));
            }
            "delete_resource" => {
                let (resource, namespace) = self.resource(args).await?;
                return Ok(Reply::Confirm(format!(
                    "Удалить из кластера {resource} (namespace {namespace})? Данные, которые в нём \
                     хранятся, вернуть будет нельзя. {HOW_TO_AGREE}"
                )));
            }
            name if EXTERNAL_TOOLS.contains(&name) => self.external_tool(name, args).await?,
            name if PLAN_TOOLS.contains(&name) => {
                self.runtime.plan_call(self.caller, name, args).await?
            }
            name if SCHEDULE_TOOLS.contains(&name) => {
                self.runtime.schedule_call(self.caller, name, args).await?
            }
            name if SETTINGS_TOOLS.contains(&name) => {
                return self.settings_call(name, args, None).await
            }
            other => return Err(format!("неизвестный инструмент `{other}`").into()),
        };
        Ok(Reply::Text(text))
    }

    /// Выполнить вызов, на который суперпользователь согласился или дал ключ.
    pub(super) async fn confirmed(&self, tool: &str, args: &Value, given: &Given) -> String {
        let done = match tool {
            "delete_station" => self.delete_station(args).await,
            "delete_resource" => self.delete_resource(args).await,
            name if SETTINGS_TOOLS.contains(&name) => {
                let done = self.settings_call(name, args, Some(given)).await;
                done.map(|(Reply::Text(text) | Reply::Confirm(text) | Reply::Secret(text))| text)
            }
            other => Err(format!("инструмент `{other}` согласия не ждёт").into()),
        };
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

    /// Новая станция — копия станций стенда, со своим набором и томом. Под не
    /// поднялся — запись остаётся, и тот же вызов продолжает с неё.
    async fn create_station(&self, args: &Value) -> Result<String, BoxError> {
        let store = &self.runtime.chat_store;
        // Сначала команда: с опечаткой в ней станции не нужно.
        let team = match str_arg(args, "team") {
            Some(name) => Some(self.team(name).await?),
            None => None,
        };
        let name = str_arg(args, "name").unwrap_or_default();
        let ws = match store.find_workstation(name).await? {
            Some(ws) if ws.state == "ready" => {
                return Err(format!("станция «{name}» уже есть: {}", station_handle(ws.id)).into())
            }
            Some(ws) => ws,
            // Номер станции даёт БД: имя `ws-7` у станции ws-4 путало бы всех.
            None if name.strip_prefix("ws-").is_some() => store.create_workstation("").await?,
            None => store.create_workstation(name).await?,
        };
        let handle = station_handle(ws.id);
        let origin = self.raise(&ws).await.map_err(|e| {
            format!(
                "{handle} записана, но её под не поднялся: {e}. Посмотри причину (`shell`, \
                 station: \"{CLUSTER}\") и вызови create_station с name: \"{handle}\" ещё раз"
            )
        })?;
        store.set_workstation_state(ws.id, "ready").await?;
        let given = match team {
            Some(team) => self.give(&ws, &team).await?,
            None => "Она ничья: выдели её команде (`give_station`).".into(),
        };
        Ok(format!("Станция {handle} готова{origin}. {given}"))
    }

    /// Поднять под станции и дождаться его. Возвращает приписку о том, откуда он.
    async fn raise(&self, ws: &Workstation) -> Result<&'static str, BoxError> {
        let cluster = &self.runtime.cluster;
        let exists = |kind: &'static str, name: String| async move {
            let found = cluster
                .kubectl(
                    &["get", kind, &name, "--ignore-not-found", "-o", "name"],
                    None,
                )
                .await?;
            Ok::<_, BoxError>(!found.is_empty())
        };
        let handle = station_handle(ws.id);
        // Стенд поднял станцию раньше, чем её записали в БД (стенд без сида).
        if exists("pod", handle.clone()).await? {
            self.rolled_out(STAND_STATIONS).await?;
            return Ok(" — её под уже был на стенде");
        }
        let left = exists("statefulset", handle.clone()).await?;
        let stand = cluster
            .kubectl(&["get", "statefulset", STAND_STATIONS, "-o", "json"], None)
            .await?;
        let set = station_set(&serde_json::from_str(&stand)?, &handle);
        let store = &self.runtime.chat_store;
        store.set_station_pod(ws.id, &format!("{handle}-0")).await?;
        cluster
            .kubectl(&["apply", "-f", "-"], Some(&set.to_string()))
            .await?;
        self.rolled_out(&handle).await?;
        Ok(if left {
            " — её набор в кластере уже был, том и файлы на ней прежние"
        } else {
            ""
        })
    }

    async fn rolled_out(&self, set: &str) -> Result<(), BoxError> {
        let set = format!("statefulset/{set}");
        let wait = ["rollout", "status", &set, "--timeout=300s"];
        self.runtime.cluster.kubectl(&wait, None).await?;
        Ok(())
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

    /// Снять публикации станции: ссылки вели бы к чужому приложению или в никуда.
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

    async fn ask_delete_station(&self, ws: &Workstation) -> Result<String, BoxError> {
        self.deletable(ws)?;
        let team = match ws.team_id {
            Some(id) => self.runtime.platform.get_team(id).await?,
            None => None,
        };
        let team = team.map_or("ничья".to_string(), |t| {
            format!("команда «{}»", t.name)
        });
        Ok(format!(
            "Удалить станцию {} «{}» ({team}) вместе с томом? Файлы, код без отправки в git и \
             Docker станции пропадут, вернуть их будет нельзя. {HOW_TO_AGREE}",
            station_handle(ws.id),
            ws.name
        ))
    }

    /// Набор станции, которую можно удалить, или отказ.
    fn deletable(&self, ws: &Workstation) -> Result<String, BoxError> {
        own_set(ws).ok_or_else(|| {
            format!(
                "{} — станция самого стенда: её описывает манифест, и `make up` вернул бы её. \
                 Не нужна — выдели другой команде",
                station_handle(ws.id)
            )
            .into()
        })
    }

    async fn delete_station(&self, args: &Value) -> Result<String, BoxError> {
        let handle = required(args, "station", "ws-<номер>")?;
        let ws = self.runtime.find_station(handle).await?;
        let set = self.deletable(&ws)?;
        let cluster = &self.runtime.cluster;
        let volume = format!("data-{}", ws.pod);
        for (kind, name) in [("statefulset", &set), ("persistentvolumeclaim", &volume)] {
            // Том держит под: сначала дожидаемся, пока уйдёт он.
            let delete = [
                "delete",
                kind,
                name,
                "--ignore-not-found",
                "--cascade=foreground",
                "--timeout=120s",
            ];
            let deleted = cluster.kubectl(&delete, None).await;
            deleted.map_err(|e| format!("{set} удалена не до конца, {kind} {name}: {e}"))?;
        }
        let apps = self.unpublish(&ws).await?;
        self.runtime.chat_store.delete_workstation(ws.id).await?;
        Ok(format!("Станция {set} удалена вместе с томом{apps}."))
    }

    /// Ресурс из вызова — такой, каким его знает кластер (`pvc` →
    /// `persistentvolumeclaim/pgdata`), и его namespace.
    async fn resource(&self, args: &Value) -> Result<(String, String), BoxError> {
        let kind = resource_word(required(args, "kind", "вид ресурса")?, "kind")?;
        let name = resource_word(required(args, "name", "имя ресурса")?, "name")?;
        let own = self.runtime.cluster.namespace.as_str();
        let namespace = str_arg(args, "namespace").unwrap_or(own);
        let namespace = resource_word(namespace, "namespace")?;
        let get = ["-n", namespace, "get", kind, name, "-o", "name"];
        let resource = self.runtime.cluster.kubectl(&get, None).await?;
        for ws in self.runtime.chat_store.list_workstations().await? {
            let Some(set) = own_set(&ws) else { continue };
            if namespace == own && resource == format!("statefulset.apps/{set}") {
                return Err(format!("{set} — станция aga: удаляй её delete_station").into());
            }
        }
        Ok((resource, namespace.to_string()))
    }

    async fn delete_resource(&self, args: &Value) -> Result<String, BoxError> {
        let (resource, namespace) = self.resource(args).await?;
        // Том, который держит под, удалится вместе с последним его подом — ждать
        // этого здесь нечего.
        let delete = ["-n", &namespace, "delete", &resource, "--wait=false"];
        self.runtime.cluster.kubectl(&delete, None).await?;
        Ok(format!(
            "{resource} (namespace {namespace}) удаляется. Проверь, что его больше нет."
        ))
    }
}

/// Имена команд через запятую.
fn names(teams: &[Team]) -> String {
    let names: Vec<&str> = teams.iter().map(|t| t.name.as_str()).collect();
    names.join(", ")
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

impl Stations for SuperadminStations {
    fn place(&self, station: String) -> BoxFuture<Result<Placement, String>> {
        let this = self.clone();
        Box::pin(async move {
            let place = this.station_or_cluster(&station).await;
            place.map_err(|e| e.to_string())
        })
    }

    /// stdio-сервер — чужая программа, и рядом с ней были бы права на кластер.
    fn mcp_place(&self) -> BoxFuture<Result<Placement, String>> {
        Box::pin(async {
            Err("суперадмину доступны только http MCP-серверы".to_string())
        })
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
    let station = json!({"type": "string", "description": "Станция: ws-<номер>"});
    let team = json!({"type": "string", "description": "Имя команды"});
    let mut specs = vec![
        shell_spec(
            "Выполнить команду bash от root: в оболочке кластера (`cluster` — там kubectl) или на \
             любой станции.",
            "`cluster` или станция ws-<номер>",
        ),
        tool(
            "stations",
            "Свежий список всех станций (имя, состояние, команда, под) и команд. На начало работы \
             он уже есть в инструкции.",
            json!({}),
            &[],
        ),
        tool(
            "create_station",
            "Создать станцию — такую же, как остальные, со своим томом — и дождаться её. Номер \
             даёт aga; команду назвали — станция сразу выделяется ей.",
            json!({
                "name": {
                    "type": "string",
                    "description": "Короткое имя по назначению; не задано — ws-<номер>"
                },
                "team": team
            }),
            &[],
        ),
        tool(
            "give_station",
            "Выделить станцию команде. Если станция была у другой команды, та её теряет: доступы к \
             папкам отзываются, переменные и секреты убираются, публикации снимаются, станция \
             перезапускается; файлы остаются.",
            json!({"station": station, "team": team}),
            &["station", "team"],
        ),
        tool(
            "delete_station",
            "Удалить созданную станцию вместе с томом. Начнётся только после согласия \
             суперпользователя: вопрос ему задаст aga.",
            json!({"station": station}),
            &["station"],
        ),
        tool(
            "delete_resource",
            "Удалить ресурс кластера с данными: том, StatefulSet, базу, секрет, namespace. \
             Начнётся только после согласия суперпользователя: вопрос ему задаст aga. Ресурсы без \
             данных (под, Deployment, Service) удаляй kubectl.",
            json!({
                "kind": {
                    "type": "string",
                    "description": "Вид ресурса, как в kubectl: pvc, statefulset, secret…"
                },
                "name": {"type": "string", "description": "Точное имя ресурса"},
                "namespace": {
                    "type": "string",
                    "description": "Namespace; не задан — namespace этой aga"
                }
            }),
            &["kind", "name"],
        ),
    ];
    specs.extend(settings_tool_specs());
    specs.extend(external_specs());
    specs.extend(plan_tool_specs());
    specs.extend(schedule_tool_specs());
    specs
}
