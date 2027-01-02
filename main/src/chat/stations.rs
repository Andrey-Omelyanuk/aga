//! Станции: держателя и гостей нет. Станция выделена команде (`station_teams`,
//! не больше одной): её члены работают в папках, доступ к которым выдал бот-админ, —
//! в любом месте станции, вместе с дочерними; сам он заходит от root. К проекту или
//! чату станция не привязана.

use super::*;
use chrono::Utc;

const SELECT_STATION: &str = "SELECT w.*, t.team_id, \
     COALESCE(p.pod, 'ws-' || w.id) AS pod FROM workstations w \
     LEFT JOIN station_teams t ON t.workstation_id = w.id \
     LEFT JOIN station_pods p ON p.workstation_id = w.id";

impl ChatStore {
    /// Записать станцию, не дожидаясь пода (тесты). Без имени (`name` пустое)
    /// её зовут по номеру — `ws-<id>`.
    #[cfg(test)]
    pub async fn create_workstation(&self, name: &str) -> Result<Workstation, sqlx::Error> {
        let result = sqlx::query("INSERT INTO workstations (name, state) VALUES (?, 'creating')")
            .bind(name)
            .execute(&self.pool)
            .await?;
        let id = result.last_insert_rowid();
        sqlx::query("UPDATE workstations SET name = 'ws-' || id WHERE id = ? AND name = ''")
            .bind(id)
            .execute(&self.pool)
            .await?;
        self.get_workstation(id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    pub async fn get_workstation(&self, id: i64) -> Result<Option<Workstation>, sqlx::Error> {
        sqlx::query_as(&format!("{SELECT_STATION} WHERE w.id = ?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Все станции.
    pub async fn list_workstations(&self) -> Result<Vec<Workstation>, sqlx::Error> {
        sqlx::query_as(&format!("{SELECT_STATION} ORDER BY w.id"))
            .fetch_all(&self.pool)
            .await
    }

    /// Найти станцию по тому, как её называет агент: `ws-<id>` (имя пода),
    /// номер или уникальное имя записи.
    pub async fn find_workstation(&self, handle: &str) -> Result<Option<Workstation>, sqlx::Error> {
        let handle = handle.trim();
        let by_id = handle
            .strip_prefix("ws-")
            .unwrap_or(handle)
            .parse::<i64>()
            .ok();
        if let Some(id) = by_id {
            if let Some(ws) = self.get_workstation(id).await? {
                return Ok(Some(ws));
            }
        }
        let same_name: Vec<Workstation> =
            sqlx::query_as(&format!("{SELECT_STATION} WHERE w.name = ?"))
                .bind(handle)
                .fetch_all(&self.pool)
                .await?;
        Ok(match same_name.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        })
    }

    /// Выделить станцию команде; прежняя команда её теряет. Доступы и окружение
    /// прежней команды снимает вызывающий: они и на самой станции, а не только в БД.
    pub async fn set_station_team(&self, id: i64, team_id: i64) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO station_teams (workstation_id, team_id) VALUES (?, ?) \
             ON CONFLICT(workstation_id) DO UPDATE SET team_id = excluded.team_id",
        )
        .bind(id)
        .bind(team_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Выделить команде ничью станцию; false — у неё уже есть команда.
    pub async fn take_free_station(&self, id: i64, team_id: i64) -> Result<bool, sqlx::Error> {
        let taken = sqlx::query(
            "INSERT OR IGNORE INTO station_teams (workstation_id, team_id) VALUES (?, ?)",
        )
        .bind(id)
        .bind(team_id)
        .execute(&self.pool)
        .await?;
        Ok(taken.rows_affected() == 1)
    }

    /// Записать станцию, под которой найден в кластере (`station_list.rs`): новую —
    /// ничьей. У записанной раньше команда, описание и папки остаются.
    pub async fn adopt_station(&self, id: i64, pod: &str) -> Result<(), sqlx::Error> {
        let known = self.get_workstation(id).await?;
        if known.is_some_and(|ws| ws.state == "ready" && ws.pod == pod) {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO workstations (id, name, state) VALUES (?, 'ws-' || ?, 'ready') \
             ON CONFLICT(id) DO UPDATE SET state = excluded.state",
        )
        .bind(id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT OR REPLACE INTO station_pods (workstation_id, pod) VALUES (?, ?)")
            .bind(id)
            .bind(pod)
            .execute(&mut *tx)
            .await?;
        tx.commit().await
    }

    /// Забыть станцию: её команда, папки, окружение и под уходят вместе с ней.
    pub async fn delete_workstation(&self, id: i64) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM workstations WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    #[cfg(test)]
    pub async fn set_workstation_state(&self, id: i64, state: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE workstations SET state = ? WHERE id = ?")
            .bind(state)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Описание станции: что на ней стоит и для чего она годится. Длиннее
    /// `MAX_STATION_DESCRIPTION` — отказ, прежнее остаётся.
    pub async fn describe_workstation(
        &self,
        id: i64,
        description: &str,
    ) -> Result<(), StationError> {
        let description = description.trim();
        let length = description.chars().count();
        if length > MAX_STATION_DESCRIPTION {
            return Err(StationError::LongDescription(length));
        }
        sqlx::query("UPDATE workstations SET description = ? WHERE id = ?")
            .bind(description)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Выдать доступ агенту пользователя `user_id` к папке станции (рекурсивно
    /// на все дочерние папки). Папка нормализуется; путь — из любого места
    /// станции.
    pub async fn grant_folder(
        &self,
        id: i64,
        user_id: i64,
        folder: &str,
    ) -> Result<String, StationError> {
        let ws = self
            .get_workstation(id)
            .await?
            .ok_or(StationError::NotFound)?;
        let folder = crate::scope::station_folder(folder).map_err(StationError::BadFolder)?;
        sqlx::query(
            "INSERT OR IGNORE INTO workstation_folders (workstation_id, user_id, folder) \
             VALUES (?, ?, ?)",
        )
        .bind(ws.id)
        .bind(user_id)
        .bind(&folder)
        .execute(&self.pool)
        .await?;
        Ok(folder)
    }

    /// Отозвать доступ к папке; true — доступ был.
    pub async fn revoke_folder(
        &self,
        id: i64,
        user_id: i64,
        folder: &str,
    ) -> Result<bool, StationError> {
        self.get_workstation(id)
            .await?
            .ok_or(StationError::NotFound)?;
        let folder = crate::scope::station_folder(folder).map_err(StationError::BadFolder)?;
        let removed =
            sqlx::query("DELETE FROM workstation_folders WHERE workstation_id = ? AND user_id = ? AND folder = ?")
                .bind(id)
                .bind(user_id)
                .bind(&folder)
                .execute(&self.pool)
                .await?
                .rows_affected();
        Ok(removed > 0)
    }

    /// Папки станции, выданные пользователю.
    pub async fn station_folders(&self, id: i64, user_id: i64) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT folder FROM workstation_folders WHERE workstation_id = ? AND user_id = ? ORDER BY folder",
        )
        .bind(id)
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
    }

    /// Все выданные папки станции: (пользователь, папка).
    pub async fn granted_folders(&self, id: i64) -> Result<Vec<(i64, String)>, sqlx::Error> {
        sqlx::query_as(
            "SELECT user_id, folder FROM workstation_folders WHERE workstation_id = ? \
             ORDER BY user_id, folder",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
    }

    /// Доступ пользователя к станции: станция готова и ему выдана хоть одна
    /// папка. Административный доступ бота-админа — вне этой модели.
    pub async fn station_access(
        &self,
        id: i64,
        user_id: i64,
    ) -> Result<StationAccess, StationError> {
        let ws = self
            .get_workstation(id)
            .await?
            .ok_or(StationError::NotFound)?;
        if ws.state != "ready" {
            return Err(StationError::NotReady(ws.state));
        }
        let folders = self.station_folders(id, user_id).await?;
        if folders.is_empty() {
            return Err(StationError::NotYours);
        }
        Ok(StationAccess::Folders { user_id, folders })
    }

    /// Записать переменную или секрет проекта в окружение станции (передан
    /// ботом-админом). Имя и значение хранятся в БД; на станцию их пишет
    /// рантайм. Окружение у станции одно на все проекты: под тем же именем
    /// действует последнее переданное значение. Возвращает проект, чьё другое
    /// значение при этом затёрто.
    pub async fn set_station_env(
        &self,
        id: i64,
        project_id: i64,
        name: &str,
        value: &str,
        is_secret: bool,
        updated_by: i64,
    ) -> Result<Option<i64>, sqlx::Error> {
        let replaced = sqlx::query_scalar(
            "SELECT project_id FROM workstation_env WHERE workstation_id = ? AND name = ? \
             AND project_id <> ? AND value <> ?",
        )
        .bind(id)
        .bind(name)
        .bind(project_id)
        .bind(value)
        .fetch_optional(&self.pool)
        .await?;
        sqlx::query(
            "INSERT INTO workstation_env \
             (workstation_id, project_id, name, value, is_secret, updated_by) \
             VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(workstation_id, name) DO UPDATE SET \
             project_id = excluded.project_id, value = excluded.value, \
             is_secret = excluded.is_secret, updated_by = excluded.updated_by, \
             updated_at = CURRENT_TIMESTAMP",
        )
        .bind(id)
        .bind(project_id)
        .bind(name)
        .bind(value)
        .bind(is_secret)
        .bind(updated_by)
        .execute(&self.pool)
        .await?;
        Ok(replaced)
    }

    /// Убрать переменную из окружения станции (в проекте её больше нет).
    pub async fn remove_station_env(&self, id: i64, name: &str) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM workstation_env WHERE workstation_id = ? AND name = ?")
            .bind(id)
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Забыть всё окружение станции: она переходит другой команде.
    pub async fn clear_station_env(&self, id: i64) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM workstation_env WHERE workstation_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Переменные всех станций с проектом, от которого они переданы.
    pub async fn stations_env(&self) -> Result<Vec<StationVar>, sqlx::Error> {
        sqlx::query_as("SELECT * FROM workstation_env ORDER BY workstation_id, name")
            .fetch_all(&self.pool)
            .await
    }

    /// Окружение станции: (имя, значение) по порядку имён.
    pub async fn station_env(&self, id: i64) -> Result<Vec<(String, String)>, sqlx::Error> {
        sqlx::query_as(
            "SELECT name, value FROM workstation_env WHERE workstation_id = ? ORDER BY name",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
    }

    /// Значения секретов станции — чтобы закрыть их в выводе команд.
    pub async fn station_secret_values(&self, id: i64) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT value FROM workstation_env WHERE workstation_id = ? AND is_secret = 1 ORDER BY name",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
    }

    /// Выдать доступ к ресурсам ядра команде агента пользователя `user_id`,
    /// работающего в чате `chat_id` (по нему — проект и чат файлов):
    /// случайный токен, действительный до отзыва и не дольше `ttl`.
    pub async fn issue_station_token(
        &self,
        user_id: i64,
        chat_id: i64,
        ttl: std::time::Duration,
    ) -> Result<String, sqlx::Error> {
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let expires = Utc::now() + chrono::Duration::seconds(ttl.as_secs() as i64);
        sqlx::query(
            "INSERT INTO station_tokens (token, user_id, chat_id, expires_at) VALUES (?, ?, ?, ?)",
        )
        .bind(&token)
        .bind(user_id)
        .bind(chat_id)
        .bind(expires)
        .execute(&self.pool)
        .await?;
        Ok(token)
    }

    /// Отозвать доступ команды (она кончилась).
    pub async fn revoke_station_token(&self, token: &str) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM station_tokens WHERE token = ?")
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Доступ команды: пользователь и чат, где работает агент.
    pub async fn station_token(&self, token: &str) -> Result<Option<(i64, i64)>, sqlx::Error> {
        sqlx::query_as(
            "SELECT user_id, chat_id FROM station_tokens WHERE token = ? AND expires_at > ?",
        )
        .bind(token)
        .bind(Utc::now())
        .fetch_optional(&self.pool)
        .await
    }

    /// Отозвать доступы команд прошлого процесса (старт рантайма: они не
    /// продолжатся).
    pub async fn revoke_station_tokens(&self) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM station_tokens")
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
