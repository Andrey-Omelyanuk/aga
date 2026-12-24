//! # Боты, уникальные имена, деактивация
//!
//! Бот — пользователь `kind='bot'` без учётки для входа; заводит его только
//! глобальный админ (`POST /users`, имя непустое, без пробелов — 400; занятое —
//! 409). Человек с локальным паролем (`kind='human'`, `password_hash`)
//! заводится админом (`POST /users/local`, `POST /users/:id/password`), самый
//! первый админ — формой пустой aga (`POST /auth/first-admin`). Имена
//! пользователей уникальны (`idx_chat_users_name`; старые БД: тёзкам
//! дописывается `#id`); перед заведением ядро подтягивает пользователей realm
//! (если включён SSO) — логин ещё не входившего человека тоже занимает имя.
//! Человек из Keycloak с логином бота входит под этим ботом:
//! `auth::resolve_user` (и `sso_users::sync`) привязывает его `sso_subject` к
//! боту; `/users/me` отдаёт `kind='bot'` — веб-клиент предупреждает. Имя занято
//! не ботом — вход 409 (имена уникальны). `chat_users.active`: активирует и
//! деактивирует любого пользователя только глобальный админ (`POST
//! /users/:id/active`). Деактивированный входит и читает, но никуда не пишет
//! (`access::can_write` — false), поэтому агент, наследуя права, молчит;
//! начатый прогон агент доделывает до конца шага и новый не начинает
//! (`Agent::with_keep_going` — проверка перед каждым шагом, итог
//! `AgentOutcome::Stopped`, задача `stopped`, ответа в чат нет). Вид
//! пользователя — для значка бота в интерфейсе.

use super::rows::*;
use super::*;

/// Колонки `chat_users` для `user_from_row`.
const USER_COLUMNS: &str = "id, name, kind, is_super_user, sso_subject, role, active, created_at";

/// Нарушение уникальности (имя пользователя занято).
fn unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.is_unique_violation())
}

impl ChatStore {
    pub async fn insert_user(
        &self,
        name: &str,
        kind: &str,
        is_super_user: bool,
        sso_subject: Option<&str>,
        role: Option<&str>,
    ) -> Result<i64, sqlx::Error> {
        let result = sqlx::query(
            "INSERT INTO chat_users (name, kind, is_super_user, sso_subject, role) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(name)
        .bind(kind)
        .bind(is_super_user as i32)
        .bind(sso_subject)
        .bind(role)
        .execute(&self.pool)
        .await?;
        Ok(result.last_insert_rowid())
    }

    /// Завести бота — пользователя без своей учётки в Keycloak. Имя занято
    /// любым другим пользователем — `UserError::NameTaken`.
    pub async fn create_bot(&self, name: &str) -> Result<i64, UserError> {
        self.insert_user(name, USER_BOT, false, None, None)
            .await
            .map_err(|e| {
                if unique_violation(&e) {
                    UserError::NameTaken
                } else {
                    e.into()
                }
            })
    }

    /// Привязать учётку Keycloak (`sso_subject`) к боту с тем же логином:
    /// человек из Keycloak с логином бота входит под этим ботом. Бот уже
    /// привязан к другой учётке — false.
    pub async fn bind_bot_to_sso(&self, id: i64, subject: &str) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            "UPDATE chat_users SET sso_subject = ? WHERE id = ? AND kind = ? AND sso_subject IS NULL",
        )
        .bind(subject)
        .bind(id)
        .bind(USER_BOT)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn get_user(&self, id: i64) -> Result<Option<ChatUser>, sqlx::Error> {
        let row = sqlx::query(&format!(
            "SELECT {USER_COLUMNS} FROM chat_users WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| user_from_row(&r)))
    }

    pub async fn find_user_by_name(&self, name: &str) -> Result<Option<ChatUser>, sqlx::Error> {
        let row = sqlx::query(&format!(
            "SELECT {USER_COLUMNS} FROM chat_users WHERE name = ?"
        ))
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| user_from_row(&r)))
    }

