//! Git проектов по smart HTTP для станций: `GET/POST /git/<id>.git/...` —
//! `git http-backend` (CGI) над bare-репозиторием проекта в ядре.
//!
//! Вход — не токен SSO, а доступ команды агента (`user::Station`): рантайм
//! выдаёт его на время команды от имени пользователя агента. Права — права этого пользователя: клонировать
//! и тянуть может любой (видимость открытая), пушить — член команды проекта
//! (и глобальный админ); деактивированный не пушит. Бот-админ не пушит никогда, в каких бы
//! командах он ни состоял: он даёт ресурсы, а код в проект приносят боты команды. Репозиторий проекта настроек остался от прежнего
//! проекта кластера и станциям закрыт: его как будто нет. Отказ — текстом
//! (`text/plain`): git показывает его агенту строкой `remote: …`.

use std::process::Stdio;

use axum::{
    body::Body,
    extract::{Path, Request, State},
    http::{header, HeaderValue, StatusCode},
    response::Response,
};
use futures_util::StreamExt;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use super::{can_write_from_station, AppError, AppState, Station};
use crate::access::is_admin_bot;

pub(super) async fn git_http(
    station: Station,
    State(state): State<AppState>,
    Path((repo, rest)): Path<(String, String)>,
    request: Request,
) -> Result<Response, AppError> {
    let project_id: Option<i64> = repo.strip_suffix(".git").and_then(|id| id.parse().ok());
    let project_id = project_id.ok_or(StatusCode::NOT_FOUND)?;
    let project = state.platform.get_project(project_id).await?;
    let no_git = || {
        let reason = "у проекта нет git-репозитория в ядре";
        AppError::Text(StatusCode::NOT_FOUND, reason.into())
    };
    let project = project.filter(|p| p.has_git && !p.is_settings);
    let project = project.ok_or_else(no_git)?;
    let query = request.uri().query().unwrap_or("").to_string();
    let push = rest == "git-receive-pack"
        || (rest == "info/refs" && query.split('&').any(|p| p == "service=git-receive-pack"));
    let user_name = state.chat_store.user_name(station.user_id).await?;
    if push {
        let name = &project.name;
        let refused = if project.frozen {
            Some(format!(
                "проект «{name}» заморожен — его можно только читать"
            ))
        } else if is_admin_bot(&state.platform, station.user_id).await {
            Some(
                "бот-админ не меняет код проектов — эту работу делает бот команды проекта"
                    .to_string(),
            )
        } else if !can_write_from_station(&state, project_id, &station).await {
            Some(format!(
                "@{user_name} не в команде проекта «{name}» — пушить в его репозиторий может \
                 только команда проекта"
            ))
        } else {
            None
        };
        if let Some(reason) = refused {
            let reason = format!("push запрещён: {reason}");
            return Err(AppError::Text(StatusCode::FORBIDDEN, reason));
        }
    }
    http_backend(&state, project_id, &rest, &query, &user_name, request)
        .await
        .map_err(|e| AppError::internal(format!("git http-backend {repo}/{rest}: {e}")))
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
    let stream = futures_util::stream::unfold(reader, |mut reader| async move {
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
