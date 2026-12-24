//! Опубликованные приложения через роутер ядра: «станция» — эта машина,
//! приложение — маленький сервер на случайном порту.

use super::*;
use crate::platform::{Publication, Published};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Приложение: на любой запрос отвечает тем, что получил, — своим именем,
/// методом, путём, заголовками и телом. Возвращает порт.
async fn app(name: &'static str) -> (u16, tokio::task::JoinHandle<()>) {
    let echo = move |request: axum::extract::Request| async move {
        let (parts, body) = request.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let headers: Vec<String> = parts
            .headers
            .iter()
            .map(|(k, v)| format!("{k}: {}", v.to_str().unwrap()))
            .collect();
        (
            [("x-app", name)],
            format!(
                "{name}\n{} {}\n{}\n\n{}",
                parts.method,
                parts.uri,
                headers.join("\n"),
                String::from_utf8_lossy(&body)
            ),
        )
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = axum::Router::new().fallback(echo);
    let handle = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (port, handle)
}

/// Порт, на котором никто не слушает.
async fn silent_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

async fn publish(state: &AppState, project_id: i64, name: &str, port: u16) -> Published {
    let app = Publication {
        name: name.into(),
        project_id,
        workstation_id: 1,
        port,
    };
    state.platform.publish(&app, true).await.unwrap()
}

/// Запрос браузера без входа в ага: хост — из ссылки.
async fn open(state: &AppState, host: &str, path: &str) -> (StatusCode, String) {
    let request = Request::builder().uri(path).header("host", host);
    ask(state, request.body(Body::empty()).unwrap()).await
}

async fn ask(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let resp = create_router(state.clone()).oneshot(request).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

#[tokio::test]
async fn link_opens_without_login_to_aga() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (port, server) = app("shop").await;
    publish(&state, project, "shop-demo", port).await;
    // Вход включён: API без токена закрыт, а приложение открывается.
    assert_eq!(open(&state, "api.localhost", "/projects").await.0, 401);
    let (status, body) = open(&state, "shop-demo.app.localhost", "/cart?id=1").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.starts_with("shop\nGET /cart?id=1\n"), "{body}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn unpublished_app_does_not_open_from_outside_station() {
    let (state, file) = test_state(true).await;
    let (_, server) = app("shop").await;
    let (status, body) = open(&state, "shop.app.localhost", "/").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("Здесь ничего не опубликовано"), "{body}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn several_versions_of_project_open_at_once_each_by_its_link() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (v1, first) = app("first").await;
    let (v2, second) = app("second").await;
    publish(&state, project, "shop-v1", v1).await;
    publish(&state, project, "shop-v2", v2).await;
    let (_, body) = open(&state, "shop-v1.app.localhost", "/").await;
    assert!(body.starts_with("first\n"), "{body}");
    let (_, body) = open(&state, "shop-v2.app.localhost", "/").await;
    assert!(body.starts_with("second\n"), "{body}");
    first.abort();
    second.abort();
    cleanup(&file).await;
}

/// Перевод имени — `on_request_name_moves_to_another_version_and_link_stays`
/// (рантайм); здесь — что прежняя ссылка открывает уже новую версию.
#[tokio::test]
async fn moved_name_opens_new_version_by_the_same_link() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (v1, first) = app("first").await;
    let (v2, second) = app("second").await;
    publish(&state, project, "shop", v1).await;
    assert_eq!(publish(&state, project, "shop", v2).await, Published::Moved);
    let (_, body) = open(&state, "shop.app.localhost", "/").await;
    assert!(body.starts_with("second\n"), "{body}");
    first.abort();
    second.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn form_sent_by_link_reaches_app_whole() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (port, server) = app("shop").await;
    publish(&state, project, "shop", port).await;
    // Больше предела тела у ручек API (2 МБ у axum).
    let form = "x".repeat(3 * 1024 * 1024);
    let request = Request::builder()
        .method("POST")
        .uri("/upload")
        .header("host", "shop.app.localhost")
        .header("cookie", "session=1")
        .header("connection", "keep-alive, x-hop")
        .header("x-hop", "1")
        .body(Body::from(form.clone()))
        .unwrap();
    let (status, body) = ask(&state, request).await;
    assert_eq!(status, StatusCode::OK);
    let (head, sent) = body.split_once("\n\n").unwrap();
    assert!(head.starts_with("shop\nPOST /upload\n"), "{head}");
    assert!(head.contains("cookie: session=1"), "{head}");
    // Приложение видит адрес, который открыл человек.
    assert!(head.contains("host: shop.app.localhost"), "{head}");
    assert!(head.contains("x-forwarded-proto: http"), "{head}");
    // Заголовки одного соединения дальше ядра не уходят.
    assert!(!head.contains("x-hop"), "{head}");
    assert!(sent == form, "тело: {} байт", sent.len());
    server.abort();
    cleanup(&file).await;
}

