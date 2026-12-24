//! Внешний репозиторий проекта (оригинал): инструменты агента-админа, о которых
//! обычный агент не знает.

use std::path::Path;

use super::stations::{project_of, tool};
use super::*;
use crate::platform::ProjectAction;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=x", "-c", "user.email=x@x"])
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn head(repo: &Path, branch: &str) -> String {
    let name = format!("refs/heads/{branch}");
    git(repo, &["rev-parse", "--verify", "-q", &name])
}

/// Коммит в `main` репозитория `repo` поверх `base` (None — своя история).
fn commit(repo: &Path, file: &str, base: Option<&Path>) {
    let work = tempfile::tempdir().unwrap();
    let work = work.path();
    git(work, &["init", "-q", "-b", "main"]);
    if let Some(base) = base {
        git(work, &["fetch", "-q", &base.to_string_lossy(), "main"]);
        git(work, &["reset", "-q", "--hard", "FETCH_HEAD"]);
    }
    std::fs::write(work.join(file), file).unwrap();
    git(work, &["add", "-A"]);
    git(work, &["commit", "-q", "-m", file]);
    let repo = repo.to_string_lossy();
    git(work, &["push", "-q", "-f", &repo, "HEAD:refs/heads/main"]);
}

struct Fixture {
    runtime: AgentRuntime,
    alice: i64,
    chat_id: i64,
    project: i64,
    platform: PlatformStore,
    chat: ChatStore,
    /// Репозиторий проекта в ядре.
    core: std::path::PathBuf,
    /// Оригинал: пустой bare-репозиторий.
    original: std::path::PathBuf,
}

/// Проект чата с git в ядре (`main` с одним коммитом) и пустым оригиналом.
async fn with_original() -> Fixture {
    let (runtime, alice, chat_id, platform, chat) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    runtime.git.create(project).await.unwrap();
    runtime
        .git
        .seed_files(project, &[("README.md", "app")])
        .await
        .unwrap();
    platform.set_project_git(project).await.unwrap();
    let original = temp_path("original");
    std::fs::create_dir_all(&original).unwrap();
    git(&original, &["init", "-q", "--bare", "-b", "main"]);
    platform
        .set_project_external(project, Some(&original.to_string_lossy()), None)
        .await
        .unwrap();
    Fixture {
        core: runtime.git.repo_path(project),
        runtime,
        alice,
        chat_id,
        project,
        platform,
        chat,
        original,
    }
}

impl Fixture {
    async fn call(&self, is_admin: bool, name: &str, args: Value) -> String {
        tool(
            &self.runtime,
            self.alice,
            self.chat_id,
            is_admin,
            name,
            args,
        )
        .await
    }

    async fn history(&self) -> Vec<(String, ProjectAction, String)> {
        let entries = self.platform.project_history(self.project).await.unwrap();
        entries
            .into_iter()
            .map(|e| (e.actor_name, e.action, e.detail))
            .collect()
    }
}

#[tokio::test]
async fn admin_agent_sends_branch_to_original() {
    let f = with_original().await;
    let answer = f
        .call(true, "push_external", json!({"branch": "main"}))
        .await;
    assert!(answer.starts_with("Ветка main отправлена"), "{answer}");
    assert!(!head(&f.core, "main").is_empty());
    assert_eq!(head(&f.original, "main"), head(&f.core, "main"));
    assert!(f
        .history()
        .await
        .contains(&("alice".into(), ProjectAction::Pushed, "main".into())));
}

#[tokio::test]
async fn admin_agent_pulls_branch_from_original() {
    let f = with_original().await;
    commit(&f.original, "upstream.txt", Some(&f.core));
    let answer = f
        .call(true, "pull_external", json!({"branch": "main"}))
        .await;
    assert!(answer.starts_with("Ветка main оригинала"), "{answer}");
    assert_eq!(head(&f.core, "main"), head(&f.original, "main"));
    assert!(f
        .history()
        .await
        .contains(&("alice".into(), ProjectAction::Pulled, "main".into())));
}

#[tokio::test]
async fn diverged_branch_is_neither_pulled_nor_sent() {
    let f = with_original().await;
    commit(&f.original, "other.txt", None);
    let (ours, theirs) = (head(&f.core, "main"), head(&f.original, "main"));
    for name in ["pull_external", "push_external"] {
        let answer = f.call(true, name, json!({"branch": "main"})).await;
        assert!(answer.starts_with("Отказ"), "{answer}");
        assert!(answer.contains("pull_external с into"), "{answer}");
    }
    assert_eq!(head(&f.core, "main"), ours);
    assert_eq!(head(&f.original, "main"), theirs);
    assert_eq!(f.history().await, []);
}

