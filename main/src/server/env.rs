//! Переменные окружения и секреты проекта.
//!
//! Переменные задают члены команды проекта (и их агенты — со станции CLI
//! `aga env set`), видят все. Секреты задаёт только админ — на странице проекта или
//! ответом бота-админу в защищённое поле; значение секрета видит админ, остальным —
//! только имя; модели бота-админа значение секрета не показывается. На станции
//! переменные и секреты передаёт бот-админ по просьбе (инструментом); при их
//! изменении он получает уведомление и перезапускает станции с новыми значениями —
//! кроме правки, которую сделал сам в чате этого проекта. Удалить переменную
//! или секрет может тот же, кто их задаёт; со станции значение уходит при её
//! перезапуске.
//!
//! # Переменные и секреты проекта
//!
//! `project_env` (проект, имя, значение, `is_secret`) — одно пространство имён
//! (`[A-Za-z_][A-Za-z0-9_]*`, не `AGA_*`/`GIT_CONFIG_*`; переменная не затирает
//! секрет и наоборот — 409). `GET /projects/:id/env` — любой участник; значения
//! секретов видит только глобальный админ (остальным `value: null`).
//! `PUT/DELETE .../env/:name` — активный член команды (или админ); `PUT/DELETE
//! .../secrets/:name` — только админ. Со станции — `GET/PUT/DELETE
//! /station/env[/:name]` по доступу команды (проект — чат агента; секреты
//! строкой `ИМЯ=***`, менять секрет нельзя). Ответ на правку — `{notice}`:
//! `sent`, `no_chat` (нет чата, куда автор правки может писать), `no_agent` (бот-админ
//! не назначен, выключен или не ответит) или `by_admin_bot` (правил он сам).
//! `workstation_env.project_id` — чьё значение на станции; `GET
//! /projects/:id/env-stations` — состояние переменных по станциям без значений
//! (`current`/`stale`/`missing`/`deleted`/`other_project`).
//! После изменения — `env::notify_admin_bot`: сообщение с `@бот-админ` от того, кто
//! изменил (`origin` — user/agent), в чат проекта, куда он может писать
//! (`access::notice_chat`: сначала — из его списка); значения секретов в
//! сообщение не попадают. Перезапуск (`RuntimeStations::restart`, инструмент
//! `restart_station` — бот-админ): `scope::station_restart_command` пишет
//! `/etc/aga/env` (`export ИМЯ='значение'`, 0600) и в фоне зовёт `aga-restart`
//! образа станции — всё, кроме PID 1 (`exec sleep infinity` entrypoint'а),
//! останавливается, dockerd поднимается заново, файлы на месте; рантайм ждёт
//! `/run/aga-restart.done` (до 90 с). Каждая команда станции
//! (`admin_command`/`folders_sandbox_command`) читает `/etc/aga/env`. Секреты:
//! `Placement.secrets` — значения секретов проекта станции,
//! `agent::mask_secrets` закрывает их `***` в выводе команды до трассы, шага в
//! чат и модели (короче 4 символов не закрываются). Исполнитель `KubectlExec`
//! берёт путь к kubectl из кластера (`AGA_K8S_KUBECTL`) — тесты подменяют его
//! заглушкой.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::projects::{log, refuse_frozen, visible_project};
use super::{can_write_from_station, can_write_project};
use super::{Admin, AppError, AppState, Author, Station, User};
use crate::chat::NewMessage;
use crate::platform::{Project, ProjectAction};

#[derive(Deserialize)]
pub struct ValueRequest {
    pub value: String,
}

/// Переменная или секрет в API: значение секрета — только админу.
#[derive(Serialize)]
pub struct VarView {
    pub name: String,
    pub value: Option<String>,
    pub is_secret: bool,
    /// Имя того, кто задал значение последним.
    pub updated_by: Option<String>,
    pub updated_at: DateTime<Utc>,
}

/// Узнает ли об изменении бот-админ — от этого зависит, дойдут ли новые
/// значения до станций без участия людей.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Notice {
    /// Сообщение в чате проекта есть, и бот-админ на него ответит.
    Sent,
    /// В проекте нет чата, куда автор правки может писать.
    NoChat,
    /// Отвечать некому: бот-админ не назначен, выключен или его пользователь
    /// деактивирован.
    NoAgent,
    /// Правил сам бот-админ в чате этого проекта: своё сообщение его не вызвало бы,
    /// передать значение на станции он должен там же.
    ByAdminBot,
}

/// Ответ на правку переменной или секрета.
#[derive(Serialize)]
pub struct EnvChanged {
    pub notice: Notice,
}

