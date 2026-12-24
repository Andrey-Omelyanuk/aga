//! Каталог способностей: скиллы, сокращения и скрытая часть сообщения, история.

use super::*;

#[tokio::test]
async fn capability_renamed_and_deleted_via_api() {
    let state = test_state(true).await;
    let headers = alice();
    let (status, body) = post_json(
        "/skills",
        &headers,
        &state,
        json!({
            "name": "review",
            "content": "Проверять диф"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let skill_id = parse(&body)["id"].as_i64().unwrap();
    // Переименование через PATCH сохраняет содержимое.
    let (status, body) = patch_json(
        &format!("/skills/{skill_id}"),
        &headers,
        &state,
        json!({ "name": "review2" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review2"));
    assert!(body.contains("Проверять диф"));
    // Правка содержимого через PATCH делает его текущим.
    let (status, body) = patch_json(
        &format!("/skills/{skill_id}"),
        &headers,
        &state,
        json!({ "content": "Проверять диф и тесты" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Проверять диф и тесты"));
    let (status, body) = get("/skills", &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review2"));
    assert!(body.contains("Проверять диф и тесты"));
    assert!(!body.contains("пinned_version"));
    // Несуществующая способность — 404.
    let (status, _) = patch_json("/skills/999", &headers, &state, json!({ "name": "x" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Удаление убирает из активного списка; повторное — 404.
    let (status, _) = delete_json(&format!("/skills/{skill_id}"), &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = get("/skills", &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.contains("review2"));
    let (status, _) = delete_json(&format!("/skills/{skill_id}"), &headers, &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Удалённая запись остаётся в списке «Удалённые» (?deleted=1).
    let (status, body) = get("/skills?deleted=1", &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review2"));
}

#[tokio::test]
async fn capability_history_shows_who_when_and_what_via_api() {
    let state = test_state(true).await;
    let headers = alice();
    let (status, body) = post_json(
        "/skills",
        &headers,
        &state,
        json!({ "name": "review", "content": "v1" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let skill_id = parse(&body)["id"].as_i64().unwrap();
    patch_json(
        &format!("/skills/{skill_id}"),
        &headers,
        &state,
        json!({ "content": "v2" }),
    )
    .await;
    patch_json(
        &format!("/skills/{skill_id}"),
        &headers,
        &state,
        json!({ "name": "review2" }),
    )
    .await;
    delete_json(&format!("/skills/{skill_id}"), &headers, &state).await;
    // История по одной записи: кто, когда и что сделал, по порядку.
    let (status, body) = get(&format!("/skills/{skill_id}/history"), &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
    let entries = parse(&body);
    let actions: Vec<&str> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, vec!["create", "update", "rename", "delete"]);
    // Автор каждой правки — участник, сделавший её (alice).
    let actor_names: Vec<&str> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["actor_name"].as_str().unwrap())
        .collect();
    assert_eq!(actor_names, vec!["alice", "alice", "alice", "alice"]);
    // История несуществующей записи — 404.
    let (status, _) = get("/skills/999/history", &headers, &state).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn capability_edit_skips_unchanged_name_and_content_and_conflicts_return_409() {
    let state = test_state(true).await;
    let headers = alice();
    let (status, body) = post_json(
        "/skills",
        &headers,
        &state,
        json!({ "name": "review", "content": "v1" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let skill_id = parse(&body)["id"].as_i64().unwrap();
    // Фронт всегда шлёт имя: правка содержимого с тем же именем не должна
    // писать в историю лишнее «переименовал».
    let (status, _) = patch_json(
        &format!("/skills/{skill_id}"),
        &headers,
        &state,
        json!({ "name": "review", "content": "v2" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = get(&format!("/skills/{skill_id}/history"), &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
    let entries = parse(&body);
    let actions: Vec<&str> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, vec!["create", "update"]);
    // И наоборот: переименование с тем же содержимым — только «переименовал»,
    // без пустого «изменил содержимое».
    let (status, _) = patch_json(
        &format!("/skills/{skill_id}"),
        &headers,
        &state,
        json!({ "name": "review-2", "content": "v2" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = get(&format!("/skills/{skill_id}/history"), &headers, &state).await;
    let entries = parse(&body);
    let actions: Vec<&str> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, vec!["create", "update", "rename"]);
    let (status, _) = patch_json(
        &format!("/skills/{skill_id}"),
        &headers,
        &state,
        json!({ "name": "review" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Переименование в занятое имя — 409, а не 500.
    let (status, _) = post_json(
        "/skills",
        &headers,
        &state,
        json!({ "name": "taken", "content": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = patch_json(
        &format!("/skills/{skill_id}"),
        &headers,
        &state,
        json!({ "name": "taken" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Имя не поменялось — содержимое на месте.
    let (status, body) = get(&format!("/skills/{skill_id}"), &headers, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"name\":\"review\""));
    assert!(body.contains("v2"));
    // Создание с занятым именем — тоже 409.
    let (status, _) = post_json(
        "/skills",
        &headers,
        &state,
        json!({ "name": "taken", "content": "y" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

// === Сокращения и скрытая часть сообщения ===

#[tokio::test]
async fn shortcut_token_adds_text_to_message_hidden() {
    let state = test_state(true).await;
    let alice = alice();
    let (status, _) = post_json(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "review", "content": "Проверять диф"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let chat_id = create_chat(&alice, &state).await;
    let (status, body) =
        send_chat_message(chat_id, "Сделай /review пожалуйста", &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
    // Видимый текст не меняется, скрытая часть — из сокращения.
    assert_eq!(
        parse(&body)["message"]["body"].as_str(),
        Some("Сделай /review пожалуйста")
    );
    assert_eq!(
        parse(&body)["message"]["hidden"].as_str(),
        Some("Проверять диф")
    );
}

#[tokio::test]
async fn unknown_shortcut_leaves_message_hidden_unchanged() {
    let state = test_state(true).await;
    let alice = alice();
    let chat_id = create_chat(&alice, &state).await;
    let (status, body) = send_chat_message(chat_id, "/nope вопрос", &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["message"]["hidden"].as_str(), Some(""));
}

#[tokio::test]
async fn repeated_shortcut_added_once() {
    let state = test_state(true).await;
    let alice = alice();
    post_json(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "review", "content": "Проверять диф"}),
    )
    .await;
    let chat_id = create_chat(&alice, &state).await;
    let (_, body) = send_chat_message(chat_id, "/review и ещё /review", &alice, &state).await;
    assert_eq!(
        parse(&body)["message"]["hidden"].as_str(),
        Some("Проверять диф")
    );
}

#[tokio::test]
async fn several_shortcuts_added_to_hidden() {
    let state = test_state(true).await;
    let alice = alice();
    for (name, content) in [("first", "Первый текст"), ("second", "Второй текст")]
    {
        post_json(
            "/shortcuts",
            &alice,
            &state,
            json!({"name": name, "content": content}),
        )
        .await;
    }
    let chat_id = create_chat(&alice, &state).await;
    let (_, body) = send_chat_message(chat_id, "/first и /second", &alice, &state).await;
    // Оба текста в скрытой части, порядок — по появлению в сообщении.
    assert_eq!(
        parse(&body)["message"]["hidden"].as_str(),
        Some("Первый текст\nВторой текст")
    );
}

#[tokio::test]
async fn shortcut_in_thread_first_message_adds_hidden() {
    let state = test_state(true).await;
    let alice = alice();
    post_json(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "review", "content": "Проверять диф"}),
    )
    .await;
    let chat_id = create_chat(&alice, &state).await;
    let (_, body) = send_chat_message(chat_id, "задача", &alice, &state).await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();
    // Первое сообщение нити — тоже обычное сообщение: сокращение работает.
    let (status, body) = post_json(
        &format!("/messages/{msg_id}/thread"),
        &alice,
        &state,
        json!({"title": "Обсуждение", "body": "Смотри /review"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        parse(&body)["message"]["hidden"].as_str(),
        Some("Проверять диф")
    );
}

#[tokio::test]
async fn hidden_not_in_agent_context() {
    let state = test_state(true).await;
    let alice = alice();
    post_json(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "secret", "content": "СЕКРЕТНАЯ ЗАМЕТКА"}),
    )
    .await;
    let chat_id = create_chat(&alice, &state).await;
    send_chat_message(chat_id, "/secret вопрос", &alice, &state).await;
    // В контекст агентов идёт только тело: скрытой заметки там нет.
    let trigger = state
        .chat_store
        .list_messages(chat_id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    // Глазами другого участника (агента): чужое сообщение — только видимый текст.
    let context = crate::context::build_context(&state.chat_store, chat_id, 0, trigger.id, true)
        .await
        .unwrap();
    let text: String = context.iter().map(|m| m.content.clone()).collect();
    assert!(text.contains("/secret вопрос"));
    assert!(!text.contains("СЕКРЕТНАЯ ЗАМЕТКА"));
}

#[tokio::test]
async fn editing_or_deleting_shortcut_does_not_change_sent_message_hidden() {
    let state = test_state(true).await;
    let alice = alice();
    let shortcut_id = create(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "review", "content": "Версия 1"}),
    )
    .await;
    let chat_id = create_chat(&alice, &state).await;
    let (_, body) = send_chat_message(chat_id, "/review", &alice, &state).await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();
    // Правка и удаление сокращения не трогают уже отправленное сообщение:
    // скрытая часть — снимок на момент отправки.
    patch_json(
        &format!("/shortcuts/{shortcut_id}"),
        &alice,
        &state,
        json!({"content": "Версия 2"}),
    )
    .await;
    delete_json(&format!("/shortcuts/{shortcut_id}"), &alice, &state).await;
    let (_, body) = get(&format!("/chats/{chat_id}"), &alice, &state).await;
    let messages = parse(&body)["messages"].clone();
    let msg = messages
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"].as_i64() == Some(msg_id))
        .unwrap();
    assert_eq!(msg["hidden"].as_str(), Some("Версия 1"));
}

#[tokio::test]
async fn sent_message_hidden_cannot_be_changed() {
    let state = test_state(true).await;
    let alice = alice();
    let chat_id = create_chat(&alice, &state).await;
    // Скрытую часть нельзя задать вводом: присланное поле игнорируется,
    // она собирается только из сокращений.
    let (_, body) = post_json(
        &format!("/chats/{chat_id}/messages"),
        &alice,
        &state,
        json!({"body": "текст", "hidden": "подмена"}),
    )
    .await;
    assert_eq!(parse(&body)["message"]["hidden"].as_str(), Some(""));
}

#[tokio::test]
async fn shortcut_name_allows_any_alphabet_without_spaces() {
    let state = test_state(true).await;
    let alice = alice();
    // Имя может быть на любом алфавите.
    let (status, _) = post_json(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "проверка", "content": "Текст"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Пробел в имени недопустим: слово `/имя` не набрать.
    let (status, _) = post_json(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "my shortcut", "content": "Текст"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Переименование в имя с пробелом тоже отклоняется.
    let id = create(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "ok", "content": "Текст"}),
    )
    .await;
    let (status, _) = patch_json(
        &format!("/shortcuts/{id}"),
        &alice,
        &state,
        json!({"name": "bad name"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn shortcut_occupied_name_rejected() {
    let state = test_state(true).await;
    let alice = alice();
    let (status, _) = post_json(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "dup", "content": "a"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post_json(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "dup", "content": "b"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn shortcut_changes_written_to_history() {
    let state = test_state(true).await;
    let alice = alice();
    let id = create(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "review", "content": "v1"}),
    )
    .await;
    patch_json(
        &format!("/shortcuts/{id}"),
        &alice,
        &state,
        json!({"content": "v2"}),
    )
    .await;
    patch_json(
        &format!("/shortcuts/{id}"),
        &alice,
        &state,
        json!({"name": "review2"}),
    )
    .await;
    delete_json(&format!("/shortcuts/{id}"), &alice, &state).await;
    let (status, body) = get(&format!("/shortcuts/{id}/history"), &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
    let entries = parse(&body);
    let actions: Vec<&str> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, vec!["create", "update", "rename", "delete"]);
}

#[tokio::test]
async fn deleted_shortcut_stays_with_history() {
    let state = test_state(true).await;
    let alice = alice();
    let id = create(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "review", "content": "v1"}),
    )
    .await;
    delete_json(&format!("/shortcuts/{id}"), &alice, &state).await;
    // Удалённая запись видна в списке «Удалённые» и её историю можно открыть.
    let (status, body) = get("/shortcuts?deleted=1", &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review"));
    let (status, _) = get(&format!("/shortcuts/{id}/history"), &alice, &state).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn any_participant_can_edit_shortcuts_and_see_hidden() {
    let state = test_state(true).await;
    let alice = alice();
    let bob = participant("bob");
    // Сокращение создал alice — перечень общий, его видит и правит bob.
    post_json(
        "/shortcuts",
        &alice,
        &state,
        json!({"name": "review", "content": "Проверять диф"}),
    )
    .await;
    let (status, body) = get("/shortcuts", &bob, &state).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review"));
    let (_, body) =
        send_chat_message(create_chat(&bob, &state).await, "/review", &bob, &state).await;
    // Скрытую часть видит любой участник.
    assert_eq!(
        parse(&body)["message"]["hidden"].as_str(),
        Some("Проверять диф")
    );
}