/// Приложение, которое переходит на WebSocket и возвращает байты заглавными.
/// Протокол настоящий (HTTP Upgrade), кадры здесь не важны: ядро их не читает.
async fn upgrading_app() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let head = read_head(&mut socket).await.to_ascii_lowercase();
        assert!(head.contains("connection: upgrade"), "{head}");
        assert!(head.contains("upgrade: websocket"), "{head}");
        assert!(head.contains("sec-websocket-key: abc"), "{head}");
        socket
            .write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\n\
                  Upgrade: websocket\r\nSec-WebSocket-Accept: xyz\r\n\r\n",
            )
            .await
            .unwrap();
        let mut buf = [0u8; 64];
        while let Ok(n @ 1..) = socket.read(&mut buf).await {
            let reply = buf[..n].to_ascii_uppercase();
            socket.write_all(&reply).await.unwrap();
        }
    });
    port
}

/// Заголовки HTTP-сообщения — до пустой строки, не читая дальше.
async fn read_head(socket: &mut tokio::net::TcpStream) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(socket.read_u8().await.unwrap());
    }
    String::from_utf8(head).unwrap()
}

#[tokio::test]
async fn app_websocket_works_by_link() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    publish(&state, project, "shop", upgrading_app().await).await;
    let (url, core) = serve(&state).await;
    let mut socket = tokio::net::TcpStream::connect(url.trim_start_matches("http://"))
        .await
        .unwrap();
    socket
        .write_all(
            b"GET /ws HTTP/1.1\r\nHost: shop.app.localhost\r\nConnection: keep-alive, Upgrade\r\n\
              Upgrade: websocket\r\nSec-WebSocket-Key: abc\r\nSec-WebSocket-Version: 13\r\n\r\n",
        )
        .await
        .unwrap();
    let head = read_head(&mut socket).await.to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 101"), "{head}");
    assert!(head.contains("sec-websocket-accept: xyz"), "{head}");
    // Сообщения идут в обе стороны, пока соединение открыто.
    for word in ["ping", "again"] {
        socket.write_all(word.as_bytes()).await.unwrap();
        let mut reply = vec![0u8; word.len()];
        socket.read_exact(&mut reply).await.unwrap();
        assert_eq!(String::from_utf8(reply).unwrap(), word.to_uppercase());
    }
    core.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn aga_api_is_unavailable_at_publication_address() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (port, server) = app("shop").await;
    publish(&state, project, "shop", port).await;
    let api = [
        "/healthz",
        "/auth/config",
        "/projects",
        "/f/x",
        "/git/1.git/info/refs",
    ];
    for path in api {
        // Публикация отвечает сама — на те же пути, что есть у API.
        let (_, body) = open(&state, "shop.app.localhost", path).await;
        assert!(body.starts_with("shop\n"), "{path}: {body}");
        // Имени нет, имя составное, хост самой зоны — тоже не API.
        for host in [
            "none.app.localhost",
            "a.shop.app.localhost",
            "app.localhost",
        ] {
            let (status, body) = open(&state, host, path).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{host}{path}");
            assert!(body.contains("ничего не опубликовано"), "{host}{path}");
        }
    }
    // Токен ага на адресе публикации API не открывает.
    let mut request = Request::builder()
        .uri("/projects")
        .header("host", "none.app.localhost");
    for (k, v) in &admin() {
        request = request.header(k, v);
    }
    let (status, _) = ask(&state, request.body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn after_unpublish_link_does_not_open() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (port, server) = app("shop").await;
    publish(&state, project, "shop", port).await;
    assert_eq!(open(&state, "shop.app.localhost", "/").await.0, 200);
    assert!(state.platform.unpublish("shop").await.unwrap());
    assert_eq!(open(&state, "shop.app.localhost", "/").await.0, 404);
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn link_to_stopped_app_says_it_does_not_respond() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    publish(&state, project, "shop", silent_port().await).await;
    let (status, body) = open(&state, "shop.app.localhost", "/").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(
        body.contains("Приложение «shop» опубликовано, но сейчас не отвечает"),
        "{body}"
    );
    cleanup(&file).await;
}

