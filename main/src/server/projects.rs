//! Проекты: имя, команды, git-репозиторий в ядре и внешний репозиторий.
//!
//! Проект создаётся сразу с командой, в которой состоит его автор (или
//! глобальным админом — с любой), без git-репозитория: проект может состоять
//! только из файлов и чатов. Git-репозиторий в ядре заводит админ; адрес
//! внешнего репозитория, ключ к нему, отправку туда и подтягивание оттуда
//! ведёт только админ. Добавить и убрать команду проекта и переименовать его
//! может только глобальный админ; хотя бы одна команда у проекта остаётся.
//! Каждая правка пишется в историю проекта.
//! Удаления проектов нет: админ замораживает проект — его только читают
//! (отправить git замороженного проекта во внешний репозиторий можно).
//!
//! # Заморозка проекта вместо удаления
//!
//! `DELETE /projects/:id` нет (405). `projects.frozen`; `POST /projects/:id/frozen {frozen}` —
//! только админ. Замороженный проект только читают: `access::can_write` — false
//! для его чатов (даже суперпользователю; тем же правилом молчат агенты);
//! `projects::refuse_frozen` — 409 с причиной на открытие сессии, правку
//! команд, заведение git, правку внешнего репозитория, подтягивание из
//! внешнего, загрузку файлов (и со станции), переменные и секреты; пуш в git —
//! 403 текстом (`remote: …`), клон работает; отправка во внешний репозиторий и
//! скачивание файлов — можно.
//!
//! # Проект настроек
//!
//! Участнику его нет: в списке он не показан, а на любой его адрес — 404
//! (`visible_project`), как и на проект, которого нет. Команду ему не добавить и
//! не заморозить — 409 с причиной. Зачем он и почему так — `settings_project.rs`.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use super::{merge_secret, Admin, AppError, AppState, Author, Found, User};
use crate::access::can_read_project;
use crate::git_host::{
    check_branch, key_target, public_url, Branch, External, GitError, GitHost, NotReady,
};
use crate::platform::{Project, ProjectAction, ProjectHistoryEntry};

#[derive(Serialize)]
pub struct ProjectInfo {
    pub id: i64,
    pub name: String,
    /// Команды проекта.
    pub team_ids: Vec<i64>,
    /// Есть ли git-репозиторий в ядре.
    pub has_git: bool,
    /// Путь git-репозитория в ядре (`/git/<id>.git`), если он есть.
    pub git_path: Option<String>,
    /// Адрес внешнего репозитория — без пароля и токена (его видят все).
    pub external_url: Option<String>,
    /// Ключ к внешнему репозиторию задан (сам ключ наружу не отдаётся).
    pub has_external_key: bool,
    /// Замороженный проект только читают.
    pub frozen: bool,
    /// Проект настроек: без команд, виден только суперпользователям.
    pub is_settings: bool,
}

impl From<Project> for ProjectInfo {
    fn from(p: Project) -> Self {
        Self {
            id: p.id,
            git_path: p
                .has_git
                .then(|| format!("/git/{}", GitHost::repo_name(p.id))),
            name: p.name,
            team_ids: p.team_ids,
            has_git: p.has_git,
            external_url: p.external_url.as_deref().map(public_url),
            has_external_key: p.external_key.is_some(),
            frozen: p.frozen,
            is_settings: p.is_settings,
        }
    }
}

#[derive(Deserialize)]
pub struct CreateProjectRequest {
    pub name: String,
    /// Первая команда проекта; нет или неизвестная — 400.
    #[serde(default)]
    pub team_id: Option<i64>,
}

#[derive(Deserialize)]
pub struct AddTeamRequest {
    pub team_id: i64,
}

/// Внешний репозиторий: адрес (пусто — убрать) и ключ (нет — оставить
/// прежний, пусто — удалить).
#[derive(Deserialize)]
pub struct SetExternalRequest {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
}

#[derive(Deserialize)]
pub struct BranchRequest {
    pub branch: String,
}

// === API для управления проектами ===

pub(super) async fn list_projects(
    User(user_id): User,
    State(state): State<AppState>,
) -> Result<Json<Vec<ProjectInfo>>, AppError> {
    // Любой вошедший участник видит все проекты, кроме проекта настроек.
    let mut projects = Vec::new();
    for project in state.platform.get_all_projects().await? {
        if can_read_project(&state.chat_store, &project, user_id).await {
            projects.push(project.into());
        }
    }
    Ok(Json(projects))
}