    pub async fn find_user_by_sso(&self, subject: &str) -> Result<Option<ChatUser>, sqlx::Error> {
        let row = sqlx::query(&format!(
            "SELECT {USER_COLUMNS} FROM chat_users WHERE sso_subject = ?"
        ))
        .bind(subject)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| user_from_row(&r)))
    }

    pub async fn list_users(&self) -> Result<Vec<ChatUser>, sqlx::Error> {
        let rows = sqlx::query(&format!(
            "SELECT {USER_COLUMNS} FROM chat_users ORDER BY id"
        ))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(user_from_row).collect())
    }

    /// id аноним-суперпользователя.
    pub async fn anonymous_id(&self) -> Result<i64, sqlx::Error> {
        let row =
            sqlx::query("SELECT id FROM chat_users WHERE kind = 'anonymous' ORDER BY id LIMIT 1")
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|r| r.get("id")).unwrap_or(1))
    }

    pub async fn is_super_user(&self, id: i64) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT is_super_user FROM chat_users WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row
            .map(|r| r.get::<i32, _>("is_super_user") != 0)
            .unwrap_or(false))
    }

    /// Активен ли пользователь. Неизвестный — нет.
    pub async fn is_active(&self, id: i64) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT active FROM chat_users WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| r.get::<i32, _>("active") != 0).unwrap_or(false))
    }

    /// Активировать или деактивировать пользователя. Нет такого — false.
    pub async fn set_user_active(&self, id: i64, active: bool) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("UPDATE chat_users SET active = ? WHERE id = ?")
            .bind(active as i32)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Обновить флаг суперпользователя (роль могла измениться в Keycloak).
    pub async fn set_super_user(&self, id: i64, is_super: bool) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE chat_users SET is_super_user = ? WHERE id = ?")
            .bind(is_super as i32)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Обновить отображаемое имя человека (логин из SSO).
    pub async fn update_user_name(&self, id: i64, name: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE chat_users SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Завести человека для локального входа (логин + хеш пароля). Имя
    /// занято любым другим пользователем — `UserError::NameTaken`.
    pub async fn insert_local_user(
        &self,
        name: &str,
        is_super_user: bool,
        password_hash: &str,
    ) -> Result<i64, UserError> {
        let result = sqlx::query(
            "INSERT INTO chat_users (name, kind, is_super_user, sso_subject, role, password_hash) \
             VALUES (?, ?, ?, NULL, NULL, ?)",
        )
        .bind(name)
        .bind(USER_HUMAN)
        .bind(is_super_user as i32)
        .bind(password_hash)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            if unique_violation(&e) {
                UserError::NameTaken
            } else {
                e.into()
            }
        })?;
        Ok(result.last_insert_rowid())
    }

    /// Есть ли хоть одна учётка с паролем — под кем войти локально.
    pub async fn has_password_users(&self) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT 1 FROM chat_users WHERE password_hash IS NOT NULL LIMIT 1")
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.is_some())
    }

    /// Завести первого админа; учётка с паролем уже есть — None. Проверка и
    /// вставка — одним запросом: два запроса подряд дали бы двух админов.
    pub async fn insert_first_admin(
        &self,
        name: &str,
        password_hash: &str,
    ) -> Result<Option<i64>, UserError> {
        let result = sqlx::query(
            "INSERT INTO chat_users (name, kind, is_super_user, password_hash) \
             SELECT ?, ?, 1, ? WHERE NOT EXISTS \
             (SELECT 1 FROM chat_users WHERE password_hash IS NOT NULL)",
        )
        .bind(name)
        .bind(USER_HUMAN)
        .bind(password_hash)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            if unique_violation(&e) {
                UserError::NameTaken
            } else {
                e.into()
            }
        })?;
        Ok((result.rows_affected() > 0).then(|| result.last_insert_rowid()))
    }

    /// Хеш пароля пользователя по имени (только у людей с локальной учёткой).
    pub async fn find_user_password(
        &self,
        name: &str,
    ) -> Result<Option<(i64, String)>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT id, password_hash FROM chat_users WHERE name = ? AND password_hash IS NOT NULL",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| (r.get("id"), r.get("password_hash"))))
    }

    /// Задать (или сменить) пароль локальной учётки.
    pub async fn set_user_password(
        &self,
        id: i64,
        password_hash: &str,
    ) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("UPDATE chat_users SET password_hash = ? WHERE id = ?")
            .bind(password_hash)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Секрет подписи локальных токенов (генерируется один раз и живёт в БД).
    pub async fn local_auth_secret(&self) -> Result<Vec<u8>, sqlx::Error> {
        use base64::Engine;
        let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        loop {
            let row = sqlx::query("SELECT value FROM auth_settings WHERE key = 'local_jwt_secret'")
                .fetch_optional(&self.pool)
                .await?;
            if let Some(row) = row {
                let value: String = row.get("value");
                if let Ok(secret) = engine.decode(value.as_bytes()) {
                    if secret.len() >= 32 {
                        return Ok(secret);
                    }
                }
            }
            let mut bytes = Vec::with_capacity(32);
            bytes.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
            bytes.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
            let encoded = engine.encode(&bytes);
            sqlx::query(
                "INSERT OR IGNORE INTO auth_settings (key, value) VALUES ('local_jwt_secret', ?)",
            )
            .bind(encoded)
            .execute(&self.pool)
            .await?;
        }
    }
}
