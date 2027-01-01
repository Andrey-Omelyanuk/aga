//! Проект настроек: он есть в каждой aga, и заводит его она сама — при старте
//! HTTP-сервера и в сиде.
//!
//! Чатов вне проектов нет, а о самой aga — командах, проектах, людях, подключениях —
//! суперпользователи говорят с ботом-админом: для этих чатов проект и нужен. Кода в
//! нём нет, поэтому нет и git. У стенда, где он был проектом кластера, остаются
//! прежние чаты, планы и репозиторий: отправить его в оригинал админ может со
//! страницы проекта, а станциям он закрыт (`server/git.rs`).
//!
//! # Кто его видит
//!
//! Команд у проекта нет и не будет: член команды увидел бы переписку с
//! ботом-админом. Участнику проекта не существует — 404 на любой его адрес
//! (`access::can_read_project`, `server/projects.rs::visible_project`). Заморозить
//! проект нельзя: в замороженном бот-админ молчал бы.

use crate::chat::ChatStore;
use crate::platform::PlatformStore;

/// Завести проект настроек и перенести в него закрытые чаты прежней версии.
/// Повторный вызов ничего не меняет. Возвращает id проекта.
pub async fn ensure(platform: &PlatformStore, chats: &ChatStore) -> Result<i64, sqlx::Error> {
    let project = platform.ensure_settings_project().await?;
    let adopted = chats.adopt_private_chats(project).await?;
    if adopted > 0 {
        tracing::info!("В проект настроек перенесены закрытые чаты: {adopted}");
    }
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{human, temp_db, ALICE};

    async fn fresh() -> (PlatformStore, ChatStore) {
        let db = temp_db();
        (
            PlatformStore::new(&db).await.unwrap(),
            ChatStore::new(&db).await.unwrap(),
        )
    }

    #[tokio::test]
    async fn in_new_aga_settings_project_has_no_git_repo() {
        let (platform, chats) = fresh().await;
        let id = ensure(&platform, &chats).await.unwrap();
        let project = platform.get_project(id).await.unwrap().unwrap();
        assert!(project.is_settings && !project.has_git && !project.frozen);
        assert_eq!(
            (project.name.as_str(), project.team_ids),
            ("settings", vec![])
        );
        // Следующий старт второго не заводит.
        assert_eq!(ensure(&platform, &chats).await.unwrap(), id);
        assert_eq!(platform.get_all_projects().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn settings_project_takes_free_name_when_its_own_is_taken() {
        let (platform, chats) = fresh().await;
        let team = platform.create_team("ops", ALICE).await.unwrap();
        let taken = platform.create_project("settings", team).await.unwrap();
        let id = ensure(&platform, &chats).await.unwrap();
        assert_ne!(id, taken);
        let project = platform.get_project(id).await.unwrap().unwrap();
        assert_eq!(project.name, "settings-2");
        let old = platform.get_project(taken).await.unwrap().unwrap();
        assert!(!old.is_settings);
    }

    #[tokio::test]
    async fn previous_private_chats_become_chats_of_settings_project() {
        let (platform, chats) = fresh().await;
        let boss = human(&chats, "boss").await;
        let team = platform.create_team("ops", ALICE).await.unwrap();
        let app = platform.create_project("app", team).await.unwrap();
        let ordinary = chats.open_session(app, None, boss).await.unwrap().id;
        let open = chats.open_chat_without_project(boss).await.unwrap();
        let closed = chats.open_chat_without_project(boss).await.unwrap();
        chats.archive_chat(closed, boss).await.unwrap();
        // Закрыты они и до переноса: сервер мог ещё не подняться.
        assert!(chats.is_private(open).await);

        let id = ensure(&platform, &chats).await.unwrap();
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
        // Владелец прежний: чатом он распоряжается по-прежнему.
        chats.archive_chat(open, boss).await.unwrap();
    }
}
