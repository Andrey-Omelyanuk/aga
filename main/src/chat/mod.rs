//! Модель чата: пользователи, чаты и нити, сообщения, артефакты, станции
//! и сессии. Разбита по доменам:
//! - `types` — типы и константы;
//! - `users` — пользователи чата;
//! - `chats` — чаты, участники, закрытие;
//! - `messages` — сообщения, нити, шаринг, артефакты;
//! - `overview` — сводка списка чатов: последняя реплика, непрочитанное;
//! - `sessions` — сессии (чат проекта);
//! - `stations` — станции: папки доступа, описание;
//! - `rows` — мапперы строк SQL → типы;
//! - `commands` — команда чата (`#end`) и `@упоминания`;
//! - `files` — файлы ядра: области (проект, чат, пользователь), папки, адреса.
//!
//! `impl ChatStore` разнесён по файлам: Rust позволяет несколько impl-блоков
//! одного типа в одном модуле, поэтому методы живут рядом со своим доменом,
//! а тип и схема БД — здесь.

use crate::db::table_has_column;
use sqlx::{Row, SqlitePool};

mod chats;
mod commands;
pub mod files;
mod messages;
mod overview;
mod rows;
mod sessions;
mod stations;
mod types;
mod users;

pub use commands::*;
pub use files::{FileArea, FileEntry, Resolved};
pub use overview::*;
pub use types::*;

#[cfg(test)]
mod tests;

pub struct ChatStore {
    pool: SqlitePool,
}

/// Схема сессий: и для новых БД, и для пересоздания таблицы в миграции
/// старых (`detach_sessions_from_workstations`).
const SESSIONS_DDL: &str = r#"
    CREATE TABLE IF NOT EXISTS sessions (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        chat_id INTEGER NOT NULL UNIQUE REFERENCES chats(id),
        project_id INTEGER NOT NULL,
        owner_id INTEGER NOT NULL REFERENCES chat_users(id),
        result_id INTEGER,
        created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
        closed_at DATETIME
    )
"#;

impl Clone for ChatStore {
    fn clone(&self) -> Self {
        Self {
            pool: self.pool.clone(),
        }
    }
}

