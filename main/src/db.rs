//! # БД ядра: открытие и миграции
//!
//! Файл один, у каждого хранилища свой пул. Схему ведут миграции —
//! `migrations/<ГГГГММДДччммсс>_<имя>.sql`, они встроены в бинарь. Недостающие
//! накатываются при открытии базы, по порядку и одной транзакцией: не прошла одна —
//! база остаётся прежней, а процесс не стартует. Что уже применено, помнит таблица
//! `_sqlx_migrations`.
//!
//! Нужна новая колонка или таблица — новый файл с текущим временем в имени (по
//! номерам столкнулись бы ветки). Применённый файл не правим, даже комментарий:
//! sqlx сверяет его хеш, и ядро с другим файлом базу не откроет.
//!
//! База может быть новее кода: стенд вернули на другую ветку, установку — на прежнюю
//! версию. Открываем и такую, поэтому новая колонка — с `DEFAULT` или без `NOT NULL`:
//! прежний код её не заполнит.

use std::str::FromStr;
use std::time::{Duration, Instant};

use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Connection, SqliteConnection, SqlitePool};

static MIGRATIONS: Migrator = Migrator {
    ignore_missing: true,
    ..sqlx::migrate!()
};

/// Сколько ждать, пока миграции накатывает другой процесс: ядро и агент-рантайм
/// стартуют вместе и открывают один файл.
const MIGRATION_WAIT: Duration = Duration::from_secs(60);

/// Пул к файлу БД с применёнными миграциями; нет файла — создаётся
/// (`SqlitePool::connect` не создаёт).
pub async fn open(db_path: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(db_path)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal);
    migrate(&options).await?;
    SqlitePoolOptions::new().connect_with(options).await
}

/// Накатить недостающие миграции.
async fn migrate(options: &SqliteConnectOptions) -> Result<(), sqlx::Error> {
    // Внешние ключи выключены: иначе миграция не пересоздаст таблицу, на которую
    // ссылаются другие.
    let options = options
        .clone()
        .foreign_keys(false)
        .busy_timeout(MIGRATION_WAIT);
    let mut conn = connect(&options).await?;
    let mut tx = conn.begin().await?;
    // Запись — первым делом: она берёт блокировку, и второй процесс ждёт здесь, а
    // применённое читает уже после первого. Сам sqlx для SQLite блокировку не берёт.
    sqlx::query("PRAGMA user_version = 0")
        .execute(&mut *tx)
        .await?;
    MIGRATIONS.run_direct(&mut *tx).await?;
    tx.commit().await?;
    conn.close().await
}

/// Соединение с файлом, который, возможно, прямо сейчас открывает другой процесс.
/// Новый файл первое соединение переводит в WAL, и занятого файла SQLite при этом не
/// ждёт, а сразу отказывает — ждём сами. Дальше файл уже в WAL, и пулы не спорят.
async fn connect(options: &SqliteConnectOptions) -> Result<SqliteConnection, sqlx::Error> {
    let deadline = Instant::now() + MIGRATION_WAIT;
    loop {
        match SqliteConnection::connect_with(options).await {
            Err(e) if is_busy(&e) && Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            opened => return opened,
        }
    }
}

/// База занята: `SQLITE_BUSY` с любым уточнением (оно — в старших байтах кода).
fn is_busy(e: &sqlx::Error) -> bool {
    let code = e.as_database_error().and_then(|e| e.code());
    code.and_then(|code| code.parse::<i32>().ok())
        .is_some_and(|code| code & 0xff == 5)
}

/// Стереть все данные и счётчики id: после пересоздания id те же
/// (`aga seed`). Настройки входа остаются — иначе всех бы разлогинило, — и
/// история миграций: таблицы ведь на месте.
pub async fn clear(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name NOT IN ('auth_settings', '_sqlx_migrations')",
    )
    .fetch_all(pool)
    .await?;
    let mut tx = pool.begin().await?;
    // Внешние ключи — при фиксации: порядок таблиц не важен.
    sqlx::query("PRAGMA defer_foreign_keys = ON")
        .execute(&mut *tx)
        .await?;
    for table in tables.iter().map(String::as_str).chain(["sqlite_sequence"]) {
        sqlx::query(&format!("DELETE FROM {table}"))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_path;

    /// Схема до начала истории миграций: такой файл ядро накатывало при каждом старте.
    const BEFORE_HISTORY: &str = include_str!("../migrations/20270102000000_schema.sql");

    fn new_path() -> String {
        temp_path("migrations").display().to_string()
    }

    async fn applied(pool: &SqlitePool) -> Vec<i64> {
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    fn known() -> Vec<i64> {
        MIGRATIONS.iter().map(|m| m.version).collect()
    }

    /// Таблицы и колонки — без комментариев и порядка строк.
    async fn columns(pool: &SqlitePool) -> Vec<(String, String, String)> {
        sqlx::query_as(
            "SELECT t.name, c.name, c.type FROM sqlite_master t, pragma_table_info(t.name) c \
             WHERE t.type = 'table' ORDER BY t.name, c.name",
        )
        .fetch_all(pool)
        .await
        .unwrap()
    }

    /// База, где таблицы есть, а истории миграций ещё нет.
    async fn old_base() -> String {
        let path = new_path();
        let options = SqliteConnectOptions::from_str(&path)
            .unwrap()
            .create_if_missing(true);
        let pool = SqlitePool::connect_with(options).await.unwrap();
        sqlx::raw_sql(BEFORE_HISTORY).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO chat_users (name) VALUES ('alice')")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        path
    }

    #[tokio::test]
    async fn base_from_before_migrations_is_updated_and_keeps_its_data() {
        let old = open(&old_base().await).await.unwrap();
        let new = open(&new_path()).await.unwrap();
        assert_eq!(applied(&old).await, known());
        assert_eq!(columns(&old).await, columns(&new).await);
        let (name, banned): (String, bool) = sqlx::query_as("SELECT name, banned FROM chat_users")
            .fetch_one(&old)
            .await
            .unwrap();
        assert_eq!((name.as_str(), banned), ("alice", false));
    }

    /// Ядро и агент-рантайм стартуют вместе, у каждого по три пула.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn processes_starting_together_apply_each_migration_once() {
        for path in [new_path(), old_base().await] {
            let opened = (0..6).map(|_| {
                let path = path.clone();
                tokio::spawn(async move { open(&path).await })
            });
            for pool in futures_util::future::join_all(opened).await {
                assert_eq!(applied(&pool.unwrap().unwrap()).await, known());
            }
        }
    }

    #[tokio::test]
    async fn clearing_data_keeps_migration_history() {
        let path = old_base().await;
        let pool = open(&path).await.unwrap();
        clear(&pool).await.unwrap();
        let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chat_users")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(users, 0);
        assert_eq!(applied(&open(&path).await.unwrap()).await, known());
    }

    /// Стенд вернули на ветку, где последней миграции ещё нет.
    #[tokio::test]
    async fn base_newer_than_code_opens() {
        let path = new_path();
        let pool = open(&path).await.unwrap();
        sqlx::query(
            "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
             VALUES (99990101000000, 'from another branch', TRUE, x'00', 0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert!(open(&path).await.is_ok());
    }
}
