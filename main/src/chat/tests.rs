use super::*;

#[test]
fn parses_commands() {
    assert_eq!(parse_command("#end"), Some(ChatCommand::End));
    assert_eq!(parse_command("hello"), None);
    assert_eq!(parse_command("\n#start X"), None);
    // #start больше не команда: нити начинаются действием у сообщения.
    assert_eq!(parse_command("#start New thread"), None);
}

#[test]
fn finds_shortcut_names_once_in_order() {
    // Слова вида `/имя`, по одному разу, в порядке появления.
    assert_eq!(shortcut_names("/review текст"), vec!["review"]);
    assert_eq!(
        shortcut_names("/first и /second, /first"),
        vec!["first", "second"]
    );
    // Без слэша — не сокращение; путь с внутренним слэшем пропускается.
    assert!(shortcut_names("review /usr/bin").is_empty());
    assert!(shortcut_names("http://example.com/x").is_empty());
}

#[tokio::test]
async fn chatstore_opens_db() {
    let path =
        crate::testing::temp_dir().join(format!("aga_chat_test_{}.db", uuid::Uuid::new_v4()));
    let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let users = store.list_users().await.unwrap();
    assert!(!users.is_empty());
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn participant_sees_all_sessions() {
    let path =
        crate::testing::temp_dir().join(format!("aga_chat_see_test_{}.db", uuid::Uuid::new_v4()));
    let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let participant = store
        .insert_user("bob", "human", false, None, None)
        .await
        .unwrap();
    let alice = store
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let carol = store
        .insert_user("carol", "human", false, None, None)
        .await
        .unwrap();
    let c1 = store.open_session(1, Some("s1"), alice).await.unwrap();
    let c2 = store.open_session(1, Some("s2"), carol).await.unwrap();
    let chats = store.list_chats_for_user(participant).await.unwrap();
    assert!(chats.iter().any(|c| c.id == c1.id));
    assert!(chats.iter().any(|c| c.id == c2.id));
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn session_closed_only_by_owner() {
    let path =
        crate::testing::temp_dir().join(format!("aga_chat_owner_test_{}.db", uuid::Uuid::new_v4()));
    let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let owner = store
        .insert_user("owner", "human", false, None, None)
        .await
        .unwrap();
    let chat = store.open_session(1, Some("s"), owner).await.unwrap();
    store.close_session(chat.id, owner).await.unwrap();
    assert_eq!(
        store.get_chat(chat.id).await.unwrap().unwrap().state,
        "CLOSED"
    );
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn participant_cannot_close_foreign_session() {
    let path = crate::testing::temp_dir()
        .join(format!("aga_chat_foreign_test_{}.db", uuid::Uuid::new_v4()));
    let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let owner = store
        .insert_user("owner", "human", false, None, None)
        .await
        .unwrap();
    let other = store
        .insert_user("other", "human", false, None, None)
        .await
        .unwrap();
    let chat = store.open_session(1, Some("s"), owner).await.unwrap();
    let err = store.close_session(chat.id, other).await.unwrap_err();
    assert!(matches!(err, SessionError::Forbidden));
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn session_project_is_direct() {
    let path = crate::testing::temp_dir().join(format!(
        "aga_chat_sessproj_test_{}.db",
        uuid::Uuid::new_v4()
    ));
    let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let user = store
        .insert_user("bob", "human", false, None, None)
        .await
        .unwrap();
    // Проект чата (и его нитей) достаётся напрямую из sessions.
    let first = store.open_session(1, Some("s1"), user).await.unwrap();
    let second = store.open_session(2, Some("s2"), user).await.unwrap();
    assert_eq!(store.project_id_for_chat(first.id).await.unwrap(), Some(1));
    assert_eq!(store.project_id_for_chat(second.id).await.unwrap(), Some(2));
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

async fn chat_fixture() -> (ChatStore, std::path::PathBuf, i64) {
    let path = crate::testing::temp_dir()
        .join(format!("aga_chat_thread_test_{}.db", uuid::Uuid::new_v4()));
    let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let user = store
        .insert_user("bob", "human", false, None, None)
        .await
        .unwrap();
    (store, path, user)
}

#[tokio::test]
async fn thread_starts_from_message_with_title_on_first_message() {
    let (store, path, user) = chat_fixture().await;
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let msg = store
        .send_message(root.id, user, "задача", "", None, None)
        .await
        .unwrap()
        .unwrap();
    let (thread, first) = store
        .start_thread(root.id, msg.id, "Обсуждение", "Что падает?", "", user)
        .await
        .unwrap()
        .unwrap();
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
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn one_message_spawns_several_threads() {
    let (store, path, user) = chat_fixture().await;
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let msg = store
        .send_message(root.id, user, "задача", "", None, None)
        .await
        .unwrap()
        .unwrap();
    store
        .start_thread(root.id, msg.id, "Разбор демо", "Первое.", "", user)
        .await
        .unwrap()
        .unwrap();
    store
        .start_thread(root.id, msg.id, "Таймеры", "Второе.", "", user)
        .await
        .unwrap()
        .unwrap();
    let threads = store.list_threads(root.id).await.unwrap();
    assert_eq!(threads.len(), 2);
    assert!(threads.iter().all(|t| t.start_message_id == Some(msg.id)));
    // Заголовки нитей — по своим первым сообщениям.
    let mut titles: Vec<String> = Vec::new();
    for t in &threads {
        let first = &store.list_messages(t.id).await.unwrap()[0];
        titles.push(first.title.clone().unwrap());
    }
    assert!(titles.contains(&"Разбор демо".to_string()));
    assert!(titles.contains(&"Таймеры".to_string()));
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn threads_not_listed_for_user() {
    let (store, path, user) = chat_fixture().await;
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let other = store.open_session(1, Some("g"), user).await.unwrap();
    let msg = store
        .send_message(root.id, user, "задача", "", None, None)
        .await
        .unwrap()
        .unwrap();
    store
        .start_thread(root.id, msg.id, "Обсуждение", "Что падает?", "", user)
        .await
        .unwrap()
        .unwrap();
    let chats = store.list_chats_for_user(user).await.unwrap();
    let ids: Vec<i64> = chats.iter().map(|c| c.id).collect();
    // В списке — только корневые чаты, нитей нет.
    assert!(ids.contains(&root.id));
    assert!(ids.contains(&other.id));
    assert_eq!(ids.len(), 2);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn post_to_parent_puts_copy_with_thread_link() {
    let (store, path, user) = chat_fixture().await;
    let other = store
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let msg = store
        .send_message(root.id, user, "задача", "", None, None)
        .await
        .unwrap()
        .unwrap();
    let (thread, _) = store
        .start_thread(root.id, msg.id, "Обсуждение", "Что падает?", "", user)
        .await
        .unwrap()
        .unwrap();
    let reply = store
        .send_message(thread.id, other, "Гоняю run-tests.", "", None, None)
        .await
        .unwrap()
        .unwrap();
    let copy = store.post_to_parent(reply.id).await.unwrap().unwrap();
    // Копия в ленте родителя со ссылкой на сообщение-источник нити;
    // оригинал остаётся в нити.
    assert_eq!(copy.chat_id, root.id);
    assert_eq!(copy.body, "Гоняю run-tests.");
    assert_eq!(copy.author_id, other);
    assert_eq!(copy.thread_of_id, Some(msg.id));
    assert!(store.get_message(reply.id).await.unwrap().is_some());
    assert_eq!(store.list_messages(thread.id).await.unwrap().len(), 2);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn nested_thread_spawns_from_message_inside_thread() {
    let (store, path, user) = chat_fixture().await;
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let msg = store
        .send_message(root.id, user, "задача", "", None, None)
        .await
        .unwrap()
        .unwrap();
    let (thread, _) = store
        .start_thread(root.id, msg.id, "Первая", "тело", "", user)
        .await
        .unwrap()
        .unwrap();
    let tmsg = store
        .send_message(thread.id, user, "внутри", "", None, None)
        .await
        .unwrap()
        .unwrap();
    // Вложенная нить: начинается от сообщения внутри нити, родитель — нить.
    let (nested, _) = store
        .start_thread(thread.id, tmsg.id, "Вторая", "глубже", "", user)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(nested.parent_id, Some(thread.id));
    assert_eq!(nested.level, 2);
    assert_eq!(nested.start_message_id, Some(tmsg.id));
    assert_eq!(nested.root_id, root.id);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn thread_depth_limited_to_max_level() {
    let (store, path, user) = chat_fixture().await;
    let root = store.open_session(1, Some("s"), user).await.unwrap();
    let mut parent = root.clone();
    let mut origin = store
        .send_message(root.id, user, "start", "", None, None)
        .await
        .unwrap()
        .unwrap();
    // Допустимо до max_chat_level() уровней вложенности.
    for _ in 0..crate::chat::max_chat_level() {
        let (thread, _) = store
            .start_thread(parent.id, origin.id, "т", "б", "", user)
            .await
            .unwrap()
            .unwrap();
        parent = thread;
        origin = store
            .send_message(parent.id, user, "сообщение", "", None, None)
            .await
            .unwrap()
            .unwrap();
    }
    // Следующий уровень за пределом не создаётся.
    assert!(store
        .start_thread(parent.id, origin.id, "т", "б", "", user)
        .await
        .unwrap()
        .is_none());
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn thread_accepts_at_most_max_messages_root_chat_unlimited() {
    let path =
        crate::testing::temp_dir().join(format!("aga_chat_limit_test_{}.db", uuid::Uuid::new_v4()));
    let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let alice = store
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let chat = store.open_session(1, Some("s"), alice).await.unwrap();
    let source = store
        .send_message(chat.id, alice, "тема", "", None, None)
        .await
        .unwrap()
        .unwrap();
    let (thread, _) = store
        .start_thread(chat.id, source.id, "нить", "первое", "", alice)
        .await
        .unwrap()
        .unwrap();
    // Первое сообщение уже есть — дописываем до предела.
    for i in 1..max_thread_messages() {
        assert!(store
            .send_message(thread.id, alice, &format!("m{i}"), "", None, None)
            .await
            .unwrap()
            .is_some());
    }
    assert!(store
        .send_message(thread.id, alice, "сверх предела", "", None, None)
        .await
        .unwrap()
        .is_none());
    // Шаги работы тоже считаются сообщениями нити.
    assert!(store
        .send_step(thread.id, alice, "ls", "", "{}", "agent")
        .await
        .unwrap()
        .is_none());
    // Корневой чат не ограничен.
    for _ in 0..max_thread_messages() {
        store
            .send_message(chat.id, alice, "x", "", None, None)
            .await
            .unwrap()
            .unwrap();
    }
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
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

async fn station_fixture() -> (ChatStore, std::path::PathBuf, i64, i64, i64) {
    let path = crate::testing::temp_dir()
        .join(format!("aga_chat_station_test_{}.db", uuid::Uuid::new_v4()));
    let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let alice = store
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let bob = store
        .insert_user("bob", "human", false, None, None)
        .await
        .unwrap();
    let ws = store.create_workstation("w1").await.unwrap();
    store.set_workstation_state(ws.id, "ready").await.unwrap();
    (store, path, ws.id, alice, bob)
}

fn cleanup_db(path: &std::path::Path) {
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn station_has_no_holder() {
    let (store, path, ws, _alice, _bob) = station_fixture().await;
    let json = serde_json::to_value(store.get_workstation(ws).await.unwrap().unwrap()).unwrap();
    assert!(json.get("holder_id").is_none(), "{json}");
    assert!(json.get("holder_name").is_none(), "{json}");
    cleanup_db(&path);
}

#[tokio::test]
async fn station_has_no_full_access_guests() {
    let (store, path, ws, _alice, bob) = station_fixture().await;
    // Без выданных папок пользователь на станции не работает — гостей нет.
    assert!(matches!(
        store.station_access(ws, bob).await,
        Err(StationError::NotYours)
    ));
    cleanup_db(&path);
}

#[tokio::test]
async fn station_is_not_tied_to_project_or_chat() {
    let (store, path, ws, _alice, _bob) = station_fixture().await;
    let json = serde_json::to_value(store.get_workstation(ws).await.unwrap().unwrap()).unwrap();
    for field in ["project_id", "project_name", "taken_chat_id"] {
        assert!(json.get(field).is_none(), "{field}: {json}");
    }
    cleanup_db(&path);
}

#[tokio::test]
async fn admin_agent_grants_ordinary_agent_folder_access() {
    let (store, path, ws, _alice, bob) = station_fixture().await;
    let folder = store.grant_folder(ws, bob, "/work/project").await.unwrap();
    assert_eq!(folder, "/work/project");
    assert_eq!(
        store.station_access(ws, bob).await.unwrap(),
        StationAccess::Folders {
            user_id: bob,
            folders: vec!["/work/project".into()]
        }
    );
    cleanup_db(&path);
}

#[tokio::test]
async fn ordinary_agent_can_receive_several_folders_on_station() {
    let (store, path, ws, _alice, bob) = station_fixture().await;
    store.grant_folder(ws, bob, "/work/project").await.unwrap();
    store.grant_folder(ws, bob, "/var/log/app").await.unwrap();
    assert_eq!(
        store.station_access(ws, bob).await.unwrap(),
        StationAccess::Folders {
            user_id: bob,
            folders: vec!["/var/log/app".into(), "/work/project".into()]
        }
    );
    cleanup_db(&path);
}

#[tokio::test]
async fn admin_agent_revokes_granted_folder_access() {
    let (store, path, ws, _alice, bob) = station_fixture().await;
    store.grant_folder(ws, bob, "/work/project").await.unwrap();
    assert!(store.revoke_folder(ws, bob, "/work/project").await.unwrap());
    assert!(matches!(
        store.station_access(ws, bob).await,
        Err(StationError::NotYours)
    ));
    cleanup_db(&path);
}

#[tokio::test]
async fn folder_can_be_anywhere_on_station() {
    let (store, path, ws, _alice, bob) = station_fixture().await;
    store.grant_folder(ws, bob, "/var/log/app").await.unwrap();
    assert!(matches!(
        store.grant_folder(ws, bob, "relative").await,
        Err(StationError::BadFolder(_))
    ));
    cleanup_db(&path);
}

#[tokio::test]
async fn station_environment_and_secrets_are_stored_per_station() {
    let (store, path, ws, alice, _bob) = station_fixture().await;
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
    cleanup_db(&path);
}

/// Старая БД: переменная станции не помнит проект — его находят по имени и
/// значению, по имени, по соседним переменным станции; иначе он неизвестен.
#[tokio::test]
async fn old_db_station_variables_get_their_project() {
    let (store, path, ws, _alice, _bob) = station_fixture().await;
    for ddl in [
        "DROP TABLE workstation_env",
        "CREATE TABLE workstation_env (workstation_id INTEGER NOT NULL, name TEXT NOT NULL, value TEXT NOT NULL, is_secret INTEGER NOT NULL DEFAULT 0, updated_by INTEGER, updated_at DATETIME DEFAULT CURRENT_TIMESTAMP, PRIMARY KEY (workstation_id, name))",
        "CREATE TABLE IF NOT EXISTS project_env (project_id INTEGER NOT NULL, name TEXT NOT NULL, value TEXT NOT NULL, is_secret INTEGER NOT NULL DEFAULT 0, updated_by INTEGER, updated_at DATETIME DEFAULT CURRENT_TIMESTAMP, PRIMARY KEY (project_id, name))",
        "INSERT INTO project_env (project_id, name, value) VALUES (7, 'BY_NAME', 'new'), \
         (7, 'BY_VALUE', '1'), (8, 'BY_VALUE', '2'), (7, 'BY_STATION', 'x'), (8, 'BY_STATION', 'y')",
        // На второй станции есть переменные обоих проектов — соседи не помогают.
        "INSERT INTO workstation_env (workstation_id, name, value) VALUES \
         (1001, 'BY_STATION', '1'), (1001, 'BY_NAME', '1'), (1001, 'BY_VALUE', '2')",
    ] {
        sqlx::query(ddl).execute(&store.pool).await.unwrap();
    }
    for name in ["BY_NAME", "BY_VALUE", "BY_STATION", "NOWHERE"] {
        sqlx::query("INSERT INTO workstation_env (workstation_id, name, value) VALUES (?, ?, '1')")
            .bind(ws)
            .bind(name)
            .execute(&store.pool)
            .await
            .unwrap();
    }
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let env = store.stations_env().await.unwrap();
    let project = |station: i64, name: &str| {
        env.iter()
            .find(|v| v.workstation_id == station && v.name == name)
            .unwrap()
            .project_id
    };
    assert_eq!(project(ws, "BY_NAME"), Some(7));
    assert_eq!(project(ws, "BY_VALUE"), Some(7));
    assert_eq!(project(ws, "BY_STATION"), Some(7));
    assert_eq!(project(ws, "NOWHERE"), None);
    assert_eq!(project(1001, "BY_VALUE"), Some(8));
    assert_eq!(project(1001, "BY_STATION"), None);
    cleanup_db(&path);
}

#[tokio::test]
async fn old_db_sessions_lose_station_link_and_keep_rows() {
    // Старая БД: сессия на станции (workstation_id NOT NULL) и ссылка станции
    // на текущую сессию. Миграция отвязывает сессии от станций, строки целы,
    // держателя и гостей больше нет.
    let path = crate::testing::temp_dir()
        .join(format!("aga_chat_migrate_test_{}.db", uuid::Uuid::new_v4()));
    {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;
        let options = SqliteConnectOptions::from_str(path.to_str().unwrap())
            .unwrap()
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .connect_with(options)
            .await
            .unwrap();
        for ddl in [
            "CREATE TABLE chat_users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, kind TEXT NOT NULL DEFAULT 'human', is_super_user INTEGER NOT NULL DEFAULT 0, sso_subject TEXT, role TEXT, created_at DATETIME DEFAULT CURRENT_TIMESTAMP)",
            "CREATE TABLE workstations (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'creating', secret TEXT, current_session_id INTEGER, created_at DATETIME DEFAULT CURRENT_TIMESTAMP)",
            "CREATE TABLE chats (id INTEGER PRIMARY KEY AUTOINCREMENT, root_id INTEGER NOT NULL, parent_id INTEGER, level INTEGER NOT NULL DEFAULT 0, title TEXT, start_message_id INTEGER, created_by_id INTEGER NOT NULL, created_at DATETIME DEFAULT CURRENT_TIMESTAMP, updated_at DATETIME DEFAULT CURRENT_TIMESTAMP, state TEXT NOT NULL DEFAULT 'OPEN')",
            "CREATE TABLE sessions (id INTEGER PRIMARY KEY AUTOINCREMENT, chat_id INTEGER NOT NULL UNIQUE REFERENCES chats(id), project_id INTEGER NOT NULL, workstation_id INTEGER NOT NULL REFERENCES workstations(id), owner_id INTEGER NOT NULL REFERENCES chat_users(id), result_id INTEGER, continues_session_id INTEGER, created_at DATETIME DEFAULT CURRENT_TIMESTAMP, closed_at DATETIME)",
            "INSERT INTO chat_users (name) VALUES ('bob')",
            "INSERT INTO workstations (name, state, current_session_id) VALUES ('w1', 'ready', 1)",
            "INSERT INTO chats (root_id, created_by_id, title) VALUES (1, 1, 'старая')",
            "INSERT INTO sessions (chat_id, project_id, workstation_id, owner_id) VALUES (1, 7, 1, 1)",
        ] {
            sqlx::query(ddl).execute(&pool).await.unwrap();
        }
        pool.close().await;
    }
    let _ = crate::platform::PlatformStore::new(path.to_str().unwrap())
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    assert_eq!(store.project_id_for_chat(1).await.unwrap(), Some(7));
    let ws = store.get_workstation(1).await.unwrap().unwrap();
    assert_eq!(ws.description, "");
    store.open_session(7, Some("новая"), 1).await.unwrap();
    cleanup_db(&path);
}

#[tokio::test]
async fn old_db_users_become_active_and_namesakes_get_id_suffix() {
    // Старая БД: тёзки (имена не были уникальны) и нет колонки active.
    let path = crate::testing::temp_dir()
        .join(format!("aga_chat_migrate_test_{}.db", uuid::Uuid::new_v4()));
    {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;
        let options = SqliteConnectOptions::from_str(path.to_str().unwrap())
            .unwrap()
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .connect_with(options)
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE chat_users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, kind TEXT NOT NULL DEFAULT 'human', is_super_user INTEGER NOT NULL DEFAULT 0, sso_subject TEXT, role TEXT, created_at DATETIME DEFAULT CURRENT_TIMESTAMP)",
            "INSERT INTO chat_users (name) VALUES ('bob')",
            "INSERT INTO chat_users (name) VALUES ('bob')",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        pool.close().await;
    }
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    let first = store.get_user(1).await.unwrap().unwrap();
    let second = store.get_user(2).await.unwrap().unwrap();
    assert_eq!(first.name, "bob");
    assert_eq!(second.name, "bob#2");
    assert!(first.active && second.active);
    // Дальше имена уникальны: тёзку не завести.
    assert!(store
        .insert_user("bob", "human", false, None, None)
        .await
        .is_err());
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    let _ = std::fs::remove_file(&path);
}

/// Хранилище во временной БД и путь к ней.
async fn overview_store() -> (ChatStore, std::path::PathBuf) {
    let path = crate::testing::temp_dir().join(format!("aga_overview_{}.db", uuid::Uuid::new_v4()));
    (ChatStore::new(path.to_str().unwrap()).await.unwrap(), path)
}

fn drop_db(path: &std::path::Path) {
    for suffix in ["-wal", "-shm", ""] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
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
    let (store, path) = overview_store().await;
    let alice = store
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let chat = store.open_session(1, Some("c"), alice).await.unwrap();
    let msg = store
        .send_message(chat.id, alice, "старое", "", None, None)
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE messages SET created_at = '2026-01-02 03:04:05' WHERE id = ?")
        .bind(msg.id)
        .execute(&store.pool)
        .await
        .unwrap();
    let msg = store.get_message(msg.id).await.unwrap().unwrap();
    assert_eq!(msg.created_at.to_rfc3339(), "2026-01-02T03:04:05+00:00");
    drop_db(&path);
}

#[tokio::test]
async fn untitled_chat_is_named_after_first_message_and_keeps_the_name() {
    let (store, path) = overview_store().await;
    let alice = store
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let untitled = store.open_session(1, None, alice).await.unwrap();
    let titled = store.open_session(1, Some("Своё"), alice).await.unwrap();
    for chat in [untitled.id, titled.id] {
        for body in ["@bob почини тесты", "и ещё одно"] {
            store
                .send_message(chat, alice, body, "", None, None)
                .await
                .unwrap()
                .unwrap();
        }
    }
    let title = |id| {
        let store = store.clone();
        async move { store.get_chat(id).await.unwrap().unwrap().title.unwrap() }
    };
    assert_eq!(title(untitled.id).await, "почини тесты");
    assert_eq!(title(titled.id).await, "Своё");
    drop_db(&path);
}

#[tokio::test]
async fn overview_counts_threads_in_the_root_and_skips_steps() {
    let (store, path) = overview_store().await;
    let alice = store
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let bob = store
        .insert_user("bob", "human", false, None, None)
        .await
        .unwrap();
    let chat = store.open_session(1, Some("c"), alice).await.unwrap();
    let first = store
        .send_message(chat.id, bob, "привет", "", None, None)
        .await
        .unwrap()
        .unwrap();
    let (thread, _) = store
        .start_thread(chat.id, first.id, "Нить", "в нити", "", bob)
        .await
        .unwrap()
        .unwrap();
    store
        .send_step(chat.id, bob, "ls", "вывод", "{}", "agent")
        .await
        .unwrap()
        .unwrap();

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
    store
        .send_message_with_origin(thread.id, bob, "за bob", "", None, None, "agent")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unread(bob).await, 1);
    drop_db(&path);
}

#[tokio::test]
async fn chat_not_opened_by_an_outsider_has_no_unread() {
    let (store, path) = overview_store().await;
    let alice = store
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let ivan = store
        .insert_user("ivan", "human", false, None, None)
        .await
        .unwrap();
    let chat = store.open_session(1, Some("c"), alice).await.unwrap();
    let send = || store.send_message(chat.id, alice, "текст", "", None, None);
    let seen = send().await.unwrap().unwrap();
    assert!(store.unread_counts(ivan).await.unwrap().is_empty());
    // Открыл чат — дальше новое в нём для него непрочитано.
    store.mark_read(chat.id, ivan, seen.id).await.unwrap();
    send().await.unwrap().unwrap();
    assert_eq!(store.unread_counts(ivan).await.unwrap()[&chat.id], 1);
    drop_db(&path);
}

#[tokio::test]
async fn history_before_read_marks_counts_as_read_after_upgrade() {
    let (store, path) = overview_store().await;
    let alice = store
        .insert_user("alice", "human", false, None, None)
        .await
        .unwrap();
    let bob = store
        .insert_user("bob", "human", false, None, None)
        .await
        .unwrap();
    let chat = store.open_session(1, Some("c"), alice).await.unwrap();
    store
        .send_message(chat.id, bob, "давно", "", None, None)
        .await
        .unwrap()
        .unwrap();
    // БД прежней версии: таблицы отметок ещё нет.
    sqlx::query("DROP TABLE chat_reads")
        .execute(&store.pool)
        .await
        .unwrap();
    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    assert!(store.unread_counts(alice).await.unwrap().is_empty());
    store
        .send_message(chat.id, bob, "новое", "", None, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(store.unread_counts(alice).await.unwrap()[&chat.id], 1);
    drop_db(&path);
}

/// Общий чат старой БД: корневой чат без строки в `sessions`, с нитью.
/// (чат, нить, сообщение чата)
async fn old_general_chat(store: &ChatStore, user: i64) -> (i64, i64, i64) {
    let chat = store.open_session(1, Some("общий"), user).await.unwrap();
    let msg = store
        .send_message(chat.id, user, "привет всем", "", None, None)
        .await
        .unwrap()
        .unwrap();
    let (thread, _) = store
        .start_thread(chat.id, msg.id, "нить", "в нити", "", user)
        .await
        .unwrap()
        .unwrap();
    store
        .add_artifact(msg.id, "result", None, "итог")
        .await
        .unwrap();
    store.mark_read(chat.id, user, msg.id).await.unwrap();
    sqlx::query("DELETE FROM sessions WHERE chat_id = ?")
        .bind(chat.id)
        .execute(&store.pool)
        .await
        .unwrap();
    (chat.id, thread.id, msg.id)
}

#[tokio::test]
async fn chats_without_project_from_old_db_are_deleted_with_threads_messages_and_files() {
    let (store, path, user) = chat_fixture().await;
    let dir = tempfile::tempdir().unwrap();
    let blobs = crate::blobs::Blobs::Fs(dir.path().to_path_buf());
    let project = store.open_session(1, Some("проект"), user).await.unwrap();
    let kept = store
        .send_message(project.id, user, "остаётся", "", None, None)
        .await
        .unwrap()
        .unwrap();
    let (general, thread, msg) = old_general_chat(&store, user).await;
    let mut keys = Vec::new();
    for (chat, message) in [(project.id, kept.id), (general, msg)] {
        let file = store
            .write_file(
                FileArea::Chat(chat),
                &format!("{message}/a.txt"),
                5,
                "text/plain",
                user,
                Some(message),
            )
            .await
            .unwrap();
        blobs
            .put(&file.blob_key, b"bytes".to_vec(), "text/plain")
            .await
            .unwrap();
        keys.push(file.blob_key);
    }

    // Запуск новой версии на этой БД — дважды: повтор ничего не портит.
    for _ in 0..2 {
        let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
        store.delete_files_of_deleted_chats(&blobs).await.unwrap();
    }

    let chats = store.list_chats_for_user(user).await.unwrap();
    assert_eq!(chats.iter().map(|c| c.id).collect::<Vec<_>>(), [project.id]);
    assert!(store.get_chat(thread).await.unwrap().is_none());
    assert!(store.get_message(msg).await.unwrap().is_none());
    for (table, left) in [
        ("messages", 1),
        ("artifacts", 0),
        ("chat_participants", 1),
        ("file_areas", 1),
        ("file_nodes", 2),
    ] {
        let row = sqlx::query(&format!("SELECT COUNT(*) AS n FROM {table}"))
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(row.get::<i64, _>("n"), left, "{table}");
    }
    // Файл чата проекта цел, байты удалённого чата стёрты.
    assert!(blobs.get(&keys[0]).await.unwrap().is_some());
    assert!(blobs.get(&keys[1]).await.unwrap().is_none());
    drop_db(&path);
}

#[tokio::test]
async fn message_forwarded_from_deleted_chat_to_project_chat_stays_there() {
    let (store, path, user) = chat_fixture().await;
    let project = store.open_session(1, Some("проект"), user).await.unwrap();
    let (general, _, msg) = old_general_chat(&store, user).await;
    // Пересланное — ответ: копия несёт ссылки и на оригинал, и на то, на что
    // он отвечал.
    let reply = store
        .send_message(general, user, "беру", "", Some(msg), None)
        .await
        .unwrap()
        .unwrap();
    let copy = store
        .share_message(project.id, reply.id, user)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(copy.share_of_id, Some(reply.id));

    let store = ChatStore::new(path.to_str().unwrap()).await.unwrap();
    assert!(store.get_message(reply.id).await.unwrap().is_none());
    let left = store.list_messages(project.id).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].id, left[0].body.as_str()), (copy.id, "беру"));
    assert_eq!(left[0].shared_by_id, Some(user));
    // Ссылок на удалённое не осталось.
    assert_eq!((left[0].share_of_id, left[0].parent_id), (None, None));
    drop_db(&path);
}
