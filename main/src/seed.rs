//! # Тестовый набор (`aga seed --yes`)
//!
//! Без `--yes` команда отказывается: стирает всю БД и git-репозитории проектов
//! и заливает детерминированную фикстуру — id одинаковые между запусками.
//! Запуск — `make seed` (под ядра стенда), локально — `cargo run -- seed --yes`
//! в `main/`. `roles.yaml` не нужен: подкоманда отрабатывает до загрузки конфига.
//!
//! - **Люди:** `alice` (участник) и `bob` (админ), пароли `alice-pass` /
//!   `bob-pass`; `sso_subject` — из `infra/k8s/core/keycloak-realm.json`, вход
//!   через Keycloak находит их же. Агент alice — её замена, выключен; у bob
//!   агента нет.
//! - **Две одинаковые команды**, отличаются LLM: `opencode` (боты `backend`,
//!   `frontend`, `reviewer`, `ops`; подключение `opencode-go`) — для настоящей
//!   работы, `ollama` (те же с `-lite`; `ollama-local`) — проверить, что всё
//!   работает, в том числе без платной подписки. LLM задана каждому боту явно:
//!   смена дефолтной команды не уравняет. `ops` и `ops-lite` — агенты-админы.
//!   Дежурный `duty` — только у `opencode`: в чатах `site` ботов зовут по имени.
//! - **Команда `studio`** (`opencode-go`) — видеоблог: `writer` пишет сценарии,
//!   люди по ним снимают, `director` собирает из отрезков монтажный план,
//!   `editor` — ролик; `studio-ops` — агент-админ. Пары на `ollama` у неё нет:
//!   маленькой модели такая работа не по силам.
//! - **Суперадмин кластера** — бот `superadmin` (`opencode-go`) вне команд:
//!   говорит с ним bob в проекте кластера (`cluster`, заводится последним).
//! - **Проекты**, по одному на команду, код — в git ядра: `site` (ollama) —
//!   одна страница без сборки, `tasks` (opencode) — список задач на Rust, SQLite
//!   и React (`seed/site/`, `seed/tasks/`). В `tasks` есть ветка
//!   `feature/due-date` (`seed/due-date-*.patch`): в ней намеренно не
//!   проверяется дата — об этом замечание ревьюера в чате проекта. Проект не
//!   делят команды: на смену его переменных отвечали бы оба агента-админа.
//!   `blog` (studio) — программа монтажа и сценарий, по которому пора снимать
//!   (`seed/blog/`).
//! - **Станции** выделены командам: `ws-2` — opencode, `ws-1` — ollama, `ws-3` — studio; ботам выдана
//!   `/work/project`, но проект и инструменты на станцию ставит агент-админ.
//! - **Каталог:** скиллы (`seed/skills/`) — по ролям, у `-lite` один `lite`;
//!   сокращения `review`, `deploy-check`, `bug` — чек-листы людям, агенты их
//!   текста не видят.
//!
//! Ключ OpenCode Go админ вводит на странице «LLM» один раз: повторный сид
//! переносит его по адресу подключения.

use crate::chat::{ChatStore, NewMessage, USER_HUMAN};
use crate::platform::{Actor, AgentSpec, CapabilityKind, PlatformStore};
use crate::trace::TraceStore;

/// OpenCode Go (подписка opencode.ai/go): OpenAI-совместимый адрес и модель.
/// DeepSeek доступен, только если в консоли OpenCode включён регион Global
/// (Settings → Privacy).
const OPENCODE_GO_URL: &str = "https://opencode.ai/inference/go/openai/v1";
const OPENCODE_GO_MODEL: &str = "deepseek-v4.1-flash";

/// Содержимое скилла из `seed/skills/`.
macro_rules! skill {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../seed/skills/", $name, ".md")),
        )
    };
}

const SKILLS: &[(&str, &str)] = &[
    skill!("rust-backend"),
    skill!("react-frontend"),
    skill!("git-workflow"),
    skill!("code-review"),
    skill!("tasks-ops"),
    skill!("video-script"),
    skill!("video-plan"),
    skill!("video-edit"),
    skill!("studio-ops"),
    skill!("team-chat"),
    skill!("lite"),
];

const SHORTCUTS: &[(&str, &str)] = &[
    (
        "review",
        "Проверь дифф и прогони тесты: cargo test, тесты фронта; API совпадает \
         с README и frontend/src/api.ts.",
    ),
    (
        "deploy-check",
        "Перед деплоем: миграции на копии базы, сборка обоих образов, /health, \
         переменные и секреты, план отката.",
    ),
    (
        "bug",
        "Опиши ошибку: где — бэкенд или фронтенд; шаги; что ожидалось; что \
         получилось; лог или скриншот.",
    ),
];

