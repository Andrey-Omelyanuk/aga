//! # Пропуск суперадмина в API ядра
//!
//! Команды, проекты, ботов, людей и подключения суперадмин кластера ведёт теми же
//! запросами, что и страницы настроек (`runtime/settings/`): проверки, истории,
//! удаление файлов из хранилища и оповещения у них одни. Права при этом — того, кто
//! попросил: пропуск называет и его, и суперадмина, и сервер проверяет человека, а
//! в историю пишет обоих (`server/user.rs`).
//!
//! Пропуск живёт один вызов инструмента. Модель его не видит, а доступ команды
//! (`station_tokens`), который есть в оболочке кластера, вместо него не годится:
//! иначе она удаляла бы данные без согласия человека.

use chrono::Utc;
use uuid::Uuid;

use super::*;

/// По началу токена сервер узнаёт пропуск, не заглядывая в БД на каждый запрос.
const PREFIX: &str = "superadmin-";

/// Кого называет пропуск.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Pass {
    /// Кто попросил: права — его.
    pub asker_id: i64,
    /// Кто выполняет.
    pub superadmin_id: i64,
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
            "INSERT INTO superadmin_passes (token, asker_id, superadmin_id, expires_at) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(&token)
        .bind(pass.asker_id)
        .bind(pass.superadmin_id)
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
            "SELECT asker_id, superadmin_id FROM superadmin_passes \
             WHERE token = ? AND expires_at > ?",
        )
        .bind(token)
        .bind(Utc::now())
        .fetch_optional(&self.pool)
        .await
    }

    pub async fn revoke_pass(&self, token: &str) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM superadmin_passes WHERE token = ?")
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Отозвать пропуска прошлого процесса суперадмина: его вызовы не продолжатся.
    pub async fn revoke_passes(&self) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM superadmin_passes")
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
