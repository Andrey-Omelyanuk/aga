-- Схема БД ядра: одна на все хранилища, накатывается при каждом открытии
-- (`db::open`). Миграций нет: новая колонка — правка здесь и сброс стенда
-- (`make reset`). Схема в картинках — er-diagram.md в корне.

-- === Модель чата (chat/) ===

CREATE TABLE IF NOT EXISTS chat_users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'human',
    is_super_user INTEGER NOT NULL DEFAULT 0,
    sso_subject TEXT,
    -- Деактивированный (0) входит и читает, но никуда не пишет.
    active INTEGER NOT NULL DEFAULT 1,
    -- Локальный вход: хеш пароля (у людей, не у ботов).
    password_hash TEXT,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
-- По имени `@имя` находит адресата, а человек из Keycloak с логином бота входит
-- под этим ботом.
CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_users_name ON chat_users(name);

-- Служебные настройки входа (секрет подписи локальных токенов).
CREATE TABLE IF NOT EXISTS auth_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS chats (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    root_id INTEGER NOT NULL,
    parent_id INTEGER,
    level INTEGER NOT NULL DEFAULT 0,
    title TEXT,
    -- Нить: сообщение родителя, от которого она начата.
    start_message_id INTEGER,
    created_by_id INTEGER NOT NULL REFERENCES chat_users(id),
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    -- 'CLOSED' — в архиве: так называлось закрытие, и прежние закрытые чаты
    -- оказались в архиве без переноса.
    state TEXT NOT NULL DEFAULT 'OPEN'
);
CREATE INDEX IF NOT EXISTS idx_chats_root ON chats(root_id);

-- Сессия — корневой чат проекта (1:1). Чаты проекта настроек (`cluster_project`)
-- закрытые: их видят и пишут в них только суперпользователи и бот-админ.
CREATE TABLE IF NOT EXISTS sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id INTEGER NOT NULL UNIQUE REFERENCES chats(id),
    project_id INTEGER NOT NULL,
    owner_id INTEGER NOT NULL REFERENCES chat_users(id),
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    closed_at DATETIME
);

-- Участники корневого чата: автор, позванные и те, кто в нём писал. У них чат в
-- списке; нити своих участников не имеют. Таблицей с новым именем, а не прежней
-- `chat_participants`: в той были только авторы и агенты, и по пустоте этой видно,
-- что чат прежней версии ещё не перенесён (`ChatStore::adopt_members`).
CREATE TABLE IF NOT EXISTS chat_members (
    chat_id INTEGER NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES chat_users(id),
    -- Закрепил у себя; вышел из чата — закрепление пропало вместе со строкой.
    pinned INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat_id, user_id)
);

CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id INTEGER NOT NULL REFERENCES chats(id),
    parent_id INTEGER,
    author_id INTEGER NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    -- Заголовок нити — на её первом сообщении.
    title TEXT,
    -- Отправленное из нити в родителя: сообщение-источник.
    thread_of_id INTEGER,
    body TEXT NOT NULL,
    -- Тексты сокращений `/имя`, снимком на момент отправки.
    hidden TEXT NOT NULL DEFAULT '',
    origin TEXT NOT NULL DEFAULT 'user',
    kind TEXT NOT NULL DEFAULT 'text',
    tool_call TEXT
);
CREATE INDEX IF NOT EXISTS idx_messages_chat ON messages(chat_id);
CREATE INDEX IF NOT EXISTS idx_messages_parent ON messages(parent_id);

-- По какому сообщению агент написал своё: по цепочке виден человек, с чьей просьбы
-- всё началось, даже если её передавали боты (`ChatStore::request_of`).
CREATE TABLE IF NOT EXISTS message_triggers (
    message_id INTEGER PRIMARY KEY,
    trigger_id INTEGER NOT NULL
);

-- До какого сообщения корневой чат прочитан пользователем.
CREATE TABLE IF NOT EXISTS chat_reads (
    chat_id INTEGER NOT NULL REFERENCES chats(id),
    user_id INTEGER NOT NULL REFERENCES chat_users(id),
    message_id INTEGER NOT NULL,
    PRIMARY KEY (chat_id, user_id)
);

-- === Задачи по расписанию (chat/schedule.rs) ===
-- Всё время — в UTC, записанное ядром (не CURRENT_TIMESTAMP): сроки сравниваются
-- строками одного вида.

