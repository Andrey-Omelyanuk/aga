//! Роутер целиком: гейт токена, аноним без SSO, права админа на настройки
//! платформы, удалённые ручки.

use super::*;

#[tokio::test]
async fn invalid_token_rejected_by_api() {
    let state = test_state(true).await;
    let client = bearer(&state, "not.a.jwt");
    let (status, _) = client.get("/projects").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn anonymous_superuser_works_without_sso() {
    let state = test_state(false).await;
    let client = anonymous(&state);
    // Без SSO списки работают — ручки не требуют токена.
    let (status, _) = client.get("/projects").await;
    assert_eq!(status, StatusCode::OK);
}

/// Настройки платформы меняет только админ: участник читает список
/// подключений и MCP-серверов, но не создаёт, не правит и не удаляет их,
/// не меняет дефолтную LLM и не удаляет проекты.
#[tokio::test]
async fn participant_cannot_change_platform_settings() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let alice = alice(&state);
    let llm = json!({
        "name": "ollama", "api_url": "http://llm/v1", "api_key": "k", "model_name": "m"
    });
    let mcp = json!({"name": "gh", "transport": "http", "url": "http://mcp"});
    let llm_id = admin.create("/llms", llm.clone()).await;
    let mcp_id = admin.create("/mcp-servers", mcp.clone()).await;

    let forbidden = [
        alice.post("/llms", llm.clone()).await.0,
        alice.patch(format!("/llms/{llm_id}"), llm.clone()).await.0,
        alice.delete(format!("/llms/{llm_id}")).await.0,
        alice
            .post("/settings/llm-default", json!({"llm_id": llm_id}))
            .await
            .0,
        alice.post("/mcp-servers", mcp.clone()).await.0,
        alice
            .patch(format!("/mcp-servers/{mcp_id}"), mcp.clone())
            .await
            .0,
        alice.delete(format!("/mcp-servers/{mcp_id}")).await.0,
    ];
    assert!(
        forbidden.iter().all(|s| *s == StatusCode::FORBIDDEN),
        "{forbidden:?}"
    );
    // Читать участнику можно — без ключей.
    let (status, body) = alice.get("/mcp-servers").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"has_api_key\":false"), "{body}");
    let (status, _) = alice.get("/llms").await;
    assert_eq!(status, StatusCode::OK);
}

/// Гейт роутера: без токена при включённом SSO закрыто всё, кроме входа и
/// пробы живости; неизвестный путь — 404, а не 401.
#[tokio::test]
async fn every_route_except_auth_and_healthz_requires_token() {
    let state = test_state(true).await;
    let none = anonymous(&state);
    for uri in [
        "/trace/some-task",
        "/chats/1",
        "/projects",
        "/llms",
        "/mcp-servers",
        "/workstations",
        // git станций — без доступа команды агента тоже 401.
        "/git/1.git/info/refs?service=git-upload-pack",
    ] {
        let (status, _) = none.get(uri).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (status, body) = none.get("/healthz").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "ok"));
    let (status, _) = none.get("/no-such-route").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // С токеном трасса доступна (здесь — 404: её нет).
    let alice = alice(&state);
    let (status, _) = alice.get("/trace/some-task").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn role_endpoints_removed() {
    let state = test_state(true).await;
    let alice = alice(&state);
    // Глобальные роли и ручная настройка ролей проекта исчезли.
    let (status, _) = alice.get("/roles").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = alice.get("/projects/1/roles").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = alice
        .post("/projects/1/roles", json!({ "active_roles": ["dev"] }))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
