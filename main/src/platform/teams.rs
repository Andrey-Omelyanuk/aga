//! # Команды вместо наборов
//!
//! Команда — пользователи без ролей (только членство); у проекта одна команда
//! (`projects.team_id`), команда ведёт много проектов. Создаёт команду только
//! глобальный админ — он становится её членом (`POST /teams`, участник — 403,
//! пустое имя — 400, занятое — 409). Состав (`POST /teams/:id/members`, `DELETE
//! /teams/:id/members/:user_id`) тоже меняет только глобальный админ (403);
//! смены роли нет. Каждое добавление и удаление (и создатель при создании)
//! пишется в `team_history` — кто, когда, кого, имена снимком; `GET
//! /teams/:id/history` видит любой участник; проекты команды в историю не
//! пишутся. Проект создаётся сразу с командой (`POST /projects` с `team_id`;
//! нет/неизвестная — 400), в которой состоит автор (глобальному админу — любая;
//! иначе 403). Команду проекта меняет только глобальный админ (`POST
//! /projects/:id/team`). Старые БД: `projects.team_id` добавляется пустым
//! (`migrate_projects_team_column`), колонка `team_members.role` удаляется
//! (`migrate_drop_team_roles`), таблицы наборов и прежние агенты удаляются
//! (`migrate_drop_agent_sets`) — данные тестовые, не переносим.

use super::*;
use sqlx::Row;

/// Кто правит состав команды (имя — снимок для истории).
pub struct Actor<'a> {
    pub id: i64,
    pub name: &'a str,
}

impl PlatformStore {
    // === Команды: члены без ролей, история состава, команда проекта ===

    /// Создать команду; создатель становится её членом (и первой записью
    /// истории — «добавил себя»).
    pub async fn create_team(&self, name: &str, creator: Actor<'_>) -> Result<i64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("INSERT INTO teams (name) VALUES (?)")
            .bind(name)
            .execute(&mut *tx)
            .await?;
        let id = result.last_insert_rowid();
        sqlx::query("INSERT INTO team_members (team_id, user_id) VALUES (?, ?)")
            .bind(id)
            .bind(creator.id)
            .execute(&mut *tx)
            .await?;
        Self::log_team(
            &mut tx,
            id,
            TeamAction::Added,
            creator.id,
            creator.name,
            &creator,
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Переименовать команду (только админ — проверяется в хендлере).
    pub async fn rename_team(&self, team_id: i64, name: &str) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("UPDATE teams SET name = ? WHERE id = ?")
            .bind(name)
            .bind(team_id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Занято ли имя команды.
    pub async fn team_name_taken(&self, name: &str) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT EXISTS (SELECT 1 FROM teams WHERE name = ?) AS taken")
            .bind(name)
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get::<bool, _>("taken"))
    }

    /// Состав команды по порядку появления пользователей в aga.
    async fn team_members(&self, team_id: i64) -> Result<Vec<TeamMember>, sqlx::Error> {
        let rows =
            sqlx::query("SELECT user_id FROM team_members WHERE team_id = ? ORDER BY user_id")
                .bind(team_id)
                .fetch_all(&self.pool)
                .await?;
        Ok(rows
            .iter()
            .map(|r| TeamMember {
                user_id: r.get("user_id"),
            })
            .collect())
    }

    pub async fn get_team(&self, team_id: i64) -> Result<Option<Team>, sqlx::Error> {
        let row = sqlx::query("SELECT id, name FROM teams WHERE id = ?")
            .bind(team_id)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(Team {
            id: row.get("id"),
            name: row.get("name"),
            members: self.team_members(team_id).await?,
        }))
    }

    pub async fn list_teams(&self) -> Result<Vec<Team>, sqlx::Error> {
        let rows = sqlx::query("SELECT id FROM teams ORDER BY id")
            .fetch_all(&self.pool)
            .await?;
        let mut teams = Vec::new();
        for r in rows {
            if let Some(team) = self.get_team(r.get("id")).await? {
                teams.push(team);
            }
        }
        Ok(teams)
    }

    /// Член ли пользователь команды.
    pub async fn is_team_member(&self, team_id: i64, user_id: i64) -> Result<bool, sqlx::Error> {
        let row = sqlx::query(
            "SELECT EXISTS (SELECT 1 FROM team_members WHERE team_id = ? AND user_id = ?) AS m",
        )
        .bind(team_id)
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.get::<bool, _>("m"))
    }

    /// Добавить пользователя `user_name` в команду; движение — в историю.
    pub async fn add_team_member(
        &self,
        team_id: i64,
        user_id: i64,
        user_name: &str,
        actor: Actor<'_>,
    ) -> Result<(), TeamError> {
        if self.get_team(team_id).await?.is_none() {
            return Err(TeamError::NotFound);
        }
        let mut tx = self.pool.begin().await?;
        let result =
            sqlx::query("INSERT OR IGNORE INTO team_members (team_id, user_id) VALUES (?, ?)")
                .bind(team_id)
                .bind(user_id)
                .execute(&mut *tx)
                .await?;
        if result.rows_affected() == 0 {
            return Err(TeamError::AlreadyMember);
        }
        Self::log_team(
            &mut tx,
            team_id,
            TeamAction::Added,
            user_id,
            user_name,
            &actor,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Убрать пользователя `user_name` из команды; движение — в историю.
    pub async fn remove_team_member(
        &self,
        team_id: i64,
        user_id: i64,
        user_name: &str,
        actor: Actor<'_>,
    ) -> Result<(), TeamError> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("DELETE FROM team_members WHERE team_id = ? AND user_id = ?")
            .bind(team_id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        if result.rows_affected() == 0 {
            return Err(TeamError::NotFound);
        }
        Self::log_team(
            &mut tx,
            team_id,
            TeamAction::Removed,
            user_id,
            user_name,
            &actor,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn log_team(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        team_id: i64,
        action: TeamAction,
        user_id: i64,
        user_name: &str,
        actor: &Actor<'_>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO team_history (team_id, action, user_id, user_name, actor_id, actor_name)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(team_id)
        .bind(action.as_str())
        .bind(user_id)
        .bind(user_name)
        .bind(actor.id)
        .bind(actor.name)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// История состава команды по порядку: кто, когда и кого добавил или убрал.
    pub async fn team_history(&self, team_id: i64) -> Result<Vec<TeamHistoryEntry>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, action, user_id, user_name, actor_id, actor_name, created_at
             FROM team_history WHERE team_id = ? ORDER BY id",
        )
        .bind(team_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                Some(TeamHistoryEntry {
                    id: r.get("id"),
                    action: TeamAction::parse(&r.get::<String, _>("action"))?,
                    user_id: r.get("user_id"),
                    user_name: r.get("user_name"),
                    actor_id: r.get("actor_id"),
                    actor_name: r.get("actor_name"),
                    created_at: r.get("created_at"),
                })
            })
            .collect())
    }

    /// Проекты, которые ведёт команда.
    pub async fn team_projects(&self, team_id: i64) -> Result<Vec<Project>, sqlx::Error> {
        Ok(self
            .get_all_projects()
            .await?
            .into_iter()
            .filter(|p| p.team_id == Some(team_id))
            .collect())
    }
}
