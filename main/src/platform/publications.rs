//! Опубликованные приложения (`publications`): имя субдомена → станция и порт.
//! Имя одно на весь стенд. Без записи приложение снаружи не открыть; снятие —
//! удаление записи, приложение на станции при этом не трогаем. Зачем и как —
//! `apps.rs`.

use super::*;
use sqlx::Row;

/// Публикация: под каким именем какое приложение открыто.
#[derive(Debug, Clone, PartialEq)]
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

const SELECT: &str = "SELECT name, project_id, workstation_id, port FROM publications";

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Publication {
    Publication {
        name: r.get("name"),
        project_id: r.get("project_id"),
        workstation_id: r.get("workstation_id"),
        port: r.get("port"),
    }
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

    pub async fn publication(&self, name: &str) -> Result<Option<Publication>, sqlx::Error> {
        let row = sqlx::query(&format!("{SELECT} WHERE name = ?"))
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.as_ref().map(from_row))
    }

    /// Все публикации стенда, по имени.
    pub async fn publications(&self) -> Result<Vec<Publication>, sqlx::Error> {
        let rows = sqlx::query(&format!("{SELECT} ORDER BY name"))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(from_row).collect())
    }
}
