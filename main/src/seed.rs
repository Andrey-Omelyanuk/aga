use crate::chat::{ChatStore, USER_HUMAN};
use crate::trace::{Actor, AgentSpec, CapabilityKind, TraceStore};

/// Тестовый набор: очищает БД и восстанавливает детерминированную фикстуру
/// (фиксированные ID) для демо и отладки. Запуск — `aga seed` (см. main.rs),
/// из make — `make dev-seed` / `make k8s-seed`.
pub async fn seed(db_path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let trace = TraceStore::new(db_path).await?;
    let chat = ChatStore::new(db_path).await?;

    trace.clear_all().await?;
    chat.clear_all().await?;

    // --- Юзеры: anonymous создаёт ChatStore, участники — фикстура.
    // alice/bob — люди с локальными учётками: пароли alice-pass / bob-pass
    // (хеш в password_hash), плюс фиксированные sso_subject (id из realm
    // infra/k8s/core/keycloak-realm.json) — если включён опциональный SSO, вход
    // через Keycloak находит этих же юзеров. coder/reviewer — боты: их заводит
    // админ прямо в aga, входа у них нет; агента на боте настраивает админ.
    let anonymous = chat
        .insert_user("anonymous", "anonymous", true, None, None)
        .await?;
    let alice = chat
        .insert_user(
            "alice",
            USER_HUMAN,
            false,
            Some("1a1a1a1a-1a1a-4a1a-8a1a-1a1a1a1a1a1a"),
            Some("participant"),
        )
        .await?;
    let bob = chat
        .insert_user(
            "bob",
            USER_HUMAN,
            true, // admin в Keycloak (realmRoles: admin + participant)
            Some("2b2b2b2b-2b2b-4b2b-8b2b-2b2b2b2b2b2b"),
            Some("participant"),
        )
        .await?;
    chat.set_user_password(alice, &crate::auth::hash_password("alice-pass"))
        .await?;
    chat.set_user_password(bob, &crate::auth::hash_password("bob-pass"))
        .await?;
    let coder = chat.create_bot("coder").await?;
    let reviewer = chat.create_bot("reviewer").await?;
    let _ = anonymous;

    // --- Каталог способностей: скиллы и сокращения с одним текущим содержимым.
    // Создание пишет запись истории (актор — alice, участник из фикстуры).
    let review = trace
        .create_capability(
            CapabilityKind::Skill,
            "code-review",
            "Ревью по чеклисту: архитектура, безопасность, тесты, перфора",
            alice,
            "alice",
        )
        .await?;
    let _ = review;
    trace
        .create_capability(
            CapabilityKind::Skill,
            "git-workflow",
            "Ветки feature/*, коммиты по conventional-commits.",
            alice,
            "alice",
        )
        .await?;
    // Скилл UI-ревью (UI-библиотека mobx-model-ui).
    trace
        .create_capability(
            CapabilityKind::Skill,
            "ui-review",
            "Ревью UI-компонентов: доступность, состояния, реакции на observable.",
            alice,
            "alice",
        )
        .await?;
    // Сокращения (kind='shortcut'): слово `/имя` в сообщении добавляет этот
    // текст в скрытую часть. Агентам не даются — это заметка к сообщению.
    trace
        .create_capability(
            CapabilityKind::Shortcut,
            "review",
            "Проверь дифф и прогони тесты, замечания — списком.",
            alice,
            "alice",
        )
        .await?;
    trace
        .create_capability(
            CapabilityKind::Shortcut,
            "deploy-check",
            "Перед деплоем: миграции, health-check, план отката.",
            alice,
            "alice",
        )
        .await?;

    // --- LLM: дефолтное подключение к контейнеру ollama dev-стенда
    // (`ollama:11434/v1`, модель granite4:tiny-h): seed запускается в
    // контейнере ядра той же compose-сети и пишет подключение прямо в БД
    // (ядро LLM из env не читает — всё живёт в БД). Локально `cargo run --
    // seed` адрес не поменяет: для host-ollama подключение правится на
    // странице «LLM».
    let ollama = trace
        .create_llm_connection(&crate::trace::LlmConnectionSpec {
            name: "ollama-local".into(),
            api_url: "http://ollama:11434/v1".into(),
            api_key: None,
            model_name: "granite4:tiny-h".into(),
            native_tools: true,
            max_tokens: None,
            // Маленькая модель при 0.7 (дефолт клиента) то и дело пересылает
            // вопрос людям (ask_human) вместо ответа; при 0.2 — отвечает сама.
            temperature: Some(0.2),
        })
        .await?;
    trace.set_default_llm(ollama).await?;

    // --- Команды: ролей внутри нет, состав ведёт глобальный админ (bob),
    // создатель — член команды. core ведёт backend и mobile (bob, alice,
    // coder, reviewer), ui — UI-библиотеку (bob, alice, coder). Каждое
    // добавление пишется в историю команды.
    let by_bob = || Actor {
        id: bob,
        name: "bob",
    };
    let core = trace.create_team("core", by_bob()).await?;
    for (user, name) in [(alice, "alice"), (coder, "coder"), (reviewer, "reviewer")] {
        trace
            .add_team_member(core, user, name, by_bob())
            .await
            .map_err(|e| format!("team core: {e:?}"))?;
    }
    let ui = trace.create_team("ui", by_bob()).await?;
    for (user, name) in [(alice, "alice"), (coder, "coder")] {
        trace
            .add_team_member(ui, user, name, by_bob())
            .await
            .map_err(|e| format!("team ui: {e:?}"))?;
    }

    // --- Агенты: на ботах (coder, reviewer) — настраивает админ; агент alice
    // — её замена, пока её нет (настроила сама): выключен.
    let agent = |user_id: i64, description: &str, tools: &[&str], skills: &[&str]| AgentSpec {
        user_id,
        description: description.into(),
        tools: tools.iter().map(|t| t.to_string()).collect(),
        max_iterations: 5,
        llm_id: None,
        skills: skills.iter().map(|s| s.to_string()).collect(),
        mcp: vec![],
        enabled: true,
    };
    trace
        .create_agent(&AgentSpec {
            llm_id: Some(ollama),
            ..agent(
                coder,
                "Разработчик: API, БД, интеграции, UI-компоненты.",
                &["cat", "ls", "grep", "find", "git"],
                &["git-workflow", "ui-review"],
            )
        })
        .await
        .map_err(|e| format!("agent coder: {e:?}"))?;
    trace
        .create_agent(&agent(
            reviewer,
            "Ревьюер: читает дифф и код, замечания — списком.",
            &["cat", "grep", "git"],
            &["code-review"],
        ))
        .await
        .map_err(|e| format!("agent reviewer: {e:?}"))?;
    trace
        .create_agent(&AgentSpec {
            enabled: false,
            ..agent(
                alice,
                "Замена alice, пока её нет: отвечает на вопросы о проекте по коду.",
                &["cat", "ls", "grep"],
                &[],
            )
        })
        .await
        .map_err(|e| format!("agent alice: {e:?}"))?;

    // --- Проекты с командой. git-репозиторий в ядре — у backend (пустой) и
    // mobx-model-ui (README в первом коммите: с него станция ставит проект в
    // e2e); mobile — без git, только файлы и чаты. У mobx-model-ui —
    // внешний репозиторий без ключа.
    let p1 = trace.create_project("backend", core).await?;
    let p2 = trace.create_project("mobile", core).await?;
    let p3 = trace.create_project("mobx-model-ui", ui).await?;
    trace
        .set_project_external(
            p3,
            Some("git@github.com:Andrey-Omelyanuk/mobx-model-ui.git"),
            None,
        )
        .await?;
    let git = crate::git_host::GitHost::from_env(db_path);
    // Сид — полный сброс: репозитории прежнего сида уходят вместе с БД.
    let _ = std::fs::remove_dir_all(git.root());
    git.create(p1).await?;
    trace.set_project_git(p1).await?;
    git.create(p3).await?;
    git.seed_files(
        p3,
        &[(
            "README.md",
            "# mobx-model-ui\n\nUI-библиотека на mobx (тестовый набор aga).\n",
        )],
    )
    .await?;
    trace.set_project_git(p3).await?;

    // --- Станции: готовые (контейнеры ws-1/ws-2 dev-стенда). ws-1 держит
    // alice (её агент-замена занял станцию под backend) и пустила bob
    // гостем; ws-2 свободна. На этом раскладе стоит e2e (40-agent-cycle).
    let ws1 = chat.create_workstation("ws-1", None).await?;
    let ws2 = chat.create_workstation("ws-2", None).await?;
    chat.set_workstation_state(ws1.id, "ready").await?;
    chat.set_workstation_state(ws2.id, "ready").await?;
    chat.take_workstation(ws1.id, alice).await?;
    chat.describe_workstation(
        ws1.id,
        alice,
        "backend (example.com/backend.git) в /work/project, ветка feature/auth; \
         Docker для интеграционных тестов",
    )
    .await?;
    chat.invite_guest(ws1.id, alice, bob).await?;

    // --- Сессия проекта p1: чат проекта, станции у сессии нет.
    let session = chat
        .open_session(p1, Some("Сессия: backend"), alice)
        .await?;
    // Демонстрация скрытой части: в тексте есть `/review`, в реальной отправке
    // ядро само собрало бы `hidden` из сокращения — сид ставит его напрямую
    // (сообщения сида идут мимо HTTP-обработчика).
    let review_note = trace
        .resolve_capability(CapabilityKind::Shortcut, "review")
        .await?
        .unwrap_or_default();
    let task_msg = chat
        .send_message(
            session.id,
            alice,
            "@reviewer проверь пул-реквест #42 в ветке feature/auth /review",
            &review_note,
            None,
            None,
        )
        .await?
        .ok_or("message failed")?;
    // Ответ агента в фикстуре: от имени reviewer (к нему привязан агент),
    // origin='agent' — как это делает рантайм, а не человек.
    let review_msg = chat
        .send_message_with_origin(
            session.id,
            reviewer,
            "Ревью сделал: конфликт в auth.rs, тесты проваливаются — см. артефакт.",
            "",
            Some(task_msg.id),
            None,
            "agent",
        )
        .await?
        .ok_or("message failed")?;
    chat.add_artifact(
        review_msg.id,
        "review",
        Some("review.md"),
        "# Ревью PR #42\n- конфликт в auth.rs\n- тесты: 2 падают",
    )
    .await?;

    // Тред в сессии: нить от сообщения ревью, заголовок на первом сообщении.
    let (thread, _first) = chat
        .start_thread(
            session.id,
            review_msg.id,
            "Обсуждение ревью",
            "Что именно падает в тестах?",
            "",
            alice,
        )
        .await?
        .ok_or("thread failed")?;
    chat.send_message(
        thread.id,
        bob,
        "Гоняю run-tests, приложу вывод.",
        "",
        None,
        None,
    )
    .await?;

    chat.send_message(session.id, bob, "Отправил фикс в ветку.", "", None, None)
        .await?;

    // --- Общий чат (без воркстейшна) с зашаренным сообщением.
    let general = chat.create_chat(None, Some("Общий чат"), bob).await?;
    chat.add_participant(general.id, alice).await?;
    chat.send_message(
        general.id,
        bob,
        "Привет! Кто возьмёт мобильный клиент?",
        "",
        None,
        None,
    )
    .await?;
    chat.share_message(general.id, review_msg.id, bob).await?;

    // --- Трассировка: выполненная задача + pending human-запрос.
    trace.create_task("seed-task-001", "dev").await?;
    trace
        .add_entry(
            "seed-task-001",
            0,
            "prompt",
            "Проверь пул-реквест #42",
            None,
        )
        .await?;
    trace
        .add_entry(
            "seed-task-001",
            1,
            "llm",
            "План: ревью auth.rs, прогнать тесты.",
            None,
        )
        .await?;
    trace
        .add_entry("seed-task-001", 2, "command", "git diff --stat", None)
        .await?;
    trace
        .add_entry(
            "seed-task-001",
            3,
            "result",
            "Конфликт в auth.rs, тесты падают.",
            None,
        )
        .await?;
    trace.complete_task("seed-task-001", "success").await?;
    let hr = trace
        .create_human_request("seed-task-001", "Какой порт открыть для API?")
        .await?;
    trace.answer_human_request(&hr, "8080").await?;

    trace.create_task("seed-task-002", "dev").await?;
    trace
        .create_human_request("seed-task-002", "Разрешить деплой на прод?")
        .await?;

    tracing::info!(
        "Тестовый набор восстановлен: users={}, teams={} (core)/{} (ui), \
         projects={}/{}/{} ws, chats={}; вход в aga: alice/alice-pass, bob/bob-pass",
        5,
        core,
        ui,
        p1,
        p2,
        p3,
        session.id
    );
    Ok(())
}
