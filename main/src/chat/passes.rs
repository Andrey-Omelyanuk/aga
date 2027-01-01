//! # Пропуск бота-админа в API ядра
//!
//! Команды, проекты, ботов, людей и подключения бот-админ ведёт теми же
//! запросами, что и страницы настроек (`runtime/settings/`): проверки, истории,
//! удаление файлов из хранилища и оповещения у них одни. Права при этом — того, кто
//! попросил: пропуск называет и его, и бота-админа, и сервер проверяет человека, а
//! в историю пишет обоих (`server/user.rs`).
//!
//! # Откуда просят
//!
//! Настройка aga — дело закрытого чата. Пропуск, выданный в чате проекта, помнит этот
//! проект (`Pass::project_id`), и годится он только для его переменных и секретов
//! (`Pass::opens`): текст в чате проекта пишут участники и чужие программы, и просьба
//! админа рядом с ними не должна открывать всю aga. Держит это сервер, а не набор
//! инструментов у модели.
//!
//! Пропуск живёт один вызов инструмента. Модель его не видит, а доступ команды
//! (`station_tokens`), который есть на станции, вместо него не годится: иначе она
//! удаляла бы данные без согласия человека.

use chrono::Utc;
use uuid::Uuid;

use super::*;

/// По началу токена сервер узнаёт пропуск, не заглядывая в БД на каждый запрос.
const PREFIX: &str = "admin-bot-";

/// Кого называет пропуск.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Pass {
    /// Кто попросил: права — его.
    pub asker_id: i64,
    /// Бот-админ, который выполняет.
    pub admin_id: i64,
    /// Проект чата, где попросили; None — чат настроек.
    pub project_id: Option<i64>,
}

impl Pass {
    /// Годится ли пропуск для запроса по адресу `path`.
    pub fn opens(&self, path: &str) -> bool {
        let Some(project) = self.project_id else {
            return true;
        };
        let rest = path.strip_prefix(&format!("/projects/{project}/"));
        rest.is_some_and(|rest| rest.starts_with("env/") || rest.starts_with("secrets/"))
    }
}

impl ChatStore {
    /// Выдать пропуск не дольше чем на `ttl`.
    pub async fn issue_pass(
        &self,
        pass: Pass,
        ttl: std::time::Duration,
    ) -> Result<String, sqlx::Error> {
        let (a, b) = (Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let token = format!("{PREFIX}{a}{b}");
        sqlx::query(
            "INSERT INTO admin_passes (token, asker_id, admin_id, project_id, expires_at) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&token)
        .bind(pass.asker_id)
        .bind(pass.admin_id)
        .bind(pass.project_id)
        .bind(Utc::now() + chrono::Duration::seconds(ttl.as_secs() as i64))
        .execute(&self.pool)
        .await?;
        Ok(token)
    }

    /// Действующий пропуск по токену запроса; обычный токен — None.
    pub async fn pass(&self, token: &str) -> Result<Option<Pass>, sqlx::Error> {
        if !token.starts_with(PREFIX) {
            return Ok(None);
        }
        sqlx::query_as(
            "SELECT asker_id, admin_id, project_id FROM admin_passes \
             WHERE token = ? AND expires_at > ?",
        )
        .bind(token)
        .bind(Utc::now())
        .fetch_optional(&self.pool)
        .await
    }

    pub async fn revoke_pass(&self, token: &str) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM admin_passes WHERE token = ?")
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Отозвать пропуска прошлого процесса: его вызовы не продолжатся.
    pub async fn revoke_passes(&self) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM admin_passes")
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