CREATE TABLE IF NOT EXISTS scheduled_tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Нить задачи: в ней появляются сообщения по расписанию.
    chat_id INTEGER NOT NULL UNIQUE REFERENCES chats(id),
    title TEXT NOT NULL,
    text TEXT NOT NULL,
    -- Человек, который попросил: сообщения по расписанию — от его имени.
    asked_by_id INTEGER NOT NULL REFERENCES chat_users(id),
    -- Чей агент поставил задачу и отвечает на них.
    agent_user_id INTEGER NOT NULL REFERENCES chat_users(id),
    -- От него считаются повторы: время дня, число месяца.
    first_at DATETIME NOT NULL,
    -- Повтор (`Every`); NULL — один раз.
    every TEXT,
    -- Часовой пояс попросившего, минут от UTC: по нему — дни недели и числа.
    utc_offset INTEGER NOT NULL,
    -- NULL — запусков больше не будет.
    next_at DATETIME,
    -- Сообщение, по которому бот сейчас работает.
    run_message_id INTEGER,
    -- active; done — разовая, чей прогон кончился; cancelled.
    state TEXT NOT NULL DEFAULT 'active'
);

-- Сообщения по расписанию и отчёты о них в самом чате.
CREATE TABLE IF NOT EXISTS scheduled_runs (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id),
    task_id INTEGER NOT NULL REFERENCES scheduled_tasks(id),
    report_id INTEGER
);
CREATE INDEX IF NOT EXISTS idx_scheduled_runs_report ON scheduled_runs(report_id);

-- Часовой пояс пользователя, минут от UTC: его присылает браузер с сообщением.
CREATE TABLE IF NOT EXISTS user_offsets (
    user_id INTEGER PRIMARY KEY REFERENCES chat_users(id),
    minutes INTEGER NOT NULL
);

-- Настройки пользователя в веб-клиенте, одинаковые на всех его устройствах: язык,
-- последний проект, что свёрнуто. Нет строки — значение по умолчанию.
CREATE TABLE IF NOT EXISTS user_preferences (
    user_id INTEGER NOT NULL REFERENCES chat_users(id),
    -- Имя и значение (JSON) даёт веб-клиент, ядро их не разбирает.
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (user_id, name)
);

-- === Станции (chat/stations.rs) ===

CREATE TABLE IF NOT EXISTS workstations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'creating',
    description TEXT NOT NULL DEFAULT '',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- Команда, которой станция выделена, — не больше одной. Строки нет — станция
-- ничья: на ней не работает никто. Таблицей, а не колонкой станции: её
-- старая БД получит без сброса стенда.
CREATE TABLE IF NOT EXISTS station_teams (
    workstation_id INTEGER PRIMARY KEY REFERENCES workstations(id) ON DELETE CASCADE,
    team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE
);

-- Под станции, как его назвал кластер: `ws-<id>` у набора стенда, `ws-<id>-0` у
-- поднятой отдельно. Строки нет — `ws-<id>`.
CREATE TABLE IF NOT EXISTS station_pods (
    workstation_id INTEGER PRIMARY KEY REFERENCES workstations(id) ON DELETE CASCADE,
    pod TEXT NOT NULL
);

