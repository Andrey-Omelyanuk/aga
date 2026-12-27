//! Суперадмин и проект кластера: доступ к репозиторию из оболочки и оригиналы
//! любых проектов.

use super::external::{commit, give_original, head};
use super::stations::{ready_station, st, text};
use super::superadmin::{calls, private, Private};
use super::*;
use crate::workstation::Stations;

/// Шаги работы суперадмина в чате: что вывели его команды.
async fn outputs(p: &Private) -> String {
    let messages = p.stand.chat.list_messages(p.chat_id).await.unwrap();
    let steps = messages.into_iter().filter(|m| m.kind == KIND_STEP);
    steps.map(|m| m.hidden).collect::<Vec<_>>().join("\n")
}

/// Клонирует и пушит он на деле — в тестах сервера (`server/tests/cluster_project.rs`).
#[tokio::test]
async fn superadmin_knows_cluster_repo_address_from_first_step() {
    let mut p = private(vec!["Готово"]).await;
    // Адрес ядра не задан — доступа нет, и обещать его незачем.
    assert!(!p.stations().note().await.contains("$AGA_URL"));
    p.stand.runtime.station_core_url = Some("http://core.invalid:8080".into());
    let note = p.stations().note().await;
    let address = format!(
        "проект «cluster» (этого чата): $AGA_URL/git/{}.git",
        p.project
    );
    assert!(note.contains(&address), "{note}");
}

#[tokio::test]
async fn core_access_is_given_to_cluster_shell_only() {
    let mut p = private(vec!["Готово"]).await;
    p.stand.runtime.station_core_url = Some("http://core.invalid:8080".into());
    let ws = ready_station(&p.stand.chat, "spare").await;
    let stations = p.stations();
    let shell = stations.place("cluster".into()).await.unwrap();
    let token = shell.core.as_ref().unwrap().token.clone();
    let owner = p.stand.chat.station_token(&token).await.unwrap();
    assert_eq!(owner, Some((p.bot, p.chat_id)));
    assert!(stations.place(st(ws)).await.unwrap().core.is_none());
}

#[tokio::test]
async fn restart_of_agents_leaves_access_of_running_superadmin_command() {
    let p = private(vec!["Готово"]).await;
    let chat = &p.stand.chat;
    let ttl = std::time::Duration::from_secs(60);
    let issue = |user, chat_id| chat.issue_station_token(user, chat_id, ttl);
    let superadmin = issue(p.bot, p.chat_id).await.unwrap();
    let agent = issue(p.stand.alice, p.stand.chat_id).await.unwrap();
    chat.revoke_station_tokens(false).await.unwrap();
    assert!(chat.station_token(&agent).await.unwrap().is_none());
    assert!(chat.station_token(&superadmin).await.unwrap().is_some());
    chat.revoke_station_tokens(true).await.unwrap();
    assert!(chat.station_token(&superadmin).await.unwrap().is_none());
}

// === Оригиналы ===

#[tokio::test]
async fn superadmin_sends_branch_of_any_project_to_original() {
    let p = private(vec!["Готово"]).await;
    let (core, original) = give_original(&p.stand).await;
    let args = json!({"project": "rt", "branch": "main"});
    let answer = text(p.call("push_external", args.clone()).await);
    assert!(answer.starts_with("Ветка main отправлена"), "{answer}");
    assert!(!head(&core, "main").is_empty());
    assert_eq!(head(&original, "main"), head(&core, "main"));
    // Замороженный отправить тоже можно: сам проект от этого не меняется.
    let platform = &p.stand.platform;
    platform
        .set_project_frozen(p.stand.project, true)
        .await
        .unwrap();
    let answer = text(p.call("push_external", args).await);
    assert!(answer.starts_with("Ветка main отправлена"), "{answer}");
}

#[tokio::test]
async fn superadmin_pulls_branch_from_original_of_any_unfrozen_project() {
    let p = private(vec!["Готово"]).await;
    let (core, original) = give_original(&p.stand).await;
    commit(&original, "upstream.txt", Some(&core));
    let args = json!({"project": "rt", "branch": "main"});
    let platform = &p.stand.platform;
    platform
        .set_project_frozen(p.stand.project, true)
        .await
        .unwrap();
    let refused = text(p.call("pull_external", args.clone()).await);
    assert!(refused.contains("заморожен"), "{refused}");
    assert_ne!(head(&core, "main"), head(&original, "main"));

    platform
        .set_project_frozen(p.stand.project, false)
        .await
        .unwrap();
    let answer = text(p.call("pull_external", args).await);
    assert!(answer.starts_with("Ветка main оригинала"), "{answer}");
    assert_eq!(head(&core, "main"), head(&original, "main"));
}

#[tokio::test]
async fn superadmin_sees_which_projects_have_original() {
    let p = private(vec!["Готово"]).await;
    let all = text(p.call("external_repo", Value::Null).await);
    assert_eq!(all, "«rt» — git в ядре нет\n«cluster» — оригинала нет");
    let (_, original) = give_original(&p.stand).await;
    let all = text(p.call("external_repo", Value::Null).await);
    let line = format!("«rt» — оригинал {}", original.display());
    assert!(all.contains(&line), "{all}");
    let one = text(p.call("external_repo", json!({"project": "rt"})).await);
    assert!(one.contains("- main: ядро"), "{one}");
    let missing = text(p.call("external_repo", json!({"project": "tr"})).await);
    assert!(missing.contains("проекта «tr» нет"), "{missing}");
    let nameless = text(p.call("push_external", json!({"branch": "main"})).await);
    assert!(nameless.contains("нужен аргумент project"), "{nameless}");
}

#[tokio::test]
async fn key_of_original_is_not_shown_to_superadmin() {
    let leak = json!({"station": "cluster", "command": "print-secrets"});
    let p = private(vec![calls("shell", leak), "Готово"]).await;
    let (_, original) = give_original(&p.stand).await;
    let platform = &p.stand.platform;
    let url = original.to_string_lossy();
    // Ключ из файла кончается переводом строки, в выводе его уже нет.
    let key = Some("pa55-in-project\n");
    let set = platform.set_project_external(p.stand.project, Some(&url), key);
    set.await.unwrap();
    for (tool, args) in [
        ("external_repo", json!({})),
        ("external_repo", json!({"project": "rt"})),
        ("push_external", json!({"project": "rt", "branch": "main"})),
        ("push_external", json!({"project": "rt", "branch": "nope"})),
    ] {
        let answer = text(p.call(tool, args).await);
        assert!(!answer.contains("pa55"), "{answer}");
    }
    // И прочитанный командой — тоже.
    assert!(p.ask("покажи ключ").await);
    let out = outputs(&p).await;
    assert!(out.contains("db=***"), "{out}");
}

#[tokio::test]
async fn project_history_shows_that_superadmin_sent_or_pulled_branch() {
    let p = private(vec!["Готово"]).await;
    let (core, original) = give_original(&p.stand).await;
    let args = json!({"project": "rt", "branch": "main"});
    p.call("push_external", args.clone()).await;
    commit(&original, "upstream.txt", Some(&core));
    p.call("pull_external", args).await;
    let by_superadmin = |action| ("root-bot".to_string(), action, "main".to_string());
    assert_eq!(
        p.stand.history().await,
        [
            by_superadmin(ProjectAction::Pulled),
            by_superadmin(ProjectAction::Pushed)
        ]
    );
}
