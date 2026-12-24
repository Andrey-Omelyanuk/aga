//! Роутер целиком: гейт токена, аноним без SSO, права админа на настройки
//! платформы, удалённые ручки.

use super::*;

#[tokio::test]
async fn invalid_token_rejected_by_api() {
    let state = test_state(true).await;
    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::AUTHORIZATION,
        "Bearer not.a.jwt".parse().unwrap(),
    );
    let (status, _) = get("/projects", &headers, &state).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn anonymous_superuser_works_without_sso() {
    let state = test_state(false).await;
    let headers = HeaderMap::new();
    // Без SSO списки работают — ручки не требуют токена.
    let (status, _) = get("/projects", &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
}

/// Настройки платформы меняет только админ: участник читает список
/// подключений и MCP-серверов, но не создаёт, не правит и не удаляет их,
/// не меняет дефолтную LLM и не удаляет проекты.
#[tokio::test]
async fn participant_cannot_change_platform_settings() {
    let state = test_state(true).await;
    let admin = auth_headers("bob", &["admin"]);
    let alice = alice();
    let llm = json!({
        "name": "ollama", "api_url": "http://llm/v1", "api_key": "k", "model_name": "m"
    });
    let mcp = json!({"name": "gh", "transport": "http", "url": "http://mcp"});
    let (_, body) = post_json("/llms", &admin, &state, llm.clone()).await;
    let llm_id = parse(&body)["id"].as_i64().unwrap();
    let (_, body) = post_json("/mcp-servers", &admin, &state, mcp.clone()).await;
    let mcp_id = parse(&body)["id"].as_i64().unwrap();

    let forbidden = [
        post_json("/llms", &alice, &state, llm.clone()).await.0,
        patch_json(&format!("/llms/{llm_id}"), &alice, &state, llm.clone())
            .await
            .0,
        delete_json(&format!("/llms/{llm_id}"), &alice, &state)
            .await
            .0,
        post_json(
            "/settings/llm-default",
            &alice,
            &state,
            json!({"llm_id": llm_id}),
        )
        .await
        .0,
        post_json("/mcp-servers", &alice, &state, mcp.clone())
            .await
            .0,
        patch_json(
            &format!("/mcp-servers/{mcp_id}"),
            &alice,
            &state,
            mcp.clone(),
        )
        .await
        .0,
        delete_json(&format!("/mcp-servers/{mcp_id}"), &alice, &state)
            .await
            .0,
    ];
    assert!(
        forbidden.iter().all(|s| *s == StatusCode::FORBIDDEN),
        "{forbidden:?}"
    );
    // Читать участнику можно — без ключей.
    let (status, body) = get("/mcp-servers", &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"has_api_key\":false"), "{body}");
    let (status, _) = get("/llms", &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
}

/// Гейт роутера: без токена при включённом SSO закрыто всё, кроме входа и
/// пробы живости; неизвестный путь — 404, а не 401.
#[tokio::test]
async fn every_route_except_auth_and_healthz_requires_token() {
    let state = test_state(true).await;
    let none = HeaderMap::new();
    for uri in [
        "/trace/some-task",
        "/messages/1/artifacts",
        "/projects",
        "/llms",
        "/mcp-servers",
        "/workstations",
        // git станций — без доступа команды агента тоже 401.
        "/git/1.git/info/refs?service=git-upload-pack",
    ] {
        let (status, _) = get(uri, &none, &state).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (status, body) = get("/healthz", &none, &state).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "ok"));
    let (status, _) = get("/no-such-route", &none, &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // С токеном трасса и артефакты доступны (здесь — 404: их нет).
    let alice = alice();
    let (status, _) = get("/trace/some-task", &alice, &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get("/messages/1/artifacts", &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn role_endpoints_removed() {
    let state = test_state(true).await;
    let headers = alice();
    // Глобальные роли и ручная настройка ролей проекта исчезли.
    let (status, _) = get("/roles", &headers, &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get("/projects/1/roles", &headers, &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = post_json(
        "/projects/1/roles",
        &headers,
        &state,
        json!({ "active_roles": ["dev"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
