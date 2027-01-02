//! Станции агента: место его команд и инструменты станций.
//!
//! # Станции: команда, бот-админ и папки доступа
//!
//! Держателя и гостей нет — к проекту, чату и пользователю станция не
//! привязана, она выделена команде (`Workstation::team_id`; выделяет бот-админ в чате
//! настроек, а свободную — и в чате проекта, `runtime/resources.rs`). Агент видит
//! станции команд, где состоит его пользователь, а бот-админ — команд проекта, в чате
//! которого его позвали: команд у него нет, и просьба из одного проекта до станций
//! другого не дойдёт. Ничья станция не видна никому. Все
//! инструменты берут станцию через `RuntimeStations::station`,
//! там и проверка. `workstation_folders` (станция, пользователь, папка) — доступ
//! обычного агента к папке станции и всем её дочерним
//! (`ChatStore::station_folders`, `StationAccess::Folders`); вышел из команды —
//! выданные папки не действуют. Бот-админ имеет
//! `StationAccess::Admin` на каждой `ready` станции команд проекта. Инструменты
//! (нативный режим): `stations` (`ws-<id>`, имя, состояние, описание; обычному —
//! его папки или что доступа нет и у кого его просить; тот же список — в
//! системном промпте прогона, `runtime/job.rs`),
//! `grant_station_folder`/`revoke_station_folder` (только бот-админ:
//! выдать/отозвать папку члену команды станции — и права на самой станции, и
//! запись; папка — абсолютный путь в любом месте станции, без `..` и ссылок),
//! `describe_station` (бот-админ; не длиннее `MAX_STATION_DESCRIPTION`),
//! `apply_station_variable`/`apply_station_secret` (бот-админ: записать значение в
//! `/etc/aga/env` и `workstation_env`; секрет — только по имени, значение
//! модели не возвращается), `restart_station` (бот-админ: обновить окружение из
//! текущих переменных/секретов проекта, убрать удалённые из него и
//! перезапустить; затёрли значение другого проекта — предупреждает), публикация
//! приложений (бот-админ, `runtime/apps.rs`), внешний репозиторий проекта (бот-админ,
//! `runtime/external.rs`), переменная и секрет проекта (бот-админ,
//! `runtime/settings/`), установка проекта и свободная станция (бот-админ,
//! `runtime/resources.rs`), планы проекта (все, кроме бота-админа, `runtime/plans.rs`),
//! задачи по расписанию (все, `runtime/schedule.rs`). `shell`
//! требует `station` и работает только при `station_access` (станция `ready`):
//! бот-админ — root, cwd `/work`, код проекта ему только на чтение
//! (`scope::admin_command`); обычный агент — только в
//! выданных папках от своего пользователя станции без root/sudo
//! (`scope::folders_sandbox_command`). Без выданного доступа — отказ, где
//! назван бот-админ, который ответит в этом чате (`access::agent_answers`),
//! или сказано, что просить некого. Текст отказа уходит агенту результатом
//! инструмента. Станционных мьютексов нет: бот-админ и обычные
//! агенты работают одновременно. Docker станции (DinD) общий. Текстовый режим:
//! блок ```` ```sh ws-3 ```` — команда на станции ws-3, управлять станциями
//! нельзя. Шаг в чате — `ws-3$ <команда>`, станция — и в аргументах вызова
//! (контекст восстанавливает блок со станцией).

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::plans::{plan_tool_specs, PLAN_TOOLS};
use super::schedule::{schedule_tool_specs, SCHEDULE_TOOLS};
use super::settings::{project_tool_specs, SETTINGS_TOOLS};
use super::{AgentRuntime, Caller, Given};
use crate::access::agent_answers;
use crate::agent::{mask_secrets, run_as, BoxError, RunAs};
use crate::chat::{StationAccess, StationError, Workstation};
use crate::platform::{Actor, Project, ProjectAction};
use crate::scope::{self, CoreAccess};
use crate::workstation::{
    admin_tool_specs, agent_tool_specs, executor_for_pod, external_tool_specs, str_arg, BoxFuture,
    OnDrop, Placement, Reply, Stations, STATION_TOOLS,
};

