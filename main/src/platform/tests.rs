use super::*;
use crate::config::LlmConfig;
use crate::testing::{agent_spec, llm_spec, ALICE};

async fn store() -> PlatformStore {
    PlatformStore::new(&crate::testing::temp_db())
        .await
        .unwrap()
}

/// Подключение `name`: адрес, ключ и модель — по имени.
fn connection(name: &str) -> LlmConnectionSpec {
    LlmConnectionSpec {
        api_key: Some(format!("{name}-key")),
        model_name: format!("{name}-model"),
        ..llm_spec(name, format!("http://{name}/v1"))
    }
}

/// Подключение, с которым работает агент.
async fn llm_of(store: &PlatformStore, agent: i64) -> LlmConfig {
    let agent = store.get_agent(agent).await.unwrap().unwrap();
    store.llm_config_for(&agent).await.unwrap()
}

/// Агент работает с подключением `connection(name)`.
fn assert_llm(cfg: LlmConfig, name: &str) {
    assert_eq!(cfg.api_url, Some(format!("http://{name}/v1")));
    assert_eq!(cfg.api_key, Some(format!("{name}-key")));
    assert_eq!(cfg.model, Some(format!("{name}-model")));
}

#[tokio::test]
async fn each_agent_keeps_own_rules_and_llm() {
    let store = store().await;
    let conn = store
        .create_llm_connection(&connection("own"))
        .await
        .unwrap();
    let own = AgentSpec {
        description: "Правила разработчика".to_string(),
        max_iterations: 2,
        llm_id: Some(conn),
        ..agent_spec(1)
    };
    let dev = store.create_agent(&own).await.unwrap();
    let deploy = store.create_agent(&agent_spec(2)).await.unwrap();
    let dev = store.get_agent(dev).await.unwrap().unwrap();
    let deploy = store.get_agent(deploy).await.unwrap().unwrap();
    assert_eq!(dev.description, "Правила разработчика");
    assert_eq!(dev.max_iterations, 2);
    assert_eq!(dev.llm_id, Some(conn));
    assert_eq!(deploy.max_iterations, 3);
    assert!(deploy.llm_id.is_none());
}

#[tokio::test]
async fn updated_connection_changes_url_and_key_for_agents() {
    let store = store().await;
    let conn = store
        .create_llm_connection(&connection("old"))
        .await
        .unwrap();
    let own = AgentSpec {
        llm_id: Some(conn),
        ..agent_spec(1)
    };
    let agent = store.create_agent(&own).await.unwrap();
    assert_llm(llm_of(&store, agent).await, "old");
    // Правка подключения — без перенастройки агентов.
    let changed = store.update_llm_connection(conn, &connection("new")).await;
    assert!(changed.unwrap());
    assert_llm(llm_of(&store, agent).await, "new");
}

#[tokio::test]
async fn deleted_default_connection_clears_default_and_agent_has_no_llm() {
    let store = store().await;
    let conn = store
        .create_llm_connection(&connection("own"))
        .await
        .unwrap();
    store.set_default_llm(conn).await.unwrap();
    let own = AgentSpec {
        llm_id: Some(conn),
        ..agent_spec(1)
    };
    let agent = store.create_agent(&own).await.unwrap();
    store.delete_llm_connection(conn).await.unwrap();
    assert!(store.list_llm_connections().await.unwrap().is_empty());
    assert!(store.default_llm_connection().await.unwrap().is_none());
    // Агент, его использовавший, остаётся без подключения — LLM нет.
    let cfg = llm_of(&store, agent).await;
    assert!(cfg.api_url.is_none());
    assert!(cfg.api_key.is_none());
}

#[tokio::test]
async fn agent_without_connection_uses_default_llm() {
    let store = store().await;
    let default = store.create_llm_connection(&connection("default")).await;
    store.set_default_llm(default.unwrap()).await.unwrap();
    let agent = store.create_agent(&agent_spec(1)).await.unwrap();
    assert_llm(llm_of(&store, agent).await, "default");
}

#[tokio::test]
async fn own_connection_wins_over_default() {
    let store = store().await;
    let default = store.create_llm_connection(&connection("default")).await;
    store.set_default_llm(default.unwrap()).await.unwrap();
    let own = AgentSpec {
        llm_id: Some(
            store
                .create_llm_connection(&connection("own"))
                .await
                .unwrap(),
        ),
        ..agent_spec(1)
    };
    let agent = store.create_agent(&own).await.unwrap();
    assert_llm(llm_of(&store, agent).await, "own");
}

