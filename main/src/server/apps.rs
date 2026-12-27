//! Опубликованные приложения (зачем и как — `apps.rs`): прокси по хосту запроса
//! и список публикаций проекта.
//!
//! # Прокси (`by_host`)
//!
//! Самый внешний слой роутера: хост из зоны публикаций — запрос целиком (путь,
//! тело, заголовки, `OPTIONS`) уходит в приложение, до API ядра, его CORS и
//! гейта токена он не доходит. Входа нет: ссылка не секрет, её открывают и
//! люди извне. Имени нет среди публикаций — 404, приложение не отвечает — 502;
//! обе страницы для людей. Соединение с приложением — своё на каждый запрос;
//! `Upgrade` (WebSocket) после ответа 101 — труба байтов в обе стороны.
//!
//! `GET /projects/:id/apps` — публикации проекта любому участнику: ссылка,
//! станция, порт и отвечает ли приложение сейчас.

use std::time::Duration;

use axum::{
    body::Body,
    extract::{Path, Request, State},
    http::{
        header::{self, HeaderName},
        uri::PathAndQuery,
        HeaderMap, HeaderValue, StatusCode, Uri, Version,
    },
    middleware::Next,
    response::{Html, IntoResponse, Response},
    Json,
};
use hyper_util::rt::TokioIo;
use serde::Serialize;
use tokio::net::TcpStream;

use super::projects::visible_project;
use super::{AppError, AppState, User};
use crate::platform::Publication;

/// Сколько ждать соединения с приложением: под рядом, а несуществующий порт
/// отказывает сразу — дольше молчит только недоступная станция.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

type BoxError = Box<dyn std::error::Error + Send + Sync>;

pub(super) async fn by_host(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .or_else(|| request.uri().host());
    match host.and_then(|h| state.apps_zone.name_in(h)) {
        Some(name) => open(&state, &name, request).await,
        None => next.run(request).await,
    }
}

async fn open(state: &AppState, name: &str, request: Request) -> Response {
    let app = match state.platform.publication(name).await {
        Ok(Some(app)) => app,
        Ok(None) => return page(StatusCode::NOT_FOUND, "Здесь ничего не опубликовано."),
        Err(e) => {
            tracing::error!("публикация {name}: {e}");
            return page(StatusCode::INTERNAL_SERVER_ERROR, "Внутренняя ошибка.");
        }
    };
    match proxy(state, &app, request).await {
        Ok(response) => response,
        Err(e) => {
            tracing::debug!("публикация {name} не отвечает: {e}");
            page(
                StatusCode::BAD_GATEWAY,
                &format!("Приложение «{name}» опубликовано, но сейчас не отвечает."),
            )
        }
    }
}

/// Страница вместо приложения. `text` — без чужих данных: имя сюда попадает,
/// только если такая публикация есть.
fn page(status: StatusCode, text: &str) -> Response {
    let html = format!(
        "<!doctype html><html lang=\"ru\"><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\"><title>{text}</title>\
         <body style=\"font:16px system-ui;margin:20vh auto;max-width:32rem;padding:0 1rem\">\
         <p>{text}</p></body></html>"
    );
    (status, Html(html)).into_response()
}

async fn connect(state: &AppState, app: &Publication) -> Result<TcpStream, BoxError> {
    let station = state.chat_store.get_workstation(app.workstation_id).await?;
    let pod = station.ok_or("станции публикации нет")?.pod;
    let host = (state.station_host)(&state.cluster, &pod);
    let connecting = TcpStream::connect((host.as_str(), app.port));
    Ok(tokio::time::timeout(CONNECT_TIMEOUT, connecting).await??)
}

async fn proxy(
    state: &AppState,
    app: &Publication,
    mut request: Request,
) -> Result<Response, BoxError> {
    let stream = connect(state, app).await?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(async move {
        if let Err(e) = connection.with_upgrades().await {
            tracing::debug!("соединение с приложением: {e}");
        }
    });

    let upgrade = upgrade_of(request.headers());
    let client = upgrade.is_some().then(|| hyper::upgrade::on(&mut request));
    strip_hop_by_hop(request.headers_mut());
    if let Some(protocol) = upgrade {
        let headers = request.headers_mut();
        headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
        headers.insert(header::UPGRADE, protocol);
    }
    // TLS снимают до стенда, и ingress об этом не знает: настоящую схему
    // приложению говорит зона. Без неё его абсолютные ссылки вели бы на http.
    if let Ok(scheme) = HeaderValue::from_str(state.apps_zone.scheme()) {
        request
            .headers_mut()
            .insert(HeaderName::from_static("x-forwarded-proto"), scheme);
    }
    let path = request
        .uri()
        .path_and_query()
        .cloned()
        .unwrap_or_else(|| PathAndQuery::from_static("/"));
    *request.uri_mut() = Uri::from(path);
    *request.version_mut() = Version::HTTP_11;

    let mut response = sender.send_request(request).await?;
    if response.status() == StatusCode::SWITCHING_PROTOCOLS {
        let client = client.ok_or("приложение сменило протокол без просьбы")?;
        let app = hyper::upgrade::on(&mut response);
        tokio::spawn(async move {
            let piped = async {
                let (client, app) = tokio::try_join!(client, app)?;
                tokio::io::copy_bidirectional(&mut TokioIo::new(client), &mut TokioIo::new(app))
                    .await?;
                Ok::<_, BoxError>(())
            };
            if let Err(e) = piped.await {
                tracing::debug!("WebSocket приложения: {e}");
            }
        });
    } else {
        strip_hop_by_hop(response.headers_mut());
    }
    Ok(response.map(Body::new))
}

/// Протокол, на который клиент просит перейти (`Connection: upgrade`).
fn upgrade_of(headers: &HeaderMap) -> Option<HeaderValue> {
    let asked = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|v| v.trim().eq_ignore_ascii_case("upgrade"));
    headers.get(header::UPGRADE).filter(|_| asked).cloned()
}

/// Убрать заголовки одного соединения (RFC 9110, 7.6.1): у ядра с клиентом и с
/// приложением соединения разные.
fn strip_hop_by_hop(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    for name in named {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-connection",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
}

/// Публикация на странице проекта.
#[derive(Serialize)]
pub struct AppView {
    pub name: String,
    pub url: String,
    pub workstation_id: i64,
    pub port: u16,
    /// Приложение сейчас принимает соединения.
    pub responds: bool,
}

pub(super) async fn project_apps(
    User(user_id): User,
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
) -> Result<Json<Vec<AppView>>, AppError> {
    visible_project(&state, project_id, user_id).await?;
    let apps = state.platform.publications().await?;
    let views = apps
        .into_iter()
        .filter(|app| app.project_id == project_id)
        .map(|app| {
            let state = &state;
            async move {
                AppView {
                    responds: connect(state, &app).await.is_ok(),
                    url: state.apps_zone.link(&app.name),
                    name: app.name,
                    workstation_id: app.workstation_id,
                    port: app.port,
                }
            }
        });
    Ok(Json(futures_util::future::join_all(views).await))
}
