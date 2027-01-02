//! Ресурсы проекта, которые бот-админ даёт в его чате: сам проект на станции и
//! свободная станция.
//!
//! # Установка проекта — действие ядра, а не команды модели
//!
//! `install_project` ставит проект чата из git ядра в папку проекта станции и сразу
//! открывает её ботам команды станции. Руками бот-админ этого не сделает: код проекта
//! ему только на чтение (`scope::admin_command`). Проект на станции один: стоит другой
//! или лежит чужой код — отказ с причиной. Так боты одного проекта не окажутся в коде
//! другого: им достаточно попросить «поставь проект», а какой именно — решает чат.
//! Повторный вызов ничего не обновляет, только заново выдаёт доступ: новый бот команды
//! получает его так же. Обновляют код сами боты (`git pull`).
//!
//! # Свободная станция — по слову админа
//!
//! `add_station` выделяет команде проекта ничью станцию, если об этом попросил
//! суперпользователь, — сам или через бота (`ChatStore::request_of`). Станций мало, и
//! участники одного проекта не должны разобрать их у других. Забрать станцию у другой
//! команды отсюда нельзя: с неё снимаются доступы, окружение и публикации — это делают
//! в чате настроек (`settings_chat.rs`).

use serde_json::Value;

use super::stations::{station_handle, RuntimeStations};
use crate::agent::{execute_via_executor, BoxError};
use crate::chat::{StationError, Workstation, USER_BOT};
use crate::platform::{Project, Team};
use crate::project_files::PROJECT_ROOT;
use crate::scope::{self, OnStation};
use crate::workstation::{executor_for_pod, str_arg};

impl RuntimeStations {
    /// Поставить проект чата на станцию и открыть его ботам её команды.
    pub(super) async fn install_project(&self, ws: &Workstation) -> Result<String, BoxError> {
        let name = station_handle(ws.id);
        if ws.state != "ready" {
            return Err(format!("{name}: {}", StationError::NotReady(ws.state.clone())).into());
        }
        let project = self.chat_project().await?;
        if !project.has_git {
            let reason = "git в ядре нет, ставить нечего; заводит его администратор aga";
            return Err(format!("у проекта «{}» {reason}", project.name).into());
        }
        let done = if self.installed(ws, &project).await? {
            "уже стоит"
        } else {
            self.clone_to(ws, &project).await?;
            "поставлен"
        };
        let bots = self.open_to_bots(ws).await?;
        let bots = match bots.as_slice() {
            [] => "Ботов в её команде нет — доступ к папке никому не выдан.".to_string(),
            bots => format!("Папка открыта ботам её команды: {}.", bots.join(", ")),
        };
        Ok(format!(
            "Проект «{}» {done} на {name} в {PROJECT_ROOT}. {bots} Обнови описание станции и \
             напиши тому, кто просил.",
            project.name
        ))
    }

    /// Стоит ли проект на станции; место занято другим кодом — отказ с причиной.
    async fn installed(&self, ws: &Workstation, project: &Project) -> Result<bool, BoxError> {
        let name = station_handle(ws.id);
        let executor = executor_for_pod(&ws.pod, &self.runtime.cluster);
        let answer = execute_via_executor(&executor, scope::PROJECT_CHECK).await;
        let answer = answer.map_err(|e| format!("{name}: что в {PROJECT_ROOT}, не узнать: {e}"))?;
        let other = match scope::on_station(&answer) {
            OnStation::Nothing => return Ok(false),
            OnStation::Project(id) if id == project.id => return Ok(true),
            OnStation::Project(id) => {
                let other = self.runtime.project_name(id).await;
                format!("стоит другой проект — «{other}»")
            }
            OnStation::Foreign => "лежит код не из git этого проекта".to_string(),
        };
        Err(format!(
            "{name}: в {PROJECT_ROOT} {other}, а проект на станции один. Нужна другая станция: \
             свободную выделит `add_station` по просьбе администратора aga. Если прежний код \
             больше не нужен, его уберёт бот команды, которой выделена станция."
        )
        .into())
    }