/// Файлы проекта из `seed/<папка>/`: путь в репозитории и содержимое.
macro_rules! project_files {
    ($dir:literal: $($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../seed/", $dir, "/", $path)))),*]
    };
}

const SITE: &[(&str, &str)] = project_files!["site":
    "README.md",
    "docker-compose.yml",
    "public/index.html",
    "public/script.js",
    "public/style.css",
];

const TASKS: &[(&str, &str)] = project_files!["tasks":
    ".gitignore",
    "README.md",
    "docker-compose.yml",
    "backend/.dockerignore",
    "backend/Cargo.lock",
    "backend/Cargo.toml",
    "backend/Dockerfile",
    "backend/migrations/001_tasks.sql",
    "backend/src/lib.rs",
    "backend/src/main.rs",
    "frontend/.dockerignore",
    "frontend/Dockerfile",
    "frontend/index.html",
    "frontend/nginx.conf",
    "frontend/package-lock.json",
    "frontend/package.json",
    "frontend/src/App.test.tsx",
    "frontend/src/App.tsx",
    "frontend/src/api.ts",
    "frontend/src/main.tsx",
    "frontend/src/style.css",
    "frontend/tsconfig.json",
    "frontend/vite.config.ts",
];

const BLOG: &[(&str, &str)] = project_files!["blog":
    ".gitignore",
    "README.md",
    "montage.py",
    "test_montage.py",
    "videos/coffee/script.md",
];

/// Ветка `tasks`, о которой переписка в его чате: автор, сообщение, правка.
const DUE_DATE_BRANCH: &str = "feature/due-date";
const DUE_DATE: &[(&str, &str, &str)] = &[
    (
        "backend",
        "feat(api): срок выполнения задачи",
        include_str!("../seed/due-date-api.patch"),
    ),
    (
        "frontend",
        "feat(ui): срок в форме и в списке",
        include_str!("../seed/due-date-form.patch"),
    ),
];

/// Бот — суперадмин кластера.
const SUPERADMIN: &str = "superadmin";

/// Дежурный: отдельный бот, чтобы долгая работа не мешала ему отвечать.
const DUTY: &str = "duty";

/// Папка проекта на станции, выданная обычным ботам её команды.
const PROJECT_FOLDER: &str = "/work/project";

/// Бот команды: имя, роль, шаги, скиллы, агент-админ ли.
struct Bot {
    name: &'static str,
    description: &'static str,
    max_iterations: u32,
    skills: &'static [&'static str],
    is_admin: bool,
}

const OPENCODE_BOTS: &[Bot] = &[
    Bot {
        name: "backend",
        description: "Разработчик бэкенда на Rust: API, данные и их тесты в \
                      backend/. Фронтенд не правит. Поменялся API — описывает \
                      контракт тому, кто делает фронтенд (frontend).",
        max_iterations: 40,
        skills: &["rust-backend", "git-workflow", "team-chat"],
        is_admin: false,
    },
    Bot {
        name: "frontend",
        description: "Разработчик фронтенда на React: страницы, компоненты и \
                      запросы к API в frontend/. Бэкенд не правит. Не хватает \
                      чего-то в API — просит того, кто делает бэкенд (backend).",
        max_iterations: 40,
        skills: &["react-frontend", "git-workflow", "team-chat"],
        is_admin: false,
    },
    Bot {
        name: "reviewer",
        description: "Ревьюер: проверяет ветку целиком — бэкенд, фронтенд и их \
                      стыковку. Код не правит, замечания отдаёт авторам.",
        max_iterations: 20,
        skills: &["code-review", "team-chat"],
        is_admin: false,
    },
    Bot {
        name: "ops",
        description: "Админ станций: доступы, инструменты, переменные и секреты, \
                      запуск и публикация приложения. Код не пишет. Станция \
                      команды — ws-2.",
        max_iterations: 30,
        skills: &["tasks-ops", "team-chat"],
        is_admin: true,
    },
    Bot {
        name: DUTY,
        description: "Дежурный: первым отвечает людям в чате проекта. На вопросы \
                      о проекте отвечает сам — по коду, README и переписке. Код \
                      не правит, станции не настраивает: работу сразу передаёт \
                      тому, кто ею занимается.",
        max_iterations: 20,
        skills: &["team-chat"],
        is_admin: false,
    },
];

