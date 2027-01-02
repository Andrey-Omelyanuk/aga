//! Подключения к LLM и дефолтная LLM.

use super::*;

/// Параметры генерации подключения: сохраняются и отдаются, мусор — 400.
#[tokio::test]
async fn llm_connection_generation_params_validated_and_returned() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let base = |extra: Value| {
        let mut v = json!({"name": "o", "api_url": "http://l/v1", "model_name": "m"});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        v
    };
    for bad in [
        json!({"max_tokens": 0}),
        json!({"max_tokens": 2_000_000}),
        json!({"temperature": 2.5}),
        json!({"temperature": -0.1}),
    ] {
        let (status, _) = admin.post("/llms", base(bad.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (status, body) = admin
        .post(
            "/llms",
            base(json!({"max_tokens": 8192, "temperature": 0.2})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"max_tokens\":8192"), "{body}");
    assert!(body.contains("\"temperature\":0.2"), "{body}");
}

#[tokio::test]
async fn created_llm_connection_listed_via_api() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let (status, body) = admin
        .post(
            "/llms",
            json!({
                "name": "ollama",
                "api_url": "http://llm:11434/v1",
                "api_key": "secret-key",
                "model_name": "qwen3:0.6b"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("ollama"));
    assert!(body.contains("http://llm:11434/v1"));
    assert!(body.contains("qwen3:0.6b"));
    // Ключ наружу не отдаётся — только признак, что он задан.
    assert!(!body.contains("secret-key"), "{body}");
    assert!(body.contains("\"has_api_key\":true"), "{body}");
    // Созданное подключение видно в списке любому участнику: название,
    // url и модель, но не ключ.
    let alice = alice(&state);
    let (status, body) = alice.get("/llms").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("ollama"));
    assert!(body.contains("http://llm:11434/v1"));
    assert!(body.contains("qwen3:0.6b"));
    assert!(!body.contains("secret-key"), "{body}");
    assert!(!body.contains("\"api_key\""), "{body}");
    // Сам ключ сохранён — агенты ходят с ним.
    let stored = state.platform.list_llm_connections().await.unwrap();
    assert_eq!(stored[0].api_key.as_deref(), Some("secret-key"));
}

/// Какой ключ задан, админ узнаёт по его краям — у LLM и у MCP. Участник их не видит.
#[tokio::test]
async fn only_admin_sees_ends_of_keys() {
    let state = test_state(true).await;
    let admin = admin(&state);
    for (path, spec) in [
        (
            "/llms",
            json!({"api_url": "http://l/v1", "model_name": "m"}),
        ),
        (
            "/mcp-servers",
            json!({"transport": "http", "url": "http://m"}),
        ),
    ] {
        let create = |name: &str, key: &str| {
            let mut spec = spec.clone();
            spec["name"] = json!(name);
            spec["api_key"] = json!(key);
            admin.create(path, spec)
        };
        // Чем ключ короче, тем меньше от него видно: 32, 31, 12 и 11 символов.
        let long = create("long", "sk-proj-9f3c0123456789abcdefa1b2").await;
        let middle = create("middle", "sk-proj-9f3c0123456789abcdea1b2").await;
        let least = create("least", "sk-01234abcd").await;
        let short = create("short", "sk-01234567").await;
        let hint = |who: Client, id: i64| async move {
            let one = parse(&who.get(format!("{path}/{id}")).await.1);
            let all = parse(&who.get(path).await.1);
            let listed = all.as_array().unwrap().iter().find(|c| c["id"] == id);
            assert_eq!(listed.unwrap(), &one);
            assert_eq!(one["has_api_key"], true);
            one["api_key_hint"].clone()
        };
        for (id, seen) in [
            (long, json!("sk-proj-9f3c…a1b2")),
            (middle, json!("…a1b2")),
            (least, json!("…abcd")),
            (short, Value::Null),
        ] {
            assert_eq!(hint(admin.clone(), id).await, seen, "{path}");
            assert_eq!(hint(alice(&state), id).await, Value::Null, "{path}");
        }
    }
}

#[tokio::test]
async fn updated_llm_connection_changes_url_and_key_via_api() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let id = admin
        .create(
            "/llms",
            json!({
                "name": "ollama",
                "api_url": "http://old/v1",
                "api_key": "old-key",
                "model_name": "qwen3:0.6b"
            }),
        )
        .await;
    let (status, body) = admin
        .patch(
            format!("/llms/{id}"),
            json!({
                "name": "ollama2",
                "api_url": "http://new/v1",
                "api_key": "new-key",
                "model_name": "qwen3:1b"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("http://new/v1"));
    assert!(!body.contains("new-key"), "{body}");
    assert!(body.contains("qwen3:1b"));
    assert!(!body.contains("http://old/v1"));
    let key = |state: AppState| async move {
        state
            .platform
            .get_llm_connection(id)
            .await
            .unwrap()
            .unwrap()
            .api_key
    };
    assert_eq!(key(state.clone()).await.as_deref(), Some("new-key"));
    // Форма правки ключа не знает: без поля (или null) ключ остаётся.
    let (status, _) = admin
        .patch(
            format!("/llms/{id}"),
            json!({
                "name": "ollama2",
                "api_url": "http://new/v1",
                "model_name": "qwen3:1b"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(key(state.clone()).await.as_deref(), Some("new-key"));
    // Пустая строка — удалить ключ.
    let (status, body) = admin
        .patch(
            format!("/llms/{id}"),
            json!({
                "name": "ollama2",
                "api_url": "http://new/v1",
                "api_key": "",
                "model_name": "qwen3:1b"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"has_api_key\":false"), "{body}");
    assert_eq!(key(state.clone()).await, None);
}

#[tokio::test]
async fn deleted_llm_connection_disappears_from_list_via_api() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let id = admin
        .create(
            "/llms",
            json!({
                "name": "ollama",
                "api_url": "http://llm:11434/v1",
                "api_key": null,
                "model_name": "qwen3:0.6b"
            }),
        )
        .await;
    let (status, _) = admin.delete(format!("/llms/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = admin.get("/llms").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.contains("ollama"));
    let (status, _) = admin.delete(format!("/llms/{id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn llm_connections_require_authentication() {
    let state = test_state(true).await;
    let client = anonymous(&state);
    let (status, _) = client.get("/llms").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = client
        .post(
            "/llms",
            json!({
                "name": "ollama",
                "api_url": "http://llm:11434/v1",
                "api_key": null,
                "model_name": "qwen3:0.6b"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn default_llm_set_and_cleared_via_api() {
    let state = test_state(true).await;
    let admin = admin(&state);
    let id = admin
        .create(
            "/llms",
            json!({
                "name": "ollama",
                "api_url": "http://llm:11434/v1",
                "api_key": null,
                "model_name": "qwen3:0.6b"
            }),
        )
        .await;
    // Выбор дефолтной LLM: подключение отмечено, снять выбор можно.
    let (status, body) = admin
        .post("/settings/llm-default", json!({ "llm_id": id }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("ollama"));
    let (status, body) = admin.get("/llms").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"is_default\":true"));
    let (status, body) = admin
        .post("/settings/llm-default", json!({ "llm_id": null }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "null");
    let (status, body) = admin.get("/llms").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"is_default\":false"));
    // Несуществующее подключение дефолтным не становится.
    let (status, _) = admin
        .post("/settings/llm-default", json!({ "llm_id": 9999 }))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn default_llm_requires_authentication() {
    let state = test_state(true).await;
    let client = anonymous(&state);
    let (status, _) = client
        .post("/settings/llm-default", json!({ "llm_id": null }))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
