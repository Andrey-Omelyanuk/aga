//! Git проектов по smart HTTP для станций: `GET/POST /git/<id>.git/...` —
//! `git http-backend` (CGI) над bare-репозиторием проекта в ядре.
//!
//! Вход — не токен SSO, а доступ команды агента (`Authorization: Bearer`,
//! `ChatStore::station_token_user`): рантайм выдаёт его на время команды от
//! имени пользователя агента. Права — права этого пользователя: клонировать
//! и тянуть может любой (видимость открытая), пушить — член команды проекта
//! (и глобальный админ); деактивированный не пушит. Отказ — текстом
//! (`text/plain`): git показывает его агенту строкой `remote: …`.

use std::process::Stdio;

use axum::{
    body::Body,
    extract::{Path, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use futures::StreamExt;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use super::AppState;

/// Отказ текстом: git покажет его строкой `remote: …`.
fn refuse(code: StatusCode, text: &str) -> Response {
    (
        code,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("{text}\n"),
    )
        .into_response()
}

/// Пользователь доступа команды из `Authorization: Bearer <токен>`.
async fn station_user(state: &AppState, headers: &HeaderMap) -> Option<i64> {
    let token = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")?
        .trim();
    state
        .chat_store
        .station_token_user(token)
        .await
        .ok()
        .flatten()
}

/// Может ли пользователь пушить в репозиторий проекта: активен и член
/// команды проекта (или глобальный админ) — то же правило, что запись в
/// чаты проекта.
async fn can_push(state: &AppState, project_id: i64, user_id: i64) -> bool {
    if !state.chat_store.is_active(user_id).await.unwrap_or(false) {
        return false;
    }
    if state
        .chat_store
        .is_super_user(user_id)
        .await
        .unwrap_or(false)
    {
        return true;
    }
    crate::access::in_project_team(&state.trace_store, project_id, user_id).await
}

pub(super) async fn git_http(
    State(state): State<AppState>,
    Path((repo, rest)): Path<(String, String)>,
    request: Request,
) -> Response {
    let Some(project_id) = repo
        .strip_suffix(".git")
        .and_then(|id| id.parse::<i64>().ok())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let headers = request.headers().clone();
    let Some(user_id) = station_user(&state, &headers).await else {
        return refuse(
            StatusCode::UNAUTHORIZED,
            "нужен доступ команды агента на станции (AGA_TOKEN): он выдаётся на время команды",
        );
    };
    let project = match state.trace_store.get_project(project_id).await {
        Ok(Some(p)) if p.has_git => p,
        Ok(_) => {
            return refuse(
                StatusCode::NOT_FOUND,
                "у проекта нет git-репозитория в ядре",
            )
        }
        Err(e) => {
            tracing::error!("git: проект {project_id}: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let query = request.uri().query().unwrap_or("").to_string();
    let push = rest == "git-receive-pack"
        || (rest == "info/refs" && query.split('&').any(|p| p == "service=git-receive-pack"));
    let user_name = match state.chat_store.get_user(user_id).await {
        Ok(Some(u)) => u.name,
        _ => format!("#{user_id}"),
    };
    if push && project.frozen {
        return refuse(
            StatusCode::FORBIDDEN,
            &format!(
                "push запрещён: проект «{}» заморожен — его можно только читать",
                project.name
            ),
        );
    }
    if push && !can_push(&state, project_id, user_id).await {
        return refuse(
            StatusCode::FORBIDDEN,
            &format!(
                "push запрещён: @{user_name} не в команде проекта «{}» — пушить в его \
                 репозиторий может только команда проекта",
                project.name
            ),
        );
    }
    match http_backend(&state, project_id, &rest, &query, &user_name, request).await {
        Ok(response) => response,
        Err(e) => {
            tracing::error!("git http-backend {repo}/{rest}: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Запуск `git http-backend` (CGI): тело запроса — в stdin, ответ — из
/// stdout (заголовки CGI, пустая строка, тело — потоком).
async fn http_backend(
    state: &AppState,
    project_id: i64,
    rest: &str,
    query: &str,
    user_name: &str,
    request: Request,
) -> std::io::Result<Response> {
    let (parts, body) = request.into_parts();
    let header = |name: header::HeaderName| {
        parts
            .headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("http-backend")
        .env("GIT_PROJECT_ROOT", state.git.root())
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env(
            "PATH_INFO",
            format!(
                "/{}/{rest}",
                crate::git_host::GitHost::repo_name(project_id)
            ),
        )
        .env("REQUEST_METHOD", parts.method.as_str())
        .env("QUERY_STRING", query)
        .env("CONTENT_TYPE", header(header::CONTENT_TYPE))
        .env("REMOTE_USER", user_name)
        .env("REMOTE_ADDR", "127.0.0.1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let encoding = header(header::CONTENT_ENCODING);
    if !encoding.is_empty() {
        cmd.env("HTTP_CONTENT_ENCODING", encoding);
    }
    let length = header(header::CONTENT_LENGTH);
    if !length.is_empty() {
        cmd.env("CONTENT_LENGTH", length);
    }
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().expect("stdin piped");
    let stdout = child.stdout.take().expect("stdout piped");
    let mut stderr = child.stderr.take().expect("stderr piped");
    // Тело запроса — в stdin потоком (пуш может быть большим).
    tokio::spawn(async move {
        let mut stream = body.into_data_stream();
        while let Some(chunk) = stream.next().await {
            let Ok(chunk) = chunk else { break };
            if stdin.write_all(&chunk).await.is_err() {
                break;
            }
        }
        let _ = stdin.shutdown().await;
    });
    tokio::spawn(async move {
        let mut err = String::new();
        let _ = stderr.read_to_string(&mut err).await;
        let _ = child.wait().await;
        if !err.trim().is_empty() {
            tracing::warn!("git http-backend: {}", err.trim());
        }
    });
    let mut reader = BufReader::new(stdout);
    let mut builder = Response::builder().status(StatusCode::OK);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 {
            break;
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("Status") {
            let code = value
                .split_whitespace()
                .next()
                .and_then(|c| c.parse::<u16>().ok())
                .and_then(|c| StatusCode::from_u16(c).ok())
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            builder = builder.status(code);
        } else if let Ok(v) = HeaderValue::from_str(value) {
            builder = builder.header(name, v);
        }
    }
    let stream = futures::stream::unfold(reader, |mut reader| async move {
        let mut buf = vec![0u8; 64 * 1024];
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<_, std::io::Error>(bytes::Bytes::from(buf)), reader))
            }
        }
    });
    builder
        .body(Body::from_stream(stream))
        .map_err(std::io::Error::other)
}
