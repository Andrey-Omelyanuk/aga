//! # Команды вместо наборов
//!
//! Команда — пользователи без ролей (только членство); у проекта одна или
//! несколько команд (`project_teams`), команда ведёт много проектов. Бот
//! отвечает только членам своих команд (`access::agent_answers`). Создаёт команду только
//! глобальный админ — он становится её членом (`POST /teams`, участник — 403,
//! пустое имя — 400, занятое — 409); создаёт суперадмин по просьбе админа — членом
//! становится попросивший. Состав (`POST /teams/:id/members`, `DELETE
//! /teams/:id/members/:user_id`) тоже меняет только глобальный админ (403);
//! смены роли нет. Каждое добавление и удаление (и создатель при создании)
//! пишется в `team_history` — кто, когда, кого, имена снимком, а у правок
//! суперадмина ещё и кто попросил (`team_history_askers`, `Editor`); `GET
//! /teams/:id/history` видит любой участник; проекты команды в историю не
//! пишутся. Проект создаётся сразу с командой (`POST /projects` с `team_id`;
//! нет/неизвестная — 400), в которой состоит автор (глобальному админу — любая;
//! иначе 403). Остальные команды проекта добавляет и убирает только глобальный
//! админ (`POST /projects/:id/teams`, `DELETE /projects/:id/teams/:team_id`);
//! последнюю убрать нельзя (409).

use super::*;

/// Кто правит — для истории (имя — снимком: переименования учёток её не искажают).
#[derive(Debug, Clone, Copy)]
pub struct Actor<'a> {
    pub id: i64,
    pub name: &'a str,
}

/// Правка команды или проекта: кто её сделал и, если это суперадмин кластера, по
/// чьей просьбе.
#[derive(Debug, Clone, Copy)]
pub struct Editor<'a> {
    pub actor: Actor<'a>,
    pub asked_by: Option<Actor<'a>>,
}

impl<'a> From<Actor<'a>> for Editor<'a> {
    fn from(actor: Actor<'a>) -> Self {
        Self {
            actor,
            asked_by: None,
        }
    }
}

impl PlatformStore {
    // === Команды: члены без ролей, история состава ===

    /// Создать команду; создатель становится её членом (и первой записью
    /// истории — «добавил себя»). Создал суперадмин — в ней тот, кто попросил:
    /// суперадмин в командах не работает.
    pub async fn create_team(
        &self,
        name: &str,
        by: impl Into<Editor<'_>>,
    ) -> Result<i64, sqlx::Error> {
        let by = by.into();
        let member = by.asked_by.unwrap_or(by.actor);
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("INSERT INTO teams (name) VALUES (?)")
            .bind(name)
            .execute(&mut *tx)
            .await?;
        let id = result.last_insert_rowid();
        sqlx::query("INSERT INTO team_members (team_id, user_id) VALUES (?, ?)")
            .bind(id)
            .bind(member.id)
            .execute(&mut *tx)
            .await?;
        log(&mut tx, id, TeamAction::Added, member, by).await?;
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
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM teams WHERE name = ?) AS taken")
            .bind(name)
            .fetch_one(&self.pool)
            .await
    }

    /// Состав команды по порядку появления пользователей в aga.
    async fn team_members(&self, team_id: i64) -> Result<Vec<i64>, sqlx::Error> {
        sqlx::query_scalar("SELECT user_id FROM team_members WHERE team_id = ? ORDER BY user_id")
            .bind(team_id)
            .fetch_all(&self.pool)
            .await
    }

    pub async fn get_team(&self, team_id: i64) -> Result<Option<Team>, sqlx::Error> {
        let team: Option<Team> = sqlx::query_as("SELECT * FROM teams WHERE id = ?")
            .bind(team_id)
            .fetch_optional(&self.pool)
            .await?;
        let Some(mut team) = team else {
            return Ok(None);
        };
        team.members = self.team_members(team_id).await?;
        Ok(Some(team))
    }

    pub async fn list_teams(&self) -> Result<Vec<Team>, sqlx::Error> {
        let mut teams: Vec<Team> = sqlx::query_as("SELECT * FROM teams ORDER BY id")
            .fetch_all(&self.pool)
            .await?;
        for team in &mut teams {
            team.members = self.team_members(team.id).await?;
        }
        Ok(teams)
    }

    /// Член ли пользователь команды.
    pub async fn is_team_member(&self, team_id: i64, user_id: i64) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM team_members WHERE team_id = ? AND user_id = ?) AS m",
        )
        .bind(team_id)
        .bind(user_id)
        .fetch_one(&self.pool)
        .await
    }

    /// Есть ли у двух пользователей общая команда.
    pub async fn share_team(&self, a: i64, b: i64) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM team_members x JOIN team_members y USING (team_id) \
             WHERE x.user_id = ? AND y.user_id = ?) AS m",
        )
        .bind(a)
        .bind(b)
        .fetch_one(&self.pool)
        .await
    }

    /// Добавить пользователя `user_name` в команду; движение — в историю.
    pub async fn add_team_member(
        &self,
        team_id: i64,
        user_id: i64,
        user_name: &str,
        by: impl Into<Editor<'_>>,
    ) -> Result<(), TeamError> {
        let member = Actor {
            id: user_id,
            name: user_name,
        };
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
        log(&mut tx, team_id, TeamAction::Added, member, by.into()).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Убрать пользователя `user_name` из команды; движение — в историю.
    pub async fn remove_team_member(
        &self,
        team_id: i64,
        user_id: i64,
        user_name: &str,
        by: impl Into<Editor<'_>>,
    ) -> Result<(), TeamError> {
        let member = Actor {
            id: user_id,
            name: user_name,
        };
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("DELETE FROM team_members WHERE team_id = ? AND user_id = ?")
            .bind(team_id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        if result.rows_affected() == 0 {
            return Err(TeamError::NotFound);
        }
        log(&mut tx, team_id, TeamAction::Removed, member, by.into()).await?;
        tx.commit().await?;
        Ok(())
    }

    /// История состава команды по порядку: кто, когда и кого добавил или убрал.
    pub async fn team_history(&self, team_id: i64) -> Result<Vec<TeamHistoryEntry>, sqlx::Error> {
        sqlx::query_as(
            "SELECT h.*, a.asked_by_name FROM team_history h \
             LEFT JOIN team_history_askers a ON a.entry_id = h.id \
             WHERE h.team_id = ? ORDER BY h.id",
        )
        .bind(team_id)
        .fetch_all(&self.pool)
        .await
    }

    /// Проекты, которые ведёт команда.
    pub async fn team_projects(&self, team_id: i64) -> Result<Vec<Project>, sqlx::Error> {
        Ok(self
            .get_all_projects()
            .await?
            .into_iter()
            .filter(|p| p.team_ids.contains(&team_id))
            .collect())
    }
}

async fn log(
    tx: &mut sqlx::SqliteConnection,
    team_id: i64,
    action: TeamAction,
    member: Actor<'_>,
    by: Editor<'_>,
) -> Result<(), sqlx::Error> {
    let entry = sqlx::query(
        "INSERT INTO team_history (team_id, action, user_id, user_name, actor_id, actor_name)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(team_id)
    .bind(action)
    .bind(member.id)
    .bind(member.name)
    .bind(by.actor.id)
    .bind(by.actor.name)
    .execute(&mut *tx)
    .await?;
    if let Some(asker) = by.asked_by {
        sqlx::query("INSERT INTO team_history_askers (entry_id, asked_by_name) VALUES (?, ?)")
            .bind(entry.last_insert_rowid())
            .bind(asker.name)
            .execute(tx)
            .await?;
    }
    Ok(())
}