const OLLAMA_BOTS: &[Bot] = &[
    Bot {
        name: "backend-lite",
        description: "Разработчик бэкенда на Rust. Отвечай коротко.",
        max_iterations: 10,
        skills: &["lite"],
        is_admin: false,
    },
    Bot {
        name: "frontend-lite",
        description: "Разработчик фронтенда на React. Отвечай коротко.",
        max_iterations: 10,
        skills: &["lite"],
        is_admin: false,
    },
    Bot {
        name: "reviewer-lite",
        description: "Ревьюер кода. Код не правит. Отвечай коротко.",
        max_iterations: 10,
        skills: &["lite"],
        is_admin: false,
    },
    Bot {
        name: "ops-lite",
        description: "Админ станций, станция команды — ws-1. Отвечай коротко.",
        max_iterations: 10,
        skills: &["lite"],
        is_admin: true,
    },
];

const STUDIO_BOTS: &[Bot] = &[
    Bot {
        name: "writer",
        description: "Сценарист видеоблога: предлагает идеи роликов и пишет \
                      сценарии, по которым люди снимают отрезки. Монтажом не \
                      занимается — это director и editor.",
        max_iterations: 20,
        skills: &["video-script", "team-chat"],
        is_admin: false,
    },
    Bot {
        name: "director",
        description: "Режиссёр монтажа: разбирает снятые отрезки, сверяет их со \
                      сценарием и пишет монтажный план. Ролик по плану собирает \
                      editor.",
        max_iterations: 40,
        skills: &["video-plan", "team-chat"],
        is_admin: false,
    },
    Bot {
        name: "editor",
        description: "Монтажёр: собирает ролик по монтажному плану, присылает \
                      его в чат и правит по замечаниям. План с нуля пишет \
                      director.",
        max_iterations: 40,
        skills: &["video-edit", "team-chat"],
        is_admin: false,
    },
    Bot {
        name: "studio-ops",
        description: "Админ станций видеоблога: доступы, инструменты, переменные \
                      и секреты. Сценарии и планы не пишет. Станция команды — \
                      ws-3.",
        max_iterations: 30,
        skills: &["studio-ops", "team-chat"],
        is_admin: true,
    },
];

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

    crate::db::clear(&crate::db::open(db_path).await?).await?;

    // --- Люди: anonymous нужен ChatStore, боты заводятся вместе с командами.
    chat.insert_user("anonymous", "anonymous", true, None)
        .await?;
    let alice = chat
        .insert_user(
            "alice",
            USER_HUMAN,
            false,
            Some("1a1a1a1a-1a1a-4a1a-8a1a-1a1a1a1a1a1a"),
        )
        .await?;
    let bob = chat
        .insert_user(
            "bob",
            USER_HUMAN,
            true, // admin в Keycloak (realmRoles: admin + participant)
            Some("2b2b2b2b-2b2b-4b2b-8b2b-2b2b2b2b2b2b"),
        )
        .await?;
    chat.set_user_password(alice, &crate::auth::hash_password("alice-pass"))
        .await?;
    chat.set_user_password(bob, &crate::auth::hash_password("bob-pass"))
        .await?;
    let by_alice = Actor {
        id: alice,
        name: "alice",
    };
    let by_bob = Actor {
        id: bob,
        name: "bob",
    };

    // --- Каталог: скиллы и сокращения. У code-review в истории две правки,
    // code-style удалён — истории и списку «Удалённые» есть что показать.
    use CapabilityKind::{Shortcut, Skill};
    for (name, content) in SKILLS {
        let draft = match *name {
            "code-review" => "Проверь дифф, замечания — списком.",
            _ => content,
        };
        let id = platform
            .create_capability(Skill, name, draft, by_alice)
            .await?;
        if draft != *content {
            platform
                .update_capability_content(id, content, by_bob)
                .await?;
        }
    }
    let old = "Отступы — 4 пробела, строки — до 100 символов.";
    let old = platform
        .create_capability(Skill, "code-style", old, by_alice)
        .await?;
    platform.delete_capability(old, by_bob).await?;
    for (name, content) in SHORTCUTS {
        platform
            .create_capability(Shortcut, name, content, by_alice)
            .await?;
    }

    // --- LLM: дефолтное — OpenCode Go (ключ вводит админ, см. выше), запасное
    // — локальная модель. Подключение к ollama кластера
    // (`ollama:11434/v1`, модель granite4:tiny-h): seed запускается в
    // поде ядра стенда и пишет подключение прямо в БД
    // (ядро LLM из env не читает — всё живёт в БД). Локально `cargo run --
    // seed` адрес не поменяет: для host-ollama подключение правится на
    // странице «LLM».
    let ollama = platform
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

    // --- Станции: поды ws-1…ws-3 стенда.
    let ws1 = chat.create_workstation("ws-1").await?;
    let ws2 = chat.create_workstation("ws-2").await?;
    let ws3 = chat.create_workstation("ws-3").await?;
    for (ws, description) in [
        (
            &ws1,
            "Установлено: git, curl, bash, Docker с docker compose. Проект site — \
             /work/project; пока там пусто, из git его ставит ops-lite. Сборка не \
             нужна. Запуск: docker compose up -d, порт 8080.",
        ),
        (
            &ws2,
            "Установлено: git, curl, bash, Docker с docker compose. Rust и Node не \
             установлены — их ставит ops (apk). Проект tasks — /work/project; пока там \
             пусто, из git его ставит ops. Запуск: docker compose up -d --build, порт \
             8080.",
        ),
        (
            &ws3,
            "Установлено: git, curl, bash. ffmpeg, Python и шрифт не установлены — их \
             ставит studio-ops (apk). Проект blog — /work/project; пока там пусто, из \
             git его ставит studio-ops. Монтаж: python3 montage.py, как — в README.",
        ),
    ] {
        chat.set_workstation_state(ws.id, "ready").await?;
        chat.describe_workstation(ws.id, description).await?;
    }

    // --- Команды и их боты. Состав ведёт админ (bob), создатель — член команды;
    // каждое добавление — в истории команды.
    let mut teams = Vec::new();
    let mut bots = std::collections::HashMap::new();
    for (team, llm, station, roles) in [
        ("opencode", opencode, ws2.id, OPENCODE_BOTS),
        ("ollama", ollama, ws1.id, OLLAMA_BOTS),
        ("studio", opencode, ws3.id, STUDIO_BOTS),
    ] {
        let team = platform.create_team(team, by_bob).await?;
        teams.push(team);
        chat.set_station_team(station, team).await?;
        let mut members = vec![(alice, "alice")];
        for bot in roles {
            let user = chat.create_bot(bot.name).await?;
            bots.insert(bot.name, user);
            members.push((user, bot.name));
            let agent = platform
                .create_agent(&AgentSpec {
                    user_id: user,
                    description: bot.description.into(),
                    max_iterations: bot.max_iterations,
                    llm_id: Some(llm),
                    skills: bot.skills.iter().map(|s| s.to_string()).collect(),
                    mcp: vec![],
                    enabled: true,
                })
                .await
                .map_err(|e| format!("агент {}: {e:?}", bot.name))?;
            if bot.is_admin {
                platform.set_agent_admin(agent, true).await?;
            } else {
                chat.grant_folder(station, user, PROJECT_FOLDER).await?;
            }
            if bot.name == DUTY {
                platform.set_agent_duty(agent, true).await?;
            }
        }
        for (user, name) in members {
            platform
                .add_team_member(team, user, name, by_bob)
                .await
                .map_err(|e| format!("команда {team}, {name}: {e:?}"))?;
        }
    }
    let (opencode_team, ollama_team, studio_team) = (teams[0], teams[1], teams[2]);

    // --- Агент alice — её замена, пока её нет: на дефолтной LLM, выключен.
    platform
        .create_agent(&AgentSpec {
            user_id: alice,
            description: "Замена alice, пока её нет: отвечает на вопросы о проекте по коду.".into(),
            max_iterations: 10,
            llm_id: None,
            skills: vec!["team-chat".into()],
            mcp: vec![],
            enabled: false,
        })
        .await
        .map_err(|e| format!("агент alice: {e:?}"))?;
    chat.grant_folder(ws2.id, alice, PROJECT_FOLDER).await?;

    // --- Суперадмин кластера: ни в одной команде, отвечает bob в закрытом чате.
    let superadmin = chat.create_bot(SUPERADMIN).await?;
    let superadmin = platform
        .create_agent(&AgentSpec {
            user_id: superadmin,
            description: "Отвечай коротко и по делу: что было, что сделал, что стало.".into(),
            max_iterations: 40,
            llm_id: Some(opencode),
            skills: vec![],
            mcp: vec![],
            enabled: true,
        })
        .await
        .map_err(|e| format!("агент {SUPERADMIN}: {e:?}"))?;
    platform.set_superadmin(superadmin, true).await?;

    // --- Проекты. Внешний адрес site — пример, без ключа.
    let site = platform.create_project("site", ollama_team).await?;
    let tasks = platform.create_project("tasks", opencode_team).await?;
    let blog = platform.create_project("blog", studio_team).await?;
    platform
        .set_project_external(site, Some("git@example.com:site.git"), None)
        .await?;
    let git = crate::git_host::GitHost::from_env(db_path);
    // Сид — полный сброс: репозитории прежнего сида уходят вместе с БД.
    let _ = std::fs::remove_dir_all(git.root());
    for (project, files) in [(site, SITE), (tasks, TASKS), (blog, BLOG)] {
        git.create(project).await?;
        git.seed_files(project, files).await?;
        platform.set_project_git(project).await?;
    }
    git.seed_branch(tasks, DUE_DATE_BRANCH, DUE_DATE).await?;
    // Сервер при этом работает и сам его не заведёт: он делает это при старте.
    crate::cluster_project::ensure(&platform, &chat, &git).await?;

    // --- Чаты tasks: задача прошла бэкенд, фронтенд и ревью, осталось
    // исправить замечания. Ответы ботов — `by_agent`, как их пишет рантайм.
    let session = chat
        .open_session(tasks, Some("Срок выполнения задач"), alice)
        .await?;
    // Текст сокращения в `hidden` кладёт HTTP-обработчик, сид пишет мимо него.
    let review_note = platform
        .resolve_capability(Shortcut, "review")
        .await?
        .unwrap_or_default();
    let mut parent = None;
    for (author, body) in [
        (
            alice,
            "@backend добавь задачам срок выполнения: миграция и API. Потом передай \
             frontend — нужны поле в форме и дата в списке.",
        ),
        (
            bots["backend"],
            "Готово, ветка feature/due-date: миграция 002_due_date.sql, поле due_date \
             (ГГГГ-ММ-ДД или null) в ответах, POST и PATCH /api/tasks, README обновлён. \
             fmt, clippy и тесты проходят.\n\n@frontend теперь форма: поле «Срок» и дата \
             в списке, ветка та же.",
        ),
        (
            bots["frontend"],
            "Форма готова, та же ветка: поле «Срок» при добавлении и «до ДАТА» в \
             списке. Типы, тесты и сборка проходят.\n\n@reviewer проверь feature/due-date.",
        ),
        (
            bots["reviewer"],
            "feature/due-date, два замечания:\n\n\
             - **важно**, backend/src/lib.rs:134 и :150 — due_date сохраняется без \
             проверки: «завтра» или 2027-99-99 попадут в базу. Нужен ответ 400 и тест.\n\
             - мелочь, backend/src/lib.rs:159 — убрать срок нельзя: null в PATCH не \
             отличается от отсутствия поля.\n\n\
             Показывать рано: сначала исправить проверку даты.",
        ),
    ] {
        let sent = chat
            .send_message(
                session.id,
                author,
                NewMessage {
                    parent_id: parent,
                    by_agent: author != alice,
                    ..body.into()
                },
            )
            .await?
            .ok_or("сообщение tasks не записано")?;
        parent = Some(sent.id);
    }
    let review = parent.ok_or("нет сообщения ревьюера")?;
    let (thread, _first) = chat
        .start_thread(
            review,
            alice,
            NewMessage {
                title: Some("Проверка даты"),
                .."Проверять дату только на бэкенде или и в форме?".into()
            },
        )
        .await?
        .ok_or("нить не создана")?;
    chat.send_message(
        thread.id,
        bob,
        "На бэкенде обязательно. В форме поле даты и так не даст ввести лишнего.",
    )
    .await?;
    chat.send_message(
        session.id,
        bob,
        NewMessage {
            hidden: &review_note,
            .."После исправления проверьте ещё раз /review и покажите, как работает".into()
        },
    )
    .await?;

    let talk = chat.open_session(tasks, Some("Идеи"), bob).await?;
    chat.send_message(talk.id, bob, "Что добавим в список задач после сроков?")
        .await?;
    chat.send_message(talk.id, alice, "Я за метки и поиск.")
        .await?;

    // --- Чат site пустой: сразу позвать `@frontend-lite`.
    chat.open_session(site, Some("Проверка"), alice).await?;

    // --- Чат blog: сценарий одобрен, дальше — снять отрезки и позвать director.
    let video = chat.open_session(blog, Some("Кофе в турке"), alice).await?;
    let mut parent = None;
    for (author, body) in [
        (
            alice,
            "@writer нужен короткий ролик про кофе дома, без кофемашины. Что предложишь?",
        ),
        (
            bots["writer"],
            "Три идеи:\n\n\
             1. **Почему кофе в турке горчит** — начать с вопроса, показать одну ошибку \
             и как её не сделать.\n\
             2. **Кофе за минуту** — вся варка без слов, только звуки и подписи.\n\
             3. **Три турки, один кофе** — сравнить, меняется ли вкус.\n\n\
             Первую снять проще всего: нужна одна варка. Какую берём?",
        ),
        (
            alice,
            "Первую. Коротко, секунд на 25, снимать буду телефоном.",
        ),
        (
            bots["writer"],
            "Сценарий — `videos/coffee/script.md`, семь сцен:\n\n\
             1. Стакан кофе с пеной — «Кофе в турке горчит? Вы его кипятите»\n\
             2. Ложка молотого кофе — «Ложка с горкой, помол — как пудра»\n\
             3. Сахар в турку — «Сахар — сразу, если пьёте сладкий»\n\
             4. Турка на огне — «Огонь — самый маленький»\n\
             5. Пена поднимается — «Пена пошла вверх — снимаем»\n\
             6. Кофе льётся в стакан — «Минуту постоял — разливаем»\n\
             7. Стакан, медленно — «Не кипятите — и не горчит»\n\n\
             Снимайте по отрезку на сцену, с запасом в секунду по краям. Отрезки \
             пришлите сюда, подпишите «сцена 2, дубль 1» и позовите director.",
        ),
    ] {
        let sent = chat
            .send_message(
                video.id,
                author,
                NewMessage {
                    parent_id: parent,
                    by_agent: author != alice,
                    ..body.into()
                },
            )
            .await?
            .ok_or("сообщение blog не записано")?;
        parent = Some(sent.id);
    }

    // --- Трассировка: выполненная задача + pending human-запрос.
    trace.create_task("seed-task-001", "dev").await?;
    for (step, (kind, content)) in [
        ("prompt", "Проверь ветку feature/due-date"),
        ("llm", "План: дифф против main, потом тесты."),
        (
            "command",
            "git diff --stat origin/main...origin/feature/due-date",
        ),
        ("result", "6 тестов проходят; due_date не проверяется."),
    ]
    .into_iter()
    .enumerate()
    {
        trace
            .add_entry("seed-task-001", step as i32, kind, content, None)
            .await?;
    }
    trace.complete_task("seed-task-001", "success").await?;
    let hr = trace
        .create_human_request("seed-task-001", "Какой порт открыть для API?")
        .await?;
    trace.answer_human_request(&hr, "8080").await?;

    trace.create_task("seed-task-002", "dev").await?;
    trace
        .create_human_request("seed-task-002", "Разрешить деплой на прод?")
        .await?;

    tracing::info!("Тестовый набор восстановлен; вход: alice/alice-pass, bob/bob-pass");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reseed_keeps_opencode_key_entered_by_admin() {
        let dir = crate::testing::temp_path("aga-seed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.db").display().to_string();

        // Первый сид: подключение дефолтное, ключа ещё нет.
        seed(&path).await.unwrap();
        let store = PlatformStore::new(&path).await.unwrap();
        let conn = store.default_llm_connection().await.unwrap().unwrap();
        assert_eq!(conn.api_url, OPENCODE_GO_URL);
        assert_eq!(conn.api_key, None);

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
    }
    /// Команды сида одинаковы по ролям, кроме дежурного, а отличает их LLM:
    /// дефолтную сменят — боты останутся на своей. Админ станций есть в каждой.
    #[tokio::test]
    async fn teams_mirror_each_other_on_different_llms() {
        let dir = crate::testing::temp_path("aga-seed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.db").display().to_string();
        seed(&path).await.unwrap();
        let store = PlatformStore::new(&path).await.unwrap();
        let chat = ChatStore::new(&path).await.unwrap();

        let llms = store.list_llm_connections().await.unwrap();
        let agents = store.list_agents().await.unwrap();
        let mut roles = Vec::new();
        for (team, llm) in [("opencode", "opencode-go"), ("ollama", "ollama-local")] {
            let llm = llms.iter().find(|c| c.name == llm).unwrap().id;
            let teams = store.list_teams().await.unwrap();
            let team = teams.into_iter().find(|t| t.name == team).unwrap();
            let mut bots = Vec::new();
            for user in team.members {
                let user = chat.get_user(user).await.unwrap().unwrap();
                if user.kind != crate::chat::USER_BOT {
                    continue;
                }
                let agent = agents.iter().find(|a| a.user_id == user.id).unwrap();
                assert_eq!(agent.llm_id, Some(llm), "{}", user.name);
                assert!(!agent.skills.is_empty(), "{}", user.name);
                if agent.is_duty {
                    continue;
                }
                let role = user.name.trim_end_matches("-lite").to_string();
                bots.push((role, agent.is_admin));
            }
            roles.push(bots);
        }
        assert_eq!(roles[0], roles[1]);
        assert_eq!(roles[0].iter().filter(|(_, admin)| *admin).count(), 1);

        // Ветка из переписки tasks есть в его git.
        let git = crate::git_host::GitHost::from_env(&path);
        let (main, branches) = git.branches(2).await.unwrap();
        assert_eq!(main, "main");
        assert!(branches.iter().any(|b| b.name == DUE_DATE_BRANCH));
    }

    #[tokio::test]
    async fn opencode_team_has_separate_duty_bot() {
        let dir = crate::testing::temp_path("aga-seed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.db").display().to_string();
        seed(&path).await.unwrap();
        let store = PlatformStore::new(&path).await.unwrap();
        let chat = ChatStore::new(&path).await.unwrap();

        // Дежурный в наборе один, и станциями он не занят.
        let [duty] = &store.list_duty_agents().await.unwrap()[..] else {
            panic!("дежурный один");
        };
        assert!(duty.enabled && !duty.is_admin);
        let user = chat.get_user(duty.user_id).await.unwrap().unwrap();
        assert_eq!((user.name.as_str(), user.kind.as_str()), (DUTY, "bot"));

        // Отвечает он людям в чатах tasks, а в чатах других команд — никто.
        let users = chat.list_users().await.unwrap();
        let alice = users.iter().find(|u| u.name == "alice").unwrap().id;
        for project in store.get_all_projects().await.unwrap() {
            let session = chat.open_session(project.id, None, alice).await.unwrap();
            let answers = crate::access::duty_agent(&chat, &store, &session, alice).await;
            let expected = (project.name == "tasks").then_some(duty.id);
            assert_eq!(answers.map(|a| a.id), expected, "{}", project.name);
        }
    }

    #[tokio::test]
    async fn seeded_aga_has_cluster_project_after_projects_of_teams() {
        let dir = crate::testing::temp_path("aga-seed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.db").display().to_string();
        seed(&path).await.unwrap();
        let store = PlatformStore::new(&path).await.unwrap();
        let projects = store.get_all_projects().await.unwrap();
        // Номера проектов команд — в адресах git и в e2e: они не сдвигаются.
        let listed = projects.iter().map(|p| (p.id, p.name.as_str()));
        let expected = [(1, "site"), (2, "tasks"), (3, "blog"), (4, "cluster")];
        assert_eq!(listed.collect::<Vec<_>>(), expected);
        assert!(projects[3].is_cluster && projects[3].has_git);
        let git = crate::git_host::GitHost::from_env(&path);
        assert!(git.repo_path(4).join("HEAD").exists());
    }

    fn skill(name: &str) -> &'static str {
        SKILLS.iter().find(|(n, _)| *n == name).unwrap().1
    }

    #[tokio::test]
    async fn seeded_superadmin_is_a_bot_outside_teams() {
        let dir = crate::testing::temp_path("aga-seed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.db").display().to_string();
        seed(&path).await.unwrap();
        let store = PlatformStore::new(&path).await.unwrap();
        let chat = ChatStore::new(&path).await.unwrap();
        let agent = store.superadmin().await.unwrap().unwrap();
        let user = chat.get_user(agent.user_id).await.unwrap().unwrap();
        assert_eq!(
            (user.name.as_str(), user.kind.as_str()),
            (SUPERADMIN, "bot")
        );
        let teams = store.list_teams().await.unwrap();
        assert!(teams.iter().all(|t| !t.members.contains(&user.id)));
    }

    /// Команда studio: сценарист, режиссёр, монтажёр и свой админ станций —
    /// на OpenCode Go, со своей станцией и проектом.
    #[tokio::test]
    async fn studio_team_runs_project_blog_on_its_own_station() {
        let dir = crate::testing::temp_path("aga-seed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.db").display().to_string();
        seed(&path).await.unwrap();
        let store = PlatformStore::new(&path).await.unwrap();
        let chat = ChatStore::new(&path).await.unwrap();

        let teams = store.list_teams().await.unwrap();
        let studio = teams.iter().find(|t| t.name == "studio").unwrap();
        let agents = store.list_agents().await.unwrap();
        let llm = store.default_llm_connection().await.unwrap().unwrap();
        let stations = chat.list_workstations().await.unwrap();
        // Номер пода — id станции: станция команды обязана быть третьей.
        let ws3 = stations.iter().find(|w| w.name == "ws-3").unwrap();
        assert_eq!(ws3.id, 3);
        assert_eq!(ws3.team_id, Some(studio.id));

        let mut bots = Vec::new();
        for user in &studio.members {
            let user = chat.get_user(*user).await.unwrap().unwrap();
            if user.kind != crate::chat::USER_BOT {
                continue;
            }
            let agent = agents.iter().find(|a| a.user_id == user.id).unwrap();
            assert_eq!(agent.llm_id, Some(llm.id), "{}", user.name);
            for ws in &stations {
                let folders = chat.station_folders(ws.id, user.id).await.unwrap();
                let expected: &[&str] = if ws.id == ws3.id && !agent.is_admin {
                    &[PROJECT_FOLDER]
                } else {
                    &[]
                };
                assert_eq!(folders, expected, "{} на {}", user.name, ws.name);
            }
            bots.push((user.name, agent.is_admin));
        }
        let expected = [
            ("writer", false),
            ("director", false),
            ("editor", false),
            ("studio-ops", true),
        ];
        assert_eq!(
            bots,
            expected.map(|(name, admin)| (name.to_string(), admin))
        );

        let projects = store.get_all_projects().await.unwrap();
        let blog = projects.iter().find(|p| p.name == "blog").unwrap();
        assert_eq!(blog.team_ids, [studio.id]);
        let git = crate::git_host::GitHost::from_env(&path);
        for file in ["montage.py", "videos/coffee/script.md"] {
            let shown = std::process::Command::new("git")
                .arg("-C")
                .arg(git.repo_path(blog.id))
                .args(["cat-file", "-e", &format!("main:{file}")])
                .status()
                .unwrap();
            assert!(shown.success(), "{file}");
        }
    }

    /// Сценарий в чате — тот же, что в git: по нему снимают и монтируют.
    #[tokio::test]
    async fn blog_chat_ends_with_approved_script_that_is_in_its_git() {
        let dir = crate::testing::temp_path("aga-seed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.db").display().to_string();
        seed(&path).await.unwrap();
        let pool = crate::db::open(&path).await.unwrap();
        let (author, body): (String, String) = sqlx::query_as(
            "SELECT u.name, m.body FROM messages m JOIN chat_users u ON u.id = m.author_id \
             WHERE m.body LIKE '%videos/coffee/script.md%' ORDER BY m.id DESC LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(author, "writer");
        let script = BLOG.iter().find(|(p, _)| *p == "videos/coffee/script.md");
        let script = script.unwrap().1;
        let lines: Vec<_> = body.split('«').skip(1).take(7).collect();
        assert_eq!(lines.len(), 7);
        for line in lines {
            let line = line.split('»').next().unwrap();
            assert!(script.contains(line), "{line}");
        }
    }

    #[test]
    fn writer_offers_ideas_first_then_writes_numbered_scenes_and_saves_approved_script() {
        let skill = skill("video-script");
        assert!(skill.contains("сначала предложи 3–5 идей"));
        assert!(skill.contains("Сценарий пиши по выбранной"));
        assert!(skill.contains("таблица с номерами сцен"));
        assert!(skill.contains("Сценарий одобрили — сохрани"));
    }

    #[test]
    fn director_asks_what_is_in_clip_when_script_and_caption_do_not_tell() {
        let skill = skill("video-plan");
        assert!(skill.contains("Картинку ты не видишь"));
        assert!(skill.contains("спроси через `ask_human`, не угадывай"));
    }

    #[test]
    fn director_keeps_montage_plan_as_file_and_not_as_chat_plan() {
        assert!(skill("video-plan").contains(
            "План — файл `videos/<ролик>/plan.json`, а не план чата: `create_plan` для него не \
             вызывай"
        ));
    }

    #[test]
    fn director_picks_take_by_speech_and_cuts_in_pauses() {
        let skill = skill("video-plan");
        assert!(skill.contains("python3 montage.py speech clips/<ролик>/*.mp4"));
        assert!(skill.contains("из дублей бери тот, где фраза сказана целиком"));
        assert!(skill.contains("Границу ставь в паузу"));
    }

    #[test]
    fn editor_changes_plan_on_remark_and_sends_new_version_as_new_message() {
        let skill = skill("video-edit");
        assert!(skill.contains("Правь план, а не `montage.py`"));
        assert!(skill.contains("новую версию пришли новым сообщением"));
    }

    #[test]
    fn git_workflow_merges_into_main_only_work_accepted_by_human() {
        let workflow = skill("git-workflow");
        assert!(workflow.contains("В `main` вливай только работу, которую принял человек"));
        assert!(!workflow.contains("В `main` не пушь"));
        // Ревьюер говорит, готово ли к показу: слияние решает человек.
        assert!(!skill("code-review").contains("можно сливать"));
    }

    /// Сценарии и планы коммитят боты, а автора git на станции не знает.
    #[test]
    fn studio_ops_sets_commit_author_when_installing_project() {
        assert!(skill("studio-ops").contains("git config user.name studio"));
    }

    /// Файл, забытый в списке, не попал бы в git проекта.
    #[test]
    fn every_project_file_is_embedded() {
        for (dir, files) in [("site", SITE), ("tasks", TASKS), ("blog", BLOG)] {
            let out = std::process::Command::new("git")
                .args(["ls-files", "-co", "--exclude-standard"])
                .current_dir(format!("{}/seed/{dir}", env!("CARGO_MANIFEST_DIR")))
                .output()
                .unwrap();
            let listed = std::str::from_utf8(&out.stdout).unwrap();
            let mut listed: Vec<_> = listed.lines().collect();
            listed.sort_unstable();
            let mut embedded: Vec<_> = files.iter().map(|(path, _)| *path).collect();
            embedded.sort_unstable();
            assert_eq!(embedded, listed, "{dir}");
        }
    }
}
