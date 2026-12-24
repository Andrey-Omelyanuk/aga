//! # Тестовый набор (`aga seed --yes`)
//!
//! Без `--yes` команда отказывается (стирает всю БД). Восстанавливает в БД
//! детерминированную фикстуру (юзеры, каталог способностей — включая сокращения
//! `review` и `deploy-check`; у сообщения задачи в сессии `hidden` заполнен по
//! `/review`, команды без ролей, созданные админом bob (он — член всех), с
//! историей состава: `core` (bob, alice, coder, reviewer) и `ui` (bob, alice,
//! coder), проекты с командой — `core` ведёт backend (git в ядре, пустой) и
//! mobile (без git), `ui` — `mobx-model-ui` (git в ядре `/git/3.git` с README в
//! первом коммите — его ставит станция в e2e; внешний адрес
//! `git@github.com:Andrey-Omelyanuk/mobx-model-ui.git` без ключа), `opencode` —
//! `playground` (git в ядре `/git/4.git`; боты `developer` и `critic` на
//! подключении `opencode-go`, папка `/work/project` на ws-2; сид стирает
//! прежние репозитории вместе с БД); агенты на ботах `coder` (скиллы
//! `git-workflow`/`ui-review`) и `reviewer` (`code-review`) и агент-замена
//! alice — выключен; станции ws-1 (описание, alice выдана папка
//! `/work/project`) и ws-2 (ботов команды `opencode`), сессия проекта с тредом
//! и артефактом, общий чат с share, выполненная задача с trace-записями +
//! pending human-запрос). Семантика — полный сброс: все таблицы очищаются
//! (`clear_all` в PlatformStore/ChatStore) и `sqlite_sequence` сбрасывается —
//! ID стабильны между запусками. Seed создаёт и подключения к LLM: дефолтное
//! `opencode-go` (OpenCode Go, `deepseek-v4.1-flash`; ключ админ вводит на
//! странице «LLM», повторный сид переносит его по адресу подключения) и
//! запасное (`ollama-local`, адрес `http://ollama:11434/v1`, модель
//! `granite4:tiny-h`, температура 0.2 — при дефолтных 0.7 маленькая модель то и
//! дело пересылает вопрос людям через `ask_human` — ollama
//! кластера, `make llm-up`; локально `cargo run -- seed --yes` для host-ollama адрес
//! правится на странице «LLM»). Запуск: `make seed` (под ядра стенда); локально — `cargo run -- seed --yes` в `main/`.
//! `roles.yaml` для сида не нужен — подкоманда отрабатывает до загрузки
//! конфига. Пользователи `alice`/`bob` (пароли `alice-pass`/`bob-pass`) —
//! локальные учётки с фиксированными `sso_subject` из
//! `infra/k8s/core/keycloak-realm.json` — при включённом SSO вход через
//! Keycloak находит именно их; `coder`/`reviewer` — боты aga.

use crate::chat::{ChatStore, USER_HUMAN};
use crate::platform::{Actor, AgentSpec, CapabilityKind, PlatformStore};
use crate::trace::TraceStore;

/// OpenCode Go (подписка opencode.ai/go): OpenAI-совместимый адрес и модель.
/// DeepSeek доступен, только если в консоли OpenCode включён регион Global
/// (Settings → Privacy).
const OPENCODE_GO_URL: &str = "https://opencode.ai/inference/go/openai/v1";
const OPENCODE_GO_MODEL: &str = "deepseek-v4.1-flash";

