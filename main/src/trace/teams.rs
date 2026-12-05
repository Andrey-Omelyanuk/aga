use super::*;
use sqlx::Row;

impl TraceStore {
    // === Команды: пользователи с ролями, команда проекта ===

    /// Создать команду; создатель становится её админом.
    pub async fn create_team(&self, name: &str, creator_id: i64) -> Result<i64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("INSERT INTO teams (name) VALUES (?)")
            .bind(name)
            .execute(&mut *tx)
            .await?;
        let id = result.last_insert_rowid();
        sqlx::query("INSERT INTO team_members (team_id, user_id, role) VALUES (?, ?, ?)")
            .bind(id)
            .bind(creator_id)
            .bind(TeamRole::Admin.as_str())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Занято ли имя команды.
    pub async fn team_name_taken(&self, name: &str) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT EXISTS (SELECT 1 FROM teams WHERE name = ?) AS taken")
            .bind(name)
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get::<bool, _>("taken"))
    }

    /// Состав команды: сначала админы, дальше по порядку появления в aga.
    async fn team_members(&self, team_id: i64) -> Result<Vec<TeamMember>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT user_id, role FROM team_members WHERE team_id = ?
             ORDER BY role = 'admin' DESC, user_id",
        )
        .bind(team_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                Some(TeamMember {
                    user_id: r.get("user_id"),
                    role: TeamRole::parse(&r.get::<String, _>("role"))?,
                })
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

    /// Роль пользователя в команде; не член — None.
    pub async fn team_role(
        &self,
        team_id: i64,
        user_id: i64,
    ) -> Result<Option<TeamRole>, sqlx::Error> {
        let row = sqlx::query("SELECT role FROM team_members WHERE team_id = ? AND user_id = ?")
            .bind(team_id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.and_then(|r| TeamRole::parse(&r.get::<String, _>("role"))))
    }

    /// Добавить пользователя в команду с ролью.
    pub async fn add_team_member(
        &self,
        team_id: i64,
        user_id: i64,
        role: TeamRole,
    ) -> Result<(), TeamError> {
        if self.get_team(team_id).await?.is_none() {
            return Err(TeamError::NotFound);
        }
        let result = sqlx::query(
            "INSERT OR IGNORE INTO team_members (team_id, user_id, role) VALUES (?, ?, ?)",
        )
        .bind(team_id)
        .bind(user_id)
        .bind(role.as_str())
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Err(TeamError::AlreadyMember);
        }
        Ok(())
    }

    /// Сменить роль члена команды. Разжаловать последнего админа нельзя —
    /// команда без админа некому было бы править.
    pub async fn set_team_member_role(
        &self,
        team_id: i64,
        user_id: i64,
        role: TeamRole,
    ) -> Result<(), TeamError> {
        let mut tx = self.pool.begin().await?;
        let current = Self::role_in(&mut tx, team_id, user_id).await?;
        let Some(current) = current else {
            return Err(TeamError::NotFound);
        };
        if current == TeamRole::Admin
            && role != TeamRole::Admin
            && Self::admin_count(&mut tx, team_id).await? <= 1
        {
            return Err(TeamError::LastAdmin);
        }
        sqlx::query("UPDATE team_members SET role = ? WHERE team_id = ? AND user_id = ?")
            .bind(role.as_str())
            .bind(team_id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Убрать пользователя из команды. Последнего админа убрать нельзя.
    pub async fn remove_team_member(&self, team_id: i64, user_id: i64) -> Result<(), TeamError> {
        let mut tx = self.pool.begin().await?;
        let Some(current) = Self::role_in(&mut tx, team_id, user_id).await? else {
            return Err(TeamError::NotFound);
        };
        if current == TeamRole::Admin && Self::admin_count(&mut tx, team_id).await? <= 1 {
            return Err(TeamError::LastAdmin);
        }
        sqlx::query("DELETE FROM team_members WHERE team_id = ? AND user_id = ?")
            .bind(team_id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn role_in(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        team_id: i64,
        user_id: i64,
    ) -> Result<Option<TeamRole>, sqlx::Error> {
        let row = sqlx::query("SELECT role FROM team_members WHERE team_id = ? AND user_id = ?")
            .bind(team_id)
            .bind(user_id)
            .fetch_optional(&mut **tx)
            .await?;
        Ok(row.and_then(|r| TeamRole::parse(&r.get::<String, _>("role"))))
    }

    async fn admin_count(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        team_id: i64,
    ) -> Result<i64, sqlx::Error> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM team_members WHERE team_id = ? AND role = 'admin'",
        )
        .bind(team_id)
        .fetch_one(&mut **tx)
        .await?;
        Ok(row.get("n"))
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
