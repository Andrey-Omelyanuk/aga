//! Переменные окружения и секреты проекта.
//!
//! Переменные задают члены команды проекта (и их агенты — со станции CLI
//! `aga env set`), видят все. Секреты задаёт только админ в интерфейсе;
//! значение секрета видит админ, остальным — только имя; модели агента-админа
//! значение секрета не показывается. На станции переменные и секреты передаёт
//! агент-админ по просьбе (инструментом); при их изменении он получает
//! уведомление и перезапускает станции с новыми значениями. Удалить переменную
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
//! `sent`, `no_chat` (нет открытого чата) или `no_agent` (никто не ответит:
//! агентов-админов нет, выключены, не пишут в чат или это агент самого автора).
//! `workstation_env.project_id` — чьё значение на станции; `GET
//! /projects/:id/env-stations` — состояние переменных по станциям без значений
//! (`current`/`stale`/`missing`/`deleted`/`other_project`/`unknown_project`).
//! После изменения — `env::notify_admin_agents`: каждому агенту-админу
//! (`agents.is_admin`) сообщение с `@его_пользователь` в чат первой сессии
//! проекта от того, кто изменил (`origin` — user/agent); значения секретов в
//! сообщение не попадают. Перезапуск (`RuntimeStations::restart`, инструмент
//! `restart_station` — агент-админ): `scope::station_restart_command` пишет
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
    body::Bytes,
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::projects::{log, refuse_frozen};
use super::{can_write_project, current_user, AppError, AppState};
use crate::platform::{EnvError, Project, ProjectAction};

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

/// Узнает ли об изменении агент-админ — от этого зависит, дойдут ли новые
/// значения до станций без участия людей.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Notice {
    /// Сообщение в чате проекта есть, и хотя бы один агент-админ на него ответит.
    Sent,
    /// Открытых чатов у проекта нет — сообщение писать некуда.
    NoChat,
    /// Отвечать некому: агентов-админов нет, они выключены, не могут писать в
    /// чат проекта или это агент самого автора правки (своё сообщение агента
    /// не вызывает).
    NoAgent,
}

/// Ответ на правку переменной или секрета.
#[derive(Serialize)]
pub struct EnvChanged {
    pub notice: Notice,
}

fn env_error(e: EnvError) -> AppError {
    match e {
        EnvError::BadName(_) => AppError::Text(StatusCode::BAD_REQUEST, e.to_string()),
        EnvError::IsSecret(_) | EnvError::IsVariable(_) => {
            AppError::Text(StatusCode::CONFLICT, e.to_string())
        }
        EnvError::Db(e) => AppError::internal(e),
    }
}

