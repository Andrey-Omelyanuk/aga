# ER-диаграмма базы данных aga

База одна — SQLite (`main/data/trace.db`, WAL). Схема — миграции `main/migrations/`:
добавили новую — правьте и диаграммы. Сплошная линия — внешний ключ, пунктир —
ссылка по id без него. Таблица, нарисованная без полей, описана в другой части.

## Чат

Чат, его нити и сообщения; сессия привязывает корневой чат к проекту.

```mermaid
erDiagram
    chat_users ||--o{ chats : "создал"
    chat_users ||--o{ chat_members : "участвует"
    chats ||--o{ chat_members : "участники корневого чата"
    chats ||..o{ chats : "нити (parent_id)"
    chats ||--o{ messages : "сообщения"
    chat_users ||..o{ messages : "автор"
    messages ||..o{ messages : "ответ, из нити"
    messages |o..o{ chats : "начало нити"
    chats ||--o| sessions : "корневой чат"
    chat_users ||--o{ sessions : "владелец"
    projects ||..o{ sessions : "сессии проекта"
    chats ||--o{ chat_reads : "прочитано"
    chat_users ||--o{ chat_reads : "кем"
    messages ||..o| message_triggers : "повод сообщения агента"
    messages ||--o| talk_messages : "из режима «Общение»"
    messages ||--o{ narrated_replies : "озвученный ответ"
    chat_users ||--o{ narrated_replies : "кто слышит"
    chats ||--o| scheduled_tasks : "нить задачи по расписанию"
    chat_users ||--o{ scheduled_tasks : "попросил; чей агент делает"
    scheduled_tasks ||--o{ scheduled_runs : "прогоны"
    messages ||--o| scheduled_runs : "сообщение по расписанию"
    chat_users ||--o| user_offsets : "часовой пояс"
    chat_users ||--o{ user_preferences : "настройки веб-клиента"

    chat_users {
        integer id PK
        text name UK "по нему находит @имя"
        text kind "human, bot, anonymous"
        integer is_super_user
        text sso_subject "учётка Keycloak"
        integer active "0 — читает, но не пишет"
        text password_hash "локальный вход"
        integer failed_logins "неверных паролей подряд"
        integer banned "1 — вход по паролю закрыт"
        datetime created_at
    }

    chats {
        integer id PK
        integer root_id "корневой чат"
        integer parent_id "у нити — чат, откуда она"
        integer level "глубина нити, 0 — корень"
        text title
        integer start_message_id "сообщение, от которого нить"
        integer created_by_id FK
        datetime created_at
        datetime updated_at
        text state "OPEN, CLOSED (в архиве)"
    }

    sessions {
        integer id PK
        integer chat_id FK, UK
        integer project_id
        integer owner_id FK
        datetime created_at
        datetime closed_at
    }

    chat_members {
        integer chat_id PK, FK
        integer user_id PK, FK
        boolean pinned "закрепил у себя"
    }

    messages {
        integer id PK
        integer chat_id FK
        integer parent_id "ответ на сообщение"
        integer author_id
        datetime created_at
        text title "заголовок нити, на первом сообщении"
        integer thread_of_id "источник сообщения из нити"
        text body
        text hidden "тексты сокращений; у шага — вывод"
        text origin "user, agent"
        text kind "text, step"
        text tool_call "вызов инструмента у шага, JSON"
    }

    chat_reads {
        integer chat_id PK, FK
        integer user_id PK, FK
        integer message_id "прочитано до него"
    }

    message_triggers {
        integer message_id PK "написал агент"
        integer trigger_id "сообщение, на которое он отвечал"
    }

    scheduled_tasks {
        integer id PK
        integer chat_id FK, UK "нить задачи"
        text title
        text text "что приходит боту"
        integer asked_by_id FK "от его имени запуски"
        integer agent_user_id FK "чей агент отвечает"
        datetime first_at "от него считаются повторы"
        text every "минуты, day, дни недели, month; нет — один раз"
        integer utc_offset "минут от UTC у попросившего"
        datetime next_at "нет — запусков больше не будет"
        integer run_message_id "идущий прогон"
        text state "active, done, cancelled"
    }

    scheduled_runs {
        integer message_id PK, FK "сообщение по расписанию"
        integer task_id FK
        integer report_id "отчёт в самом чате"
    }

    user_offsets {
        integer user_id PK, FK
        integer minutes "от UTC, из последнего сообщения"
    }

    user_preferences {
        integer user_id PK, FK
        text name PK "язык, последний проект, свёрнутый блок"
        text value "JSON"
    }
```

- Чат бывает только в проекте: у корневого чата есть сессия, нить берёт проект
  у своего корня.
- Сообщения поодиночке не удаляются; чат из архива удаляют целиком, вместе с задачами
  по расписанию.

## Проекты и команды

