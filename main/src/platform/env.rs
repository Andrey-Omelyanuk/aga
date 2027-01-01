//! Переменные окружения и секреты проекта. Переменные задают члены команды
//! проекта (и их агенты), видят все; секреты задаёт только админ, значение
//! секрета наружу не отдаётся. Имена переменных и секретов проекта — одно
//! пространство: на станции они в одном окружении.

use super::*;
use chrono::{DateTime, Utc};
use sqlx::FromRow;

/// Переменная или секрет проекта; скрытое значение секрета — `value: None`.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct ProjectVar {
    pub name: String,
    pub value: Option<String>,
    pub is_secret: bool,
    /// Кто и когда задал значение последним.
    pub updated_by: Option<i64>,
    pub updated_at: DateTime<Utc>,
}

/// Отказ в правке переменной или секрета.
#[derive(Debug, thiserror::Error)]
pub enum EnvError {
    #[error(
        "недопустимое имя переменной: {0} (латиница, цифры и `_`, не с цифры, не AGA_/GIT_CONFIG_)"
    )]
    BadName(String),
    #[error("{0} — секрет проекта: его задаёт админ")]
    IsSecret(String),
    #[error("{0} — переменная проекта, а не секрет")]
    IsVariable(String),
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}

/// Имя переменной окружения: `[A-Za-z_][A-Za-z0-9_]*`, до 64 символов. Имена
/// `AGA_*` и `GIT_CONFIG_*` заняты доступом станции к ядру.
pub fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    first_ok
        && name.len() <= 64
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.starts_with("AGA_")
        && !name.starts_with("GIT_CONFIG_")
}

impl PlatformStore {
    /// Задать переменную (`is_secret` false) или секрет проекта. Имя занято
    /// записью другого вида — отказ: переменная не затирает секрет и наоборот.
    pub async fn set_project_var(
        &self,
        project_id: i64,
        name: &str,
        value: &str,
        is_secret: bool,
        user_id: i64,
    ) -> Result<(), EnvError> {
        if !valid_env_name(name) {
            return Err(EnvError::BadName(name.to_string()));
        }
        let existing: Option<bool> = sqlx::query_scalar(
            "SELECT is_secret FROM project_env WHERE project_id = ? AND name = ?",
        )
        .bind(project_id)
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        match (existing, is_secret) {
            (Some(true), false) => return Err(EnvError::IsSecret(name.to_string())),
            (Some(false), true) => return Err(EnvError::IsVariable(name.to_string())),
            _ => {}
        }
        sqlx::query(
            "INSERT INTO project_env (project_id, name, value, is_secret, updated_by) \
             VALUES (?, ?, ?, ?, ?) ON CONFLICT(project_id, name) DO UPDATE SET \
             value = excluded.value, updated_by = excluded.updated_by, \
             updated_at = CURRENT_TIMESTAMP",
        )
        .bind(project_id)
        .bind(name)
        .bind(value)
        .bind(is_secret)
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Удалить переменную (`is_secret` false) или секрет проекта. Записи нет —
    /// false; под этим именем запись другого вида — отказ, как и при правке.
    /// На станциях значение живёт до их перезапуска.
    pub async fn delete_project_var(
        &self,
        project_id: i64,
        name: &str,
        is_secret: bool,
    ) -> Result<bool, EnvError> {
        match self.project_var_value(project_id, name).await? {
            None => return Ok(false),
            Some((_, true)) if !is_secret => return Err(EnvError::IsSecret(name.to_string())),
            Some((_, false)) if is_secret => return Err(EnvError::IsVariable(name.to_string())),
            Some(_) => {}
        }
        let result = sqlx::query(
            "DELETE FROM project_env WHERE project_id = ? AND name = ? AND is_secret = ?",
        )
        .bind(project_id)
        .bind(name)
        .bind(is_secret)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Переменные и секреты проекта для показа: у секретов значения нет.
    pub async fn project_vars(&self, project_id: i64) -> Result<Vec<ProjectVar>, sqlx::Error> {
        self.project_vars_for(project_id, false).await
    }

    /// Окружение проекта для станции: переменные и секреты со значениями.
    pub async fn project_env(&self, project_id: i64) -> Result<Vec<(String, String)>, sqlx::Error> {
        sqlx::query_as("SELECT name, value FROM project_env WHERE project_id = ? ORDER BY name")
            .bind(project_id)
            .fetch_all(&self.pool)
            .await
    }

    /// Значения секретов всех проектов и ключи подключений LLM и MCP — чтобы закрыть
    /// их в том, что читает бот-админ в чате настроек: оттуда ему видны все проекты.
    pub async fn all_secret_values(&self) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT value FROM project_env WHERE is_secret = 1 \
             UNION SELECT TRIM(key, ' ' || char(10, 13)) FROM ( \
                 SELECT external_key AS key FROM projects \
                 UNION SELECT api_key FROM llm_connections \
                 UNION SELECT api_key FROM mcp_servers \
                 UNION SELECT value FROM secret_requests) \
             WHERE key IS NOT NULL",
        )
        .fetch_all(&self.pool)
        .await
    }

    /// Значение одной переменной или секрета проекта (для передачи на станцию
    /// ботом-админом). Возвращает (значение, is_secret).
    pub async fn project_var_value(
        &self,
        project_id: i64,
        name: &str,
    ) -> Result<Option<(String, bool)>, sqlx::Error> {
        sqlx::query_as("SELECT value, is_secret FROM project_env WHERE project_id = ? AND name = ?")
            .bind(project_id)
            .bind(name)
            .fetch_optional(&self.pool)
            .await
    }

    /// Переменные и секреты проекта для показа: админ видит и значения
    /// секретов, остальным у секрета значение не отдаётся.
    pub async fn project_vars_for(
        &self,
        project_id: i64,
        reveal_secrets: bool,
    ) -> Result<Vec<ProjectVar>, sqlx::Error> {
        let mut vars: Vec<ProjectVar> =
            sqlx::query_as("SELECT * FROM project_env WHERE project_id = ? ORDER BY name")
                .bind(project_id)
                .fetch_all(&self.pool)
                .await?;
        if !reveal_secrets {
            for var in vars.iter_mut().filter(|v| v.is_secret) {
                var.value = None;
            }
        }
        Ok(vars)
    }
}
