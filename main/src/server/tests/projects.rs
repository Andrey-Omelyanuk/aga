//! Проекты и привязка набора агентов.

use super::*;

#[tokio::test]
async fn participant_sees_all_projects_via_api() {
    let (state, file) = test_state(true).await;
    let headers = auth_headers("alice", &["participant"]);
    let (_, _) = post_json(
        "/projects",
        &headers,
        state.clone(),
        serde_json::json!({"git_url": "https://example.com/a.git"}),
    )
    .await;
    let (status, _) = get("/projects", &headers, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    cleanup(&file).await;
}

#[tokio::test]
async fn participant_creates_project_visible_to_others() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    let (status, _) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({"git_url": "https://example.com/a.git"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Проект виден другому участнику.
    let bob = auth_headers("bob", &["participant"]);
    let (status, body) = get("/projects", &bob, state.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("example.com/a.git"));
    cleanup(&file).await;
}

/// git_url уходит в git clone на станции: мусор и попытки инъекции — 400.
#[tokio::test]
async fn project_with_hostile_git_url_rejected() {
    let (state, file) = test_state(true).await;
    let alice = auth_headers("alice", &["participant"]);
    for bad in [
        "x'; touch /tmp/pwned; echo '",
        "--upload-pack=touch /tmp/pwned",
        "not a url",
    ] {
        let (status, _) = post_json(
            "/projects",
            &alice,
            state.clone(),
            serde_json::json!({ "git_url": bad }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (status, body) = post_json(
        "/projects",
        &alice,
        state.clone(),
        serde_json::json!({ "git_url": " git@github.com:a/b.git " }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("\"git_url\":\"git@github.com:a/b.git\""),
        "{body}"
    );
    cleanup(&file).await;
}
