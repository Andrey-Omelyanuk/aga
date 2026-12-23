//! Переменные окружения и секреты проекта. Переменные задают члены команды
//! проекта (и их агенты), видят все; секреты задаёт только админ, значение
//! секрета наружу не отдаётся. Имена переменных и секретов проекта — одно
//! пространство: на станции они в одном окружении.

use super::*;
use chrono::{DateTime, Utc};
use sqlx::Row;

/// Переменная или секрет проекта; скрытое значение секрета — `value: None`.
#[derive(Debug, Clone, PartialEq)]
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
        let existing =
            sqlx::query("SELECT is_secret FROM project_env WHERE project_id = ? AND name = ?")
                .bind(project_id)
                .bind(name)
                .fetch_optional(&self.pool)
                .await?;
        if let Some(row) = existing {
            match (row.get::<i64, _>("is_secret") != 0, is_secret) {
                (true, false) => return Err(EnvError::IsSecret(name.to_string())),
                (false, true) => return Err(EnvError::IsVariable(name.to_string())),
                _ => {}
            }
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
        .bind(is_secret as i64)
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
        .bind(is_secret as i64)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Переменные и секреты проекта для показа: у секретов значения нет.
    pub async fn project_vars(&self, project_id: i64) -> Result<Vec<ProjectVar>, sqlx::Error> {
        self.project_vars_for(project_id, false).await
    }

    /// Окружение проекта для станции: переменные и секреты со значениями.
    #[allow(dead_code)]
    pub async fn project_env(&self, project_id: i64) -> Result<Vec<(String, String)>, sqlx::Error> {
        let rows =
            sqlx::query("SELECT name, value FROM project_env WHERE project_id = ? ORDER BY name")
                .bind(project_id)
                .fetch_all(&self.pool)
                .await?;
        Ok(rows
            .iter()
            .map(|r| (r.get("name"), r.get("value")))
            .collect())
    }

    /// Значение одной переменной или секрета проекта (для передачи на станцию
    /// агентом-админом). Возвращает (значение, is_secret).
    pub async fn project_var_value(
        &self,
        project_id: i64,
        name: &str,
    ) -> Result<Option<(String, bool)>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT value, is_secret FROM project_env WHERE project_id = ? AND name = ?",
        )
        .bind(project_id)
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| (r.get("value"), r.get::<i64, _>("is_secret") != 0)))
    }

    /// Переменные и секреты проекта для показа: админ видит и значения
    /// секретов, остальным у секрета значение не отдаётся.
    pub async fn project_vars_for(
        &self,
        project_id: i64,
        reveal_secrets: bool,
    ) -> Result<Vec<ProjectVar>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT name, value, is_secret, updated_by, updated_at FROM project_env \
             WHERE project_id = ? ORDER BY name",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let is_secret = r.get::<i64, _>("is_secret") != 0;
                ProjectVar {
                    name: r.get("name"),
                    value: (reveal_secrets || !is_secret).then(|| r.get("value")),
                    is_secret,
                    updated_by: r.get("updated_by"),
                    updated_at: r.get("updated_at"),
                }
            })
            .collect())
    }
}
