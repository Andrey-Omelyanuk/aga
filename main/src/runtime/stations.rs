//! Станции агента: место его команд и инструменты станций.
//!
//! # Станции: агенты-админы и папки доступа
//!
//! Держателя и гостей больше нет — станция не привязана к проекту, чату и
//! пользователю. `workstation_folders` (станция, пользователь, папка) — доступ
//! обычного агента к папке станции и всем её дочерним
//! (`ChatStore::station_folders`, `StationAccess::Folders`); агент-админ имеет
//! `StationAccess::Admin` на любой `ready` станции. Инструменты (нативный
//! режим): `stations` (все станции: `ws-<id>`, имя, состояние, описание;
//! обычному — его папки или что доступа нет и у кого его просить; тот же список
//! — в системном промпте прогона, `runtime/job.rs`),
//! `grant_station_folder`/`revoke_station_folder` (только `is_admin`:
//! выдать/отозвать папку пользователю — и права на самой станции, и запись;
//! папка — абсолютный путь в любом месте станции, без `..` и ссылок),
//! `describe_station` (админ; не длиннее `MAX_STATION_DESCRIPTION`),
//! `apply_station_variable`/`apply_station_secret` (админ: записать значение в
//! `/etc/aga/env` и `workstation_env`; секрет — только по имени, значение
//! модели не возвращается), `restart_station` (админ: обновить окружение из
//! текущих переменных/секретов проекта, убрать удалённые из него и
//! перезапустить; затёрли значение другого проекта — предупреждает), публикация
//! приложений (админ, `runtime/apps.rs`), внешний репозиторий проекта (админ,
//! `runtime/external.rs`). `shell`
//! требует `station` и работает только при `station_access` (станция `ready`):
//! админ — root, cwd `/work` (`scope::admin_command`); обычный агент — только в
//! выданных папках от своего пользователя станции без root/sudo
//! (`scope::folders_sandbox_command`). Без выданного доступа — отказ, где
//! назван агент-админ, который ответит в этом чате (`access::agent_answers`),
//! или сказано, что просить некого. Текст отказа уходит агенту результатом
//! инструмента. Станционных мьютексов нет: админ и обычные
//! агенты работают одновременно. Docker станции (DinD) общий. Текстовый режим:
//! блок ```` ```sh ws-3 ```` — команда на станции ws-3, управлять станциями
//! нельзя. Шаг в чате — `ws-3$ <команда>`, станция — и в аргументах вызова
//! (контекст восстанавливает блок со станцией).

use std::sync::Arc;

use serde_json::Value;

use super::AgentRuntime;
use crate::access::agent_answers;
use crate::chat::{ChatStore, StationError, Workstation};
use crate::cluster::Cluster;
use crate::platform::{Actor, PlatformStore, ProjectAction};
use crate::scope::CoreAccess;
use crate::workstation::{executor_for_workstation, BoxFuture, Placement, Stations, STATION_TOOLS};

impl AgentRuntime {
    pub(super) fn stations_for(
        &self,
        user_id: i64,
        chat_id: i64,
        is_admin: bool,
    ) -> RuntimeStations {
        RuntimeStations {
            chat_store: self.chat_store.clone(),
            platform: self.platform.clone(),
            cluster: self.cluster.clone(),
            core_url: self.station_core_url.clone(),
            user_id,
            chat_id,
            is_admin,
            apps_zone: self.apps_zone.clone(),
            git: self.git.clone(),
        }
    }
}

/// Станции агента от имени обслуживаемого пользователя: папки доступа —
/// в модели чата, команды — `kubectl exec` в под станции.
#[derive(Clone)]
pub(super) struct RuntimeStations {
    pub(super) chat_store: ChatStore,
    /// Проекты: их переменные и секреты — окружение станции, публикации.
    pub(super) platform: PlatformStore,
    pub(super) cluster: Cluster,
    /// Адрес ядра, как его видят станции (`AGA_STATION_CORE_URL`): с ним
    /// команды агента получают доступ к git проектов в ядре.
    core_url: Option<String>,
    /// Пользователь, которого обслуживает агент: от его имени выдаются и
    /// отзываются папки станции.
    pub(super) user_id: i64,
    /// Чат, где агент работает: по нему — проект для переменных и секретов.
    chat_id: i64,
    /// Агент-админ: root на любой станции и управление доступом к папкам.
    pub(super) is_admin: bool,
    /// Зона публикаций: из неё ссылки на опубликованные приложения.
    pub(super) apps_zone: crate::apps::Zone,
    /// Репозитории проектов в ядре: обмен ветками с внешним.
    pub(super) git: crate::git_host::GitHost,
}