/// Боту-админу — сообщение в чате проекта об изменении переменных или секретов: новые
/// значения он передаёт на станции и перезапускает их. Значения секретов в
/// сообщение не попадают. Возвращает, дойдёт ли новость.
async fn notify_admin_bot(
    state: &AppState,
    project: &Project,
    author: &Author,
    what: &str,
    by_agent: bool,
) -> Result<Notice, AppError> {
    let bot = state.platform.admin_bot().await?;
    // У проекта настроек станций нет: передавать значения некуда.
    let Some(bot) = bot.filter(|_| !project.is_settings) else {
        return Ok(Notice::NoAgent);
    };
    // Просили его самого — там, где станции под рукой, — или он меняет их с самой станции.
    if author.asked_in_project() || author.id == bot.user_id {
        return Ok(Notice::ByAdminBot);
    }
    let (chats, platform) = (&state.chat_store, &state.platform);
    // Правку из чата настроек в чат проекта несёт сообщение попросившего: от своего
    // бот-админ не проснулся бы.
    let asker = author.id;
    let chat = crate::access::notice_chat(chats, platform, project.id, asker).await?;
    let Some(chat) = chat else {
        return Ok(Notice::NoChat);
    };
    let body = format!(
        "@{} {what} проекта «{}» изменились — передай новые значения на станции \
         и перезапусти их (restart_station).",
        chats.user_name(bot.user_id).await?,
        project.name
    );
    let message = NewMessage {
        by_agent,
        ..body.as_str().into()
    };
    let Some(message) = chats.send_message(chat, asker, message).await? else {
        return Ok(Notice::NoChat);
    };
    state.centrifuge.publish_message(chats, &message).await;
    // То же правило, по которому рантайм решает, отвечать ли агенту.
    let answers = crate::access::agent_answers(chats, platform, chat, &bot, asker).await;
    Ok(match answers {
        true => Notice::Sent,
        false => Notice::NoAgent,
    })
}

/// Переменные и секреты проекта: любому участнику; значения секретов видит
/// только админ.
pub(super) async fn list_env(
    User(user_id): User,
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
) -> Result<Json<Vec<VarView>>, AppError> {
    visible_project(&state, project_id, user_id).await?;
    let is_admin = state.chat_store.is_super_user(user_id).await?;
    let vars = state
        .platform
        .project_vars_for(project_id, is_admin)
        .await?;
    let mut views = Vec::with_capacity(vars.len());
    for var in vars {
        let author = match var.updated_by {
            Some(id) => Some(state.chat_store.user_name(id).await?),
            None => None,
        };
        views.push(VarView {
            name: var.name,
            value: var.value,
            is_secret: var.is_secret,
            updated_by: author,
            updated_at: var.updated_at,
        });
    }
    Ok(Json(views))
}

/// Что со значением переменной на станции.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StationVarState {
    /// То же значение, что в проекте.
    Current,
    /// В проекте значение уже другое.
    Stale,
    /// На станции есть другие переменные проекта, а этой ещё нет.
    Missing,
    /// В проекте переменной больше нет, на станции она ещё живёт.
    Deleted,
    /// Под этим именем на станции действует значение другого проекта.
    OtherProject,
}

#[derive(Serialize)]
pub struct StationVarView {
    pub name: String,
    pub state: StationVarState,
}

/// Станция, на которой есть переменные проекта, и их состояние.
#[derive(Serialize)]
pub struct StationEnvView {
    pub workstation_id: i64,
    pub vars: Vec<StationVarView>,
}

/// Какие значения переменных проекта сейчас на станциях: любому участнику,
/// самих значений в ответе нет. Станции без переменных проекта не показываются.
pub(super) async fn env_on_stations(
    User(user_id): User,
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
) -> Result<Json<Vec<StationEnvView>>, AppError> {
    visible_project(&state, project_id, user_id).await?;
    let vars = state.platform.project_env(project_id).await?;
    let mut stations: std::collections::BTreeMap<i64, Vec<crate::chat::StationVar>> =
        Default::default();
    for var in state.chat_store.stations_env().await? {
        stations.entry(var.workstation_id).or_default().push(var);
    }
    let mut views = Vec::new();
    for (workstation_id, on_station) in stations {
        // Проект на станции, если там есть его переменная.
        if !on_station.iter().any(|v| v.project_id == project_id) {
            continue;
        }
        let mut list: Vec<StationVarView> = vars
            .iter()
            .map(|(name, value)| StationVarView {
                name: name.clone(),
                state: match on_station.iter().find(|v| &v.name == name) {
                    None => StationVarState::Missing,
                    Some(v) if &v.value == value => StationVarState::Current,
                    Some(v) if v.project_id != project_id => StationVarState::OtherProject,
                    Some(_) => StationVarState::Stale,
                },
            })
            .collect();
        list.extend(
            on_station
                .iter()
                .filter(|v| v.project_id == project_id)
                .filter(|v| !vars.iter().any(|(name, _)| name == &v.name))
                .map(|v| StationVarView {
                    name: v.name.clone(),
                    state: StationVarState::Deleted,
                }),
        );
        views.push(StationEnvView {
            workstation_id,
            vars: list,
        });
    }
    Ok(Json(views))
}

