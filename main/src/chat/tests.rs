use super::*;
use crate::testing::{agent_says, agent_step, chat_store, human, say, start_thread};
use serde_json::json;

#[test]
fn parses_commands() {
    assert_eq!(parse_command("#end"), Some(ChatCommand::End));
    assert_eq!(parse_command("hello"), None);
    assert_eq!(parse_command("скоро #конец"), None);
    assert_eq!(parse_command("\n#start X"), None);
    // #start больше не команда: нити начинаются действием у сообщения.
    assert_eq!(parse_command("#start New thread"), None);
}

#[test]
fn end_command_is_understood_in_any_case_and_in_russian() {
    for body in ["#END", "#End", "#конец", "#Конец", "#КОНЕЦ спасибо"] {
        assert_eq!(parse_command(body), Some(ChatCommand::End), "{body}");
    }
}

#[tokio::test]
async fn of_old_names_differing_in_case_only_the_exact_one_is_found() {
    let store = chat_store().await;
    // Так заводили раньше; сейчас второго не дадут.
    let (upper, lower) = (human(&store, "Маша").await, human(&store, "маша").await);
    let id = |user: Option<ChatUser>| user.map(|u| u.id);
    let find = |name: &'static str| store.find_user_by_name(name);
    assert_eq!(id(find("Маша").await.unwrap()), Some(upper));
    assert_eq!(id(find("маша").await.unwrap()), Some(lower));
    assert_eq!(id(find("МАША").await.unwrap()), None);
}

#[test]
fn finds_shortcut_names_once_in_order() {
    // Слова вида `/имя`, по одному разу, в порядке появления.
    assert_eq!(shortcut_names("/review текст"), vec!["review"]);
    assert_eq!(
        shortcut_names("/first и /second, /first"),
        vec!["first", "second"]
    );
    assert_eq!(shortcut_names("/Ревью и ещё /ревью"), vec!["Ревью"]);
    // Без слэша — не сокращение; путь с внутренним слэшем пропускается.
    assert!(shortcut_names("review /usr/bin").is_empty());
    assert!(shortcut_names("http://example.com/x").is_empty());
}

#[tokio::test]
async fn chatstore_opens_db() {
    let store = chat_store().await;
    let users = store.list_users().await.unwrap();
    assert!(!users.is_empty());
}

#[tokio::test]
async fn session_project_is_direct() {
    let store = chat_store().await;
    let user = human(&store, "bob").await;
    // Проект чата (и его нитей) достаётся напрямую из sessions.
    let first = store.open_session(1, Some("s1"), user).await.unwrap();
    let second = store.open_session(2, Some("s2"), user).await.unwrap();
    assert_eq!(first.project_id, Some(1));
    assert_eq!(second.project_id, Some(2));
}

async fn chat_fixture() -> (ChatStore, i64) {
    let store = chat_store().await;
    let user = human(&store, "bob").await;
    (store, user)
}

#[tokio::test]
async fn thread_starts_from_message_with_title_on_first_message() {
    let (store, user) = chat_fixture().await;
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let msg = say(&store, root.id, user, "задача").await;
    let (thread, first) = start_thread(&store, msg.id, user, "Обсуждение", "Что падает?").await;
    // Нить — дочерний чат, привязанный к сообщению; у самого чата-нити
    // заголовка нет.
    assert_eq!(thread.parent_id, Some(root.id));
    assert_eq!(thread.start_message_id, Some(msg.id));
    assert_eq!(thread.title, None);
    // Заголовок живёт на первом сообщении нити, оно отвечает на источник.
    assert_eq!(first.chat_id, thread.id);
    assert_eq!(first.title.as_deref(), Some("Обсуждение"));
    assert_eq!(first.body, "Что падает?");
    assert_eq!(first.parent_id, Some(msg.id));
}

#[tokio::test]
async fn post_to_parent_puts_copy_with_thread_link() {
    let (store, user) = chat_fixture().await;
    let other = human(&store, "alice").await;
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let msg = say(&store, root.id, user, "задача").await;
    let (thread, _) = start_thread(&store, msg.id, user, "Обсуждение", "Что падает?").await;
    let reply = say(&store, thread.id, other, "Гоняю run-tests.").await;
    let copy = store.post_to_parent(reply.id).await.unwrap().unwrap();
    // Копия в ленте родителя со ссылкой на сообщение-источник нити;
    // оригинал остаётся в нити.
    assert_eq!(copy.chat_id, root.id);
    assert_eq!(copy.body, "Гоняю run-tests.");
    assert_eq!(copy.author_id, other);
    assert_eq!(copy.thread_of_id, Some(msg.id));
    assert!(store.get_message(reply.id).await.unwrap().is_some());
    assert_eq!(store.list_messages(thread.id).await.unwrap().len(), 2);
}

