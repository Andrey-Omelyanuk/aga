//! Опубликованные приложения (`publications`): имя субдомена → станция и порт.
//! Имя одно на весь стенд. Без записи приложение снаружи не открыть; снятие —
//! удаление записи, приложение на станции при этом не трогаем. Зачем и как —
//! `apps.rs`.

use super::*;
use sqlx::FromRow;

/// Публикация: под каким именем какое приложение открыто.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct Publication {
    pub name: String,
    pub project_id: i64,
    pub workstation_id: i64,
    pub port: u16,
}

/// Чем кончилась публикация.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Published {
    New,
    /// Имя переведено на другое приложение того же проекта.
    Moved,
    /// Под этим именем уже открыто это же приложение.
    Same,
}

#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    /// Имя занято другим приложением.
    #[error("имя `{}` занято", .0.name)]
    Taken(Publication),
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}

impl PlatformStore {
    /// Опубликовать приложение под именем. Занятое имя не перехватывается:
    /// перевести его на другое приложение (`replace`) можно только в пределах
    /// проекта.
    pub async fn publish(
        &self,
        app: &Publication,
        replace: bool,
    ) -> Result<Published, PublishError> {
        let inserted = sqlx::query(
            "INSERT INTO publications (name, project_id, workstation_id, port) \
             VALUES (?, ?, ?, ?) ON CONFLICT(name) DO NOTHING",
        )
        .bind(&app.name)
        .bind(app.project_id)
        .bind(app.workstation_id)
        .bind(app.port)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if inserted > 0 {
            return Ok(Published::New);
        }
        let current = self
            .publication(&app.name)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;
        if current == *app {
            return Ok(Published::Same);
        }
        if !replace || current.project_id != app.project_id {
            return Err(PublishError::Taken(current));
        }
        sqlx::query(
            "UPDATE publications SET workstation_id = ?, port = ? \
             WHERE name = ? AND project_id = ?",
        )
        .bind(app.workstation_id)
        .bind(app.port)
        .bind(&app.name)
        .bind(app.project_id)
        .execute(&self.pool)
        .await?;
        Ok(Published::Moved)
    }

    /// Снять публикацию; false — её уже нет.
    pub async fn unpublish(&self, name: &str) -> Result<bool, sqlx::Error> {
        let removed = sqlx::query("DELETE FROM publications WHERE name = ?")
            .bind(name)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(removed > 0)
    }

    /// Снять все публикации станции; возвращает снятые.
    pub async fn unpublish_station(&self, id: i64) -> Result<Vec<Publication>, sqlx::Error> {
        sqlx::query_as("DELETE FROM publications WHERE workstation_id = ? RETURNING *")
            .bind(id)
            .fetch_all(&self.pool)
            .await
    }

    pub async fn publication(&self, name: &str) -> Result<Option<Publication>, sqlx::Error> {
        sqlx::query_as("SELECT * FROM publications WHERE name = ?")
            .bind(name)
            .fetch_optional(&self.pool)
            .await
    }

    /// Все публикации стенда, по имени.
    pub async fn publications(&self) -> Result<Vec<Publication>, sqlx::Error> {
        sqlx::query_as("SELECT * FROM publications ORDER BY name")
            .fetch_all(&self.pool)
            .await
    }
}
