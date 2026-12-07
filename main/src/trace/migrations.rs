//! Миграции старых БД: досоздание и переименование столбцов, которых
//! `CREATE TABLE IF NOT EXISTS` у существующих таблиц не добавляет.
//! Вызываются из `TraceStore::new`.

use sqlx::{Row, SqlitePool};

/// Миграция старых БД: история каталога хранит содержимое записи после
/// действия (`content`) — по нему страница истории строит дифф. Старые записи
/// получают пустое содержимое (снапшотов тогда не было).
pub(super) async fn migrate_capability_history_content(
    pool: &SqlitePool,
) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(capability_history)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    if !cols.iter().any(|c| c == "content") {
        sqlx::query("ALTER TABLE capability_history ADD COLUMN content TEXT NOT NULL DEFAULT ''")
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Перевести старые БД на новую модель каталога: у записей одно содержимое
/// (`content`) и мягкое удаление (`deleted`). Содержимое берётся из последней
/// версии; UNIQUE(kind, name) в старой схеме уже есть и сохраняется.
pub(super) async fn migrate_capabilities_columns(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(capabilities)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    if !cols.iter().any(|c| c == "content") {
        sqlx::query("ALTER TABLE capabilities ADD COLUMN content TEXT NOT NULL DEFAULT ''")
            .execute(pool)
            .await?;
        // Наполнение из последней версии. Таблицы версий может не быть вообще
        // (старая схема без версий) — тогда остаётся пустое содержимое; если
        // версий для записи нет, COALESCE не даёт NULL нарушить NOT NULL.
        let has_versions = sqlx::query(
            "SELECT COUNT(*) AS c FROM sqlite_master WHERE type = 'table' AND name = 'capability_versions'",
        )
        .fetch_one(pool)
        .await?
        .get::<i64, _>("c")
            > 0;
        if has_versions {
            sqlx::query(
                "UPDATE capabilities SET content = COALESCE((
                    SELECT v.content FROM capability_versions v
                    WHERE v.capability_id = capabilities.id
                    ORDER BY v.id DESC LIMIT 1
                ), '')",
            )
            .execute(pool)
            .await?;
        }
    }
    if !cols.iter().any(|c| c == "deleted") {
        sqlx::query("ALTER TABLE capabilities ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Удалить записи каталога команд (`kind='command'`): вид команды удалён,
/// старые записи и их история/привязки к агентам не нужны. Каскад по FK
/// чистит `capability_history` и `agent_capabilities`. Идемпотентно.
pub(super) async fn migrate_remove_command_capabilities(
    pool: &SqlitePool,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM capabilities WHERE kind = 'command'")
        .execute(pool)
        .await?;
    Ok(())
}

/// Переименовать `projects.compose_path` в `git_url` у старых БД.
/// SQLite не поддерживает `IF EXISTS` для ALTER, поэтому столбец проверяется
/// через `PRAGMA table_info`.
pub(super) async fn migrate_projects_git_url(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(projects)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    let has_compose = cols.iter().any(|c| c == "compose_path");
    let has_git = cols.iter().any(|c| c == "git_url");
    if has_compose && !has_git {
        sqlx::query("ALTER TABLE projects RENAME COLUMN compose_path TO git_url")
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Миграция старых БД: проект ведёт команда (`projects.team_id`). Старые
/// проекты остаются без команды — писать в их чаты может только админ.
pub(super) async fn migrate_projects_team_column(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(projects)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    if !cols.iter().any(|c| c == "team_id") {
        sqlx::query("ALTER TABLE projects ADD COLUMN team_id INTEGER REFERENCES teams(id)")
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Миграция старых БД: ролей внутри команды (admin/member) больше нет —
/// только членство, состав ведёт глобальный админ. Колонка `role` удаляется
/// (у неё не было дефолта — вставка члена без роли иначе падала бы).
pub(super) async fn migrate_drop_team_roles(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let has_role = sqlx::query("PRAGMA table_info(team_members)")
        .fetch_all(pool)
        .await?
        .iter()
        .any(|r| r.get::<String, _>("name") == "role");
    if has_role {
        sqlx::query("ALTER TABLE team_members DROP COLUMN role")
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Миграция старых БД: наборов агентов больше нет. Агенты наборов (дерево,
/// `set_id`, `listen_user_id`) не переносятся — мы ещё ищем модель, данные
/// тестовые: таблицы наборов и прежние агенты удаляются, агенты заводятся
/// заново (сид или страница «Агенты»).
pub(super) async fn migrate_drop_agent_sets(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(agents)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    let old_agents = cols.iter().any(|c| c == "set_id");
    // Дети раньше родителей: привязки агентов, сами агенты, наборы.
    let mut tables = vec!["project_agent_set"];
    if old_agents {
        tables.extend(["agent_capabilities", "agent_mcp_servers", "agents"]);
    }
    tables.push("agent_sets");
    for table in tables {
        sqlx::query(&format!("DROP TABLE IF EXISTS {table}"))
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Миграция старых БД: у подключения к LLM появились модель (`model`), флаг
/// дефолта (`is_default`) и режим инструментов (`native_tools`, по умолчанию 1). Модель больше не из env — она живёт в подключении;
/// старые строки получают пустую модель (их правит пользователь на странице).
pub(super) async fn migrate_llm_connection_columns(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(llm_connections)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    if !cols.iter().any(|c| c == "model") {
        sqlx::query("ALTER TABLE llm_connections ADD COLUMN model TEXT NOT NULL DEFAULT ''")
            .execute(pool)
            .await?;
    }
    if !cols.iter().any(|c| c == "is_default") {
        sqlx::query("ALTER TABLE llm_connections ADD COLUMN is_default INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await?;
    }
    if !cols.iter().any(|c| c == "native_tools") {
        sqlx::query(
            "ALTER TABLE llm_connections ADD COLUMN native_tools INTEGER NOT NULL DEFAULT 1",
        )
        .execute(pool)
        .await?;
    }
    if !cols.iter().any(|c| c == "max_tokens") {
        sqlx::query("ALTER TABLE llm_connections ADD COLUMN max_tokens INTEGER")
            .execute(pool)
            .await?;
    }
    if !cols.iter().any(|c| c == "temperature") {
        sqlx::query("ALTER TABLE llm_connections ADD COLUMN temperature REAL")
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Токены LLM за задачу (`tasks.prompt_tokens`/`completion_tokens`) —
/// добавляются в старые БД.
pub(super) async fn migrate_task_usage_columns(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(tasks)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    for col in ["prompt_tokens", "completion_tokens"] {
        if !cols.iter().any(|c| c == col) {
            sqlx::query(&format!(
                "ALTER TABLE tasks ADD COLUMN {col} INTEGER NOT NULL DEFAULT 0"
            ))
            .execute(pool)
            .await?;
        }
    }
    Ok(())
}

/// Миграция старых БД: у human_requests появились привязка к чату —
/// сообщение вопроса (`chat_id`, `question_message_id`) и имя агента,
/// задавшего вопрос (ответ ищется по «ответу на сообщение вопроса»).
pub(super) async fn migrate_human_request_chat_columns(
    pool: &SqlitePool,
) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(human_requests)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    if !cols.iter().any(|c| c == "chat_id") {
        sqlx::query("ALTER TABLE human_requests ADD COLUMN chat_id INTEGER")
            .execute(pool)
            .await?;
    }
    if !cols.iter().any(|c| c == "question_message_id") {
        sqlx::query("ALTER TABLE human_requests ADD COLUMN question_message_id INTEGER")
            .execute(pool)
            .await?;
    }
    if !cols.iter().any(|c| c == "agent_name") {
        sqlx::query("ALTER TABLE human_requests ADD COLUMN agent_name TEXT NOT NULL DEFAULT ''")
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Миграция старых БД: проект задавался внешним git-URL (`git_url`, уникален).
/// Теперь у проекта имя, git — в ядре, внешний репозиторий — необязательный
/// адрес. Таблица пересобирается: имя — последний сегмент URL без `.git`
/// (тёзкам дописывается `#id`), прежний URL становится внешним адресом,
/// git-репозиторий в ядре админ заводит заново.
pub(super) async fn migrate_projects_to_names(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let cols: Vec<String> = sqlx::query("PRAGMA table_info(projects)")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
    if !cols.iter().any(|c| c == "git_url") {
        return Ok(());
    }
    let rows = sqlx::query("SELECT id, git_url FROM projects ORDER BY id")
        .fetch_all(pool)
        .await?;
    let mut tx = pool.begin().await?;
    sqlx::query("ALTER TABLE projects RENAME TO projects_old")
        .execute(&mut *tx)
        .await?;
    sqlx::query(super::PROJECTS_DDL).execute(&mut *tx).await?;
    let mut taken = std::collections::HashSet::new();
    for r in rows {
        let id: i64 = r.get("id");
        let url: String = r.get("git_url");
        let mut name = project_name_from_url(&url);
        if !taken.insert(name.clone()) {
            name = format!("{name}#{id}");
            taken.insert(name.clone());
        }
        sqlx::query(
            "INSERT INTO projects (id, name, team_id, external_url, created_at, updated_at) \
             SELECT id, ?, team_id, git_url, created_at, updated_at FROM projects_old WHERE id = ?",
        )
        .bind(&name)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("DROP TABLE projects_old")
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// Имя проекта из git-URL: последний сегмент пути без `.git`.
fn project_name_from_url(url: &str) -> String {
    let tail = url
        .trim_end_matches('/')
        .rsplit(['/', ':'])
        .next()
        .unwrap_or(url);
    let name = tail.strip_suffix(".git").unwrap_or(tail);
    if name.is_empty() {
        url.to_string()
    } else {
        name.to_string()
    }
}

/// Миграция БД до заморозки проектов: колонки `frozen` ещё нет.
pub(super) async fn migrate_projects_frozen_column(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let has = sqlx::query("PRAGMA table_info(projects)")
        .fetch_all(pool)
        .await?
        .iter()
        .any(|r| r.get::<String, _>("name") == "frozen");
    if !has {
        sqlx::query("ALTER TABLE projects ADD COLUMN frozen INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await?;
    }
    Ok(())
}