-- Доступ обычного агента к папке в любом месте станции (с дочерними).
CREATE TABLE IF NOT EXISTS workstation_folders (
    workstation_id INTEGER NOT NULL REFERENCES workstations(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES chat_users(id),
    folder TEXT NOT NULL,
    PRIMARY KEY (workstation_id, user_id, folder)
);

-- Окружение станции: переменные и секреты, переданные на неё ботом-админом.
-- Значения секретов нужны ядру для окружения команд и закрытия `***` в выводе.
CREATE TABLE IF NOT EXISTS workstation_env (
    workstation_id INTEGER NOT NULL REFERENCES workstations(id) ON DELETE CASCADE,
    -- Проект, от которого переменная передана.
    project_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    is_secret INTEGER NOT NULL DEFAULT 0,
    updated_by INTEGER,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (workstation_id, name)
);

-- Доступ команды агента к ядру (git, файлы) от имени его пользователя: выдаётся
-- на время команды; срок — страховка на случай падения рантайма.
CREATE TABLE IF NOT EXISTS station_tokens (
    token TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES chat_users(id),
    -- Чат агента: по нему видны проект и файлы чата.
    chat_id INTEGER NOT NULL,
    expires_at DATETIME NOT NULL
);

-- Пропуск бота-админа в API ядра на время одного вызова инструмента
-- (chat/passes.rs): правка идёт с правами того, кто попросил. Отдельно от доступа
-- команд (`station_tokens`): тот модель видит на станции, и удаляла бы им без согласия.
CREATE TABLE IF NOT EXISTS admin_passes (
    token TEXT PRIMARY KEY,
    asker_id INTEGER NOT NULL REFERENCES chat_users(id),
    admin_id INTEGER NOT NULL REFERENCES chat_users(id),
    -- Проект чата, где попросили: пропуск годится только для его переменных и
    -- секретов. NULL — чат настроек, годится для всего.
    project_id INTEGER,
    expires_at DATETIME NOT NULL
);

-- === Файлы (chat/files.rs) ===
-- Байты — в хранилище по ключу `<секрет области>/<секрет файла>`.

-- Область: проект, корневой чат или пользователь.
CREATE TABLE IF NOT EXISTS file_areas (
    kind TEXT NOT NULL,
    owner_id INTEGER NOT NULL,
    secret TEXT NOT NULL UNIQUE,
    PRIMARY KEY (kind, owner_id)
);

CREATE TABLE IF NOT EXISTS file_nodes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    area_kind TEXT NOT NULL,
    area_id INTEGER NOT NULL,
    -- 0 — корень области (NULL сломал бы уникальность имени).
    parent_id INTEGER NOT NULL DEFAULT 0,
    name TEXT NOT NULL,
    is_dir INTEGER NOT NULL,
    secret TEXT NOT NULL,
    size INTEGER NOT NULL DEFAULT 0,
    content_type TEXT NOT NULL DEFAULT 'application/octet-stream',
    message_id INTEGER,
    updated_by INTEGER,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (area_kind, area_id, parent_id, name)
);
CREATE INDEX IF NOT EXISTS idx_file_nodes_message ON file_nodes(message_id);

-- Запись голоса, текст которой уже в сообщении: люди её слушают, агент не видит.
-- По секрету файла: у копии сообщения в родителе нити он тот же. Таблицей, а не
-- колонкой: её старая БД получит без сброса стенда.
CREATE TABLE IF NOT EXISTS voice_files (
    secret TEXT PRIMARY KEY
);

-- Режим «Общение» (chat/talk.rs): сообщение отправлено из него. Таблицами, а не
-- колонками сообщения: их старая БД получит без сброса стенда.
CREATE TABLE IF NOT EXISTS talk_messages (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id)
);
-- Кому слышна запись ответа дежурного.
CREATE TABLE IF NOT EXISTS narrated_replies (
    message_id INTEGER NOT NULL REFERENCES messages(id),
    user_id INTEGER NOT NULL REFERENCES chat_users(id),
    PRIMARY KEY (message_id, user_id)
);