#[tokio::test]
async fn diverged_original_is_pulled_into_another_branch() {
    let f = with_original().await;
    commit(&f.original, "other.txt", None);
    let ours = head(&f.core, "main");
    let args = json!({"branch": "main", "into": "original-main"});
    let answer = f.call(true, "pull_external", args).await;
    assert!(answer.contains("в ветку original-main ядра"), "{answer}");
    assert_eq!(head(&f.core, "original-main"), head(&f.original, "main"));
    assert_eq!(head(&f.core, "main"), ours);
}

#[tokio::test]
async fn admin_agent_sees_how_core_and_original_differ() {
    let f = with_original().await;
    let list = f.call(true, "external_repo", json!({})).await;
    assert!(list.contains("- main: ядро"), "{list}");
    assert!(list.contains("в оригинале нет"), "{list}");
    f.call(true, "push_external", json!({"branch": "main"}))
        .await;
    let list = f.call(true, "external_repo", json!({})).await;
    assert!(list.contains("- main: совпадает"), "{list}");
    commit(&f.original, "upstream.txt", Some(&f.core));
    git(&f.original, &["branch", "release", "main"]);
    let list = f.call(true, "external_repo", json!({})).await;
    assert!(list.contains("- main: различается"), "{list}");
    assert!(list.contains("- release: оригинал"), "{list}");
}

#[tokio::test]
async fn call_by_ordinary_agent_changes_nothing() {
    let f = with_original().await;
    for name in crate::workstation::EXTERNAL_TOOLS {
        let answer = f.call(false, name, json!({"branch": "main"})).await;
        assert_eq!(answer, format!("Отказ: неизвестный инструмент `{name}`"));
    }
    assert_eq!(head(&f.original, "main"), "");
}

/// Что уходит модели: инструменты и инструкция прогона.
async fn request_to_model(f: &Fixture, is_admin: bool) -> String {
    let (api_url, bodies) = mock_llm(vec!["Готово"]).await;
    use_llm(&f.platform, &format!("admin-{is_admin}"), api_url).await;
    let agent = f.platform.agent_for_user(f.alice).await.unwrap().unwrap();
    f.platform
        .set_agent_admin(agent.id, is_admin)
        .await
        .unwrap();
    let bob = user_id(&f.chat, "bob").await;
    let msg = say(&f.chat, f.chat_id, bob, "@alice привет").await;
    assert!(f.runtime.handle_message(msg.id).await);
    let bodies = bodies.lock().unwrap();
    bodies[0].to_string()
}

#[tokio::test]
async fn only_admin_agent_knows_about_original() {
    let f = with_original().await;
    let address = f.original.to_string_lossy().to_string();
    let ordinary = request_to_model(&f, false).await;
    assert!(ordinary.contains("publish_app"));
    for hidden in ["_external", "external_repo", "ригинал", address.as_str()] {
        assert!(!ordinary.contains(hidden), "{hidden}");
    }
    let admin = request_to_model(&f, true).await;
    for known in ["push_external", "pull_external", address.as_str()] {
        assert!(admin.contains(known), "{known}");
    }
}

#[tokio::test]
async fn key_and_token_from_address_are_not_shown() {
    let f = with_original().await;
    let url = "http://tok-in-url@127.0.0.1:1/app.git";
    f.platform
        .set_project_external(f.project, Some(url), Some("s3cret-key"))
        .await
        .unwrap();
    for name in crate::workstation::EXTERNAL_TOOLS {
        let answer = f.call(true, name, json!({"branch": "main"})).await;
        assert!(answer.starts_with("Отказ"), "{answer}");
        assert!(!answer.contains("tok-in-url"), "{answer}");
        assert!(!answer.contains("s3cret-key"), "{answer}");
    }
    let sent = request_to_model(&f, true).await;
    assert!(sent.contains("127.0.0.1:1/app.git"));
    assert!(!sent.contains("tok-in-url") && !sent.contains("s3cret-key"));
}

#[tokio::test]
async fn project_without_original_is_refused_with_reason() {
    let f = with_original().await;
    f.platform
        .set_project_external(f.project, None, None)
        .await
        .unwrap();
    let answer = f
        .call(true, "push_external", json!({"branch": "main"}))
        .await;
    assert!(answer.contains("не задан адрес"), "{answer}");
}

#[tokio::test]
async fn frozen_project_does_not_pull_from_original() {
    let f = with_original().await;
    commit(&f.original, "upstream.txt", Some(&f.core));
    f.platform
        .set_project_frozen(f.project, true)
        .await
        .unwrap();
    let before = head(&f.core, "main");
    let answer = f
        .call(true, "pull_external", json!({"branch": "main"}))
        .await;
    assert!(answer.contains("заморожен"), "{answer}");
    assert_eq!(head(&f.core, "main"), before);
}
