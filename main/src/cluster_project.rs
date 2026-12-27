//! Проект кластера: он есть в каждой aga, и заводит его она сама — при старте
//! HTTP-сервера и в сиде.
//!
//! В его git-репозитории суперадмин держит описание своего кластера, а в его
//! чатах с ним говорят суперпользователи: чатов вне проектов нет. Что в
//! репозитории лежит и когда его отправлять в оригинал, решает суперадмин — aga
//! даёт ему только место и доступ.
//!
//! # Кто его видит
//!
//! Команд у проекта нет и не будет: член команды увидел бы переписку с
//! суперадмином. Участнику проекта не существует — 404 на любой его адрес
//! (`access::can_read_project`, `server/projects.rs::visible_project`). Git
//! открыт только командам самого суперадмина (`access::can_open_git`): агент
//! суперпользователя ходит в ядро от его имени, но это обычный агент, и
//! описание кластера ему ни к чему. Заморозить проект нельзя: в замороженном
//! суперадмин молчал бы.

use crate::chat::ChatStore;
use crate::git_host::GitHost;
use crate::platform::PlatformStore;

/// Завести проект кластера с пустым репозиторием и перенести в него закрытые
/// чаты прежней версии. Повторный вызов ничего не меняет. Возвращает id проекта.
pub async fn ensure(
    platform: &PlatformStore,
    chats: &ChatStore,
    git: &GitHost,
) -> Result<i64, sqlx::Error> {
    let project = platform.ensure_cluster_project().await?;
    let adopted = chats.adopt_private_chats(project).await?;
    if adopted > 0 {
        tracing::info!("В проект кластера перенесены закрытые чаты: {adopted}");
    }
    // `git init` существующий репозиторий не трогает. Без него aga работает
    // дальше: заведёт следующий старт.
    if let Err(e) = git.create(project).await {
        tracing::error!("git-репозиторий проекта кластера не заведён: {e}");
    }
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{human, temp_db, temp_path, ALICE};

    async fn fresh() -> (PlatformStore, ChatStore, GitHost) {
        let db = temp_db();
        (
            PlatformStore::new(&db).await.unwrap(),
            ChatStore::new(&db).await.unwrap(),
            GitHost::new(temp_path("git")),
        )
    }

    #[tokio::test]
    async fn new_aga_already_has_cluster_project_with_empty_git_repo() {
        let (platform, chats, git) = fresh().await;
        let id = ensure(&platform, &chats, &git).await.unwrap();
        let project = platform.get_project(id).await.unwrap().unwrap();
        assert!(project.is_cluster && project.has_git && !project.frozen);
        assert_eq!(
            (project.name.as_str(), project.team_ids),
            ("cluster", vec![])
        );
        let (main, branches) = git.branches(id).await.unwrap();
        assert_eq!((main.as_str(), branches.len()), ("main", 0));
        // Следующий старт второго не заводит, а в репозиторий не лезет.
        git.seed_files(id, &[("README.md", "кластер")])
            .await
            .unwrap();
        assert_eq!(ensure(&platform, &chats, &git).await.unwrap(), id);
        assert_eq!(platform.get_all_projects().await.unwrap().len(), 1);
        assert_eq!(git.branches(id).await.unwrap().1.len(), 1);
    }

    #[tokio::test]
    async fn cluster_project_takes_free_name_when_its_own_is_taken() {
        let (platform, chats, git) = fresh().await;
        let team = platform.create_team("ops", ALICE).await.unwrap();
        let taken = platform.create_project("cluster", team).await.unwrap();
        let id = ensure(&platform, &chats, &git).await.unwrap();
        assert_ne!(id, taken);
        let project = platform.get_project(id).await.unwrap().unwrap();
        assert_eq!(project.name, "cluster-2");
        let old = platform.get_project(taken).await.unwrap().unwrap();
        assert!(!old.is_cluster);
    }

    #[tokio::test]
    async fn previous_private_chats_become_chats_of_cluster_project() {
        let (platform, chats, git) = fresh().await;
        let boss = human(&chats, "boss").await;
        let team = platform.create_team("ops", ALICE).await.unwrap();
        let app = platform.create_project("app", team).await.unwrap();
        let ordinary = chats.open_session(app, None, boss).await.unwrap().id;
        let open = chats.open_chat_without_project(boss).await.unwrap();
        let closed = chats.open_chat_without_project(boss).await.unwrap();
        chats.close_chat(closed).await.unwrap();
        // Закрыты они и до переноса: сервер мог ещё не подняться.
        assert!(chats.is_private(open).await);

        let id = ensure(&platform, &chats, &git).await.unwrap();
        for (chat, project, state) in [
            (open, id, "OPEN"),
            (closed, id, "CLOSED"),
            (ordinary, app, "OPEN"),
        ] {
            let chat = chats.get_chat(chat).await.unwrap().unwrap();
            assert_eq!(chat.project_id, Some(project));
            assert_eq!(chat.state, state);
            assert_eq!(chat.is_private, project == id);
        }
        // Владелец прежний: закрыть свой чат он может по-прежнему.
        assert!(chats.is_owner(open, boss).await.unwrap());
        chats.close_session(open, boss).await.unwrap();
    }
}