#[tokio::test]
async fn publications_made_before_project_freeze_keep_opening() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (port, server) = app("shop").await;
    publish(&state, project, "shop", port).await;
    let (status, body) = post_json(
        &format!("/projects/{project}/frozen"),
        &admin(),
        state.clone(),
        serde_json::json!({ "frozen": true }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(open(&state, "shop.app.localhost", "/").await.0, 200);
    server.abort();
    cleanup(&file).await;
}

/// Публикации проекта, как их видит участник вне его команды.
async fn project_page(state: &AppState, project: i64) -> serde_json::Value {
    let carol = auth_headers("carol", &["participant"]);
    let (status, body) = get(&format!("/projects/{project}/apps"), &carol, state.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn any_participant_sees_project_publications_with_links() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (port, server) = app("shop").await;
    publish(&state, project, "shop-demo", port).await;
    publish(&state, project + 1, "other", port).await;
    assert_eq!(
        project_page(&state, project).await,
        serde_json::json!([{
            "name": "shop-demo",
            "url": "http://shop-demo.app.localhost",
            "workstation_id": 1,
            "port": port,
            "responds": true
        }])
    );
    let (status, _) = get("/projects/999/apps", &alice(), state.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get(
        &format!("/projects/{project}/apps"),
        &HeaderMap::new(),
        state.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn project_page_shows_which_publications_do_not_respond() {
    let (state, file) = test_state(true).await;
    let (project, _) = project_with_session(&state).await;
    let (port, server) = app("shop").await;
    publish(&state, project, "live", port).await;
    publish(&state, project, "stopped", silent_port().await).await;
    let page = project_page(&state, project).await;
    let responds: Vec<(&str, bool)> = page
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["name"].as_str().unwrap(),
                a["responds"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(responds, [("live", true), ("stopped", false)]);
    server.abort();
    cleanup(&file).await;
}

/// Стенд с внешним доменом публикаций.
async fn external_state() -> (AppState, std::path::PathBuf) {
    let (mut state, file) = test_state(true).await;
    state.apps_zone = crate::apps::Zone::parse("https://apps.example.com").unwrap();
    (state, file)
}

/// DNS и доставку трафика до стенда настраивает внешний админ; дальше запрос
/// приходит с хостом внешнего домена — по нему и открывается приложение.
#[tokio::test]
async fn with_external_domain_link_opens_from_another_computer() {
    let (state, file) = external_state().await;
    let (project, _) = project_with_session(&state).await;
    let (port, server) = app("shop").await;
    publish(&state, project, "shop", port).await;
    let page = project_page(&state, project).await;
    assert_eq!(page[0]["url"], "https://shop.apps.example.com");
    let (status, body) = open(&state, "shop.apps.example.com", "/").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // TLS сняли до стенда — приложение знает, что снаружи https.
    assert!(body.contains("x-forwarded-proto: https"), "{body}");
    server.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn aga_does_not_open_at_external_domain_of_publications() {
    let (state, file) = external_state().await;
    for host in ["api", "dev", "auth", "pub-sub", "aga"] {
        for path in ["/", "/healthz", "/auth/config", "/projects"] {
            let host = format!("{host}.apps.example.com");
            let (status, body) = open(&state, &host, path).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{host}{path}");
            assert!(body.contains("ничего не опубликовано"), "{host}{path}");
        }
    }
    assert_eq!(open(&state, "apps.example.com", "/healthz").await.0, 404);
    // По своему адресу ядро отвечает как раньше.
    assert_eq!(open(&state, "api.localhost", "/healthz").await.0, 200);
    cleanup(&file).await;
}