/// Правка переменной или секрета: новое значение или удаление (`None`).
/// Переменную меняет член команды проекта (иначе 403), секрет — только админ
/// (его проверяет хендлер); замороженный проект не меняется (409), записи для
/// удаления нет — 404. Со станции (`station`) права — у команды агента. Пишет
/// историю проекта (без значения) и оповещает бота-админа.
async fn change(
    state: &AppState,
    project: &Project,
    name: &str,
    value: Option<&str>,
    is_secret: bool,
    author: &Author,
    station: Option<&Station>,
) -> Result<EnvChanged, AppError> {
    refuse_frozen(project)?;
    let allowed = match station {
        // Секрет задаёт только админ: его проверил хендлер.
        None if is_secret => true,
        None => can_write_project(state, project.id, author.id).await,
        Some(station) => can_write_from_station(state, project.id, station).await,
    };
    if !allowed {
        let reason = "менять переменные проекта может только член его команды";
        return Err(AppError::Text(StatusCode::FORBIDDEN, reason.into()));
    }
    let store = &state.platform;
    if let Some(value) = value {
        store
            .set_project_var(project.id, name, value, is_secret, author.actor().id)
            .await?;
    } else if !store
        .delete_project_var(project.id, name, is_secret)
        .await?
    {
        let reason = format!("у проекта нет {name}");
        return Err(AppError::Text(StatusCode::NOT_FOUND, reason));
    }
    let (action, what) = match (value.is_some(), is_secret) {
        (true, true) => (ProjectAction::SecretSet, "секреты"),
        (false, true) => (ProjectAction::SecretDeleted, "секреты"),
        (true, false) => (ProjectAction::VariableSet, "переменные"),
        (false, false) => (ProjectAction::VariableDeleted, "переменные"),
    };
    log(state, project.id, author, action, name).await?;
    // Значение уже изменено: сбой оповещения правку не отменяет.
    let notice = notify_admin_bot(state, project, author, what, station.is_some())
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("оповещение бота-админа: {e:?}");
            Notice::NoAgent
        });
    Ok(EnvChanged { notice })
}

/// Правка из интерфейса.
async fn change_from_web(
    state: &AppState,
    author: &Author,
    project_id: i64,
    name: &str,
    value: Option<&str>,
    is_secret: bool,
) -> Result<Json<EnvChanged>, AppError> {
    let project = visible_project(state, project_id, author.id).await?;
    let changed = change(state, &project, name, value, is_secret, author, None);
    Ok(Json(changed.await?))
}

/// Задать переменную проекта: член команды проекта.
pub(super) async fn set_variable(
    author: Author,
    State(state): State<AppState>,
    Path((project, name)): Path<(i64, String)>,
    Json(payload): Json<ValueRequest>,
) -> Result<Json<EnvChanged>, AppError> {
    change_from_web(&state, &author, project, &name, Some(&payload.value), false).await
}

/// Удалить переменную проекта: член команды проекта.
pub(super) async fn delete_variable(
    author: Author,
    State(state): State<AppState>,
    Path((project, name)): Path<(i64, String)>,
) -> Result<Json<EnvChanged>, AppError> {
    change_from_web(&state, &author, project, &name, None, false).await
}

/// Задать секрет проекта: только админ, даже член команды — нет.
pub(super) async fn set_secret(
    _: Admin,
    author: Author,
    State(state): State<AppState>,
    Path((project, name)): Path<(i64, String)>,
    Json(payload): Json<ValueRequest>,
) -> Result<Json<EnvChanged>, AppError> {
    change_from_web(&state, &author, project, &name, Some(&payload.value), true).await
}

/// Удалить секрет проекта: только админ.
pub(super) async fn delete_secret(
    _: Admin,
    author: Author,
    State(state): State<AppState>,
    Path((project, name)): Path<(i64, String)>,
) -> Result<Json<EnvChanged>, AppError> {
    change_from_web(&state, &author, project, &name, None, true).await
}

// === Станция: CLI `aga env` ===

/// `GET /station/env`: переменные проекта строками `ИМЯ=значение`, секреты —
/// `ИМЯ=***`.
pub(super) async fn station_list(
    station: Station,
    State(state): State<AppState>,
) -> Result<String, AppError> {
    let project = station.project(&state).await?;
    let vars = state.platform.project_vars(project.id).await?;
    Ok(vars
        .iter()
        .map(|v| format!("{}={}\n", v.name, v.value.as_deref().unwrap_or("***")))
        .collect())
}

/// `PUT /station/env/:name` (тело — значение): задать переменную проекта.
/// Секрет так не изменить — его ведёт только админ.
pub(super) async fn station_set(
    station: Station,
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: String,
) -> Result<String, AppError> {
    let project = station.project(&state).await?;
    let value = Some(body.trim_end_matches('\n'));
    let author = Author::of(&state, station.user_id).await?;
    change(
        &state,
        &project,
        &name,
        value,
        false,
        &author,
        Some(&station),
    )
    .await?;
    Ok(format!(
        "{name} задана; на станциях проекта она будет после перезапуска (restart_station)\n"
    ))
}

/// `DELETE /station/env/:name`: удалить переменную проекта.
pub(super) async fn station_delete(
    station: Station,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<String, AppError> {
    let project = station.project(&state).await?;
    let author = Author::of(&state, station.user_id).await?;
    change(
        &state,
        &project,
        &name,
        None,
        false,
        &author,
        Some(&station),
    )
    .await?;
    Ok(format!(
        "{name} удалена; со станций проекта она уйдёт после перезапуска (restart_station)\n"
    ))
}
