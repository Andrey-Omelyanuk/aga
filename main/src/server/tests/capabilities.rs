//! Каталог способностей: скиллы, сокращения и скрытая часть сообщения, история.

use super::*;

#[tokio::test]
async fn capability_renamed_and_deleted_via_api() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let skill_id = alice
        .create(
            "/skills",
            json!({
                "name": "review",
                "content": "Проверять диф"
            }),
        )
        .await;
    // Переименование через PATCH сохраняет содержимое.
    let (status, body) = alice
        .patch(format!("/skills/{skill_id}"), json!({ "name": "review2" }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review2"));
    assert!(body.contains("Проверять диф"));
    // Правка содержимого через PATCH делает его текущим.
    let (status, body) = alice
        .patch(
            format!("/skills/{skill_id}"),
            json!({ "content": "Проверять диф и тесты" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Проверять диф и тесты"));
    let (status, body) = alice.get("/skills").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review2"));
    assert!(body.contains("Проверять диф и тесты"));
    assert!(!body.contains("пinned_version"));
    // Несуществующая способность — 404.
    let (status, _) = alice.patch("/skills/999", json!({ "name": "x" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Удаление убирает из активного списка; повторное — 404.
    let (status, _) = alice.delete(format!("/skills/{skill_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = alice.get("/skills").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.contains("review2"));
    let (status, _) = alice.delete(format!("/skills/{skill_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Удалённая запись остаётся в списке «Удалённые» (?deleted=1).
    let (status, body) = alice.get("/skills?deleted=1").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review2"));
}

#[tokio::test]
async fn capability_history_shows_who_when_and_what_via_api() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let skill_id = alice
        .create("/skills", json!({ "name": "review", "content": "v1" }))
        .await;
    alice
        .patch(format!("/skills/{skill_id}"), json!({ "content": "v2" }))
        .await;
    alice
        .patch(format!("/skills/{skill_id}"), json!({ "name": "review2" }))
        .await;
    alice.delete(format!("/skills/{skill_id}")).await;
    // История по одной записи: кто, когда и что сделал, по порядку.
    let (status, body) = alice.get(format!("/skills/{skill_id}/history")).await;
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
    let (status, _) = alice.get("/skills/999/history").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn capability_edit_skips_unchanged_name_and_content_and_conflicts_return_409() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let skill_id = alice
        .create("/skills", json!({ "name": "review", "content": "v1" }))
        .await;
    // Фронт всегда шлёт имя: правка содержимого с тем же именем не должна
    // писать в историю лишнее «переименовал».
    let (status, _) = alice
        .patch(
            format!("/skills/{skill_id}"),
            json!({ "name": "review", "content": "v2" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = alice.get(format!("/skills/{skill_id}/history")).await;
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
    let (status, _) = alice
        .patch(
            format!("/skills/{skill_id}"),
            json!({ "name": "review-2", "content": "v2" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = alice.get(format!("/skills/{skill_id}/history")).await;
    let entries = parse(&body);
    let actions: Vec<&str> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, vec!["create", "update", "rename"]);
    let (status, _) = alice
        .patch(format!("/skills/{skill_id}"), json!({ "name": "review" }))
        .await;
    assert_eq!(status, StatusCode::OK);
    // Переименование в занятое имя — 409, а не 500.
    let (status, _) = alice
        .post("/skills", json!({ "name": "taken", "content": "x" }))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = alice
        .patch(format!("/skills/{skill_id}"), json!({ "name": "taken" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Имя не поменялось — содержимое на месте.
    let (status, body) = alice.get(format!("/skills/{skill_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"name\":\"review\""));
    assert!(body.contains("v2"));
    // Создание с занятым именем — тоже 409.
    let (status, _) = alice
        .post("/skills", json!({ "name": "taken", "content": "y" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

// === Сокращения и скрытая часть сообщения ===

#[tokio::test]
async fn shortcut_token_adds_text_to_message_hidden() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, _) = alice
        .post(
            "/shortcuts",
            json!({"name": "review", "content": "Проверять диф"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let chat_id = alice.chat().await;
    let (status, body) = alice.say(chat_id, "Сделай /review пожалуйста").await;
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
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    let (status, body) = alice.say(chat_id, "/nope вопрос").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["message"]["hidden"].as_str(), Some(""));
}

#[tokio::test]
async fn shortcut_is_called_in_any_case() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let review = json!({"name": "ревью", "content": "Проверять диф"});
    alice.create("/shortcuts", review).await;
    let (_, body) = alice.say(alice.chat().await, "Сделай /Ревью").await;
    let hidden = &parse(&body)["message"]["hidden"];
    assert_eq!(hidden.as_str(), Some("Проверять диф"));
}

#[tokio::test]
async fn shortcut_with_name_differing_only_in_case_is_not_created() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let review = json!({"name": "ревью", "content": "Проверять диф"});
    let id = alice.create("/shortcuts", review).await;
    let twin = json!({"name": "Ревью", "content": "Другое"});
    let (status, _) = alice.post("/shortcuts", twin).await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Своё имя другим регистром — не чужое: переименовать можно.
    let uri = format!("/shortcuts/{id}");
    let (status, _) = alice.patch(uri, json!({"name": "РЕВЬЮ"})).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn repeated_shortcut_added_once() {
    let state = test_state(true).await;
    let alice = alice(&state);
    alice
        .post(
            "/shortcuts",
            json!({"name": "review", "content": "Проверять диф"}),
        )
        .await;
    let chat_id = alice.chat().await;
    let (_, body) = alice.say(chat_id, "/review и ещё /review").await;
    assert_eq!(
        parse(&body)["message"]["hidden"].as_str(),
        Some("Проверять диф")
    );
}

#[tokio::test]
async fn several_shortcuts_added_to_hidden() {
    let state = test_state(true).await;
    let alice = alice(&state);
    for (name, content) in [("first", "Первый текст"), ("second", "Второй текст")]
    {
        alice
            .post("/shortcuts", json!({"name": name, "content": content}))
            .await;
    }
    let chat_id = alice.chat().await;
    let (_, body) = alice.say(chat_id, "/first и /second").await;
    // Оба текста в скрытой части, порядок — по появлению в сообщении.
    assert_eq!(
        parse(&body)["message"]["hidden"].as_str(),
        Some("Первый текст\nВторой текст")
    );
}

#[tokio::test]
async fn shortcut_in_thread_first_message_adds_hidden() {
    let state = test_state(true).await;
    let alice = alice(&state);
    alice
        .post(
            "/shortcuts",
            json!({"name": "review", "content": "Проверять диф"}),
        )
        .await;
    let chat_id = alice.chat().await;
    let (_, body) = alice.say(chat_id, "задача").await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();
    // Первое сообщение нити — тоже обычное сообщение: сокращение работает.
    let (status, body) = alice
        .post(
            format!("/messages/{msg_id}/thread"),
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
async fn editing_or_deleting_shortcut_does_not_change_sent_message_hidden() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let shortcut_id = alice
        .create(
            "/shortcuts",
            json!({"name": "review", "content": "Версия 1"}),
        )
        .await;
    let chat_id = alice.chat().await;
    let (_, body) = alice.say(chat_id, "/review").await;
    let msg_id = parse(&body)["message"]["id"].as_i64().unwrap();
    // Правка и удаление сокращения не трогают уже отправленное сообщение:
    // скрытая часть — снимок на момент отправки.
    alice
        .patch(
            format!("/shortcuts/{shortcut_id}"),
            json!({"content": "Версия 2"}),
        )
        .await;
    alice.delete(format!("/shortcuts/{shortcut_id}")).await;
    let (_, body) = alice.get(format!("/chats/{chat_id}")).await;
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
    let alice = alice(&state);
    let chat_id = alice.chat().await;
    // Скрытую часть нельзя задать вводом: присланное поле игнорируется,
    // она собирается только из сокращений.
    let (_, body) = alice
        .post(
            format!("/chats/{chat_id}/messages"),
            json!({"body": "текст", "hidden": "подмена"}),
        )
        .await;
    assert_eq!(parse(&body)["message"]["hidden"].as_str(), Some(""));
}

#[tokio::test]
async fn shortcut_name_allows_any_alphabet_without_spaces() {
    let state = test_state(true).await;
    let alice = alice(&state);
    // Имя может быть на любом алфавите.
    let (status, _) = alice
        .post(
            "/shortcuts",
            json!({"name": "проверка", "content": "Текст"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    // Пробел в имени недопустим: слово `/имя` не набрать.
    let (status, _) = alice
        .post(
            "/shortcuts",
            json!({"name": "my shortcut", "content": "Текст"}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Переименование в имя с пробелом тоже отклоняется.
    let id = alice
        .create("/shortcuts", json!({"name": "ok", "content": "Текст"}))
        .await;
    let (status, _) = alice
        .patch(format!("/shortcuts/{id}"), json!({"name": "bad name"}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn shortcut_occupied_name_rejected() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let (status, _) = alice
        .post("/shortcuts", json!({"name": "dup", "content": "a"}))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = alice
        .post("/shortcuts", json!({"name": "dup", "content": "b"}))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn shortcut_changes_written_to_history() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let id = alice
        .create("/shortcuts", json!({"name": "review", "content": "v1"}))
        .await;
    alice
        .patch(format!("/shortcuts/{id}"), json!({"content": "v2"}))
        .await;
    alice
        .patch(format!("/shortcuts/{id}"), json!({"name": "review2"}))
        .await;
    alice.delete(format!("/shortcuts/{id}")).await;
    let (status, body) = alice.get(format!("/shortcuts/{id}/history")).await;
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
    let alice = alice(&state);
    let id = alice
        .create("/shortcuts", json!({"name": "review", "content": "v1"}))
        .await;
    alice.delete(format!("/shortcuts/{id}")).await;
    // Удалённая запись видна в списке «Удалённые» и её историю можно открыть.
    let (status, body) = alice.get("/shortcuts?deleted=1").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review"));
    let (status, _) = alice.get(format!("/shortcuts/{id}/history")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn any_participant_can_edit_shortcuts_and_see_hidden() {
    let state = test_state(true).await;
    let alice = alice(&state);
    let bob = participant(&state, "bob");
    // Сокращение создал alice — перечень общий, его видит и правит bob.
    alice
        .post(
            "/shortcuts",
            json!({"name": "review", "content": "Проверять диф"}),
        )
        .await;
    let (status, body) = bob.get("/shortcuts").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("review"));
    let (_, body) = bob.say(bob.chat().await, "/review").await;
    // Скрытую часть видит любой участник.
    assert_eq!(
        parse(&body)["message"]["hidden"].as_str(),
        Some("Проверять диф")
    );
}
