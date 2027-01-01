//! Чат настроек: оригиналы (внешние репозитории) любых проектов.

use super::external::{commit, give_original, head};
use super::settings_chat::private;
use super::stations::text;
use super::*;

#[tokio::test]
async fn admin_bot_sends_branch_of_any_project_to_original() {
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
async fn admin_bot_pulls_branch_from_original_of_any_unfrozen_project() {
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
async fn admin_bot_sees_which_projects_have_original() {
    let p = private(vec!["Готово"]).await;
    let all = text(p.call("external_repo", Value::Null).await);
    assert_eq!(all, "«rt» — git в ядре нет\n«settings» — git в ядре нет");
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
async fn key_of_original_is_not_shown_to_admin_bot() {
    let p = private(vec!["Готово"]).await;
    let (_, original) = give_original(&p.stand).await;
    let platform = &p.stand.platform;
    let url = original.to_string_lossy();
    let key = Some("pa55-in-project");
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
}

#[tokio::test]
async fn project_history_shows_that_admin_bot_sent_or_pulled_branch() {
    let p = private(vec!["Готово"]).await;
    let (core, original) = give_original(&p.stand).await;
    let args = json!({"project": "rt", "branch": "main"});
    p.call("push_external", args.clone()).await;
    commit(&original, "upstream.txt", Some(&core));
    p.call("pull_external", args).await;
    let by_admin_bot = |action| ("root-bot".to_string(), action, "main".to_string());
    assert_eq!(
        p.stand.history().await,
        [
            by_admin_bot(ProjectAction::Pulled),
            by_admin_bot(ProjectAction::Pushed)
        ]
    );
}