/// Строковый аргумент инструмента (обрезанный, непустой).
pub(super) fn str_arg<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    args.get(name)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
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
    pub(super) fn admin_only(&self) -> Result<(), String> {
        if self.is_admin {
            Ok(())
        } else {
            Err("это может делать только агент-админ".to_string())
        }
    }

    /// Служебная команда на станции от root. `failed` — что не вышло: с этого
    /// начинается причина для агента.
    async fn root(&self, ws_id: i64, command: &str, failed: &str) -> Result<(), String> {
        let executor = executor_for_workstation(Some(ws_id), &self.cluster);
        let out = crate::agent::run_as(&executor, command, crate::agent::RunAs::Root)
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
        Err(format!("{failed}: {}", reason.trim()))
    }

    /// Записать окружение станции на сам под (без перезапуска).
    async fn write_env(&self, ws_id: i64, env: &[(String, String)]) -> Result<(), String> {
        self.root(
            ws_id,
            &crate::scope::station_env_command(env),
            "окружение станции не записано",
        )
        .await
    }

    /// Перезапустить станцию с её окружением: процессы останавливаются,
    /// Docker станции поднимается заново, файлы и папки остаются. Ждёт конца
    /// перезапуска (до 90 с).
    async fn restart(&self, ws_id: i64, env: &[(String, String)]) -> Result<(), String> {
        self.root(
            ws_id,
            &crate::scope::station_restart_command(env),
            "перезапуск не запустился",
        )
        .await?;
        let executor = executor_for_workstation(Some(ws_id), &self.cluster);
        let done = format!("test -f {}", crate::scope::RESTART_DONE);
        for _ in 0..90 {
            let ready = crate::agent::run_as(&executor, &done, crate::agent::RunAs::Root)
                .await
                .is_ok_and(|o| o.status.success());
            if ready {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        Err("станция не поднялась после перезапуска за 90 с".into())
    }

    /// Доступ команды к ресурсам ядра от имени пользователя агента: токен на
    /// время команды (не дольше предела команды с запасом) и его отзыв, когда
    /// место команды отброшено. Адрес ядра для станций не задан — доступа нет.
    async fn core_access(
        &self,
    ) -> Result<(Option<CoreAccess>, Option<Arc<crate::workstation::OnDrop>>), String> {
        let Some(url) = self.core_url.clone() else {
            return Ok((None, None));
        };
        let ttl = crate::agent::command_timeout() + std::time::Duration::from_secs(60);
        let token = self
            .chat_store
            .issue_station_token(self.user_id, Some(self.chat_id), ttl)
            .await
            .map_err(|e| format!("доступ команды к ядру не выдан: {e}"))?;
        let store = self.chat_store.clone();
        let revoked = token.clone();
        let revoke = crate::workstation::OnDrop::new(move || {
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

    /// Станция по имени из вызова или отказ текстом.
    pub(super) async fn station(&self, handle: &str) -> Result<Workstation, String> {
        match self.chat_store.find_workstation(handle).await {
            Ok(Some(ws)) => Ok(ws),
            Ok(None) => Err(format!(
                "станция `{handle}` не найдена (список — инструмент stations)"
            )),
            Err(e) => Err(format!("станция `{handle}`: {e}")),
        }
    }

    /// Участник по имени (`@имя` или `имя`).
    async fn user(&self, name: &str) -> Result<i64, String> {
        let name = name.trim_start_matches('@');
        match self.chat_store.find_user_by_name(name).await {
            Ok(Some(user)) => Ok(user.id),
            Ok(None) => Err(StationError::UnknownUser(name.to_string()).to_string()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Записать в окружение станции свежие переменные и секреты проекта чата
    /// (на сам под их кладёт перезапуск). Возвращает переменные, которых в
    /// проекте больше нет, и пометку о затёртых значениях других проектов.
    /// Чат без проекта — окружение не меняется.
    async fn refresh_env(&self, ws_id: i64) -> Result<(Vec<String>, String), String> {
        let store = &self.chat_store;
        let Some(project) = store
            .project_id_for_chat(self.chat_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok((Vec::new(), String::new()));
        };
        let vars = self
            .platform
            .project_vars_for(project, true)
            .await
            .map_err(|e| e.to_string())?;
        let mut replaced = Vec::new();
        for v in &vars {
            let value = v.value.as_deref().unwrap_or_default();
            let other = store
                .set_station_env(ws_id, project, &v.name, value, v.is_secret, self.user_id)
                .await
                .map_err(|e| e.to_string())?;
            replaced.extend(other.map(|p| (v.name.as_str(), p)));
        }
        let deleted = store
            .stations_env()
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|s| s.workstation_id == ws_id && s.project_id == project)
            .filter(|s| !vars.iter().any(|v| v.name == s.name))
            .map(|s| s.name)
            .collect();
        Ok((deleted, self.replaced_note(&replaced).await))
    }

    /// Пометка для агента-админа: под этими именами на станции действовали
    /// значения других проектов, теперь — проекта чата. Окружение станции одно.
    async fn replaced_note(&self, replaced: &[(&str, i64)]) -> String {
        let mut note = String::new();
        for (var, project) in replaced {
            let project = match self.platform.get_project(*project).await {
                Ok(Some(p)) => p.name,
                _ => format!("#{project}"),
            };
            note.push_str(&format!(
                "\nВнимание: {var} на станции была от проекта «{project}» с другим значением — \
                 теперь действует значение проекта этого чата."
            ));
        }
        note
    }

    /// Проект текущего чата; `why` — почему без него нельзя (для отказа).
    pub(super) async fn chat_project(&self, why: &str) -> Result<i64, String> {
        match self.chat_store.project_id_for_chat(self.chat_id).await {
            Ok(Some(project)) => Ok(project),
            Ok(None) => Err(format!("у чата нет проекта — {why}")),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Правка проекта — в его историю, от имени пользователя агента. Сбой
    /// записи сделанного не отменяет.
    pub(super) async fn log_project(&self, project: i64, action: ProjectAction, detail: &str) {
        let name = match self.chat_store.get_user(self.user_id).await {
            Ok(Some(user)) => user.name,
            _ => format!("#{}", self.user_id),
        };
        let actor = Actor {
            id: self.user_id,
            name: &name,
        };
        if let Err(e) = self
            .platform
            .log_project(project, action, detail, actor)
            .await
        {
            tracing::warn!("история проекта {project}: {e}");
        }
    }

    async fn placement_for(
        &self,
        ws: &Workstation,
        access: crate::chat::StationAccess,
    ) -> Result<Placement, String> {
        let (core, revoke) = self.core_access().await?;
        let secrets = self
            .chat_store
            .station_secret_values(ws.id)
            .await
            .unwrap_or_default();
        Ok(Placement {
            executor: executor_for_workstation(Some(ws.id), &self.cluster),
            access,
            core,
            revoke,
            secrets,
        })
    }

    pub(super) async fn run_tool(&self, tool: &str, args: &Value) -> Result<String, String> {
        if tool == "stations" {
            return self.list_stations().await;
        }
        if let Some(result) = self.app_tool(tool, args).await {
            return result;
        }
        if let Some(result) = self.external_tool(tool, args).await {
            return result;
        }
        let ws = self
            .station(required(args, "station", "ws-<номер>")?)
            .await?;
        if !STATION_TOOLS.contains(&tool) {
            return Err(format!("неизвестный инструмент станций `{tool}`"));
        }
        // Всё, кроме списка станций, — только агент-админ.
        self.admin_only()?;
        match tool {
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
            other => Err(format!("неизвестный инструмент станций `{other}`")),
        }
    }

    /// Агенты-админы, которые ответят обычному агенту в этом чате (`@имя`):
    /// остальных просить без толку — они промолчат.
    async fn answering_admins(&self) -> Vec<String> {
        let mut names = Vec::new();
        for agent in self.platform.list_admin_agents().await.unwrap_or_default() {
            if agent.user_id == self.user_id
                || !agent_answers(
                    &self.chat_store,
                    &self.platform,
                    self.chat_id,
                    &agent,
                    self.user_id,
                )
                .await
            {
                continue;
            }
            if let Ok(Some(user)) = self.chat_store.get_user(agent.user_id).await {
                names.push(format!("@{}", user.name));
            }
        }
        names
    }

    /// У кого просить доступ — или что в этом чате просить некого.
    async fn whom_to_ask(&self) -> String {
        match self.answering_admins().await.as_slice() {
            [] => "попросить доступ некого: в этом чате не ответит ни один агент-админ \
                   (нет их, выключены, не в команде проекта или не в одной команде с тобой) — скажи об этом людям"
                .to_string(),
            names => format!(
                "попроси агента-админа выдать доступ к папке: {}",
                names.join(", ")
            ),
        }
    }

    /// Все станции с описаниями: обычный агент по ним выбирает, где работать и
    /// куда просить доступ. Они же — в системном промпте прогона.
    pub(super) async fn list_stations(&self) -> Result<String, String> {
        let list = self
            .chat_store
            .list_workstations()
            .await
            .map_err(|e| e.to_string())?;
        if list.is_empty() {
            return Ok("Станций нет.".to_string());
        }
        let mut lines = Vec::new();
        for ws in &list {
            if self.is_admin {
                lines.push(station_line(ws, None));
                continue;
            }
            let folders = self
                .chat_store
                .station_folders(ws.id, self.user_id)
                .await
                .map_err(|e| e.to_string())?;
            lines.push(station_line(ws, Some(&folders)));
        }
        if !self.is_admin {
            lines.push(format!(
                "Нужна другая папка — {}.",
                self.whom_to_ask().await
            ));
        }
        Ok(lines.join("\n"))
    }

    /// Выдать папку: сначала права на самой станции, потом запись — иначе в
    /// списке была бы папка, в которой агент не работает.
    async fn grant_folder(&self, ws: &Workstation, args: &Value) -> Result<String, String> {
        let agent = required(args, "agent", "@имя")?.trim_start_matches('@');
        let folder = required(args, "folder", "")?;
        let name = station_handle(ws.id);
        let refuse = |e: StationError| format!("{name}: {e}");
        if ws.state != "ready" {
            return Err(refuse(StationError::NotReady(ws.state.clone())));
        }
        let user_id = self.user(agent).await?;
        let folder =
            crate::scope::station_folder(folder).map_err(|e| refuse(StationError::BadFolder(e)))?;
        self.root(
            ws.id,
            &crate::scope::grant_folder_command(user_id, &folder),
            &format!("{name}: доступ не выдан"),
        )
        .await?;
        self.chat_store
            .grant_folder(ws.id, user_id, &folder)
            .await
            .map_err(refuse)?;
        Ok(format!(
            "Агенту @{agent} выдан доступ к папке {folder} станции {name} (со всеми дочерними). \
             Сам он об этом не узнает — напиши в ответе @{agent}, что доступ есть."
        ))
    }

    /// Отозвать папку: сначала запись — новых команд уже не будет, — потом
    /// права на самой станции.
    async fn revoke_folder(&self, ws: &Workstation, args: &Value) -> Result<String, String> {
        let agent = required(args, "agent", "@имя")?.trim_start_matches('@');
        let folder = required(args, "folder", "")?;
        let name = station_handle(ws.id);
        let refuse = |e: StationError| format!("{name}: {e}");
        let user_id = self.user(agent).await?;
        let folder =
            crate::scope::station_folder(folder).map_err(|e| refuse(StationError::BadFolder(e)))?;
        let store = &self.chat_store;
        if !store
            .revoke_folder(ws.id, user_id, &folder)
            .await
            .map_err(refuse)?
        {
            return Err(format!("доступ к этой папке у @{agent} не выдан"));
        }
        let left = store
            .station_folders(ws.id, user_id)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(outer) = left.iter().find(|f| crate::scope::inside(&folder, f)) {
            return Ok(format!(
                "Доступ @{agent} к папке {folder} станции {name} отозван, но она лежит в {outer} — \
                 к ней доступ остался."
            ));
        }
        self.root(
            ws.id,
            &crate::scope::revoke_folder_command(user_id, &folder),
            &format!("{name}: доступ отозван, но права на самой станции не сняты"),
        )
        .await?;
        Ok(format!(
            "Доступ @{agent} к папке {folder} станции {name} отозван, его процессы на станции \
             остановлены."
        ))
    }

    async fn describe(&self, ws: &Workstation, args: &Value) -> Result<String, String> {
        let text = required(args, "description", "")?;
        let name = station_handle(ws.id);
        self.chat_store
            .describe_workstation(ws.id, text)
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        Ok(format!("Описание станции {name} записано."))
    }

    /// Передать на станцию переменную или секрет проекта чата. Значение
    /// секрета не возвращается модели и не пишется в трассу — только имя.
    async fn apply_var(&self, ws: &Workstation, var: &str, secret: bool) -> Result<String, String> {
        let project = self
            .chat_project("переменных и секретов проекта нет")
            .await?;
        let found = self
            .platform
            .project_var_value(project, var)
            .await
            .map_err(|e| e.to_string())?;
        let value = match (found, secret) {
            (Some((value, is_secret)), _) if is_secret == secret => value,
            (Some(_), false) => {
                return Err(format!(
                    "{var} — секрет; передавай его apply_station_secret"
                ))
            }
            (Some(_), true) => return Err(format!("{var} — переменная, а не секрет")),
            (None, false) => return Err(format!("у проекта нет переменной {var}")),
            (None, true) => return Err(format!("у проекта нет секрета {var}")),
        };
        let name = station_handle(ws.id);
        let store = &self.chat_store;
        let replaced = store
            .set_station_env(ws.id, project, var, &value, secret, self.user_id)
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        let env = store.station_env(ws.id).await.map_err(|e| e.to_string())?;
        self.write_env(ws.id, &env).await?;
        let note = self
            .replaced_note(replaced.map(|p| (var, p)).as_slice())
            .await;
        Ok(if secret {
            format!("Секрет {var} передан на станцию {name}.{note}")
        } else {
            format!("Переменная {var} передана на станцию {name}.{note}")
        })
    }

    async fn restart_tool(&self, ws: &Workstation) -> Result<String, String> {
        let name = station_handle(ws.id);
        let store = &self.chat_store;
        let (deleted, note) = self.refresh_env(ws.id).await?;
        let mut env = store.station_env(ws.id).await.map_err(|e| e.to_string())?;
        env.retain(|(var, _)| !deleted.contains(var));
        self.restart(ws.id, &env).await?;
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
}

impl Stations for RuntimeStations {
    fn place(&self, station: String) -> BoxFuture<Result<Placement, String>> {
        let this = self.clone();
        Box::pin(async move {
            let ws = this.station(&station).await?;
            let name = station_handle(ws.id);
            let access = if this.is_admin {
                if ws.state != "ready" {
                    return Err(format!(
                        "{name}: {}",
                        StationError::NotReady(ws.state.clone())
                    ));
                }
                crate::chat::StationAccess::Admin
            } else {
                match this.chat_store.station_access(ws.id, this.user_id).await {
                    Ok(access) => access,
                    Err(e @ StationError::NotYours) => {
                        return Err(format!("{name}: {e} — {}", this.whom_to_ask().await))
                    }
                    Err(e) => return Err(format!("{name}: {e}")),
                }
            };
            this.placement_for(&ws, access).await
        })
    }

    fn mcp_place(&self) -> BoxFuture<Result<Placement, String>> {
        let this = self.clone();
        Box::pin(async move {
            let list = this
                .chat_store
                .list_workstations()
                .await
                .map_err(|e| e.to_string())?;
            for ws in list.into_iter().filter(|ws| ws.state == "ready") {
                let access = if this.is_admin {
                    Some(crate::chat::StationAccess::Admin)
                } else {
                    let folders = this
                        .chat_store
                        .station_folders(ws.id, this.user_id)
                        .await
                        .unwrap_or_default();
                    (!folders.is_empty()).then_some(crate::chat::StationAccess::Folders {
                        user_id: this.user_id,
                        folders,
                    })
                };
                if let Some(access) = access {
                    return this.placement_for(&ws, access).await;
                }
            }
            if this.is_admin {
                return Err("stdio MCP-серверу нужна готовая станция, а их нет".to_string());
            }
            Err(format!(
                "stdio MCP-серверу нужна станция с доступной папкой — {}",
                this.whom_to_ask().await
            ))
        })
    }

    fn is_admin(&self) -> bool {
        self.is_admin
    }

    fn call(&self, tool: String, args: Value) -> BoxFuture<String> {
        let this = self.clone();
        Box::pin(async move {
            match this.run_tool(&tool, &args).await {
                Ok(text) => text,
                Err(e) => format!("Отказ: {e}"),
            }
        })
    }
}