impl ChatStore {
    pub async fn new(db_path: &str) -> Result<Self, sqlx::Error> {
        let pool = crate::db::open(db_path).await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS chat_users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'human',
                is_super_user INTEGER NOT NULL DEFAULT 0,
                sso_subject TEXT,
                role TEXT,
                active INTEGER NOT NULL DEFAULT 1,
                password_hash TEXT,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP
            )
            "#,
        )
        .execute(&pool)
        .await?;

        // Служебные настройки аутентификации (секрет подписи локальных
        // токенов); создаётся при первом обращении.
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS auth_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            )
            "#,
        )
        .execute(&pool)
        .await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS workstations (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                state TEXT NOT NULL DEFAULT 'creating',
                description TEXT NOT NULL DEFAULT '',
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP
            )
            "#,
        )
        .execute(&pool)
        .await?;

        // Доступ обычного агента к папкам станции. Папка может быть в любом
        // месте станции; доступ рекурсивный (все дочерние папки тоже).
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS workstation_folders (
                workstation_id INTEGER NOT NULL REFERENCES workstations(id) ON DELETE CASCADE,
                user_id INTEGER NOT NULL REFERENCES chat_users(id),
                folder TEXT NOT NULL,
                PRIMARY KEY (workstation_id, user_id, folder)
            )
            "#,
        )
        .execute(&pool)
        .await?;

        // Окружение станции: переменные и секреты проекта, переданные на неё
        // агентом-админом. Значения секретов нужны только ядру для записи в
        // окружение команд и закрытия `***` в выводе.
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS workstation_env (
                workstation_id INTEGER NOT NULL REFERENCES workstations(id) ON DELETE CASCADE,
                project_id INTEGER,
                name TEXT NOT NULL,
                value TEXT NOT NULL,
                is_secret INTEGER NOT NULL DEFAULT 0,
                updated_by INTEGER,
                updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                PRIMARY KEY (workstation_id, name)
            )
            "#,
        )
        .execute(&pool)
        .await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS chats (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                root_id INTEGER NOT NULL,
                parent_id INTEGER,
                level INTEGER NOT NULL DEFAULT 0,
                title TEXT,
                start_message_id INTEGER,
                created_by_id INTEGER NOT NULL,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                state TEXT NOT NULL DEFAULT 'OPEN',
                FOREIGN KEY (created_by_id) REFERENCES chat_users(id)
            )
            "#,
        )
        .execute(&pool)
        .await?;

        // Доступ команды агента к ресурсам ядра (git проектов): выдаётся на
        // время команды от имени пользователя агента и отзывается, когда она
        // кончилась; срок — страховка на случай падения рантайма.
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS station_tokens (
                token TEXT PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES chat_users(id),
                chat_id INTEGER,
                expires_at DATETIME NOT NULL
            )
            "#,
        )
        .execute(&pool)
        .await?;

        // Файлы ядра: область (проект, корневой чат, пользователь) с секретом
        // адреса и дерево папок и файлов — у каждого свой секрет. Байты — в
        // хранилище по ключу `<секрет области>/<секрет файла>`. parent_id 0 —
        // корень области (NULL сломал бы уникальность имени).
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS file_areas (
                kind TEXT NOT NULL,
                owner_id INTEGER NOT NULL,
                secret TEXT NOT NULL UNIQUE,
                PRIMARY KEY (kind, owner_id)
            )
            "#,
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS file_nodes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                area_kind TEXT NOT NULL,
                area_id INTEGER NOT NULL,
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
            )
            "#,
        )
        .execute(&pool)
        .await?;

        // Сессии: корневой чат проекта. Станции у сессии нет — станции под
        // работу занимают агенты. Сессионные поля (result_id, closed_at)
        // живут здесь, а не в chats.
        sqlx::query(SESSIONS_DDL).execute(&pool).await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS chat_participants (
                chat_id INTEGER NOT NULL,
                chat_user_id INTEGER NOT NULL,
                PRIMARY KEY (chat_id, chat_user_id),
                FOREIGN KEY (chat_id) REFERENCES chats(id) ON DELETE CASCADE,
                FOREIGN KEY (chat_user_id) REFERENCES chat_users(id)
            )
            "#,
        )
        .execute(&pool)
        .await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                chat_id INTEGER NOT NULL,
                parent_id INTEGER,
                author_id INTEGER NOT NULL,
                shared_by_id INTEGER,
                share_of_id INTEGER,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                last_message_id INTEGER,
                title TEXT,
                thread_of_id INTEGER,
                body TEXT NOT NULL,
                hidden TEXT NOT NULL DEFAULT '',
                origin TEXT NOT NULL DEFAULT 'user',
                FOREIGN KEY (chat_id) REFERENCES chats(id)
            )
            "#,
        )
        .execute(&pool)
        .await?;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS artifacts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                message_id INTEGER NOT NULL,
                kind TEXT NOT NULL,
                title TEXT,
                content TEXT NOT NULL,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                FOREIGN KEY (message_id) REFERENCES messages(id)
            )
            "#,
        )
        .execute(&pool)
        .await?;

        sqlx::query("CREATE INDEX IF NOT EXISTS idx_chats_root ON chats(root_id)")
            .execute(&pool)
            .await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS idx_messages_chat ON messages(chat_id)")
            .execute(&pool)
            .await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS idx_messages_parent ON messages(parent_id)")
            .execute(&pool)
            .await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS idx_artifacts_message ON artifacts(message_id)")
            .execute(&pool)
            .await?;
        sqlx::query("PRAGMA journal_mode=WAL")
            .execute(&pool)
            .await?;

        // До создания таблицы: старой БД отметки «прочитано» ставятся сразу,
        // иначе вся прежняя переписка стала бы непрочитанной.
        let first_reads = !Self::table_exists(&pool, "chat_reads").await?;
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS chat_reads (
                chat_id INTEGER NOT NULL REFERENCES chats(id),
                user_id INTEGER NOT NULL REFERENCES chat_users(id),
                message_id INTEGER NOT NULL,
                PRIMARY KEY (chat_id, user_id)
            )
            "#,
        )
        .execute(&pool)
        .await?;

        let store = Self { pool };
        if first_reads {
            store.mark_history_read().await?;
        }

        // Миграции существующих БД: новые колонки появляются только на CREATE,
        // поэтому досоздаём их вручную, если таблицы уже были.
        store
            .ensure_column(
                "workstations",
                "description",
                "description TEXT NOT NULL DEFAULT ''",
            )
            .await?;
        store
            .ensure_column("chats", "start_message_id", "start_message_id INTEGER")
            .await?;
        store
            .ensure_column("messages", "title", "title TEXT")
            .await?;
        store
            .ensure_column("messages", "thread_of_id", "thread_of_id INTEGER")
            .await?;
        store
            .ensure_column("messages", "hidden", "hidden TEXT NOT NULL DEFAULT ''")
            .await?;
        store
            .ensure_column("messages", "origin", "origin TEXT NOT NULL DEFAULT 'user'")
            .await?;
        store
            .ensure_column("messages", "kind", "kind TEXT NOT NULL DEFAULT 'text'")
            .await?;
        store
            .ensure_column("messages", "tool_call", "tool_call TEXT")
            .await?;

        // Миграция старых БД: сессионные поля жили в chats, теперь — в
        // sessions. Переносим существующие корневые сессии в sessions.
        store.migrate_sessions().await?;
        // Проект станции больше не хранится в workstations. Удаляем мёртвую
        // колонку старых БД (после migrate_sessions, которая читает
        // w.project_id).
        store.drop_column("workstations", "project_id").await?;
        // Сессия больше не открывается на станции: связь сессии и станции
        // (`sessions.workstation_id`, `workstations.current_session_id`)
        // уходит вместе с восстановлением прерванной сессии.
        store.detach_sessions_from_workstations().await?;
        store
            .drop_column("workstations", "current_session_id")
            .await?;

        // Доступ команды знает чат агента (проект и файлы чата).
        store
            .ensure_column("station_tokens", "chat_id", "chat_id INTEGER")
            .await?;

        // Чат всегда в проекте. После двух миграций выше: до них чаты старых
        // сессий тоже выглядят чатами без проекта.
        store.delete_chats_without_project().await?;

        // Держателя, гостей и привязки станции к проекту/чату больше нет:
        // старые таблица и колонки уходят.
        sqlx::query("DROP TABLE IF EXISTS workstation_guests")
            .execute(&store.pool)
            .await?;
        store.drop_column("workstations", "holder_id").await?;
        store
            .drop_column("workstations", "taken_project_id")
            .await?;
        store.drop_column("workstations", "taken_chat_id").await?;

        // Переменная станции помнит проект, от которого передана.
        store.migrate_station_env_project().await?;

        // Деактивированный пользователь входит и читает, но никуда не пишет.
        store
            .ensure_column("chat_users", "active", "active INTEGER NOT NULL DEFAULT 1")
            .await?;
        // Локальный вход: хеш пароля (учётки людей, не ботов).
        store
            .ensure_column("chat_users", "password_hash", "password_hash TEXT")
            .await?;
        // Имена пользователей уникальны: по имени `@имя` находит адресата, а
        // человек из Keycloak с логином бота входит под этим ботом.
        store.unique_user_names().await?;

        // Аноним-суперпользователь создаётся автоматически.
        if !store.user_exists_by_kind("anonymous").await? {
            store
                .insert_user("anonymous", "anonymous", true, None, None)
                .await?;
        }

        Ok(store)
    }

    /// Проект переменных станции в старой БД — первое, что даёт один ответ:
    /// единственный проект с таким именем и значением; единственный с таким
    /// именем; проект остальных переменных станции, если у него есть это имя.
    /// Иначе проект остаётся неизвестным до следующей передачи на станцию.
    async fn migrate_station_env_project(&self) -> Result<(), sqlx::Error> {
        if table_has_column(&self.pool, "workstation_env", "project_id").await? {
            return Ok(());
        }
        self.ensure_column("workstation_env", "project_id", "project_id INTEGER")
            .await?;
        if Self::table_exists(&self.pool, "project_env").await? {
            for candidate in [
                "p.value = workstation_env.value",
                "1 = 1",
                "p.project_id IN (SELECT o.project_id FROM workstation_env o \
                 WHERE o.workstation_id = workstation_env.workstation_id)",
            ] {
                sqlx::query(&format!(
                    "UPDATE workstation_env SET project_id = \
                     (SELECT CASE WHEN COUNT(*) = 1 THEN MIN(p.project_id) END \
                      FROM project_env p WHERE p.name = workstation_env.name AND {candidate}) \
                     WHERE project_id IS NULL"
                ))
                .execute(&self.pool)
                .await?;
            }
        }
        Ok(())
    }

    /// Уникальность имён пользователей. Старые БД могли накопить тёзок —
    /// у всех, кроме первого, к имени дописывается `#id` (данные тестовые,
    /// сообщения остаются за теми же id).
    async fn unique_user_names(&self) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE chat_users SET name = name || '#' || id
             WHERE id NOT IN (SELECT MIN(id) FROM chat_users GROUP BY name)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query("CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_users_name ON chat_users(name)")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn user_exists_by_kind(&self, kind: &str) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT COUNT(*) as c FROM chat_users WHERE kind = ?")
            .bind(kind)
            .fetch_one(&self.pool)
            .await?;
        let c: i64 = row.get("c");
        Ok(c > 0)
    }

    /// Добавить колонку в существующую таблицу, если её ещё нет (миграция
    /// старых БД, где CREATE TABLE IF NOT EXISTS её не создал).
    async fn ensure_column(&self, table: &str, column: &str, ddl: &str) -> Result<(), sqlx::Error> {
        if !table_has_column(&self.pool, table, column).await? {
            sqlx::query(&format!("ALTER TABLE {table} ADD COLUMN {ddl}"))
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    /// Удалить колонку старой БД, если она есть (новые БД её не создают).
    async fn drop_column(&self, table: &str, column: &str) -> Result<(), sqlx::Error> {
        if table_has_column(&self.pool, table, column).await? {
            sqlx::query(&format!("ALTER TABLE {table} DROP COLUMN {column}"))
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    /// Миграция старых БД: у `sessions` была колонка `workstation_id` с
    /// внешним ключом — SQLite такую колонку не удаляет, поэтому таблица
    /// пересоздаётся по новой схеме (`SESSIONS_DDL`) с переносом строк.
    async fn detach_sessions_from_workstations(&self) -> Result<(), sqlx::Error> {
        if !table_has_column(&self.pool, "sessions", "workstation_id").await? {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("ALTER TABLE sessions RENAME TO sessions_old")
            .execute(&mut *tx)
            .await?;
        sqlx::query(SESSIONS_DDL).execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO sessions (id, chat_id, project_id, owner_id, result_id, created_at, closed_at) \
             SELECT id, chat_id, project_id, owner_id, result_id, created_at, closed_at FROM sessions_old",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query("DROP TABLE sessions_old")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Миграция старых БД: сессионные поля жили в `chats` (`result_id`,
    /// `workstation_id`), теперь они — в `sessions`. Для каждого корневого
    /// чата (`root_id = id`) с привязкой к воркстейшну создаём запись в
    /// `sessions` с проектом станции. Идемпотентно: вставляем только если для
    /// `chat_id` в `sessions` ещё нет записи.
    async fn migrate_sessions(&self) -> Result<(), sqlx::Error> {
        // Старые БД уже имеют колонку workstation_id в chats и project_id в
        // workstations; новые БД их не создают, а старые — теряют после
        // миграции. Нет любой из нужных колонок — мигрировать нечего.
        if !table_has_column(&self.pool, "chats", "workstation_id").await?
            || !table_has_column(&self.pool, "workstations", "project_id").await?
        {
            return Ok(());
        }

        sqlx::query(
            "INSERT INTO sessions (chat_id, project_id, owner_id, result_id) \
             SELECT c.id, w.project_id, c.created_by_id, c.result_id \
             FROM chats c JOIN workstations w ON w.id = c.workstation_id \
             WHERE c.root_id = c.id AND c.workstation_id IS NOT NULL \
               AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.chat_id = c.id)",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Удалить чаты без проекта (общие чаты старых БД) вместе с нитями,
    /// сообщениями и артефактами. Сообщение, пересланное из такого чата в чат
    /// проекта, — самостоятельная копия: остаётся, теряя только ссылки на
    /// удалённые. Файлы дочищает `delete_files_of_deleted_chats`: байты лежат
    /// не в БД. Идемпотентно; первой идёт запись — БД открывают сразу два
    /// процесса, и транзакция, начатая чтением, второму не дала бы дописать.
    async fn delete_chats_without_project(&self) -> Result<(), sqlx::Error> {
        const CHATS: &str = "SELECT id FROM chats WHERE root_id NOT IN \
                             (SELECT chat_id FROM sessions)";
        let messages = format!("SELECT id FROM messages WHERE chat_id IN ({CHATS})");
        let mut tx = self.pool.begin().await?;
        for sql in [
            format!("UPDATE messages SET share_of_id = NULL WHERE share_of_id IN ({messages})"),
            format!("UPDATE messages SET parent_id = NULL WHERE parent_id IN ({messages})"),
            format!("DELETE FROM artifacts WHERE message_id IN ({messages})"),
            format!("DELETE FROM chat_reads WHERE chat_id IN ({CHATS})"),
            format!("DELETE FROM station_tokens WHERE chat_id IN ({CHATS})"),
            format!("DELETE FROM chat_participants WHERE chat_id IN ({CHATS})"),
            format!("DELETE FROM messages WHERE chat_id IN ({CHATS})"),
            format!("DELETE FROM chats WHERE id IN ({CHATS})"),
        ] {
            sqlx::query(&sql).execute(&mut *tx).await?;
        }
        tx.commit().await
    }

    /// Полностью очистить таблицы модели чата и сбросить автоинкрементные
    /// счётчики (детерминированные ID после пересоздания). Используется
    /// тестовым набором (`aga seed`).
    pub(crate) async fn clear_all(&self) -> Result<(), sqlx::Error> {
        // Дети раньше родителей (внешние ключи без каскада в части таблиц).
        for table in [
            "chat_reads",
            "artifacts",
            "messages",
            "chat_participants",
            "sessions",
            "workstation_folders",
            "workstation_env",
            "station_tokens",
            "file_nodes",
            "file_areas",
            "chats",
            "workstations",
            "chat_users",
        ] {
            sqlx::query(&format!("DELETE FROM {table}"))
                .execute(&self.pool)
                .await?;
        }
        sqlx::query("DELETE FROM sqlite_sequence")
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