#[tokio::test]
async fn setting_default_moves_it_and_clearing_removes_it() {
    let store = store().await;
    let a = store.create_llm_connection(&connection("a")).await.unwrap();
    let b = store.create_llm_connection(&connection("b")).await.unwrap();
    assert!(store.default_llm_connection().await.unwrap().is_none());
    store.set_default_llm(a).await.unwrap();
    assert_eq!(store.default_llm_connection().await.unwrap().unwrap().id, a);
    // Новый дефолт снимает прежний: дефолтная LLM одна.
    store.set_default_llm(b).await.unwrap();
    assert_eq!(store.default_llm_connection().await.unwrap().unwrap().id, b);
    // Снять выбор: ни одна не дефолтная.
    store.clear_default_llm().await.unwrap();
    assert!(store.default_llm_connection().await.unwrap().is_none());
}

#[tokio::test]
async fn tools_are_plain_list_capabilities_have_single_content() {
    let store = store().await;
    let skill = store
        .create_capability(CapabilityKind::Skill, "review", "v1", ALICE)
        .await
        .unwrap();
    let set_id = store
        .create_agent(&AgentSpec {
            skills: vec!["review".to_string()],
            ..agent_spec(1)
        })
        .await
        .unwrap();
    let dev = &store.get_agent(set_id).await.unwrap().unwrap();
    // Инструменты — плоский список без версий.
    assert_eq!(dev.skills.len(), 1);
    assert_eq!(dev.skills[0], "review");
    // У записи каталога одно текущее содержимое — версий и фиксации нет.
    let skill_item = store.get_capability(skill).await.unwrap().unwrap();
    assert_eq!(skill_item.content, "v1");
    assert!(!skill_item.deleted);
}

#[tokio::test]
async fn agent_uses_only_assigned_skills() {
    let store = store().await;
    store
        .create_capability(CapabilityKind::Skill, "review", "Описание review", ALICE)
        .await
        .unwrap();
    store
        .create_capability(CapabilityKind::Skill, "polish", "Описание polish", ALICE)
        .await
        .unwrap();
    let set_id = store
        .create_agent(&AgentSpec {
            skills: vec!["review".to_string()],
            ..agent_spec(1)
        })
        .await
        .unwrap();
    let dev = &store.get_agent(set_id).await.unwrap().unwrap();
    assert_eq!(dev.skills, vec!["review".to_string()]);
    let prompt = store.agent_prompt(dev).await.unwrap();
    // В промпте только данные агенту скиллы.
    assert!(prompt.contains("Описание review"));
    assert!(!prompt.contains("polish"));
}

#[tokio::test]
async fn agent_always_uses_latest_capability_content() {
    let store = store().await;
    let skill = store
        .create_capability(CapabilityKind::Skill, "review", "Формат диффов", ALICE)
        .await
        .unwrap();
    let set_id = store
        .create_agent(&AgentSpec {
            skills: vec!["review".to_string()],
            ..agent_spec(1)
        })
        .await
        .unwrap();
    let dev = &store.get_agent(set_id).await.unwrap().unwrap();
    assert!(store
        .agent_prompt(dev)
        .await
        .unwrap()
        .contains("Формат диффов"));
    // Правка содержимого подхватывается без настройки агента: версий и
    // фиксации нет — агент всегда берёт единственное текущее содержимое.
    store
        .update_capability_content(skill, "Прогон тестов и правки", ALICE)
        .await
        .unwrap();
    let prompt = store.agent_prompt(dev).await.unwrap();
    assert!(prompt.contains("Прогон тестов и правки"));
    assert!(!prompt.contains("Формат диффов"));
    // Удалённая запись агенту не раскрывается.
    store.delete_capability(skill, ALICE).await.unwrap();
    assert!(!store
        .agent_prompt(dev)
        .await
        .unwrap()
        .contains("Прогон тестов и правки"));
}

