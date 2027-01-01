//! Планы проектов: список, история и отмена. Создают и ведут их агенты
//! (`runtime/plans.rs`), поэтому других правок у API нет.
//!
//! - `GET /plans?project=&state=&chat=` — планы видимых проектов, открытые первыми;
//!   `state` — `open`, `done`, `cancelled`; `chat` — корневой чат, где план создали
//!   или дополняли. `can_cancel` — может ли смотрящий отменить план.
//! - `GET /plans/:id/history` — кто, по чьей просьбе и что менял, последнее первым.
//! - `POST /plans/:id/cancel` — отменить открытый план: член команды проекта или
//!   админ (403), проект не заморожен и план ещё открыт (409 с причиной). Начатую
//!   работу агента отмена не обрывает.
//!
//! Проект, которого пользователь не видит (проект кластера у участника), — 404, и
//! в списке его планов нет.

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use super::projects::{refuse_frozen, visible_project};
use super::{can_write_project, AppError, AppState, Author, Found, User};
use crate::access::can_read_project;
use crate::platform::{Plan, PlanEntry, PlanError, PlanFilter, PlanState};

#[derive(Deserialize)]
pub struct PlansQuery {
    pub project: Option<i64>,
    pub state: Option<PlanState>,
    pub chat: Option<i64>,
}

#[derive(Serialize)]
pub struct PlanView {
    #[serde(flatten)]
    plan: Plan,
    can_cancel: bool,
}

pub(super) async fn list_plans(
    User(user_id): User,
    State(state): State<AppState>,
    Query(query): Query<PlansQuery>,
) -> Result<Json<Vec<PlanView>>, AppError> {
    // Видимые проекты: может ли пользователь менять их планы.
    let mut projects = HashMap::new();
    for project in state.platform.get_all_projects().await? {
        if can_read_project(&state.chat_store, &project, user_id).await {
            let writes = !project.frozen && can_write_project(&state, project.id, user_id).await;
            projects.insert(project.id, writes);
        }
    }
    let filter = PlanFilter {
        id: None,
        project: query.project,
        state: query.state,
        chat: query.chat,
    };
    let plans = state.platform.plans(filter).await?;
    let view = |plan: Plan| {
        let writes = projects.get(&plan.row.project_id)?;
        Some(PlanView {
            can_cancel: *writes && plan.row.state == PlanState::Open,
            plan,
        })
    };
    Ok(Json(plans.into_iter().filter_map(view).collect()))
}

pub(super) async fn plan_history(
    User(user_id): User,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<Vec<PlanEntry>>, AppError> {
    let plan = state.platform.plan(id).await.found()?;
    visible_project(&state, plan.row.project_id, user_id).await?;
    Ok(Json(state.platform.plan_history(id).await?))
}

pub(super) async fn cancel_plan(
    author: Author,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    let plan = state.platform.plan(id).await.found()?;
    let project = visible_project(&state, plan.row.project_id, author.id).await?;
    if !can_write_project(&state, project.id, author.id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    refuse_frozen(&project)?;
    let platform = &state.platform;
    match platform.close_plan(id, false, author.actor(), None).await {
        Err(PlanError::Db(e)) => return Err(e.into()),
        Err(_) => {
            let reason = format!("план «{}» уже закрыт", plan.row.title);
            return Err(AppError::Text(StatusCode::CONFLICT, reason));
        }
        Ok(()) => {}
    }
    let events = &state.centrifuge;
    events.publish_plan(&state.chat_store, platform, id).await?;
    Ok(StatusCode::OK)
}
