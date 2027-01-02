//! # Боты, уникальные имена, деактивация
//!
//! Бот — пользователь `kind='bot'` без учётки для входа; заводит его только
//! глобальный админ (`POST /users`, имя непустое, без пробелов — 400; занятое —
//! 409). Человек с локальным паролем (`kind='human'`, `password_hash`)
//! заводится админом (`POST /users/local`, `POST /users/:id/password`), самый
//! первый админ — формой пустой aga (`POST /auth/first-admin`). Имена
//! пользователей уникальны без учёта регистра (`names.rs`; точные совпадения держит
//! и `idx_chat_users_name`); перед заведением ядро подтягивает пользователей realm
//! (если включён SSO) — логин ещё не входившего человека тоже занимает имя. Имён
//! `team` и `here` не бывает: `@team` и `@here` — обращения ко всем (`commands.rs`).
//! Человек из Keycloak с логином бота входит под этим ботом:
//! `ChatStore::sso_user` привязывает его `sso_subject` к
//! боту; `/users/me` отдаёт `kind='bot'` — веб-клиент предупреждает. Имя занято
//! не ботом — вход 409 (имена уникальны). `chat_users.active`: активирует и
//! деактивирует любого пользователя только глобальный админ (`POST
//! /users/:id/active`). Деактивированный входит и читает, но никуда не пишет
//! (`access::can_write` — false), поэтому агент, наследуя права, молчит;
//! начатый прогон агент доделывает до конца шага и новый не начинает
//! (`Agent::with_keep_going` — проверка перед каждым шагом, итог
//! `AgentOutcome::Stopped`, задача `stopped`, ответа в чат нет). Вид
//! пользователя — для значка бота в интерфейсе.
//!
//! # Бан после неверных паролей
//!
//! `MAX_FAILED_LOGINS` неверных паролей подряд — и вход по паролю закрыт
//! (`chat_users.banned`), даже с верным. Сам бан не проходит: снимает его админ
//! (`POST /users/:id/unban` или новым паролем), а если забанен он сам — владелец
//! кластера командой `aga unban <логин>`. Открытых сессий, агента человека и входа
//! через Keycloak бан не касается: подбирали пароль, а не их, — иначе выгнать
//! человека из aga мог бы любой, кто знает его логин.

use std::collections::HashMap;

use serde_json::Value;

use super::*;
use crate::names;

/// Сколько неверных паролей подряд закрывают вход.
pub const MAX_FAILED_LOGINS: i64 = 5;

/// Попытка входа, уже посчитанная: пароль ещё не проверен.
pub enum LoginAttempt {
    /// Сверить пароль с хешем; `last` — ошибка в нём закроет вход.
    Check {
        user_id: i64,
        password_hash: String,
        last: bool,
    },
    Banned,
    /// Локальной учётки с таким именем нет.
    Unknown,
}

impl ChatStore {
    pub async fn insert_user(
        &self,
        name: &str,
        kind: &str,
        is_super_user: bool,
        sso_subject: Option<&str>,
    ) -> Result<i64, sqlx::Error> {
        let result = sqlx::query(
            "INSERT INTO chat_users (name, kind, is_super_user, sso_subject) VALUES (?, ?, ?, ?)",
        )
        .bind(name)
        .bind(kind)
        .bind(is_super_user)
        .bind(sso_subject)
        .execute(&self.pool)
        .await?;
        Ok(result.last_insert_rowid())
    }

    /// Завести бота — пользователя без своей учётки в Keycloak.
    pub async fn create_bot(&self, name: &str) -> Result<i64, UserError> {
        self.refuse_taken(name).await?;
        Ok(self.insert_user(name, USER_BOT, false, None).await?)
    }