/// Агентам-админам — сообщение в чате проекта об изменении переменных или
/// секретов: новые значения они передают на станции и перезапускают их.
/// Значения секретов в сообщение не попадают. Возвращает, дойдёт ли новость.
async fn notify_admin_agents(
    state: &AppState,
    project_id: i64,
    actor: i64,
    what: &str,
    origin: &str,
) -> Notice {
    let agents = match state.platform.list_admin_agents().await {
        Ok(agents) if !agents.is_empty() => agents,
        Ok(_) => return Notice::NoAgent,
        Err(e) => {
            tracing::warn!("оповещение агентов-админов: {e}");
            return Notice::NoAgent;
        }
    };
    let Ok(Some(chat)) = state.chat_store.first_project_chat(project_id).await else {
        return Notice::NoChat;
    };
    let mut notice = Notice::NoAgent;
    let project = state
        .platform
        .get_project(project_id)
        .await
        .ok()
        .flatten()
        .map(|p| p.name)
        .unwrap_or_default();
    for agent in agents {
        let name = state
            .chat_store
            .get_user(agent.user_id)
            .await
            .ok()
            .flatten()
            .map(|u| u.name)
            .unwrap_or_else(|| format!("#{}", agent.user_id));
        let body = format!(
            "@{name} {what} проекта «{project}» изменились — передай новые значения на станции \
             и перезапусти их (restart_station)."
        );
        match state
            .chat_store
            .send_message_with_origin(chat, actor, &body, "", None, None, origin)
            .await
        {
            Ok(Some(msg)) => {
                state.centrifuge.publish_message(chat, msg.id, actor).await;
                // То же правило, по которому рантайм решает, отвечать ли агенту.
                if agent.user_id != actor
                    && crate::access::agent_answers(
                        &state.chat_store,
                        &state.platform,
                        chat,
                        &agent,
                    )
                    .await
                {
                    notice = Notice::Sent;
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("оповещение агента-админа {name}: {e}"),
        }
    }
    notice
}

async fn find_project(state: &AppState, id: i64) -> Result<Project, AppError> {
    Ok(state
        .platform
        .get_project(id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?)
}

/// Переменные и секреты проекта: любому участнику; значения секретов видит
/// только админ.
pub(super) async fn list_env(
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
    headers: HeaderMap,
) -> Result<Json<Vec<VarView>>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    find_project(&state, project_id).await?;
    let is_admin = state.chat_store.is_super_user(user_id).await?;
    let vars = state
        .platform
        .project_vars_for(project_id, is_admin)
        .await?;
    let mut views = Vec::with_capacity(vars.len());
    for var in vars {
        let author = match var.updated_by {
            Some(id) => state.chat_store.get_user(id).await?.map(|u| u.name),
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
    /// На станции другое значение, а чьё — неизвестно (передано до того, как
    /// станция стала помнить проект).
    UnknownProject,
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
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
    headers: HeaderMap,
) -> Result<Json<Vec<StationEnvView>>, AppError> {
    current_user(&state, &headers).await?;
    find_project(&state, project_id).await?;
    let vars = state.platform.project_env(project_id).await?;
    let mut stations: std::collections::BTreeMap<i64, Vec<crate::chat::StationVar>> =
        Default::default();
    for var in state.chat_store.stations_env().await? {
        stations.entry(var.workstation_id).or_default().push(var);
    }
    let mut views = Vec::new();
    for (workstation_id, on_station) in stations {
        // Проект на станции, если там есть его переменная. Переменные без
        // проекта показываем по имени, но остальные «не переданными» не считаем.
        let ours = on_station.iter().any(|v| v.project_id == Some(project_id));
        let mut list: Vec<StationVarView> = vars
            .iter()
            .filter(|(name, _)| {
                ours || on_station
                    .iter()
                    .any(|v| v.project_id.is_none() && &v.name == name)
            })
            .map(|(name, value)| StationVarView {
                name: name.clone(),
                state: match on_station.iter().find(|v| &v.name == name) {
                    None => StationVarState::Missing,
                    Some(v) if &v.value == value => StationVarState::Current,
                    Some(v) if v.project_id.is_some_and(|p| p != project_id) => {
                        StationVarState::OtherProject
                    }
                    Some(v) if v.project_id.is_none() => StationVarState::UnknownProject,
                    Some(_) => StationVarState::Stale,
                },
            })
            .collect();
        list.extend(
            on_station
                .iter()
                .filter(|v| v.project_id == Some(project_id))
                .filter(|v| !vars.iter().any(|(name, _)| name == &v.name))
                .map(|v| StationVarView {
                    name: v.name.clone(),
                    state: StationVarState::Deleted,
                }),
        );
        if !list.is_empty() {
            views.push(StationEnvView {
                workstation_id,
                vars: list,
            });
        }
    }
    Ok(Json(views))
}

/// Правка переменной или секрета: новое значение или удаление (`None`).
/// Записи для удаления нет — 404. Пишет историю проекта (без значения) и
/// оповещает агентов-админов.
async fn change(
    state: &AppState,
    project_id: i64,
    name: &str,
    value: Option<&str>,
    is_secret: bool,
    actor: i64,
    origin: &str,
) -> Result<Notice, AppError> {
    let store = &state.platform;
    let action = match value {
        Some(value) => {
            store
                .set_project_var(project_id, name, value, is_secret, actor)
                .await
                .map_err(env_error)?;
            if is_secret {
                ProjectAction::SecretSet
            } else {
                ProjectAction::VariableSet
            }
        }
        None => {
            if !store
                .delete_project_var(project_id, name, is_secret)
                .await
                .map_err(env_error)?
            {
                return Err(AppError::Text(
                    StatusCode::NOT_FOUND,
                    format!("у проекта нет {name}"),
                ));
            }
            if is_secret {
                ProjectAction::SecretDeleted
            } else {
                ProjectAction::VariableDeleted
            }
        }
    };
    log(state, project_id, actor, action, name).await?;
    let what = if is_secret {
        "секреты"
    } else {
        "переменные"
    };
    Ok(notify_admin_agents(state, project_id, actor, what, origin).await)
}

/// Правка из интерфейса: переменную меняет член команды проекта, секрет —
/// только админ (иначе 403); замороженный проект не меняется (409).
async fn change_from_web(
    state: &AppState,
    headers: &HeaderMap,
    project_id: i64,
    name: &str,
    value: Option<&str>,
    is_secret: bool,
) -> Result<Json<EnvChanged>, AppError> {
    let user_id = if is_secret {
        super::require_admin(state, headers).await?
    } else {
        current_user(state, headers).await?
    };
    refuse_frozen(&find_project(state, project_id).await?)?;
    if !is_secret && !can_write_project(state, project_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let notice = change(state, project_id, name, value, is_secret, user_id, "user").await?;
    Ok(Json(EnvChanged { notice }))
}

/// Задать переменную проекта: член команды проекта.
pub(super) async fn set_variable(
    State(state): State<AppState>,
    Path((project, name)): Path<(i64, String)>,
    headers: HeaderMap,
    Json(payload): Json<ValueRequest>,
) -> Result<Json<EnvChanged>, AppError> {
    change_from_web(
        &state,
        &headers,
        project,
        &name,
        Some(&payload.value),
        false,
    )
    .await
}

/// Удалить переменную проекта: член команды проекта.
pub(super) async fn delete_variable(
    State(state): State<AppState>,
    Path((project, name)): Path<(i64, String)>,
    headers: HeaderMap,
) -> Result<Json<EnvChanged>, AppError> {
    change_from_web(&state, &headers, project, &name, None, false).await
}

/// Задать секрет проекта: только админ, даже член команды — нет.
pub(super) async fn set_secret(
    State(state): State<AppState>,
    Path((project, name)): Path<(i64, String)>,
    headers: HeaderMap,
    Json(payload): Json<ValueRequest>,
) -> Result<Json<EnvChanged>, AppError> {
    change_from_web(&state, &headers, project, &name, Some(&payload.value), true).await
}

/// Удалить секрет проекта: только админ.
pub(super) async fn delete_secret(
    State(state): State<AppState>,
    Path((project, name)): Path<(i64, String)>,
    headers: HeaderMap,
) -> Result<Json<EnvChanged>, AppError> {
    change_from_web(&state, &headers, project, &name, None, true).await
}

// === Станция: CLI `aga env` ===

fn text(code: StatusCode, body: impl Into<String>) -> Response {
    (
        code,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("{}\n", body.into()),
    )
        .into_response()
}

/// Проект чата, где работает агент (доступ команды), и пользователь агента.
async fn station_project(state: &AppState, headers: &HeaderMap) -> Result<(i64, i64), AppError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    let Ok(Some((user_id, chat_id))) = state.chat_store.station_token(token).await else {
        return Err(AppError::Text(
            StatusCode::UNAUTHORIZED,
            "нужен доступ команды агента на станции (AGA_TOKEN): он выдаётся на время команды"
                .into(),
        ));
    };
    let project = match chat_id {
        Some(chat) => state
            .chat_store
            .project_id_for_chat(chat)
            .await
            .ok()
            .flatten(),
        None => None,
    };
    match project {
        Some(project) => Ok((user_id, project)),
        None => Err(AppError::Text(
            StatusCode::NOT_FOUND,
            "у чата нет проекта — переменных проекта нет".into(),
        )),
    }
}

/// `GET /station/env`: переменные проекта строками `ИМЯ=значение`, секреты —
/// `ИМЯ=***`.
pub(super) async fn station_list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_, project) = match station_project(&state, &headers).await {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    match state.platform.project_vars(project).await {
        Ok(vars) => text(
            StatusCode::OK,
            vars.iter()
                .map(|v| format!("{}={}", v.name, v.value.as_deref().unwrap_or("***")))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Err(e) => AppError::internal(e).into_response(),
    }
}

/// Правка переменной проекта со станции (`None` — удалить). Секрет так не
/// изменить — его ведёт только админ.
async fn change_from_station(
    state: &AppState,
    headers: &HeaderMap,
    name: &str,
    value: Option<&str>,
) -> Result<(), AppError> {
    let (user_id, project) = station_project(state, headers).await?;
    refuse_frozen(&find_project(state, project).await?)?;
    if !can_write_project(state, project, user_id).await {
        return Err(AppError::Text(
            StatusCode::FORBIDDEN,
            "менять переменные проекта может только член его команды".into(),
        ));
    }
    change(state, project, name, value, false, user_id, "agent").await?;
    Ok(())
}

/// `PUT /station/env/:name` (тело — значение): задать переменную проекта.
pub(super) async fn station_set(
    State(state): State<AppState>,
    Path(name): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let value = String::from_utf8_lossy(&body)
        .trim_end_matches('\n')
        .to_string();
    match change_from_station(&state, &headers, &name, Some(&value)).await {
        Ok(()) => text(
            StatusCode::OK,
            format!(
                "{name} задана; на станциях проекта она будет после перезапуска (restart_station)"
            ),
        ),
        Err(e) => e.into_response(),
    }
}

/// `DELETE /station/env/:name`: удалить переменную проекта.
pub(super) async fn station_delete(
    State(state): State<AppState>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    match change_from_station(&state, &headers, &name, None).await {
        Ok(()) => text(
            StatusCode::OK,
            format!(
                "{name} удалена; со станций проекта она уйдёт после перезапуска (restart_station)"
            ),
        ),
        Err(e) => e.into_response(),
    }
}