/// Проект, который видит пользователь. Чужой ему — 404, как несуществующий: о
/// проекте настроек участник не узнаёт и по ответу.
pub(super) async fn visible_project(
    state: &AppState,
    id: i64,
    user_id: i64,
) -> Result<Project, AppError> {
    let project = state.platform.get_project(id).await.found()?;
    if !can_read_project(&state.chat_store, &project, user_id).await {
        return Err(StatusCode::NOT_FOUND.into());
    }
    Ok(project)
}

/// Отказ правки, которой у проекта настроек не бывает.
fn refuse_settings(project: &Project, reason: &str) -> Result<(), AppError> {
    if project.is_settings {
        let reason = format!("«{}» — проект настроек: {reason}", project.name);
        return Err(AppError::Text(StatusCode::CONFLICT, reason));
    }
    Ok(())
}

/// Создать проект с именем и командой, без git-репозитория. Автор должен
/// состоять в команде (глобальному админу — любая команда), иначе 403:
/// иначе любой участник навешивал бы проекты на чужие команды. Пустое имя —
/// 400, занятое — 409. Деактивированный проектов не создаёт (403).
pub(super) async fn create_project(
    author: Author,
    State(state): State<AppState>,
    Json(payload): Json<CreateProjectRequest>,
) -> Result<Json<ProjectInfo>, AppError> {
    let name = project_name(&payload.name)?;
    let team_id = payload.team_id.ok_or(StatusCode::BAD_REQUEST)?;
    if state.platform.get_team(team_id).await?.is_none() {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    let is_super = state.chat_store.is_super_user(author.id).await?;
    if !is_super && !state.platform.is_team_member(team_id, author.id).await? {
        return Err(StatusCode::FORBIDDEN.into());
    }
    refuse_taken_name(&state, name).await?;
    let project_id = state.platform.create_project(name, team_id).await?;
    log(&state, project_id, &author, ProjectAction::Created, name).await?;
    view(&state, project_id).await
}

/// Имя проекта из запроса: без пробелов по краям, 1–128 байт, иначе 400.
fn project_name(name: &str) -> Result<&str, AppError> {
    let name = name.trim();
    if name.is_empty() || name.len() > 128 {
        let reason = "имя проекта пустое или слишком длинное";
        return Err(AppError::Text(StatusCode::BAD_REQUEST, reason.into()));
    }
    Ok(name)
}

async fn refuse_taken_name(state: &AppState, name: &str) -> Result<(), AppError> {
    if state.platform.project_name_taken(name).await? {
        return Err(AppError::Text(
            StatusCode::CONFLICT,
            format!("имя «{name}» уже занято"),
        ));
    }
    Ok(())
}

/// Запись в историю проекта: кто правил и по чьей просьбе.
pub(super) async fn log(
    state: &AppState,
    project_id: i64,
    author: &Author,
    action: ProjectAction,
    detail: &str,
) -> Result<(), AppError> {
    let store = &state.platform;
    let logged = store.log_project(project_id, action, detail, author.editor());
    Ok(logged.await?)
}

#[derive(Deserialize)]
pub struct RenameProjectRequest {
    pub name: String,
}

/// Переименовать проект: только админ (403). Пустое имя — 400, занятое
/// другим проектом или проект заморожен — 409.
pub(super) async fn rename_project(
    _: Admin,
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<RenameProjectRequest>,
) -> Result<Json<ProjectInfo>, AppError> {
    let current = state.platform.get_project(id).await.found()?;
    refuse_frozen(&current)?;
    let name = project_name(&payload.name)?;
    if name != current.name {
        refuse_taken_name(&state, name).await?;
        state.platform.rename_project(id, name).await?;
        let detail = format!("{} → {name}", current.name);
        log(&state, id, &author, ProjectAction::Renamed, &detail).await?;
    }
    view(&state, id).await
}

/// История проекта, последние правки — первыми. Видна всем, кто видит проект.
pub(super) async fn project_history(
    User(user_id): User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<Vec<ProjectHistoryEntry>>, AppError> {
    visible_project(&state, id, user_id).await?;
    Ok(Json(state.platform.project_history(id).await?))
}

async fn view(state: &AppState, id: i64) -> Result<Json<ProjectInfo>, AppError> {
    Ok(Json(state.platform.get_project(id).await.found()?.into()))
}

pub(super) async fn get_project(
    User(user_id): User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<ProjectInfo>, AppError> {
    let project = visible_project(&state, id, user_id).await?;
    Ok(Json(project.into()))
}

#[derive(Deserialize)]
pub struct FrozenRequest {
    pub frozen: bool,
}

/// Отказ правки замороженного проекта: его можно только читать.
pub(super) fn refuse_frozen(project: &Project) -> Result<(), AppError> {
    if project.frozen {
        return Err(AppError::Text(
            StatusCode::CONFLICT,
            format!(
                "проект «{}» заморожен: его можно только читать",
                project.name
            ),
        ));
    }
    Ok(())
}

/// Заморозить или разморозить проект: только админ (403). Удаления проектов
/// нет — замороженный проект только читают.
pub(super) async fn set_project_frozen(
    _: Admin,
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<FrozenRequest>,
) -> Result<Json<ProjectInfo>, AppError> {
    let current = state.platform.get_project(id).await.found()?;
    refuse_settings(
        &current,
        "его не заморозить — бот-админ перестал бы отвечать",
    )?;
    if current.frozen != payload.frozen {
        state
            .platform
            .set_project_frozen(id, payload.frozen)
            .await?;
        let action = if payload.frozen {
            ProjectAction::Frozen
        } else {
            ProjectAction::Unfrozen
        };
        log(&state, id, &author, action, "").await?;
    }
    view(&state, id).await
}

// === Команды проекта ===

/// Добавить проекту команду: только глобальный админ (403) — ролей внутри
/// команды нет. Неизвестная команда — 400; уже добавлена — без изменений.
pub(super) async fn add_project_team(
    _: Admin,
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<AddTeamRequest>,
) -> Result<Json<ProjectInfo>, AppError> {
    let current = state.platform.get_project(id).await.found()?;
    refuse_frozen(&current)?;
    refuse_settings(
        &current,
        "команд у него нет — её члены увидели бы переписку с ботом-админом",
    )?;
    let Some(team) = state.platform.get_team(payload.team_id).await? else {
        return Err(StatusCode::BAD_REQUEST.into());
    };
    if state.platform.add_project_team(id, team.id).await? {
        log(&state, id, &author, ProjectAction::TeamAdded, &team.name).await?;
    }
    view(&state, id).await
}

/// Убрать команду у проекта: только глобальный админ (403). Команды у проекта
/// нет — 404, она последняя — 409: без команды в проекте некому работать.
pub(super) async fn remove_project_team(
    _: Admin,
    author: Author,
    Path((id, team_id)): Path<(i64, i64)>,
    State(state): State<AppState>,
) -> Result<Json<ProjectInfo>, AppError> {
    let current = state.platform.get_project(id).await.found()?;
    refuse_frozen(&current)?;
    if !current.team_ids.contains(&team_id) {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let team = state.platform.get_team(team_id).await.found()?;
    if !state.platform.remove_project_team(id, team_id).await? {
        return Err(AppError::Text(
            StatusCode::CONFLICT,
            "это последняя команда проекта: сначала добавьте другую".into(),
        ));
    }
    log(&state, id, &author, ProjectAction::TeamRemoved, &team.name).await?;
    view(&state, id).await
}

// === Git проекта в ядре и внешний репозиторий ===

/// Завести проекту git-репозиторий в ядре: только админ (403), даже член
/// команды проекта — нет. Уже есть — 409.
pub(super) async fn create_project_git(
    _: Admin,
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<ProjectInfo>, AppError> {
    let p = state.platform.get_project(id).await.found()?;
    refuse_settings(&p, "кода в нём нет, git ему не нужен")?;
    refuse_frozen(&p)?;
    if p.has_git {
        let reason = format!("git у проекта «{}» уже есть", p.name);
        return Err(AppError::refuse(StatusCode::CONFLICT, reason));
    }
    state
        .git
        .create(id)
        .await
        .map_err(|e| AppError::internal(format!("git-репозиторий проекта {id}: {e}")))?;
    state.platform.set_project_git(id).await?;
    log(&state, id, &author, ProjectAction::GitCreated, "").await?;
    view(&state, id).await
}

/// Ветки репозитория проекта в ядре.
#[derive(Serialize)]
pub struct BranchesInfo {
    pub default_branch: String,
    pub branches: Vec<Branch>,
}

/// Ветки репозитория проекта и их последние коммиты: всем, кто видит проект. У
/// проекта нет git — 404.
pub(super) async fn project_branches(
    User(user_id): User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<BranchesInfo>, AppError> {
    if !visible_project(&state, id, user_id).await?.has_git {
        return Err(StatusCode::NOT_FOUND.into());
    }
    let (default_branch, branches) = state
        .git
        .branches(id)
        .await
        .map_err(|e| AppError::internal(format!("ветки проекта {id}: {e}")))?;
    Ok(Json(BranchesInfo {
        default_branch,
        branches,
    }))
}

/// Адрес внешнего репозитория и ключ к нему: только админ. Адрес проверяется
/// (мусор — 400): он уходит в git ядра. Пароль или токен в адресе — 400: адрес
/// видят все, для них есть ключ. Ключ наружу не отдаётся; сменился протокол
/// или хост — прежний ключ сбрасывается, чтобы не уйти на чужой сервер.
pub(super) async fn set_project_external(
    _: Admin,
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<SetExternalRequest>,
) -> Result<Json<ProjectInfo>, AppError> {
    let current = state.platform.get_project(id).await.found()?;
    refuse_frozen(&current)?;
    let url = match payload.url.map(|u| u.trim().to_string()) {
        None => current.external_url.clone(),
        Some(u) if u.is_empty() => None,
        // Форма вернула показанный ей адрес: прежний (токен из него не
        // показывается) — он не менялся.
        Some(u) if current.external_url.as_deref().map(public_url).as_ref() == Some(&u) => {
            current.external_url.clone()
        }
        Some(u) => {
            crate::ws_ops::validate_git_url(&u)
                .map_err(|e| AppError::Text(StatusCode::BAD_REQUEST, e))?;
            if public_url(&u) != u {
                return Err(AppError::Text(
                    StatusCode::BAD_REQUEST,
                    "в адресе есть пароль или токен, а адрес видят все: уберите его из адреса \
                     и задайте ключом"
                        .into(),
                ));
            }
            Some(u)
        }
    };
    let same_target =
        url.as_deref().map(key_target) == current.external_url.as_deref().map(key_target);
    let old_key = current.external_key.clone().filter(|_| same_target);
    let key = merge_secret(payload.key, old_key);
    if url == current.external_url && key == current.external_key {
        return Ok(Json(current.into()));
    }
    state
        .platform
        .set_project_external(id, url.as_deref(), key.as_deref())
        .await?;
    let detail = url.as_deref().map(public_url).unwrap_or_default();
    log(&state, id, &author, ProjectAction::External, &detail).await?;
    view(&state, id).await
}

/// Внешний репозиторий проекта для обмена веткой. Нет git в ядре или
/// внешнего адреса — 409 с причиной; плохая ветка — 400.
fn external_ready<'a>(project: &'a Project, branch: &str) -> Result<External<'a>, AppError> {
    check_branch(branch)
        .and_then(|()| External::of(project))
        .map_err(|e| {
            let status = match e {
                NotReady::BadBranch(_) => StatusCode::BAD_REQUEST,
                NotReady::NoGit | NotReady::NoExternal => StatusCode::CONFLICT,
            };
            AppError::Text(status, e.to_string())
        })
}

/// Отправить ветку репозитория проекта во внешний: только админ. Сбой —
/// 502 с причиной от git.
pub(super) async fn push_project_external(
    _: Admin,
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<BranchRequest>,
) -> Result<StatusCode, AppError> {
    let branch = payload.branch.trim();
    let p = state.platform.get_project(id).await.found()?;
    let external = external_ready(&p, branch)?;
    state
        .git
        .push_external(id, external, branch)
        .await
        .map_err(|e| AppError::Text(StatusCode::BAD_GATEWAY, e.to_string()))?;
    log(&state, id, &author, ProjectAction::Pushed, branch).await?;
    Ok(StatusCode::OK)
}

/// Подтянуть ветку из внешнего репозитория: только админ, только перемоткой
/// вперёд (иначе 409 с причиной); сбой git — 502 с причиной.
pub(super) async fn pull_project_external(
    _: Admin,
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(payload): Json<BranchRequest>,
) -> Result<StatusCode, AppError> {
    let branch = payload.branch.trim();
    let p = state.platform.get_project(id).await.found()?;
    let external = external_ready(&p, branch)?;
    // Подтягивание меняет репозиторий проекта; отправка — нет, её можно.
    refuse_frozen(&p)?;
    match state.git.pull_external(id, external, branch, branch).await {
        Ok(()) => {
            log(&state, id, &author, ProjectAction::Pulled, branch).await?;
            Ok(StatusCode::OK)
        }
        Err(GitError::NotFastForward(reason)) => Err(AppError::Text(StatusCode::CONFLICT, reason)),
        Err(GitError::Failed(reason)) => Err(AppError::Text(StatusCode::BAD_GATEWAY, reason)),
    }
}