    /// Пользователь учётки Keycloak (`sso_subject`) с этим логином: известному
    /// обновляется имя, у нового заводится человек. Логин бота — это сам бот:
    /// человек из Keycloak входит под ним. Имя занято не ботом (или ботом
    /// другой учётки) — None: имена уникальны, второго не завести. Регистр не
    /// важен: Keycloak хранит логины строчными, а бота могли назвать `Ops`.
    pub async fn sso_user(&self, subject: &str, name: &str) -> Result<Option<i64>, sqlx::Error> {
        if let Some(user) = self.find_user_by_sso(subject).await? {
            if !names::same(&user.name, name) && !self.name_taken(name).await? {
                let _ = self.update_user_name(user.id, name).await;
            }
            return Ok(Some(user.id));
        }
        let Some(user) = self.find_user_by_name(name).await? else {
            if self.name_taken(name).await? {
                return Ok(None);
            }
            let id = self.insert_user(name, USER_HUMAN, false, Some(subject));
            return Ok(Some(id.await?));
        };
        let bound = self.bind_bot_to_sso(user.id, subject).await?;
        Ok(bound.then_some(user.id))
    }

    /// Привязать учётку Keycloak к боту. Не бот или бот другой учётки — false.
    async fn bind_bot_to_sso(&self, id: i64, subject: &str) -> Result<bool, sqlx::Error> {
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
        sqlx::query_as("SELECT * FROM chat_users WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Имя пользователя, а неизвестного — `#id`.
    pub async fn user_name(&self, id: i64) -> Result<String, sqlx::Error> {
        let user = self.get_user(id).await?;
        Ok(user.map_or_else(|| format!("#{id}"), |u| u.name))
    }

    /// Пользователь с этим именем; регистр не важен (`names::pick`).
    pub async fn find_user_by_name(&self, name: &str) -> Result<Option<ChatUser>, sqlx::Error> {
        Ok(names::pick(self.list_users().await?, name, |u| &u.name))
    }

    /// Занято ли имя: другим пользователем или общим обращением (`@team`).
    async fn name_taken(&self, name: &str) -> Result<bool, sqlx::Error> {
        if is_common_address(name) {
            return Ok(true);
        }
        let users = self.list_users().await?;
        Ok(users.iter().any(|u| names::same(&u.name, name)))
    }

    async fn refuse_taken(&self, name: &str) -> Result<(), UserError> {
        match self.name_taken(name).await? {
            true => Err(UserError::NameTaken),
            false => Ok(()),
        }
    }

    pub async fn find_user_by_sso(&self, subject: &str) -> Result<Option<ChatUser>, sqlx::Error> {
        sqlx::query_as("SELECT * FROM chat_users WHERE sso_subject = ?")
            .bind(subject)
            .fetch_optional(&self.pool)
            .await
    }

    pub async fn list_users(&self) -> Result<Vec<ChatUser>, sqlx::Error> {
        sqlx::query_as("SELECT * FROM chat_users ORDER BY id")
            .fetch_all(&self.pool)
            .await
    }

    /// id аноним-суперпользователя.
    pub async fn anonymous_id(&self) -> Result<i64, sqlx::Error> {
        let id: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM chat_users WHERE kind = 'anonymous' ORDER BY id LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        Ok(id.unwrap_or(1))
    }

    pub async fn is_super_user(&self, id: i64) -> Result<bool, sqlx::Error> {
        let is_super_user: Option<bool> =
            sqlx::query_scalar("SELECT is_super_user FROM chat_users WHERE id = ?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(is_super_user.unwrap_or(false))
    }

    /// Активен ли пользователь. Неизвестный — нет.
    pub async fn is_active(&self, id: i64) -> Result<bool, sqlx::Error> {
        let active: Option<bool> = sqlx::query_scalar("SELECT active FROM chat_users WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(active.unwrap_or(false))
    }

    /// Настройки пользователя в веб-клиенте.
    pub async fn preferences(&self, user_id: i64) -> Result<HashMap<String, Value>, sqlx::Error> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT name, value FROM user_preferences WHERE user_id = ?")
                .bind(user_id)
                .fetch_all(&self.pool)
                .await?;
        let parsed = |(name, value): (String, String)| Some((name, value.parse().ok()?));
        Ok(rows.into_iter().filter_map(parsed).collect())
    }

    /// Запомнить настройку `name`.
    pub async fn set_preference(
        &self,
        user_id: i64,
        name: &str,
        value: &Value,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO user_preferences (user_id, name, value) VALUES (?, ?, ?) \
             ON CONFLICT (user_id, name) DO UPDATE SET value = excluded.value",
        )
        .bind(user_id)
        .bind(name)
        .bind(value.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Активировать или деактивировать пользователя. Нет такого — false.
    pub async fn set_user_active(&self, id: i64, active: bool) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("UPDATE chat_users SET active = ? WHERE id = ?")
            .bind(active)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Обновить флаг суперпользователя (роль могла измениться в Keycloak).
    pub async fn set_super_user(&self, id: i64, is_super: bool) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE chat_users SET is_super_user = ? WHERE id = ?")
            .bind(is_super)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Обновить отображаемое имя человека (логин из SSO).
    async fn update_user_name(&self, id: i64, name: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE chat_users SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Завести человека для локального входа (логин + хеш пароля).
    pub async fn insert_local_user(
        &self,
        name: &str,
        is_super_user: bool,
        password_hash: &str,
    ) -> Result<i64, UserError> {
        self.refuse_taken(name).await?;
        let result = sqlx::query(
            "INSERT INTO chat_users (name, kind, is_super_user, password_hash) VALUES (?, ?, ?, ?)",
        )
        .bind(name)
        .bind(USER_HUMAN)
        .bind(is_super_user)
        .bind(password_hash)
        .execute(&self.pool)
        .await?;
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
        self.refuse_taken(name).await?;
        let result = sqlx::query(
            "INSERT INTO chat_users (name, kind, is_super_user, password_hash) \
             SELECT ?, ?, 1, ? WHERE NOT EXISTS \
             (SELECT 1 FROM chat_users WHERE password_hash IS NOT NULL)",
        )
        .bind(name)
        .bind(USER_HUMAN)
        .bind(password_hash)
        .execute(&self.pool)
        .await?;
        Ok((result.rows_affected() > 0).then(|| result.last_insert_rowid()))
    }

    /// Начать вход по паролю. Попытка считается неверной, пока пароль не сошёлся
    /// (`unban`): иначе запросы, пришедшие разом, проверили бы больше паролей, чем
    /// можно.
    pub async fn start_login(&self, name: &str) -> Result<LoginAttempt, sqlx::Error> {
        let counted: Option<(i64, String, bool)> = sqlx::query_as(
            "UPDATE chat_users SET failed_logins = failed_logins + 1, \
             banned = failed_logins + 1 >= ? \
             WHERE name = ? AND password_hash IS NOT NULL AND NOT banned \
             RETURNING id, password_hash, banned",
        )
        .bind(MAX_FAILED_LOGINS)
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        if let Some((user_id, password_hash, last)) = counted {
            return Ok(LoginAttempt::Check {
                user_id,
                password_hash,
                last,
            });
        }
        let known: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM chat_users WHERE name = ? AND password_hash IS NOT NULL",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(match known {
            Some(_) => LoginAttempt::Banned,
            None => LoginAttempt::Unknown,
        })
    }

    /// Забыть неверные пароли и снять бан. Нет такого пользователя — false.
    pub async fn unban(&self, id: i64) -> Result<bool, sqlx::Error> {
        let result =
            sqlx::query("UPDATE chat_users SET failed_logins = 0, banned = 0 WHERE id = ?")
                .bind(id)
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Задать (или сменить) пароль локальной учётки. Бан снимается: подбирали
    /// прежний.
    pub async fn set_user_password(
        &self,
        id: i64,
        password_hash: &str,
    ) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            "UPDATE chat_users SET password_hash = ?, failed_logins = 0, banned = 0 WHERE id = ?",
        )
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
            let value: Option<String> = sqlx::query_scalar(
                "SELECT value FROM auth_settings WHERE key = 'local_jwt_secret'",
            )
            .fetch_optional(&self.pool)
            .await?;
            if let Some(value) = value {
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
