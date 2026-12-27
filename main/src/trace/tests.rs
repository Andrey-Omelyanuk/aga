use super::*;

async fn store() -> TraceStore {
    TraceStore::new(&crate::testing::temp_db()).await.unwrap()
}

#[tokio::test]
async fn human_request_links_to_question_message_and_resolves() {
    let store = store().await;
    store.create_task("t1", "dev").await.unwrap();
    let id = store
        .create_human_request("t1", "Какой порт?")
        .await
        .unwrap();
    // Пока вопрос не опубликован в чат — по сообщению ничего не находится.
    assert!(store
        .pending_for_question_message(42)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .link_human_request_chat(&id, 7, 42, "dev")
        .await
        .unwrap());
    let req = store
        .pending_for_question_message(42)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(req.id, id);
    assert_eq!(req.chat_id, 7);
    assert_eq!(req.agent_name, "dev");
    store.wait_human_task("t1").await.unwrap();
    assert_eq!(
        store.get_trace("t1").await.unwrap().unwrap().status,
        "waiting_human"
    );
    assert!(store.answer_human_request(&id, "8080").await.unwrap());
    // Закрытый запрос больше не находится как pending.
    assert!(store
        .pending_for_question_message(42)
        .await
        .unwrap()
        .is_none());
    // Повторный ответ ничего не меняет.
    assert!(!store.answer_human_request(&id, "ещё").await.unwrap());
}

#[tokio::test]
async fn running_tasks_of_previous_process_become_interrupted() {
    let store = store().await;
    store.create_task("t-run", "dev").await.unwrap();
    store.create_task("t-wait", "dev").await.unwrap();
    store.wait_human_task("t-wait").await.unwrap();
    store.create_task("t-done", "dev").await.unwrap();
    store.complete_task("t-done", "completed").await.unwrap();
    assert_eq!(store.interrupt_running_tasks(false).await.unwrap(), 1);
    // Ждущая ответа человека и завершённая не тронуты.
    assert_eq!(
        store.task_statuses().await.unwrap(),
        vec!["interrupted", "waiting_human", "completed"]
    );
}

/// Рантаймов два: перезапуск одного не обрывает работу другого.
#[tokio::test]
async fn restart_of_one_runtime_leaves_tasks_of_the_other() {
    let db = crate::testing::temp_db();
    let store = TraceStore::new(&db).await.unwrap();
    let chats = crate::chat::ChatStore::new(&db).await.unwrap();
    let admin = crate::testing::human(&chats, "admin").await;
    let project = chats.open_session(100, None, admin).await.unwrap().id;
    let platform = crate::platform::PlatformStore::new(&db).await.unwrap();
    let cluster = platform.ensure_cluster_project().await.unwrap();
    let private = chats.open_session(cluster, None, admin).await.unwrap().id;
    for (task, chat) in [("t-project", project), ("t-private", private)] {
        store.link_task_chat(task, chat).await.unwrap();
        store.create_task(task, "bot").await.unwrap();
        store.start_agent_run(chat, admin).await.unwrap();
    }
    assert_eq!(store.interrupt_running_tasks(true).await.unwrap(), 1);
    store.clear_agent_runs(true).await.unwrap();
    let statuses = store.task_statuses().await.unwrap();
    assert_eq!(statuses, ["running", "interrupted"]);
    let runs = store.active_agent_runs().await.unwrap();
    assert_eq!(runs, [(project, admin)]);
    assert_eq!(store.interrupt_running_tasks(false).await.unwrap(), 1);
    store.clear_agent_runs(false).await.unwrap();
    assert!(store.active_agent_runs().await.unwrap().is_empty());
}

#[tokio::test]
async fn task_accumulates_llm_token_usage() {
    let store = store().await;
    store.create_task("t", "dev").await.unwrap();
    store.add_task_usage("t", 100, 20).await.unwrap();
    store.add_task_usage("t", 50, 5).await.unwrap();
    let trace = store.get_trace("t").await.unwrap().unwrap();
    assert_eq!((trace.prompt_tokens, trace.completion_tokens), (150, 25));
}
