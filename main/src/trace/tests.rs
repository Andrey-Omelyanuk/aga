use super::*;

fn temp_db_path() -> (String, std::path::PathBuf) {
    let path =
        crate::testing::temp_dir().join(format!("aga_trace_test_{}.db", uuid::Uuid::new_v4()));
    (path.to_string_lossy().into_owned(), path)
}

#[tokio::test]
async fn human_request_links_to_question_message_and_resolves() {
    let (path, file) = temp_db_path();
    let store = TraceStore::new(&path).await.unwrap();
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
    let _ = std::fs::remove_file(format!("{}-wal", file.display()));
    let _ = std::fs::remove_file(format!("{}-shm", file.display()));
    let _ = std::fs::remove_file(&file);
}

#[tokio::test]
async fn running_tasks_of_previous_process_become_interrupted() {
    let file =
        crate::testing::temp_dir().join(format!("aga_trace_int_{}.db", uuid::Uuid::new_v4()));
    let store = TraceStore::new(&file.to_string_lossy()).await.unwrap();
    store.create_task("t-run", "dev").await.unwrap();
    store.create_task("t-wait", "dev").await.unwrap();
    store.wait_human_task("t-wait").await.unwrap();
    store.create_task("t-done", "dev").await.unwrap();
    store.complete_task("t-done", "completed").await.unwrap();
    assert_eq!(store.interrupt_running_tasks().await.unwrap(), 1);
    // Ждущая ответа человека и завершённая не тронуты.
    assert_eq!(
        store.task_statuses().await.unwrap(),
        vec!["interrupted", "waiting_human", "completed"]
    );
    let _ = std::fs::remove_file(&file);
}

#[tokio::test]
async fn task_accumulates_llm_token_usage() {
    let file =
        crate::testing::temp_dir().join(format!("aga_trace_use_{}.db", uuid::Uuid::new_v4()));
    let store = TraceStore::new(&file.to_string_lossy()).await.unwrap();
    store.create_task("t", "dev").await.unwrap();
    store.add_task_usage("t", 100, 20).await.unwrap();
    store.add_task_usage("t", 50, 5).await.unwrap();
    let trace = store.get_trace("t").await.unwrap().unwrap();
    assert_eq!((trace.prompt_tokens, trace.completion_tokens), (150, 25));
    let _ = std::fs::remove_file(&file);
}