```mermaid
erDiagram
    teams ||--o{ team_members : "состав"
    chat_users ||..o{ team_members : "член"
    teams ||--o{ team_history : "история состава"
    team_history ||--o| team_history_askers : "кто попросил бота-админа"
    teams ||--o{ project_teams : "ведёт"
    projects ||--o{ project_teams : "команды; у проекта настроек нет"
    projects ||--o| cluster_project : "проект настроек"
    projects ||..o{ project_env : "переменные и секреты"
    projects ||..o{ project_history : "история правок"
    project_history ||--o| project_history_askers : "кто попросил бота-админа"
    projects ||..o{ publications : "приложения"
    workstations ||..o{ publications : "где запущено"
    projects ||..o{ plans : "планы"
    plans ||--o{ plan_items : "пункты"
    plans ||--o{ plan_history : "история правок"
    chats |o..o{ plan_items : "откуда; чат удалят — план останется"
    chats |o..o{ plan_history : "откуда"

    teams {
        integer id PK
        text name UK
        datetime created_at
    }

    team_members {
        integer team_id PK, FK
        integer user_id PK
    }

    team_history {
        integer id PK
        integer team_id FK
        text action "added, removed"
        integer user_id
        text user_name "снимок имени"
        integer actor_id
        text actor_name "снимок имени"
        datetime created_at
    }

    team_history_askers {
        integer entry_id PK, FK
        text asked_by_name "снимок имени"
    }

    projects {
        integer id PK
        text name UK
        integer has_git "есть репозиторий в ядре"
        text external_url "внешний репозиторий"
        text external_key "ключ к нему, наружу не отдаётся"
        integer frozen "1 — только чтение"
        datetime created_at
        datetime updated_at
    }

    cluster_project {
        integer id PK "всегда 1 — он один"
        integer project_id FK
    }

    project_teams {
        integer project_id PK, FK
        integer team_id PK, FK
    }

    project_env {
        integer project_id PK
        text name PK
        text value
        integer is_secret
        integer updated_by
        datetime updated_at
    }

    project_history {
        integer id PK
        integer project_id
        text action
        text detail "без значений переменных"
        integer actor_id
        text actor_name "снимок имени"
        datetime created_at
    }

    project_history_askers {
        integer entry_id PK, FK
        text asked_by_name "снимок имени"
    }

    publications {
        text name PK "субдомен, один на стенд"
        integer project_id
        integer workstation_id
        integer port
    }

    plans {
        integer id PK
        integer project_id
        text title
        text state "open, done, cancelled"
        datetime created_at
        datetime closed_at
    }

    plan_items {
        integer id PK
        integer plan_id FK
        text text
        integer done
        text asked_by_name "кто попросил, снимок имени"
        datetime asked_at
        integer chat_id "чат или нить"
        integer message_id "сообщение, вызвавшее агента"
    }

    plan_history {
        integer id PK
        integer plan_id FK
        text action
        text detail "текст пункта, название"
        integer actor_id
        text actor_name "агент; у отмены кнопкой — человек"
        text asked_by_name "нет — отменили кнопкой"
        integer chat_id
        integer message_id
        datetime created_at
    }
```

## Агенты

Агент привязан к пользователю, у пользователя он не больше чем один.

```mermaid
erDiagram
    chat_users ||..o| agents : "отвечает за него"
    agents ||--o| superadmin : "бот-админ"
    agents ||--o| duty_agents : "дежурный"
    llm_connections |o--o{ agents : "модель"
    llm_connections ||--o| speech_llm : "для голоса"
    llm_connections ||--o| narrator_llm : "для озвучки"
    agents ||--o{ agent_capabilities : "скиллы"
    capabilities ||--o{ agent_capabilities : "кому даны"
    capabilities ||--o{ capability_history : "история правок"
    agents ||--o{ agent_mcp_servers : "MCP"
    mcp_servers ||--o{ agent_mcp_servers : "кому даны"

    agents {
        integer id PK
        integer user_id UK
        text description "правила агента"
        integer max_iterations "предел шагов"
        integer llm_id FK "нет — дефолтная LLM"
        integer enabled
    }

    superadmin {
        integer id PK "всегда 1: он один на стенд"
        integer agent_id FK
    }

    duty_agents {
        integer agent_id PK, FK "отвечает на сообщения без обращения"
    }

    llm_connections {
        integer id PK
        text name UK
        text api_url
        text api_key "наружу не отдаётся"
        text model
        integer is_default "1 — не больше чем у одного"
        integer native_tools "0 — текстовый режим"
        integer max_tokens
        real temperature
    }

    speech_llm {
        integer id PK "всегда 1: строка одна"
        integer llm_id FK "расшифровывает голос"
    }

    narrator_llm {
        integer id PK "всегда 1: строка одна"
        integer llm_id FK "озвучивает ответы"
        text voice "каким голосом"
    }

    local_narrator {
        integer id PK "всегда 1: строка одна"
        text voice "локальный голос, пока нет подключения"
    }

    capabilities {
        integer id PK
        text kind "skill, shortcut; имя уникально в виде"
        text name
        text content
        integer deleted "мягкое удаление"
    }

    capability_history {
        integer id PK
        integer capability_id FK
        text action "create, update, rename, delete"
        integer actor_id
        text actor_name "снимок имени"
        datetime created_at
        text detail
        text content "содержимое после правки"
    }

    agent_capabilities {
        integer agent_id PK, FK
        integer capability_id PK, FK
    }

    mcp_servers {
        integer id PK
        text name UK
        text transport "http, stdio"
        text url
        text command
        text api_key "наружу не отдаётся"
    }

    agent_mcp_servers {
        integer agent_id PK, FK
        integer server_id PK, FK
    }
```

