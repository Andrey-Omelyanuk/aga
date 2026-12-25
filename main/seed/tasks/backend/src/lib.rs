//! API списка задач. Схема БД — в `migrations/`, описание ручек — в README.

use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

/// Миграции по порядку; номер последней применённой — `user_version` базы.
const MIGRATIONS: &[&str] = &[include_str!("../migrations/001_tasks.sql")];

#[derive(Debug, Serialize)]
struct Task {
    id: i64,
    title: String,
    done: bool,
}

#[derive(Deserialize)]
struct NewTask {
    title: String,
}

#[derive(Deserialize)]
struct TaskPatch {
    title: Option<String>,
    done: Option<bool>,
}

enum ApiError {
    BadRequest(&'static str),
    NotFound,
    Db(rusqlite::Error),
}

impl From<rusqlite::Error> for ApiError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Db(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, error) = match self {
            Self::BadRequest(error) => (StatusCode::BAD_REQUEST, error),
            Self::NotFound => (StatusCode::NOT_FOUND, "нет такой задачи"),
            Self::Db(error) => {
                eprintln!("ошибка базы: {error}");
                (StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка")
            }
        };
        (status, Json(serde_json::json!({ "error": error }))).into_response()
    }
}

#[derive(Clone)]
struct Db(Arc<Mutex<Connection>>);

impl Db {
    /// Паника в другом запросе базу не портит — берём соединение и после неё.
    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Открыть базу и применить недостающие миграции.
pub fn open(path: &str) -> rusqlite::Result<Connection> {
    let mut db = Connection::open(path)?;
    let applied: usize = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(applied) {
        let tx = db.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i + 1)?;
        tx.commit()?;
    }
    Ok(db)
}

pub fn app(db: Connection) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/tasks", get(list).post(create))
        .route("/api/tasks/{id}", patch(update).delete(remove))
        .with_state(Db(Arc::new(Mutex::new(db))))
}

const COLUMNS: &str = "id, title, done";

fn task(row: &Row) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        title: row.get(1)?,
        done: row.get(2)?,
    })
}

fn find(db: &Connection, id: i64) -> Result<Task, ApiError> {
    let sql = format!("SELECT {COLUMNS} FROM tasks WHERE id = ?");
    db.query_row(&sql, [id], task)
        .optional()?
        .ok_or(ApiError::NotFound)
}

fn valid_title(title: &str) -> Result<&str, ApiError> {
    match title.trim() {
        "" => Err(ApiError::BadRequest("название не может быть пустым")),
        title => Ok(title),
    }
}

async fn health(State(db): State<Db>) -> Result<&'static str, ApiError> {
    db.lock().query_row("SELECT 1", [], |_| Ok(()))?;
    Ok("ok")
}

async fn list(State(db): State<Db>) -> Result<Json<Vec<Task>>, ApiError> {
    let db = db.lock();
    let mut query = db.prepare(&format!("SELECT {COLUMNS} FROM tasks ORDER BY id"))?;
    let tasks = query.query_map([], task)?.collect::<Result<_, _>>()?;
    Ok(Json(tasks))
}

async fn create(
    State(db): State<Db>,
    Json(new): Json<NewTask>,
) -> Result<(StatusCode, Json<Task>), ApiError> {
    let title = valid_title(&new.title)?;
    let db = db.lock();
    db.execute("INSERT INTO tasks (title) VALUES (?)", [title])?;
    Ok((
        StatusCode::CREATED,
        Json(find(&db, db.last_insert_rowid())?),
    ))
}

async fn update(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(change): Json<TaskPatch>,
) -> Result<Json<Task>, ApiError> {
    let title = change.title.as_deref().map(valid_title).transpose()?;
    let db = db.lock();
    db.execute(
        "UPDATE tasks SET title = coalesce(?, title), done = coalesce(?, done) WHERE id = ?",
        params![title, change.done, id],
    )?;
    Ok(Json(find(&db, id)?))
}

async fn remove(State(db): State<Db>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    match db.lock().execute("DELETE FROM tasks WHERE id = ?", [id])? {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use serde_json::{json, Value};
    use tower::ServiceExt;

    fn test_app() -> Router {
        app(open(":memory:").unwrap())
    }

    async fn call(app: &Router, method: &str, path: &str, body: Value) -> (u16, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn created_task_is_listed() {
        let app = test_app();
        let milk = json!({"id": 1, "title": "Молоко", "done": false});
        let created = call(&app, "POST", "/api/tasks", json!({"title": " Молоко "})).await;
        assert_eq!(created, (201, milk.clone()));
        let listed = call(&app, "GET", "/api/tasks", Value::Null).await;
        assert_eq!(listed, (200, json!([milk])));
    }

    #[tokio::test]
    async fn empty_title_is_rejected() {
        let app = test_app();
        let (status, body) = call(&app, "POST", "/api/tasks", json!({"title": "  "})).await;
        assert_eq!(status, 400);
        assert_eq!(body["error"], "название не может быть пустым");
    }

    #[tokio::test]
    async fn patch_changes_only_given_fields() {
        let app = test_app();
        call(&app, "POST", "/api/tasks", json!({"title": "Молоко"})).await;
        let (status, body) = call(&app, "PATCH", "/api/tasks/1", json!({"done": true})).await;
        assert_eq!(status, 200);
        assert_eq!(body, json!({"id": 1, "title": "Молоко", "done": true}));
    }

    #[tokio::test]
    async fn deleted_task_is_gone() {
        let app = test_app();
        call(&app, "POST", "/api/tasks", json!({"title": "Молоко"})).await;
        for expected in [204, 404] {
            let (status, _) = call(&app, "DELETE", "/api/tasks/1", Value::Null).await;
            assert_eq!(status, expected);
        }
        let (status, _) = call(&app, "PATCH", "/api/tasks/1", json!({"done": true})).await;
        assert_eq!(status, 404);
    }

    #[tokio::test]
    async fn health_answers() {
        assert_eq!(
            call(&test_app(), "GET", "/health", Value::Null).await.0,
            200
        );
    }
}