-- Файл к сообщению, которое ещё не отправлено: байты уже в хранилище, а среди
-- файлов чата он появится вместе с сообщением.
CREATE TABLE IF NOT EXISTS chat_uploads (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Корневой чат: нити делят файлы с ним.
    chat_id INTEGER NOT NULL REFERENCES chats(id),
    user_id INTEGER NOT NULL REFERENCES chat_users(id),
    name TEXT NOT NULL,
    secret TEXT NOT NULL,
    size INTEGER NOT NULL,
    content_type TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- === Платформа (platform/) ===
-- Пользователи здесь — id из chat_users без внешнего ключа.

CREATE TABLE IF NOT EXISTS teams (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS team_members (
    team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL,
    PRIMARY KEY (team_id, user_id)
);

-- Истории (команды, проекта, каталога): кто, когда и что сделал. Имена — снимок
-- на момент правки: переименование учётки историю не искажает.
CREATE TABLE IF NOT EXISTS team_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    action TEXT NOT NULL,
    user_id INTEGER NOT NULL,
    user_name TEXT NOT NULL,
    actor_id INTEGER NOT NULL,
    actor_name TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- Кто попросил бота-админа о правке. Таблицами, а не колонками историй: их старая
-- БД получит без сброса стенда.
CREATE TABLE IF NOT EXISTS team_history_askers (
    entry_id INTEGER PRIMARY KEY REFERENCES team_history(id) ON DELETE CASCADE,
    asked_by_name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS project_history_askers (
    entry_id INTEGER PRIMARY KEY REFERENCES project_history(id) ON DELETE CASCADE,
    asked_by_name TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS projects (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    -- git-репозиторий в ядре необязателен, внешний — адрес и ключ.
    has_git INTEGER NOT NULL DEFAULT 0,
    external_url TEXT,
    external_key TEXT,
    frozen INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- Проект настроек — один на стенд, без команд. Имя таблицы — от прежнего
-- проекта кластера: он им и стал. Видят его только
-- суперпользователи и бот-админ. Таблицей, а не колонкой проекта: её старая БД
-- получит без сброса стенда.
CREATE TABLE IF NOT EXISTS cluster_project (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    project_id INTEGER NOT NULL REFERENCES projects(id)
);

-- Команды проекта: у всех, кроме проекта настроек, хотя бы одна есть всегда.
CREATE TABLE IF NOT EXISTS project_teams (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    team_id INTEGER NOT NULL REFERENCES teams(id),
    PRIMARY KEY (project_id, team_id)
);

-- Переменные окружения и секреты проекта (одно пространство имён).
CREATE TABLE IF NOT EXISTS project_env (
    project_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    is_secret INTEGER NOT NULL DEFAULT 0,
    updated_by INTEGER,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (project_id, name)
);

-- Без значений переменных и секретов.
CREATE TABLE IF NOT EXISTS project_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id INTEGER NOT NULL,
    action TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '',
    actor_id INTEGER NOT NULL,
    actor_name TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_project_history ON project_history(project_id);

-- Опубликованные приложения: имя субдомена (одно на стенд) → станция и порт.
CREATE TABLE IF NOT EXISTS publications (
    name TEXT PRIMARY KEY,
    project_id INTEGER NOT NULL,
    workstation_id INTEGER NOT NULL,
    port INTEGER NOT NULL
);

-- Планы проекта (platform/plans.rs). Чат и сообщение, откуда пункт или правка, —
-- id без внешнего ключа: чат удаляют, а план остаётся.
CREATE TABLE IF NOT EXISTS plans (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id INTEGER NOT NULL,
    title TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'open',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    closed_at DATETIME
);
CREATE INDEX IF NOT EXISTS idx_plans_project ON plans(project_id);

CREATE TABLE IF NOT EXISTS plan_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    plan_id INTEGER NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    done INTEGER NOT NULL DEFAULT 0,
    -- Кто и когда попросил; имя — снимком.
    asked_by_name TEXT NOT NULL,
    asked_at DATETIME NOT NULL,
    chat_id INTEGER NOT NULL,
    message_id INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_plan_items ON plan_items(plan_id);

-- Все правки плана. Без просьбы и чата — отмена кнопкой: её сделал сам человек.
CREATE TABLE IF NOT EXISTS plan_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    plan_id INTEGER NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
    action TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '',
    actor_id INTEGER NOT NULL,
    actor_name TEXT NOT NULL,
    asked_by_name TEXT,
    chat_id INTEGER,
    message_id INTEGER,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_plan_history ON plan_history(plan_id);

-- Каталог скиллов и сокращений: у записи одно текущее содержимое. Удаление —
-- мягкое (deleted = 1), имя остаётся занятым, историю можно открыть.
CREATE TABLE IF NOT EXISTS capabilities (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    content TEXT NOT NULL DEFAULT '',
    deleted INTEGER NOT NULL DEFAULT 0,
    UNIQUE (kind, name)
);

CREATE TABLE IF NOT EXISTS capability_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    capability_id INTEGER NOT NULL REFERENCES capabilities(id) ON DELETE CASCADE,
    action TEXT NOT NULL,
    actor_id INTEGER NOT NULL,
    actor_name TEXT NOT NULL DEFAULT '',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    detail TEXT,
    -- Содержимое после действия: по соседним записям строится дифф.
    content TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_capability_history ON capability_history(capability_id);

CREATE TABLE IF NOT EXISTS llm_connections (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    api_url TEXT NOT NULL,
    api_key TEXT,
    model TEXT NOT NULL DEFAULT '',
    is_default INTEGER NOT NULL DEFAULT 0,
    native_tools INTEGER NOT NULL DEFAULT 1,
    max_tokens INTEGER,
    temperature REAL
);
-- Дефолтное подключение — не больше одного.
CREATE UNIQUE INDEX IF NOT EXISTS uq_llm_connections_default
    ON llm_connections(is_default) WHERE is_default = 1;

-- Подключение, которое расшифровывает голос; строка — не больше одной. Таблицей,
-- а не колонкой подключения: её старая БД получит без сброса стенда.
CREATE TABLE IF NOT EXISTS speech_llm (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    llm_id INTEGER NOT NULL REFERENCES llm_connections(id) ON DELETE CASCADE
);

-- Подключение и голос, которыми озвучиваются ответы; строка — не больше одной.
CREATE TABLE IF NOT EXISTS narrator_llm (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    llm_id INTEGER NOT NULL REFERENCES llm_connections(id) ON DELETE CASCADE,
    voice TEXT NOT NULL
);

-- Какой из локальных голосов читает ответы, пока подключение не выбрано; нет
-- строки — голос стенда (AGA_NARRATOR_VOICE).
CREATE TABLE IF NOT EXISTS local_narrator (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    voice TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS mcp_servers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    transport TEXT NOT NULL DEFAULT 'http',
    url TEXT NOT NULL DEFAULT '',
    command TEXT NOT NULL DEFAULT '',
    api_key TEXT
);

-- Агент пользователя — не больше одного.
CREATE TABLE IF NOT EXISTS agents (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    max_iterations INTEGER NOT NULL DEFAULT 3,
    llm_id INTEGER REFERENCES llm_connections(id) ON DELETE SET NULL,
    enabled INTEGER NOT NULL DEFAULT 1
);

-- Бот-админ — не больше одного на стенд. Имя таблицы — от прежней роли
-- (суперадмин кластера): он и стал ботом-админом. Таблицей, а не колонкой
-- агента: её старая БД получит без сброса стенда.
CREATE TABLE IF NOT EXISTS superadmin (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    agent_id INTEGER NOT NULL REFERENCES agents(id) ON DELETE CASCADE
);

-- Дежурные боты: отвечают на сообщения без обращения. Таблицей — как бот-админ.
CREATE TABLE IF NOT EXISTS duty_agents (
    agent_id INTEGER PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS agent_capabilities (
    agent_id INTEGER NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    capability_id INTEGER NOT NULL REFERENCES capabilities(id) ON DELETE CASCADE,
    PRIMARY KEY (agent_id, capability_id)
);

CREATE TABLE IF NOT EXISTS agent_mcp_servers (
    agent_id INTEGER NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    server_id INTEGER NOT NULL REFERENCES mcp_servers(id) ON DELETE CASCADE,
    PRIMARY KEY (agent_id, server_id)
);

-- === Трассировка (trace/) ===

CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY,
    role TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    prompt_tokens INTEGER NOT NULL DEFAULT 0,
    completion_tokens INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    completed_at DATETIME
);

-- Чат, в котором идёт задача: по нему решается, кому видна её трасса.
CREATE TABLE IF NOT EXISTS task_chats (
    task_id TEXT PRIMARY KEY,
    chat_id INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS trace_entries (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id),
    step INTEGER NOT NULL,
    entry_type TEXT NOT NULL,
    content TEXT NOT NULL,
    metadata TEXT,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- Вопрос агента человеку: ответ — ответ на сообщение вопроса в чате.
CREATE TABLE IF NOT EXISTS human_requests (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id),
    question TEXT NOT NULL,
    answer TEXT,
    status TEXT NOT NULL DEFAULT 'pending',
    chat_id INTEGER,
    question_message_id INTEGER,
    agent_name TEXT NOT NULL DEFAULT '',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    answered_at DATETIME
);

-- Вызов инструмента, который ждёт согласия человека (`human_requests` — вопрос):
-- выполнит его рантайм, а не модель. JSON `{"name", "arguments"}`.
CREATE TABLE IF NOT EXISTS confirmations (
    request_id TEXT PRIMARY KEY REFERENCES human_requests(id) ON DELETE CASCADE,
    tool_call TEXT NOT NULL
);

-- Вызовы, которым нужен ключ или пароль: человек вводит его в защищённое поле под
-- вопросом, а не в чат. Значение лежит здесь, пока рантайм его не заберёт.
CREATE TABLE IF NOT EXISTS secret_requests (
    request_id TEXT PRIMARY KEY REFERENCES human_requests(id) ON DELETE CASCADE,
    value TEXT
);

-- Идущие прогоны: по ним чат показывает, кто сейчас работает.
CREATE TABLE IF NOT EXISTS agent_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    started_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