## Станции

```mermaid
erDiagram
    workstations ||--o| station_teams : "выделена команде"
    teams ||--o{ station_teams : ""
    workstations ||--o| station_pods : "поднята отдельно"
    workstations ||--o{ workstation_folders : "выданные папки"
    chat_users ||--o{ workstation_folders : "чьему агенту"
    workstations ||--o{ workstation_env : "окружение"
    projects ||..o{ workstation_env : "от какого проекта"
    chat_users ||--o{ station_tokens : "от чьего имени"
    chats ||..o{ station_tokens : "чат агента"

    workstations {
        integer id PK
        text name
        text state "creating, ready, down"
        text description "подсказка агентам"
        datetime created_at
    }

    station_teams {
        integer workstation_id PK, FK
        integer team_id FK "нет строки — станция ничья"
    }

    station_pods {
        integer workstation_id PK, FK
        text pod "нет строки — под стенда ws-id"
    }

    workstation_folders {
        integer workstation_id PK, FK
        integer user_id PK, FK
        text folder PK
    }

    workstation_env {
        integer workstation_id PK, FK
        integer project_id
        text name PK "одно на все проекты станции"
        text value
        integer is_secret
        integer updated_by
        datetime updated_at
    }

    station_tokens {
        text token PK "доступ команды агента к ядру"
        integer user_id FK
        integer chat_id
        datetime expires_at
    }
```

## Файлы

Здесь структура, байты — в хранилище по ключу `<секрет области>/<секрет файла>`.

```mermaid
erDiagram
    file_areas ||..o{ file_nodes : "area_kind + area_id"
    file_nodes |o..o{ file_nodes : "папка (parent_id)"
    messages |o..o{ file_nodes : "прикреплён к сообщению"
    chats ||--o{ chat_uploads : "загружено к будущему сообщению"
    chat_users ||--o{ chat_uploads : "кем"

    file_areas {
        text kind PK "проект, чат или пользователь"
        integer owner_id PK "его id"
        text secret UK "часть адреса"
    }

    file_nodes {
        integer id PK
        text area_kind
        integer area_id
        integer parent_id "0 — корень области"
        text name "уникально в папке"
        integer is_dir
        text secret "часть адреса"
        integer size
        text content_type
        integer message_id
        integer updated_by
        datetime updated_at
    }

    chat_uploads {
        integer id PK "с ним файл прикрепляют"
        integer chat_id FK "корневой чат"
        integer user_id FK
        text name
        text secret "станет секретом файла"
        integer size
        text content_type
        datetime created_at
    }
```

## Трассировка

```mermaid
erDiagram
    tasks ||--o{ trace_entries : "шаги"
    tasks ||--o{ human_requests : "вопросы людям"
    chats |o..o{ human_requests : "где спросил"
    messages |o..o| human_requests : "сообщение-вопрос"
    human_requests ||--o| confirmations : "что ждёт согласия или ключа"
    human_requests ||--o| secret_requests : "ключ или пароль из защищённого поля"
    tasks ||--o| task_chats : "чат задачи"
    chats ||..o{ agent_runs : "идущие прогоны"
    chat_users ||..o{ agent_runs : "чей агент"

    tasks {
        text id PK
        text role
        text status
        integer prompt_tokens
        integer completion_tokens
        datetime created_at
        datetime completed_at
    }

    trace_entries {
        text id PK
        text task_id FK
        integer step
        text entry_type
        text content
        text metadata
        datetime created_at
    }

    human_requests {
        text id PK
        text task_id FK
        text question
        text answer
        text status
        integer chat_id
        integer question_message_id
        text agent_name
        datetime created_at
        datetime answered_at
    }

    confirmations {
        text request_id PK, FK
        text tool_call "вызов, который выполнит рантайм"
    }

    secret_requests {
        text request_id PK, FK
        text value "живёт, пока рантайм не забрал"
    }

    task_chats {
        text task_id PK
        integer chat_id "трассу закрытого чата видит только суперпользователь"
    }

    agent_runs {
        integer id PK
        integer chat_id
        integer user_id
        datetime started_at
    }
```

Ещё две таблицы стоят отдельно: `auth_settings` (`key`, `value`) — секрет подписи
локальных токенов (сид её не очищает, иначе всех разлогинит) и `admin_passes` —
пропуска бота-админа в API ядра: кто попросил, кто делает, из чата какого проекта и до
какого времени.