#[tokio::test]
async fn nested_thread_spawns_from_message_inside_thread() {
    let (store, user) = chat_fixture().await;
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let msg = say(&store, root.id, user, "задача").await;
    let (thread, _) = start_thread(&store, msg.id, user, "Первая", "тело").await;
    let tmsg = say(&store, thread.id, user, "внутри").await;
    // Вложенная нить: начинается от сообщения внутри нити, родитель — нить.
    let (nested, _) = start_thread(&store, tmsg.id, user, "Вторая", "глубже").await;
    assert_eq!(nested.parent_id, Some(thread.id));
    assert_eq!(nested.level, 2);
    assert_eq!(nested.start_message_id, Some(tmsg.id));
    assert_eq!(nested.root_id, root.id);
}

#[tokio::test]
async fn thread_depth_limited_to_max_level() {
    let (store, user) = chat_fixture().await;
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let mut origin = say(&store, root.id, user, "start").await;
    // Допустимо до max_chat_level() уровней вложенности.
    for _ in 0..crate::chat::max_chat_level() {
        let (thread, _) = start_thread(&store, origin.id, user, "т", "б").await;
        origin = say(&store, thread.id, user, "сообщение").await;
    }
    // Следующий уровень за пределом не создаётся.
    assert!(store
        .start_thread(origin.id, "т", "б", "", user)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn thread_accepts_at_most_max_messages_root_chat_unlimited() {
    let store = chat_store().await;
    let alice = human(&store, "alice").await;
    let chat = store.open_session(1, Some("s"), alice).await.unwrap();
    let source = say(&store, chat.id, alice, "тема").await;
    let (thread, _) = start_thread(&store, source.id, alice, "нить", "первое").await;
    // Первое сообщение уже есть — дописываем до предела.
    for _ in 1..max_thread_messages() {
        assert!(store
            .send_message(thread.id, alice, "x")
            .await
            .unwrap()
            .is_some());
    }
    assert!(store
        .send_message(thread.id, alice, "сверх предела")
        .await
        .unwrap()
        .is_none());
    // Шаги работы тоже считаются сообщениями нити.
    let step = NewMessage {
        tool_call: Some("{}"),
        ..Default::default()
    };
    assert!(store
        .send_message(thread.id, alice, step)
        .await
        .unwrap()
        .is_none());
    // Корневой чат не ограничен.
    for _ in 0..max_thread_messages() {
        say(&store, chat.id, alice, "x").await;
    }
}

#[test]
fn thread_limits_come_from_env_or_default() {
    assert_eq!(limit_from(Some("25"), 10), 25);
    assert_eq!(limit_from(Some(" 7 "), 10), 7);
    for bad in [None, Some(""), Some("abc"), Some("0"), Some("-3")] {
        assert_eq!(limit_from(bad, 10), 10, "{bad:?}");
    }
}

#[test]
fn mentions_are_words_starting_with_at() {
    assert_eq!(
        mentioned_names("@alice, глянь; @bob! и @alice ещё раз (@carol) a@b @"),
        vec!["alice", "bob", "carol"]
    );
    assert!(mentioned_names("без упоминаний").is_empty());
}

// === Станции: папки и окружение ===

async fn station_fixture() -> (ChatStore, i64, i64, i64) {
    let store = chat_store().await;
    let alice = human(&store, "alice").await;
    let bob = human(&store, "bob").await;
    let ws = store.create_workstation("w1").await.unwrap();
    store.set_workstation_state(ws.id, "ready").await.unwrap();
    (store, ws.id, alice, bob)
}

#[tokio::test]
async fn ordinary_agent_can_receive_several_folders_on_station() {
    let (store, ws, _, bob) = station_fixture().await;
    store.grant_folder(ws, bob, "/work/project").await.unwrap();
    store.grant_folder(ws, bob, "/var/log/app").await.unwrap();
    assert_eq!(
        store.station_access(ws, bob).await.unwrap(),
        StationAccess::Folders {
            user_id: bob,
            folders: vec!["/var/log/app".into(), "/work/project".into()]
        }
    );
}

#[tokio::test]
async fn admin_agent_revokes_granted_folder_access() {
    let (store, ws, _, bob) = station_fixture().await;
    store.grant_folder(ws, bob, "/work/project").await.unwrap();
    assert!(store.revoke_folder(ws, bob, "/work/project").await.unwrap());
    assert!(matches!(
        store.station_access(ws, bob).await,
        Err(StationError::NotYours)
    ));
}

#[tokio::test]
async fn folder_can_be_anywhere_on_station() {
    let (store, ws, _, bob) = station_fixture().await;
    store.grant_folder(ws, bob, "/var/log/app").await.unwrap();
    assert!(matches!(
        store.grant_folder(ws, bob, "relative").await,
        Err(StationError::BadFolder(_))
    ));
}

#[tokio::test]
async fn station_environment_and_secrets_are_stored_per_station() {
    let (store, ws, alice, _) = station_fixture().await;
    store
        .set_station_env(ws, 1, "MODE", "dev", false, alice)
        .await
        .unwrap();
    store
        .set_station_env(ws, 1, "TOKEN", "secret-value", true, alice)
        .await
        .unwrap();
    assert_eq!(
        store.station_env(ws).await.unwrap(),
        vec![
            ("MODE".to_string(), "dev".to_string()),
            ("TOKEN".to_string(), "secret-value".to_string())
        ]
    );
    assert_eq!(
        store.station_secret_values(ws).await.unwrap(),
        vec!["secret-value".to_string()]
    );
}

#[test]
fn chat_title_comes_from_first_line_without_leading_mentions() {
    let title = |body: &str| title_from_body(body);
    assert_eq!(
        title("@reviewer /review почини тесты\nподробности"),
        Some("почини тесты".into())
    );
    assert_eq!(title("\n## План работ"), Some("План работ".into()));
    // Одни обращения — лучше они, чем ничего.
    assert_eq!(title("@reviewer"), Some("@reviewer".into()));
    // Команда чата и пустой текст названия не дают.
    assert_eq!(title("#end"), None);
    assert_eq!(title("  \n"), None);
    // Длинное обрезается по слову.
    let long = title(&"слово ".repeat(30)).unwrap();
    assert!(
        long.chars().count() <= 61 && long.ends_with("слово…"),
        "{long}"
    );
}

#[tokio::test]
async fn message_time_is_when_it_was_written_not_when_it_was_read() {
    let store = chat_store().await;
    let alice = human(&store, "alice").await;
    let chat = store.open_session(1, Some("c"), alice).await.unwrap();
    let msg = say(&store, chat.id, alice, "старое").await;
    sqlx::query("UPDATE messages SET created_at = '2026-01-02 03:04:05' WHERE id = ?")
        .bind(msg.id)
        .execute(&store.pool)
        .await
        .unwrap();
    let msg = store.get_message(msg.id).await.unwrap().unwrap();
    assert_eq!(msg.created_at.to_rfc3339(), "2026-01-02T03:04:05+00:00");
}

#[tokio::test]
async fn untitled_chat_is_named_after_first_message_and_keeps_the_name() {
    let store = chat_store().await;
    let alice = human(&store, "alice").await;
    let untitled = store.open_session(1, None, alice).await.unwrap();
    let titled = store.open_session(1, Some("Своё"), alice).await.unwrap();
    for chat in [untitled.id, titled.id] {
        for body in ["@bob почини тесты", "и ещё одно"] {
            say(&store, chat, alice, body).await;
        }
    }
    let title = |id| {
        let store = store.clone();
        async move { store.get_chat(id).await.unwrap().unwrap().title.unwrap() }
    };
    assert_eq!(title(untitled.id).await, "почини тесты");
    assert_eq!(title(titled.id).await, "Своё");
}

#[tokio::test]
async fn overview_counts_threads_in_the_root_and_skips_steps() {
    let store = chat_store().await;
    let alice = human(&store, "alice").await;
    let bob = human(&store, "bob").await;
    let chat = store.open_session(1, Some("c"), alice).await.unwrap();
    let first = say(&store, chat.id, bob, "привет").await;
    let (thread, _) = start_thread(&store, first.id, bob, "Нить", "в нити").await;
    agent_step(&store, chat.id, bob, json!({"command": "ls"}), "вывод").await;

    // Последняя реплика — из нити, шаг агента не в счёт.
    assert_eq!(
        store.last_messages().await.unwrap()[&chat.id].body,
        "в нити"
    );
    // Участнику непрочитаны обе реплики bob; самому bob — ничего своего.
    let unread = |user| {
        let store = store.clone();
        async move {
            let counts = store.unread_counts(user).await.unwrap();
            counts.get(&chat.id).copied().unwrap_or(0)
        }
    };
    assert_eq!(unread(alice).await, 2);
    assert_eq!(unread(bob).await, 0);

    // Прочитал всё; отметка назад не двигается.
    store.mark_read(chat.id, alice, 1_000).await.unwrap();
    store.mark_read(chat.id, alice, 1).await.unwrap();
    assert_eq!(unread(alice).await, 0);

    // Своя реплика прочитана, а написанная своим агентом — нет.
    store.mark_read(chat.id, bob, 0).await.unwrap();
    agent_says(&store, thread.id, bob, "за bob").await;
    assert_eq!(unread(bob).await, 1);
}

#[tokio::test]
async fn chat_not_opened_by_an_outsider_has_no_unread() {
    let store = chat_store().await;
    let alice = human(&store, "alice").await;
    let ivan = human(&store, "ivan").await;
    let chat = store.open_session(1, Some("c"), alice).await.unwrap();
    say(&store, chat.id, alice, "текст").await;
    assert!(store.unread_counts(ivan).await.unwrap().is_empty());
}

/// Чаты прежней версии: участников в них не вели, закрытие было навсегда.
async fn forget_members(store: &ChatStore) {
    let gone = sqlx::query("DELETE FROM chat_members").execute(&store.pool);
    gone.await.unwrap();
}

#[tokio::test]
async fn previous_chat_is_in_list_of_author_and_everyone_who_wrote_in_it() {
    let store = chat_store().await;
    let [alice, bob, carol, ivan] = [
        human(&store, "alice").await,
        human(&store, "bob").await,
        human(&store, "carol").await,
        human(&store, "ivan").await,
    ];
    let chat = store.open_session(1, Some("c"), alice).await.unwrap();
    let empty = store.open_session(1, Some("пустой"), alice).await.unwrap();
    let said = say(&store, chat.id, bob, "текст").await;
    start_thread(&store, said.id, carol, "Нить", "в нити").await;
    forget_members(&store).await;
    assert!(store.list_chats(alice).await.unwrap().is_empty());

    store.adopt_members().await.unwrap();
    let listed = |user| {
        let store = store.clone();
        async move {
            let chats = store.list_chats(user).await.unwrap();
            let mut ids: Vec<i64> = chats.iter().map(|c| c.id).collect();
            ids.sort();
            ids
        }
    };
    assert_eq!(listed(alice).await, [chat.id, empty.id]);
    assert_eq!(listed(bob).await, [chat.id]);
    assert_eq!(listed(carol).await, [chat.id]);
    assert!(listed(ivan).await.is_empty());

    // Вышедшего следующий запуск не возвращает.
    store.remove_member(chat.id, bob).await.unwrap();
    store.adopt_members().await.unwrap();
    assert!(listed(bob).await.is_empty());
}

#[tokio::test]
async fn chat_closed_before_is_restored_from_archive() {
    let store = chat_store().await;
    let alice = human(&store, "alice").await;
    let chat = store.open_session(1, Some("c"), alice).await.unwrap();
    let said = say(&store, chat.id, alice, "текст").await;
    let (thread, _) = start_thread(&store, said.id, alice, "Нить", "в нити").await;
    // Так чат закрывали раньше: вместе с нитями.
    for sql in [
        "UPDATE chats SET state = 'CLOSED'",
        "UPDATE sessions SET closed_at = CURRENT_TIMESTAMP",
    ] {
        sqlx::query(sql).execute(&store.pool).await.unwrap();
    }
    store.restore_chat(chat.id, alice).await.unwrap();
    say(&store, chat.id, alice, "снова").await;
    say(&store, thread.id, alice, "и в нити").await;
}