impl AgentRuntime {
    /// Доступ команды к ресурсам ядра от имени пользователя агента: токен на
    /// время команды (не дольше предела команды с запасом) и его отзыв, когда
    /// место команды отброшено. Адрес ядра для станций не задан — доступа нет.
    pub(super) async fn core_access(
        &self,
        user_id: i64,
        chat_id: i64,
    ) -> Result<(Option<CoreAccess>, Option<Arc<OnDrop>>), BoxError> {
        let Some(url) = self.station_core_url.clone() else {
            return Ok((None, None));
        };
        let ttl = crate::agent::command_timeout() + Duration::from_secs(60);
        let token = self
            .chat_store
            .issue_station_token(user_id, chat_id, ttl)
            .await
            .map_err(|e| format!("доступ команды к ядру не выдан: {e}"))?;
        let store = self.chat_store.clone();
        let revoked = token.clone();
        let revoke = OnDrop::new(move || {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    if let Err(e) = store.revoke_station_token(&revoked).await {
                        tracing::warn!("доступ команды к ядру не отозван: {e}");
                    }
                });
            }
        });
        Ok((Some(CoreAccess { url, token }), Some(Arc::new(revoke))))
    }

    /// Станция по имени из вызова (`ws-<id>`, номер или имя) или отказ текстом.
    pub(super) async fn find_station(&self, handle: &str) -> Result<Workstation, BoxError> {
        let found = self.chat_store.find_workstation(handle).await;
        found
            .map_err(|e| format!("станция `{handle}`: {e}"))?
            .ok_or_else(|| {
                format!("станция `{handle}` не найдена (список — инструмент stations)").into()
            })
    }

    /// Служебная команда на станции от root. `failed` — что не вышло: с этого
    /// начинается причина для агента.
    pub(super) async fn station_root(
        &self,
        ws: &Workstation,
        command: &str,
        failed: &str,
    ) -> Result<(), BoxError> {
        let executor = executor_for_pod(&ws.pod, &self.cluster);
        let out = run_as(&executor, command, RunAs::Root)
            .await
            .map_err(|e| format!("{failed}: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        // Свою строку о коде выхода kubectl дописывает к причине.
        let reason = String::from_utf8_lossy(&out.stderr)
            .lines()
            .filter(|line| !line.starts_with("command terminated with exit code"))
            .collect::<Vec<_>>()
            .join("\n");
        Err(format!("{failed}: {}", reason.trim()).into())
    }

    /// Перезапустить станцию с её окружением: процессы останавливаются,
    /// Docker станции поднимается заново, файлы и папки остаются. Ждёт конца
    /// перезапуска (до 90 с).
    pub(super) async fn restart_station(
        &self,
        ws: &Workstation,
        env: &[(String, String)],
    ) -> Result<(), BoxError> {
        self.station_root(
            ws,
            &scope::station_restart_command(env),
            "перезапуск не запустился",
        )
        .await?;
        let executor = executor_for_pod(&ws.pod, &self.cluster);
        let done = format!("test -f {}", scope::RESTART_DONE);
        for _ in 0..90 {
            let ready = run_as(&executor, &done, RunAs::Root)
                .await
                .is_ok_and(|o| o.status.success());
            if ready {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        Err("станция не поднялась после перезапуска за 90 с".into())
    }

    /// Правка проекта — в его историю, от имени пользователя агента `user_id`. Сбой
    /// записи сделанного не отменяет.
    pub(super) async fn log_project(
        &self,
        user_id: i64,
        project: i64,
        action: ProjectAction,
        detail: &str,
    ) {
        let actor = Actor {
            id: user_id,
            name: &self.user_name(user_id).await,
        };
        let store = &self.platform;
        if let Err(e) = store.log_project(project, action, detail, actor).await {
            tracing::warn!("история проекта {project}: {e}");
        }
    }

    pub(super) fn stations_for(&self, caller: Caller, is_admin: bool) -> RuntimeStations {
        RuntimeStations {
            runtime: self.clone(),
            caller,
            is_admin,
        }
    }

    /// Проект чата.
    pub(super) async fn chat_project(&self, chat_id: i64) -> Result<Project, BoxError> {
        let chat = self.chat_store.get_chat(chat_id).await?;
        let id = chat.ok_or("чата нет")?.project_id;
        let id = id.ok_or("у чата нет проекта")?;
        let project = self.platform.get_project(id).await?;
        Ok(project.ok_or("проекта чата нет")?)
    }
}

/// Станции агента от имени обслуживаемого пользователя: папки доступа —
/// в модели чата, команды — `kubectl exec` в под станции.
#[derive(Clone)]
pub(super) struct RuntimeStations {
    pub(super) runtime: AgentRuntime,
    /// Пользователь, от имени которого выдаются и отзываются папки станции, и чат,
    /// где агент работает: по нему — проект для переменных, секретов и планов.
    pub(super) caller: Caller,
    /// Бот-админ: root на станциях команд проекта чата и управление доступом к папкам.
    pub(super) is_admin: bool,
}

/// Обязательный аргумент инструмента; `hint` — подсказка о виде значения.
pub(super) fn required<'a>(args: &'a Value, name: &str, hint: &str) -> Result<&'a str, String> {
    str_arg(args, name).ok_or_else(|| match hint {
        "" => format!("нужен аргумент {name}"),
        hint => format!("нужен аргумент {name} ({hint})"),
    })
}

/// Имя станции для агентов и чата — `ws-<id>`: его принимает
/// `find_workstation`.
pub(super) fn station_handle(ws_id: i64) -> String {
    format!("ws-{ws_id}")
}

/// Строка станции в списке для агента: имя, состояние, описание и (обычному
/// агенту) выданные папки или что доступа нет.
fn station_line(ws: &Workstation, folders: Option<&[String]>) -> String {
    let description = if ws.description.is_empty() {
        "—"
    } else {
        ws.description.as_str()
    };
    let folders = match folders {
        Some([]) => "\n  доступа нет".to_string(),
        Some(list) => format!("\n  папки: {}", list.join(", ")),
        None => String::new(),
    };
    format!(
        "{} «{}» — {}\n  описание: {description}{folders}",
        station_handle(ws.id),
        ws.name,
        ws.state
    )
}

impl RuntimeStations {
    pub(super) fn admin_only(&self) -> Result<(), BoxError> {
        if self.is_admin {
            Ok(())
        } else {
            Err("это может делать только бот-админ".into())
        }
    }

    /// Записать окружение станции на сам под (без перезапуска).
    async fn write_env(&self, ws: &Workstation, env: &[(String, String)]) -> Result<(), BoxError> {
        let command = scope::station_env_command(env);
        self.runtime
            .station_root(ws, &command, "окружение станции не записано")
            .await
    }

    /// Станция команды агента по имени из вызова или отказ текстом. Через неё
    /// идут все инструменты и команды: чужую станцию не открыть ни одним.
    pub(super) async fn station(&self, handle: &str) -> Result<Workstation, BoxError> {
        let ws = self.runtime.find_station(handle).await?;
        let handle = station_handle(ws.id);
        match self.is_ours(&ws).await? {
            true => Ok(ws),
            false if self.is_admin => Err(format!(
                "{handle}: станция не выделена командам проекта этого чата — на ней ты \
                 работаешь, когда зовут в чате проекта её команды"
            )
            .into()),
            false => Err(format!("{handle}: {}", StationError::OtherTeam).into()),
        }
    }

    /// Работает ли здесь агент на станции: она выделена команде, где состоит его
    /// пользователь, а боту-админу — команде проекта этого чата.
    async fn is_ours(&self, ws: &Workstation) -> Result<bool, BoxError> {
        let Some(team) = ws.team_id else {
            return Ok(false);
        };
        if self.is_admin {
            return Ok(self.chat_project().await?.team_ids.contains(&team));
        }
        let platform = &self.runtime.platform;
        Ok(platform.is_team_member(team, self.caller.user_id).await?)
    }

    /// Станции агента в этом чате: остальных он не видит.
    async fn our_stations(&self) -> Result<Vec<Workstation>, BoxError> {
        let mut ours = Vec::new();
        for ws in self.runtime.chat_store.list_workstations().await? {
            if self.is_ours(&ws).await? {
                ours.push(ws);
            }
        }
        Ok(ours)
    }

    /// Участник по имени (`@имя` или `имя`).
    async fn user(&self, name: &str) -> Result<i64, BoxError> {
        let name = name.trim_start_matches('@');
        match self.runtime.chat_store.find_user_by_name(name).await? {
            Some(user) => Ok(user.id),
            None => Err(StationError::UnknownUser(name.to_string()).into()),
        }
    }

    /// Записать в окружение станции свежие переменные и секреты проекта чата
    /// (на сам под их кладёт перезапуск). Возвращает переменные, которых в
    /// проекте больше нет, и пометку о затёртых значениях других проектов.
    async fn refresh_env(&self, ws_id: i64) -> Result<(Vec<String>, String), BoxError> {
        let store = &self.runtime.chat_store;
        let project = self.chat_project().await?.id;
        let platform = &self.runtime.platform;
        let vars = platform.project_vars_for(project, true).await?;
        let mut replaced = Vec::new();
        for v in &vars {
            let value = v.value.as_deref().unwrap_or_default();
            let other = store
                .set_station_env(
                    ws_id,
                    project,
                    &v.name,
                    value,
                    v.is_secret,
                    self.caller.user_id,
                )
                .await?;
            replaced.extend(other.map(|p| (v.name.as_str(), p)));
        }
        let deleted = store
            .stations_env()
            .await?
            .into_iter()
            .filter(|s| s.workstation_id == ws_id && s.project_id == project)
            .filter(|s| !vars.iter().any(|v| v.name == s.name))
            .map(|s| s.name)
            .collect();
        Ok((deleted, self.replaced_note(&replaced).await))
    }

    /// Пометка для бота-админа: под этими именами на станции действовали
    /// значения других проектов, теперь — проекта чата. Окружение станции одно.
    async fn replaced_note(&self, replaced: &[(&str, i64)]) -> String {
        let mut note = String::new();
        for (var, project) in replaced {
            let project = self.runtime.project_name(*project).await;
            note.push_str(&format!(
                "\nВнимание: {var} на станции была от проекта «{project}» с другим значением — \
                 теперь действует значение проекта этого чата."
            ));
        }
        note
    }

    /// Проект текущего чата.
    pub(super) async fn chat_project(&self) -> Result<Project, BoxError> {
        self.runtime.chat_project(self.caller.chat_id).await
    }

    async fn placement_for(
        &self,
        ws: &Workstation,
        access: StationAccess,
    ) -> Result<Placement, BoxError> {
        let access_to_core = self
            .runtime
            .core_access(self.caller.user_id, self.caller.chat_id);
        let (core, revoke) = access_to_core.await?;
        let secrets = self.runtime.chat_store.station_secret_values(ws.id).await;
        Ok(Placement {
            executor: executor_for_pod(&ws.pod, &self.runtime.cluster),
            access,
            core,
            revoke,
            secrets: secrets.unwrap_or_default(),
        })
    }

    async fn run_tool(&self, tool: &str, args: &Value) -> Result<Reply, BoxError> {
        // Обычному агенту о настройках aga знать нечего: для него таких инструментов нет.
        if self.is_admin && SETTINGS_TOOLS.contains(&tool) {
            let call = self.runtime.settings_call(self.caller, tool, args, None);
            return call.await;
        }
        self.run_text_tool(tool, args).await.map(Reply::Text)
    }

    /// Выполнить вызов, которому человек дал значение; в ответе его не будет.
    pub(super) async fn confirmed(&self, tool: &str, args: &Value, given: &Given) -> String {
        let done = self.runtime.settled(self.caller, tool, args, given).await;
        let done = done.unwrap_or_else(|e| format!("Отказ: {e}"));
        match given {
            Given::Secret(value) => mask_secrets(&done, std::slice::from_ref(value)),
            _ => done,
        }
    }

    async fn run_text_tool(&self, tool: &str, args: &Value) -> Result<String, BoxError> {
        if tool == "stations" {
            return self.list_stations().await;
        }
        if let Some(result) = self.app_tool(tool, args).await {
            return result;
        }
        if let Some(result) = self.external_tool(tool, args).await {
            return result;
        }
        if PLAN_TOOLS.contains(&tool) {
            // Бот-админ здесь только даёт ресурсы: работу ведут боты команды.
            if self.is_admin {
                let reason = "планы в чате проекта ведут боты команды: назови того, кого об этом \
                              попросить";
                return Err(reason.into());
            }
            return self.runtime.plan_call(self.caller, tool, args).await;
        }
        if SCHEDULE_TOOLS.contains(&tool) {
            return self.runtime.schedule_call(self.caller, tool, args).await;
        }
        if tool == "add_station" {
            self.admin_only()?;
            return self.give_free_station(args).await;
        }
        let ws = self
            .station(required(args, "station", "ws-<номер>")?)
            .await?;
        if !STATION_TOOLS.contains(&tool) {
            return Err(format!("неизвестный инструмент станций `{tool}`").into());
        }
        // Всё, кроме списка станций, — только бот-админ.
        self.admin_only()?;
        match tool {
            "install_project" => self.install_project(&ws).await,
            "grant_station_folder" => self.grant_folder(&ws, args).await,
            "revoke_station_folder" => self.revoke_folder(&ws, args).await,
            "describe_station" => self.describe(&ws, args).await,
            "apply_station_variable" => {
                let name = required(args, "name", "")?;
                self.apply_var(&ws, name, false).await
            }
            "apply_station_secret" => {
                let name = str_arg(args, "secret")
                    .or_else(|| str_arg(args, "name"))
                    .ok_or("нужен аргумент secret (имя секрета)")?;
                self.apply_var(&ws, name, true).await
            }
            "restart_station" => self.restart_tool(&ws).await,
            other => Err(format!("неизвестный инструмент станций `{other}`").into()),
        }
    }

    /// Имя бота-админа, если в этом чате он ответит агенту и работает хотя бы на одной
    /// из `stations`: просить его о станции чужого проекта без толку.
    async fn answering_admin(&self, stations: &[Workstation]) -> Option<String> {
        let (store, platform) = (&self.runtime.chat_store, &self.runtime.platform);
        let bot = platform.admin_bot().await.ok()??;
        let teams = self.chat_project().await.ok()?.team_ids;
        let here = |ws: &Workstation| ws.team_id.is_some_and(|team| teams.contains(&team));
        let Caller {
            user_id, chat_id, ..
        } = self.caller;
        if !stations.iter().any(here)
            || !agent_answers(store, platform, chat_id, &bot, user_id).await
        {
            return None;
        }
        store.user_name(bot.user_id).await.ok()
    }

    /// У кого просить доступ к `stations` — или что в этом чате просить некого.
    async fn whom_to_ask(&self, stations: &[Workstation]) -> String {
        match self.answering_admin(stations).await {
            None => "попросить доступ некого: в этом чате не ответит бот-админ (его нет, он \
                     выключен или станция не у команд этого проекта) — скажи об этом людям"
                .to_string(),
            Some(name) => format!("попроси бота-админа выдать доступ к папке: @{name}"),
        }
    }

    /// Станции своих команд с описаниями: обычный агент по ним выбирает, где
    /// работать и куда просить доступ. Они же — в системном промпте прогона.
    pub(super) async fn list_stations(&self) -> Result<String, BoxError> {
        let store = &self.runtime.chat_store;
        let list = self.our_stations().await?;
        if list.is_empty() && self.is_admin {
            return Ok(
                "Станций у команд этого проекта нет. Свободную выделит `add_station`, если об \
                 этом здесь попросит администратор aga."
                    .to_string(),
            );
        }
        if list.is_empty() {
            return Ok(
                "Станций у твоих команд нет. Команде их выделяет администратор aga — если без \
                 станции не обойтись, скажи об этом людям."
                    .to_string(),
            );
        }
        let mut lines = Vec::new();
        for ws in &list {
            if self.is_admin {
                lines.push(station_line(ws, None));
                continue;
            }
            let folders = store.station_folders(ws.id, self.caller.user_id).await?;
            lines.push(station_line(ws, Some(&folders)));
        }
        if !self.is_admin {
            lines.push(format!(
                "Нужна другая папка — {}.",
                self.whom_to_ask(&list).await
            ));
        }
        Ok(lines.join("\n"))
    }

    /// Папки станции получают только члены её команды: чужому агенту доступ всё
    /// равно не дал бы работать на ней.
    async fn only_team_member(
        &self,
        ws: &Workstation,
        user_id: i64,
        name: &str,
    ) -> Result<(), BoxError> {
        let platform = &self.runtime.platform;
        let team = match ws.team_id {
            Some(id) => platform.get_team(id).await?,
            None => None,
        };
        match team {
            Some(team) if team.members.contains(&user_id) => Ok(()),
            Some(team) => Err(format!(
                "@{name} не в команде «{}», которой выделена {}, — папки станции выдают только её \
                 членам",
                team.name,
                station_handle(ws.id)
            )
            .into()),
            None => Err(StationError::OtherTeam.into()),
        }
    }

    async fn grant_folder(&self, ws: &Workstation, args: &Value) -> Result<String, BoxError> {
        let agent = required(args, "agent", "@имя")?.trim_start_matches('@');
        let folder = required(args, "folder", "")?;
        let name = station_handle(ws.id);
        let refuse = |e: StationError| format!("{name}: {e}");
        if ws.state != "ready" {
            return Err(refuse(StationError::NotReady(ws.state.clone())).into());
        }
        let user_id = self.user(agent).await?;
        self.only_team_member(ws, user_id, agent).await?;
        let folder =
            scope::station_folder(folder).map_err(|e| refuse(StationError::BadFolder(e)))?;
        self.open_folder(ws, user_id, &folder).await?;
        Ok(format!(
            "Агенту @{agent} выдан доступ к папке {folder} станции {name} (со всеми дочерними). \
             Сам он об этом не узнает — напиши в ответе @{agent}, что доступ есть."
        ))
    }

    /// Открыть агенту папку: сначала права на самой станции, потом запись — иначе в
    /// списке была бы папка, в которой агент не работает.
    pub(super) async fn open_folder(
        &self,
        ws: &Workstation,
        user_id: i64,
        folder: &str,
    ) -> Result<(), BoxError> {
        let name = station_handle(ws.id);
        let grant = scope::grant_folder_command(user_id, folder);
        let failed = format!("{name}: доступ не выдан");
        self.runtime.station_root(ws, &grant, &failed).await?;
        let store = &self.runtime.chat_store;
        let granted = store.grant_folder(ws.id, user_id, folder).await;
        granted.map_err(|e| format!("{name}: {e}"))?;
        Ok(())
    }

    /// Отозвать папку: сначала запись — новых команд уже не будет, — потом
    /// права на самой станции.
    async fn revoke_folder(&self, ws: &Workstation, args: &Value) -> Result<String, BoxError> {
        let agent = required(args, "agent", "@имя")?.trim_start_matches('@');
        let folder = required(args, "folder", "")?;
        let name = station_handle(ws.id);
        let refuse = |e: StationError| format!("{name}: {e}");
        let user_id = self.user(agent).await?;
        let folder =
            scope::station_folder(folder).map_err(|e| refuse(StationError::BadFolder(e)))?;
        let store = &self.runtime.chat_store;
        if !store
            .revoke_folder(ws.id, user_id, &folder)
            .await
            .map_err(refuse)?
        {
            return Err(format!("доступ к этой папке у @{agent} не выдан").into());
        }
        let left = store.station_folders(ws.id, user_id).await?;
        if let Some(outer) = left.iter().find(|f| scope::inside(&folder, f)) {
            return Ok(format!(
                "Доступ @{agent} к папке {folder} станции {name} отозван, но она лежит в {outer} — \
                 к ней доступ остался."
            ));
        }
        self.runtime
            .station_root(
                ws,
                &scope::revoke_folder_command(user_id, &folder),
                &format!("{name}: доступ отозван, но права на самой станции не сняты"),
            )
            .await?;
        Ok(format!(
            "Доступ @{agent} к папке {folder} станции {name} отозван, его процессы на станции \
             остановлены."
        ))
    }

    async fn describe(&self, ws: &Workstation, args: &Value) -> Result<String, BoxError> {
        let text = required(args, "description", "")?;
        let name = station_handle(ws.id);
        self.runtime
            .chat_store
            .describe_workstation(ws.id, text)
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        Ok(format!("Описание станции {name} записано."))
    }

    /// Передать на станцию переменную или секрет проекта чата. Значение
    /// секрета не возвращается модели и не пишется в трассу — только имя.
    async fn apply_var(
        &self,
        ws: &Workstation,
        var: &str,
        secret: bool,
    ) -> Result<String, BoxError> {
        let project = self.chat_project().await?.id;
        let platform = &self.runtime.platform;
        let value = match (platform.project_var_value(project, var).await?, secret) {
            (Some((value, is_secret)), _) if is_secret == secret => Ok(value),
            (Some(_), false) => Err(format!(
                "{var} — секрет; передавай его apply_station_secret"
            )),
            (Some(_), true) => Err(format!("{var} — переменная, а не секрет")),
            (None, false) => Err(format!("у проекта нет переменной {var}")),
            (None, true) => Err(format!("у проекта нет секрета {var}")),
        }?;
        let name = station_handle(ws.id);
        let store = &self.runtime.chat_store;
        let replaced = store
            .set_station_env(ws.id, project, var, &value, secret, self.caller.user_id)
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        let env = store.station_env(ws.id).await?;
        self.write_env(ws, &env).await?;
        let note = self
            .replaced_note(replaced.map(|p| (var, p)).as_slice())
            .await;
        Ok(if secret {
            format!("Секрет {var} передан на станцию {name}.{note}")
        } else {
            format!("Переменная {var} передана на станцию {name}.{note}")
        })
    }

    async fn restart_tool(&self, ws: &Workstation) -> Result<String, BoxError> {
        let name = station_handle(ws.id);
        let store = &self.runtime.chat_store;
        let (deleted, note) = self.refresh_env(ws.id).await?;
        let mut env = store.station_env(ws.id).await?;
        env.retain(|(var, _)| !deleted.contains(var));
        self.runtime.restart_station(ws, &env).await?;
        // Только после перезапуска: до него удалённый секрет ещё на станции и
        // в выводе команд должен закрываться `***`.
        for var in &deleted {
            store
                .remove_station_env(ws.id, var)
                .await
                .map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(format!(
            "Станция {name} перезапущена: процессы остановлены, файлы и папки на месте.{note}"
        ))
    }

    async fn station_place(&self, handle: &str) -> Result<Placement, BoxError> {
        let ws = self.station(handle).await?;
        let name = station_handle(ws.id);
        let store = &self.runtime.chat_store;
        let access = if !self.is_admin {
            store.station_access(ws.id, self.caller.user_id).await
        } else if ws.state == "ready" {
            Ok(StationAccess::Admin)
        } else {
            Err(StationError::NotReady(ws.state.clone()))
        };
        match access {
            Ok(access) => self.placement_for(&ws, access).await,
            Err(e @ StationError::NotYours) => {
                let ask = self.whom_to_ask(std::slice::from_ref(&ws)).await;
                Err(format!("{name}: {e} — {ask}").into())
            }
            Err(e) => Err(format!("{name}: {e}").into()),
        }
    }

    async fn stdio_place(&self) -> Result<Placement, BoxError> {
        if self.is_admin {
            return Err("в чате проекта MCP-серверов у бота-админа нет".into());
        }
        let store = &self.runtime.chat_store;
        let stations = self.our_stations().await?;
        for ws in stations.iter().filter(|ws| ws.state == "ready") {
            let user_id = self.caller.user_id;
            let folders = store.station_folders(ws.id, user_id).await;
            let folders = folders.unwrap_or_default();
            if !folders.is_empty() {
                let access = StationAccess::Folders { user_id, folders };
                return self.placement_for(ws, access).await;
            }
        }
        let ask = self.whom_to_ask(&stations).await;
        Err(format!("stdio MCP-серверу нужна станция с доступной папкой — {ask}").into())
    }
}

/// Отказ уходит модели текстом — здесь ошибки и становятся им.
impl Stations for RuntimeStations {
    fn place(&self, station: String) -> BoxFuture<Result<Placement, String>> {
        let this = self.clone();
        Box::pin(async move {
            let place = this.station_place(&station).await;
            place.map_err(|e| e.to_string())
        })
    }

    fn mcp_place(&self) -> BoxFuture<Result<Placement, String>> {
        let this = self.clone();
        Box::pin(async move { this.stdio_place().await.map_err(|e| e.to_string()) })
    }

    /// Бот-админ даёт ресурсы, остальные ведут работу: планы — у них, а о внешнем
    /// репозитории знает только он. Расписание есть у всех: каждый делает по нему своё.
    fn tools(&self) -> Vec<Value> {
        if self.is_admin {
            let mut specs = admin_tool_specs();
            specs.extend(external_tool_specs());
            specs.extend(project_tool_specs());
            specs.extend(schedule_tool_specs());
            return specs;
        }
        let mut specs = agent_tool_specs();
        specs.extend(plan_tool_specs());
        specs.extend(schedule_tool_specs());
        specs
    }

    fn call(&self, tool: String, args: Value) -> BoxFuture<Reply> {
        let this = self.clone();
        Box::pin(async move {
            let done = this.run_tool(&tool, &args).await;
            done.unwrap_or_else(|e| Reply::Text(format!("Отказ: {e}")))
        })
    }
}