/// Тестовый набор: очищает БД и восстанавливает детерминированную фикстуру
/// (фиксированные ID) для демо и отладки. Запуск — `aga seed` (см. main.rs),
/// из make — `make seed`.
pub async fn seed(db_path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let platform = PlatformStore::new(db_path).await?;
    let trace = TraceStore::new(db_path).await?;
    let chat = ChatStore::new(db_path).await?;

    // Ключ OpenCode Go админ вводит на странице «LLM» один раз: сид стирает
    // БД, но ключ подключения с тем же адресом переносит в новый набор.
    let opencode_key = platform
        .list_llm_connections()
        .await?
        .into_iter()
        .filter(|c| c.api_url == OPENCODE_GO_URL)
        .find_map(|c| c.api_key);

    trace.clear_all().await?;
    platform.clear_all().await?;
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
    // Боты команды opencode.
    let developer = chat.create_bot("developer").await?;
    let critic = chat.create_bot("critic").await?;
    let _ = anonymous;

    // --- Каталог способностей: скиллы и сокращения с одним текущим содержимым.
    // Создание пишет запись истории (актор — alice, участник из фикстуры).
    let review = platform
        .create_capability(
            CapabilityKind::Skill,
            "code-review",
            "Ревью по чеклисту: архитектура, безопасность, тесты, перфора",
            alice,
            "alice",
        )
        .await?;
    let _ = review;
    platform
        .create_capability(
            CapabilityKind::Skill,
            "git-workflow",
            "Ветки feature/*, коммиты по conventional-commits.",
            alice,
            "alice",
        )
        .await?;
    // Скилл UI-ревью (UI-библиотека mobx-model-ui).
    platform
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
    platform
        .create_capability(
            CapabilityKind::Shortcut,
            "review",
            "Проверь дифф и прогони тесты, замечания — списком.",
            alice,
            "alice",
        )
        .await?;
    platform
        .create_capability(
            CapabilityKind::Shortcut,
            "deploy-check",
            "Перед деплоем: миграции, health-check, план отката.",
            alice,
            "alice",
        )
        .await?;

    // --- LLM: дефолтное — OpenCode Go (ключ вводит админ, см. выше), запасное
    // — локальная модель. Подключение к ollama кластера
    // (`ollama:11434/v1`, модель granite4:tiny-h): seed запускается в
    // поде ядра стенда и пишет подключение прямо в БД
    // (ядро LLM из env не читает — всё живёт в БД). Локально `cargo run --
    // seed` адрес не поменяет: для host-ollama подключение правится на
    // странице «LLM».
    platform
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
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
    let opencode = platform
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "opencode-go".into(),
            api_url: OPENCODE_GO_URL.into(),
            api_key: opencode_key,
            model_name: OPENCODE_GO_MODEL.into(),
            native_tools: true,
            // Рассуждения модели входят в предел ответа: дефолтных 2048 мало.
            max_tokens: Some(16_384),
            temperature: None,
        })
        .await?;
    platform.set_default_llm(opencode).await?;

    // --- Команды: ролей внутри нет, состав ведёт глобальный админ (bob),
    // создатель — член команды. core ведёт backend и mobile (bob, alice,
    // coder, reviewer), ui — UI-библиотеку (bob, alice, coder). Каждое
    // добавление пишется в историю команды.
    let by_bob = || Actor {
        id: bob,
        name: "bob",
    };
    let core = platform.create_team("core", by_bob()).await?;
    for (user, name) in [(alice, "alice"), (coder, "coder"), (reviewer, "reviewer")] {
        platform
            .add_team_member(core, user, name, by_bob())
            .await
            .map_err(|e| format!("team core: {e:?}"))?;
    }
    let ui = platform.create_team("ui", by_bob()).await?;
    for (user, name) in [(alice, "alice"), (coder, "coder")] {
        platform
            .add_team_member(ui, user, name, by_bob())
            .await
            .map_err(|e| format!("team ui: {e:?}"))?;
    }

    // Команда opencode: все её боты — на подключении opencode-go, какой бы ни
    // была дефолтная LLM.
    let oc = platform.create_team("opencode", by_bob()).await?;
    for (user, name) in [
        (alice, "alice"),
        (developer, "developer"),
        (critic, "critic"),
    ] {
        platform
            .add_team_member(oc, user, name, by_bob())
            .await
            .map_err(|e| format!("team opencode: {e:?}"))?;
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
    platform
        .create_agent(&agent(
            coder,
            "Разработчик: API, БД, интеграции, UI-компоненты.",
            &["cat", "ls", "grep", "find", "git"],
            &["git-workflow", "ui-review"],
        ))
        .await
        .map_err(|e| format!("agent coder: {e:?}"))?;
    platform
        .create_agent(&agent(
            reviewer,
            "Ревьюер: читает дифф и код, замечания — списком.",
            &["cat", "grep", "git"],
            &["code-review"],
        ))
        .await
        .map_err(|e| format!("agent reviewer: {e:?}"))?;
    platform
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
    platform
        .create_agent(&AgentSpec {
            llm_id: Some(opencode),
            max_iterations: 40,
            ..agent(
                developer,
                "Разработчик: пишет код на станции в /work/project, работает в \
                 отдельной ветке, коммитит и пушит её в git проекта. Готовую \
                 работу проверяет ревьюер critic. Имя с @ в любом месте \
                 сообщения вызывает этого участника, поэтому @critic пишет, \
                 только когда ветка запушена и её пора проверить: с именем \
                 ветки и описанием изменений. Во всех остальных случаях — \
                 рассказ о себе, планы, «принято», «спасибо», «жду» — пишет \
                 имена без @.",
                &[
                    "cat", "ls", "grep", "find", "head", "tail", "wc", "sort", "diff", "sed",
                    "tee", "mkdir", "cp", "mv", "rm", "touch", "git", "aga",
                ],
                &["git-workflow"],
            )
        })
        .await
        .map_err(|e| format!("agent developer: {e:?}"))?;
    platform
        .create_agent(&AgentSpec {
            llm_id: Some(opencode),
            max_iterations: 20,
            ..agent(
                critic,
                "Ревьюер: читает дифф и код ветки, замечания — списком. Код сам не \
                 правит. Имя с @ в любом месте сообщения вызывает этого \
                 участника, поэтому автора ветки пишет через @, только когда \
                 ему нужно исправить замечания. Во всех остальных случаях — \
                 замечаний нет, проверять нечего, «принято», «жду» — пишет \
                 имена без @.",
                &[
                    "cat", "ls", "grep", "find", "head", "tail", "wc", "diff", "git",
                ],
                &["code-review"],
            )
        })
        .await
        .map_err(|e| format!("agent critic: {e:?}"))?;

    // --- Проекты с командой. git-репозиторий в ядре — у backend (пустой) и
    // mobx-model-ui (README в первом коммите: с него станция ставит проект в
    // e2e); mobile — без git, только файлы и чаты. У mobx-model-ui —
    // внешний репозиторий без ключа.
    let p1 = platform.create_project("backend", core).await?;
    let p2 = platform.create_project("mobile", core).await?;
    let p3 = platform.create_project("mobx-model-ui", ui).await?;
    platform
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
    platform.set_project_git(p1).await?;
    git.create(p3).await?;
    git.seed_files(
        p3,
        &[(
            "README.md",
            "# mobx-model-ui\n\nUI-библиотека на mobx (тестовый набор aga).\n",
        )],
    )
    .await?;
    platform.set_project_git(p3).await?;
    let p4 = platform.create_project("playground", oc).await?;
    git.create(p4).await?;
    git.seed_files(
        p4,
        &[(
            "README.md",
            "# playground\n\nПесочница команды opencode (тестовый набор aga).\n",
        )],
    )
    .await?;
    platform.set_project_git(p4).await?;

    // --- Станции: готовые (поды ws-1/ws-2 стенда). Держателя
    // и гостей нет: alice выдана папка проекта на ws-1, ботам команды
    // opencode — на ws-2.
    let ws1 = chat.create_workstation("ws-1").await?;
    let ws2 = chat.create_workstation("ws-2").await?;
    chat.set_workstation_state(ws1.id, "ready").await?;
    chat.set_workstation_state(ws2.id, "ready").await?;
    chat.describe_workstation(
        ws1.id,
        "backend (example.com/backend.git) в /work/project, ветка feature/auth; \
         Docker для интеграционных тестов",
    )
    .await?;
    chat.grant_folder(ws1.id, alice, "/work/project").await?;
    chat.describe_workstation(
        ws2.id,
        "playground в /work/project — станция команды opencode",
    )
    .await?;
    for bot in [developer, critic] {
        chat.grant_folder(ws2.id, bot, "/work/project").await?;
    }

    // --- Сессия проекта p1: чат проекта, станции у сессии нет.
    let session = chat
        .open_session(p1, Some("Сессия: backend"), alice)
        .await?;
    // Демонстрация скрытой части: в тексте есть `/review`, в реальной отправке
    // ядро само собрало бы `hidden` из сокращения — сид ставит его напрямую
    // (сообщения сида идут мимо HTTP-обработчика).
    let review_note = platform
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
        "Тестовый набор восстановлен: users={}, teams={} (core)/{} (ui)/{} (opencode), \
         projects={}/{}/{}/{}, chats={}; вход в aga: alice/alice-pass, bob/bob-pass",
        7,
        core,
        ui,
        oc,
        p1,
        p2,
        p3,
        p4,
        session.id
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reseed_keeps_opencode_key_entered_by_admin() {
        let dir = crate::testing::temp_dir().join(format!("aga-seed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.db").display().to_string();

        // Первый сид: подключение дефолтное, ключа ещё нет.
        seed(&path).await.unwrap();
        let store = PlatformStore::new(&path).await.unwrap();
        let conn = store.default_llm_connection().await.unwrap().unwrap();
        assert_eq!(conn.api_url, OPENCODE_GO_URL);
        assert_eq!(conn.api_key, None);
        // Все агенты сида ходят в это подключение — ключ нужен в одном месте.
        assert!(store
            .list_agents()
            .await
            .unwrap()
            .iter()
            .all(|a| a.llm_id.is_none_or(|id| id == conn.id)));

        // Админ ввёл ключ — следующий сид его сохраняет и никому больше не даёт.
        store
            .update_llm_connection(
                conn.id,
                &crate::platform::LlmConnectionSpec {
                    name: conn.name,
                    api_url: conn.api_url,
                    api_key: Some("go-key".into()),
                    model_name: conn.model_name,
                    native_tools: conn.native_tools,
                    max_tokens: conn.max_tokens,
                    temperature: conn.temperature,
                },
            )
            .await
            .unwrap();
        seed(&path).await.unwrap();
        for c in store.list_llm_connections().await.unwrap() {
            let expected = (c.api_url == OPENCODE_GO_URL).then_some("go-key");
            assert_eq!(c.api_key.as_deref(), expected, "{}", c.name);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
