//! Задачи чата по расписанию. Ставят их агенты (`runtime/schedule.rs`), человек
//! видит их в детали чата (`scheduled` у `GET /chats/:id`) и может отменить:
//!
//! - `POST /scheduled-tasks/:id/cancel` — любой, кто пишет в чате (403); задача уже
//!   не действует — 409. Начатый прогон отмена не обрывает.
//!
//! Время в ответе — UTC, а `every` считается по часам того, кто попросил
//! (`utc_offset`): под часы смотрящего и то и другое переводит веб-клиент.

use axum::{
    extract::{Path, State},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use super::chat::visible_chat;
use super::{can_write, ActiveUser, AppError, AppState, Found};
use crate::access::{task_blocked, Blocked};
use crate::chat::{Every, ScheduledTask};

#[derive(Serialize)]
pub struct TaskView {
    id: i64,
    /// Нить задачи.
    chat_id: i64,
    title: String,
    text: String,
    asked_by_name: String,
    agent_name: String,
    /// Нет — задача на один раз.
    every: Option<Every>,
    utc_offset: i64,
    next_at: Option<DateTime<Utc>>,
    /// Бот сейчас работает по ней.
    running: bool,
    /// Почему она не запускается; нет — запустится.
    blocked: Option<Blocked>,
    /// Разовая, чьё время прошло, пока запустить её было нельзя.
    missed: bool,
}

/// Действующие задачи корневого чата.
pub(super) async fn scheduled_tasks(
    state: &AppState,
    chat_id: i64,
) -> Result<Vec<TaskView>, sqlx::Error> {
    let mut views = Vec::new();
    for task in state.chat_store.chat_tasks(chat_id).await? {
        views.push(TaskView {
            blocked: task_blocked(&state.chat_store, &state.platform, &task).await?,
            running: task.run_message_id.is_some(),
            missed: task.missed(),
            id: task.id,
            chat_id: task.chat_id,
            title: task.title,
            text: task.text,
            asked_by_name: task.asked_by_name,
            agent_name: task.agent_name,
            every: task.every,
            utc_offset: task.utc_offset,
            next_at: task.next_at,
        });
    }
    Ok(views)
}

pub(super) async fn cancel_scheduled_task(
    ActiveUser(user_id): ActiveUser,
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    let chats = &state.chat_store;
    let task: ScheduledTask = chats.scheduled_task(id).await.found()?;
    let chat = visible_chat(&state, task.root_id, user_id).await?;
    if !can_write(&state, chat.id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    if !chats.cancel_task(id).await? {
        let reason = format!("задача «{}» уже не действует", task.title);
        return Err(AppError::Text(StatusCode::CONFLICT, reason));
    }
    let events = &state.centrifuge;
    events
        .publish_lifecycle(chats, "schedule_changed", chat.id)
        .await;
    Ok(StatusCode::OK)
}