#[tokio::test]
async fn capability_actions_written_to_history_with_author() {
    let store = store().await;
    let skill = store
        .create_capability(
            CapabilityKind::Skill,
            "review",
            "v1",
            Actor {
                id: 7,
                name: "alice",
            },
        )
        .await
        .unwrap();
    store
        .update_capability_content(
            skill,
            "v2",
            Actor {
                id: 7,
                name: "alice",
            },
        )
        .await
        .unwrap();
    store
        .rename_capability(skill, "review2", Actor { id: 8, name: "bob" })
        .await
        .unwrap();
    store
        .delete_capability(
            skill,
            Actor {
                id: 9,
                name: "carol",
            },
        )
        .await
        .unwrap();
    let history = store.capability_history(skill).await.unwrap();
    // По порядку: создание, правка содержимого, переименование, удаление —
    // каждая правка с автором и временем.
    use CapabilityAction::*;
    let actions: Vec<CapabilityAction> = history.iter().map(|h| h.action).collect();
    assert_eq!(actions, vec![Create, Update, Rename, Delete]);
    assert_eq!(history[0].actor_id, 7);
    assert_eq!(history[2].actor_id, 8);
    assert_eq!(history[3].actor_id, 9);
    assert!(history[0].created_at <= history[3].created_at);
    // Каждая запись хранит содержимое после действия — по соседним записям
    // страница истории строит дифф: create -> v1, update -> v2, rename/delete
    // содержимое не меняют.
    let contents: Vec<&str> = history.iter().map(|h| h.content.as_str()).collect();
    assert_eq!(contents, vec!["v1", "v2", "v2", "v2"]);
}

#[tokio::test]
async fn capability_name_taken_includes_active_and_deleted_but_not_self() {
    let store = store().await;
    let skill = store
        .create_capability(CapabilityKind::Skill, "review", "v1", ALICE)
        .await
        .unwrap();
    // Своё же имя не считается занятым — правка с тем же именем проходит.
    assert!(!store
        .capability_name_taken(CapabilityKind::Skill, "review", skill)
        .await
        .unwrap());
    // Другая активная запись с тем же именем — занято.
    assert!(
        store
            .create_capability(CapabilityKind::Skill, "taken", "x", ALICE)
            .await
            .unwrap()
            > 0
    );
    assert!(store
        .capability_name_taken(CapabilityKind::Skill, "taken", skill)
        .await
        .unwrap());
    // Мягко удалённая запись имя занимает.
    let taken_id = store
        .create_capability(CapabilityKind::Skill, "gone", "x", ALICE)
        .await
        .unwrap();
    store.delete_capability(taken_id, ALICE).await.unwrap();
    assert!(store
        .capability_name_taken(CapabilityKind::Skill, "gone", skill)
        .await
        .unwrap());
}

#[tokio::test]
async fn capability_renamed_and_deleted_with_history() {
    let store = store().await;
    let skill = store
        .create_capability(CapabilityKind::Skill, "review", "v1", ALICE)
        .await
        .unwrap();
    let set_id = store
        .create_agent(&AgentSpec {
            skills: vec!["review".to_string()],
            ..agent_spec(1)
        })
        .await
        .unwrap();
    // Переименование: данные агенту сохраняются, содержимое на месте.
    assert!(store
        .rename_capability(skill, "review2", ALICE)
        .await
        .unwrap());
    let item = store.get_capability(skill).await.unwrap().unwrap();
    assert_eq!(item.name, "review2");
    assert_eq!(item.content, "v1");
    assert!(!item.deleted);
    let dev = &store.get_agent(set_id).await.unwrap().unwrap();
    assert_eq!(dev.skills[0], "review2");
    // Переименование несуществующей способности — false.
    assert!(!store.rename_capability(999, "x", ALICE).await.unwrap());
    // Мягкое удаление: запись остаётся в «Удалённых» с сохранённой историей.
    assert!(store.delete_capability(skill, ALICE).await.unwrap());
    let item = store.get_capability(skill).await.unwrap().unwrap();
    assert!(item.deleted);
    assert!(store
        .list_capabilities(CapabilityKind::Skill, false)
        .await
        .unwrap()
        .is_empty());
    let deleted = store
        .list_capabilities(CapabilityKind::Skill, true)
        .await
        .unwrap();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].name, "review2");
    // История переживает удаление: создание, переименование, удаление.
    assert_eq!(store.capability_history(skill).await.unwrap().len(), 3);
    // Повторное удаление — false.
    assert!(!store.delete_capability(skill, ALICE).await.unwrap());
}
