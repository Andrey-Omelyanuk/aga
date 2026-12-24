//! # История проекта (`project_history`, `platform::ProjectAction`)
//!
//! Создание, имя, команда, заморозка, git, внешний репозиторий, отправка и
//! подтягивание, переменные и секреты (имена, без значений), публикации
//! приложений — кто (имя снимком), когда, что. Пишут хендлеры через
//! `projects::log` после удавшейся правки, публикации — агент-рантайм;
//! `GET /projects/:id/history` видит любой участник, последние —
//! первыми.

use super::*;
use sqlx::Row;

const PROJECT_SELECT: &str = "SELECT id, name, team_id, has_git, external_url, external_key, \
     frozen, created_at, updated_at FROM projects";

fn project_from_row(r: &sqlx::sqlite::SqliteRow) -> Project {
    Project {
        id: r.get("id"),
        name: r.get("name"),
        team_id: r.get("team_id"),
        has_git: r.get::<i64, _>("has_git") != 0,
        external_url: r.get("external_url"),
        external_key: r.get("external_key"),
        frozen: r.get::<i64, _>("frozen") != 0,
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

impl PlatformStore {
    // === Методы для управления проектами ===

    /// Создать проект с именем и командой, без git-репозитория. Имя занято —
    /// ошибка уникальности (проверяйте `project_name_taken` заранее).
    pub async fn create_project(&self, name: &str, team_id: i64) -> Result<i64, sqlx::Error> {
        let result = sqlx::query("INSERT INTO projects (name, team_id) VALUES (?, ?)")
            .bind(name)
            .bind(team_id)
            .execute(&self.pool)
            .await?;
        Ok(result.last_insert_rowid())
    }

    /// Занято ли имя проекта.
    pub async fn project_name_taken(&self, name: &str) -> Result<bool, sqlx::Error> {
        Ok(sqlx::query("SELECT 1 FROM projects WHERE name = ?")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?
            .is_some())
    }

    /// Переименовать проект. Имя занято — ошибка уникальности (проверяйте
    /// `project_name_taken` заранее).
    pub async fn rename_project(&self, project_id: i64, name: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE projects SET name = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(name)
            .bind(project_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Записать правку в историю проекта. Значения переменных и секретов в
    /// `detail` не передаются — только имена.
    pub async fn log_project(
        &self,
        project_id: i64,
        action: ProjectAction,
        detail: &str,
        actor: Actor<'_>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO project_history (project_id, action, detail, actor_id, actor_name)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(project_id)
        .bind(action.as_str())
        .bind(detail)
        .bind(actor.id)
        .bind(actor.name)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// История проекта, последние правки — первыми.
    pub async fn project_history(
        &self,
        project_id: i64,
    ) -> Result<Vec<ProjectHistoryEntry>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, action, detail, actor_id, actor_name, created_at
             FROM project_history WHERE project_id = ? ORDER BY id DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| ProjectHistoryEntry {
                id: r.get("id"),
                action: r.get("action"),
                detail: r.get("detail"),
                actor_id: r.get("actor_id"),
                actor_name: r.get("actor_name"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Сменить команду проекта. Проекта нет — false.
    pub async fn set_project_team(
        &self,
        project_id: i64,
        team_id: i64,
    ) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            "UPDATE projects SET team_id = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
        )
        .bind(team_id)
        .bind(project_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Отметить, что у проекта есть git-репозиторий в ядре.
    pub async fn set_project_git(&self, project_id: i64) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE projects SET has_git = 1, updated_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(project_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Адрес внешнего репозитория и ключ к нему (None — нет).
    pub async fn set_project_external(
        &self,
        project_id: i64,
        url: Option<&str>,
        key: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE projects SET external_url = ?, external_key = ?, \
             updated_at = CURRENT_TIMESTAMP WHERE id = ?",
        )
        .bind(url)
        .bind(key)
        .bind(project_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Получить проект по ID
    pub async fn get_project(&self, project_id: i64) -> Result<Option<Project>, sqlx::Error> {
        let row = sqlx::query(&format!("{PROJECT_SELECT} WHERE id = ?"))
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.as_ref().map(project_from_row))
    }

    /// Получить все проекты
    pub async fn get_all_projects(&self) -> Result<Vec<Project>, sqlx::Error> {
        let rows = sqlx::query(&format!("{PROJECT_SELECT} ORDER BY created_at, id"))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(project_from_row).collect())
    }

    /// Заморозить или разморозить проект. Удаления проектов нет — их
    /// замораживают.
    pub async fn set_project_frozen(
        &self,
        project_id: i64,
        frozen: bool,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE projects SET frozen = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(frozen as i64)
            .bind(project_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Заморожен ли проект (нет проекта — нет).
    pub async fn project_frozen(&self, project_id: i64) -> Result<bool, sqlx::Error> {
        Ok(self
            .get_project(project_id)
            .await?
            .is_some_and(|p| p.frozen))
    }
}