    async fn clone_to(&self, ws: &Workstation, project: &Project) -> Result<(), BoxError> {
        let access = self
            .runtime
            .core_access(self.caller.user_id, self.caller.chat_id);
        // Доступ живёт, пока идёт клон: его отзывает `_revoke`.
        let (core, _revoke) = access.await?;
        let core = core.ok_or("адрес ядра aga для станций не задан (AGA_STATION_CORE_URL)")?;
        let install = scope::install_project_command(&core, project.id);
        let failed = format!("{}: проект не поставлен", station_handle(ws.id));
        self.runtime.station_root(ws, &install, &failed).await
    }

    /// Открыть папку проекта всем ботам команды станции; возвращает их `@имена`.
    async fn open_to_bots(&self, ws: &Workstation) -> Result<Vec<String>, BoxError> {
        let (store, platform) = (&self.runtime.chat_store, &self.runtime.platform);
        let team = match ws.team_id {
            Some(id) => platform.get_team(id).await?,
            None => None,
        };
        let mut bots = Vec::new();
        for id in team.map(|t| t.members).unwrap_or_default() {
            let user = store.get_user(id).await?;
            let Some(bot) = user.filter(|u| u.kind == USER_BOT && u.active) else {
                continue;
            };
            self.open_folder(ws, bot.id, PROJECT_ROOT).await?;
            bots.push(format!("@{}", bot.name));
        }
        Ok(bots)
    }

    /// Выделить команде проекта свободную станцию.
    pub(super) async fn give_free_station(&self, args: &Value) -> Result<String, BoxError> {
        let store = &self.runtime.chat_store;
        let request = store.request_of(self.caller.trigger_id).await?;
        let request = request.ok_or("не видно, кто из людей об этом попросил")?;
        if !store.is_super_user(request.author_id).await? {
            let asker = store.user_name(request.author_id).await?;
            return Err(format!(
                "станцию команде выделяют только по просьбе администратора aga, а попросил \
                 @{asker}: пусть об этом напишет здесь администратор"
            )
            .into());
        }
        let team = self.team_for_station(args).await?;
        let ws = match str_arg(args, "station") {
            Some(handle) => self.runtime.find_station(handle).await?,
            None => self.free_station().await?,
        };
        let name = station_handle(ws.id);
        if ws.team_id == Some(team.id) {
            return Ok(format!("{name} уже выделена команде «{}».", team.name));
        }
        // Ничью станцию могли в эту же минуту выделить в чате другого проекта.
        if ws.team_id.is_some() || !store.take_free_station(ws.id, team.id).await? {
            return Err(format!(
                "{name} занята другой командой. Отсюда её не передать: это делают в чате \
                 настроек, по просьбе администратора aga"
            )
            .into());
        }
        Ok(format!(
            "{name} выделена команде «{}». Проект на неё ставит `install_project`.",
            team.name
        ))
    }

    /// Команда проекта, которой выделяют станцию: у проекта их может быть несколько.
    async fn team_for_station(&self, args: &Value) -> Result<Team, BoxError> {
        let project = self.chat_project().await?;
        let mut teams = self.runtime.platform.list_teams().await?;
        teams.retain(|t| project.team_ids.contains(&t.id));
        let names = super::settings::team_names(&teams);
        match str_arg(args, "team") {
            Some(name) => teams
                .into_iter()
                .find(|t| t.name == name)
                .ok_or_else(|| format!("у проекта нет команды «{name}»; есть: {names}").into()),
            None if teams.len() == 1 => Ok(teams.remove(0)),
            None => Err(format!("у проекта несколько команд, назови одну (team): {names}").into()),
        }
    }

    async fn free_station(&self) -> Result<Workstation, BoxError> {
        let all = self.runtime.chat_store.list_workstations().await?;
        all.into_iter()
            .find(|ws| ws.team_id.is_none() && ws.state == "ready")
            .ok_or_else(|| {
                "свободных станций нет: новую поднимает владелец кластера командами стенда".into()
            })
    }
}
