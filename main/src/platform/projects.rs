//! # История проекта (`project_history`, `platform::ProjectAction`)
//!
//! Создание, имя, команды, заморозка, git, внешний репозиторий, отправка и
//! подтягивание, переменные и секреты (имена, без значений), публикации
//! приложений — кто (имя снимком), когда, что, а у правок бота-админа — и кто его
//! попросил (`project_history_askers`). Пишут хендлеры через
//! `projects::log` после удавшейся правки, публикации — агент-рантайм;
//! `GET /projects/:id/history` видит любой участник (у проекта настроек —
//! только админ), последние — первыми.

use super::*;

const SELECT_PROJECT: &str = "SELECT p.*, \
     p.id IN (SELECT project_id FROM cluster_project) AS is_settings FROM projects p";

/// Имя, под которым заводится проект настроек.
const SETTINGS_PROJECT: &str = "settings";
/// Имя, под которым его завела прежняя версия: тогда это был проект кластера.
const FORMER_NAME: &str = "cluster";

impl PlatformStore {
    // === Проект настроек ===

    /// Проект настроек; None — сервер его ещё не завёл.
    pub async fn settings_project(&self) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar("SELECT project_id FROM cluster_project")
            .fetch_optional(&self.pool)
            .await
    }

    /// Завести проект настроек, если его ещё нет, — без git: код в нём не пишут.
    /// Проект кластера прежней версии им становится и, если админ его не
    /// переименовывал, получает новое имя; репозиторий, чаты и планы — прежние. Имя
    /// занято проектом людей — к нему добавляется номер.
    pub async fn ensure_settings_project(&self) -> Result<i64, sqlx::Error> {
        if let Some(id) = self.settings_project().await? {
            let former = "SELECT EXISTS (SELECT 1 FROM projects WHERE id = ? AND name = ?)";
            let former: bool = sqlx::query_scalar(former)
                .bind(id)
                .bind(FORMER_NAME)
                .fetch_one(&self.pool)
                .await?;
            if former {
                sqlx::query("UPDATE projects SET name = ? WHERE id = ?")
                    .bind(self.free_settings_name().await?)
                    .bind(id)
                    .execute(&self.pool)
                    .await?;
            }
            return Ok(id);
        }
        let name = self.free_settings_name().await?;
        let mut tx = self.pool.begin().await?;
        let id = sqlx::query("INSERT INTO projects (name) VALUES (?)")
            .bind(&name)
            .execute(&mut *tx)
            .await?
            .last_insert_rowid();
        sqlx::query("INSERT INTO cluster_project (id, project_id) VALUES (1, ?)")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(id)
    }

    async fn free_settings_name(&self) -> Result<String, sqlx::Error> {
        let mut name = SETTINGS_PROJECT.to_string();
        let mut number = 1;
        while self.project_name_taken(&name).await? {
            number += 1;
            name = format!("{SETTINGS_PROJECT}-{number}");
        }
        Ok(name)
    }

    // === Методы для управления проектами ===

    /// Создать проект с именем и командой, без git-репозитория. Имя занято —
    /// ошибка уникальности (проверяйте `project_name_taken` заранее).
    pub async fn create_project(&self, name: &str, team_id: i64) -> Result<i64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let id = sqlx::query("INSERT INTO projects (name) VALUES (?)")
            .bind(name)
            .execute(&mut *tx)
            .await?
            .last_insert_rowid();
        sqlx::query("INSERT INTO project_teams (project_id, team_id) VALUES (?, ?)")
            .bind(id)
            .bind(team_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Занято ли имя проекта.
    pub async fn project_name_taken(&self, name: &str) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM projects WHERE name = ?)")
            .bind(name)
            .fetch_one(&self.pool)
            .await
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
        by: impl Into<Editor<'_>>,
    ) -> Result<(), sqlx::Error> {
        let Editor { actor, asked_by } = by.into();
        let mut tx = self.pool.begin().await?;
        let entry = sqlx::query(
            "INSERT INTO project_history (project_id, action, detail, actor_id, actor_name)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(project_id)
        .bind(action)
        .bind(detail)
        .bind(actor.id)
        .bind(actor.name)
        .execute(&mut *tx)
        .await?;
        if let Some(asker) = asked_by {
            sqlx::query(
                "INSERT INTO project_history_askers (entry_id, asked_by_name) VALUES (?, ?)",
            )
            .bind(entry.last_insert_rowid())
            .bind(asker.name)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// История проекта, последние правки — первыми.
    pub async fn project_history(
        &self,
        project_id: i64,
    ) -> Result<Vec<ProjectHistoryEntry>, sqlx::Error> {
        sqlx::query_as(
            "SELECT h.*, a.asked_by_name FROM project_history h \
             LEFT JOIN project_history_askers a ON a.entry_id = h.id \
             WHERE h.project_id = ? ORDER BY h.id DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
    }

    /// Добавить проекту команду. Уже есть — false.
    pub async fn add_project_team(
        &self,
        project_id: i64,
        team_id: i64,
    ) -> Result<bool, sqlx::Error> {
        let result =
            sqlx::query("INSERT OR IGNORE INTO project_teams (project_id, team_id) VALUES (?, ?)")
                .bind(project_id)
                .bind(team_id)
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Убрать команду у проекта. Последнюю не убирает (false): проверка — в том
    /// же запросе, иначе две одновременные правки оставили бы проект без команд.
    pub async fn remove_project_team(
        &self,
        project_id: i64,
        team_id: i64,
    ) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            "DELETE FROM project_teams WHERE project_id = ?1 AND team_id = ?2 \
             AND (SELECT COUNT(*) FROM project_teams WHERE project_id = ?1) > 1",
        )
        .bind(project_id)
        .bind(team_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Член ли пользователь хотя бы одной команды проекта.
    pub async fn in_project_team(
        &self,
        project_id: i64,
        user_id: i64,
    ) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM project_teams p JOIN team_members m USING (team_id) \
             WHERE p.project_id = ? AND m.user_id = ?) AS m",
        )
        .bind(project_id)
        .bind(user_id)
        .fetch_one(&self.pool)
        .await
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
        let project: Option<Project> = sqlx::query_as(&format!("{SELECT_PROJECT} WHERE p.id = ?"))
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await?;
        let Some(mut project) = project else {
            return Ok(None);
        };
        project.team_ids = sqlx::query_scalar(
            "SELECT team_id FROM project_teams WHERE project_id = ? ORDER BY team_id",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(Some(project))
    }

    /// Получить все проекты; проект настроек — последним.
    pub async fn get_all_projects(&self) -> Result<Vec<Project>, sqlx::Error> {
        let mut projects: Vec<Project> = sqlx::query_as(&format!(
            "{SELECT_PROJECT} ORDER BY is_settings, created_at, id"
        ))
        .fetch_all(&self.pool)
        .await?;
        let links: Vec<(i64, i64)> =
            sqlx::query_as("SELECT project_id, team_id FROM project_teams ORDER BY team_id")
                .fetch_all(&self.pool)
                .await?;
        for project in &mut projects {
            project.team_ids = links
                .iter()
                .filter(|(id, _)| *id == project.id)
                .map(|(_, team)| *team)
                .collect();
        }
        Ok(projects)
    }

    /// Заморозить или разморозить проект. Удаления проектов нет — их
    /// замораживают.
    pub async fn set_project_frozen(
        &self,
        project_id: i64,
        frozen: bool,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE projects SET frozen = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(frozen)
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
