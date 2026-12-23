//! Станции: держателя и гостей нет. Агент-админ работает на любой станции от
//! root и выдаёт обычным агентам доступ к папкам в любом месте станции; папка
//! открывает и все дочерние. Станция не привязана к проекту или чату.

use super::rows::*;
use super::*;
use chrono::Utc;

const WORKSTATION_SELECT: &str =
    "SELECT w.id, w.name, w.state, w.secret, w.description, w.created_at FROM workstations w";

impl ChatStore {
    /// Создать запись о станции: пустой, без описания.
    pub async fn create_workstation(
        &self,
        name: &str,
        secret: Option<&str>,
    ) -> Result<Workstation, sqlx::Error> {
        let result =
            sqlx::query("INSERT INTO workstations (name, state, secret) VALUES (?, 'creating', ?)")
                .bind(name)
                .bind(secret)
                .execute(&self.pool)
                .await?;
        let id = result.last_insert_rowid();
        self.get_workstation(id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    pub async fn get_workstation(&self, id: i64) -> Result<Option<Workstation>, sqlx::Error> {
        let row = sqlx::query(&format!("{WORKSTATION_SELECT} WHERE w.id = ?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.as_ref().map(workstation_from_row))
    }

    /// Все станции.
    pub async fn list_workstations(&self) -> Result<Vec<Workstation>, sqlx::Error> {
        let rows = sqlx::query(&format!("{WORKSTATION_SELECT} ORDER BY w.id"))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(workstation_from_row).collect())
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
        let rows = sqlx::query("SELECT id FROM workstations WHERE name = ?")
            .bind(handle)
            .fetch_all(&self.pool)
            .await?;
        match rows.as_slice() {
            [one] => self.get_workstation(one.get("id")).await,
            _ => Ok(None),
        }
    }

    /// Удалить станцию из списка (вместе с папками и окружением).
    #[allow(dead_code)]
    pub async fn delete_workstation(&self, id: i64) -> Result<bool, sqlx::Error> {
        sqlx::query("DELETE FROM workstation_folders WHERE workstation_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM workstation_env WHERE workstation_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        let result = sqlx::query("DELETE FROM workstations WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn set_workstation_state(&self, id: i64, state: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE workstations SET state = ? WHERE id = ?")
            .bind(state)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Отметить упавшую станцию недоступной (`down`).
    #[allow(dead_code)]
    pub async fn mark_workstation_down(&self, id: i64) -> Result<(), sqlx::Error> {
        self.set_workstation_state(id, "down").await
    }

    /// Описание станции: что на ней стоит и для чего она годится.
    pub async fn describe_workstation(
        &self,
        id: i64,
        description: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE workstations SET description = ? WHERE id = ?")
            .bind(description.trim())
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
        let exists = sqlx::query(
            "SELECT 1 FROM workstation_folders WHERE workstation_id = ? AND user_id = ? AND folder = ?",
        )
        .bind(ws.id)
        .bind(user_id)
        .bind(&folder)
        .fetch_optional(&self.pool)
        .await?
        .is_some();
        if !exists {
            sqlx::query(
                "INSERT INTO workstation_folders (workstation_id, user_id, folder) VALUES (?, ?, ?)",
            )
            .bind(ws.id)
            .bind(user_id)
            .bind(&folder)
            .execute(&self.pool)
            .await?;
        }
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
        let rows = sqlx::query(
            "SELECT folder FROM workstation_folders WHERE workstation_id = ? AND user_id = ? ORDER BY folder",
        )
        .bind(id)
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(|r| r.get("folder")).collect())
    }

    /// Все выдачи папок станции: (пользователь, папка).
    #[allow(dead_code)]
    pub async fn all_station_folders(&self, id: i64) -> Result<Vec<(i64, String)>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT user_id, folder FROM workstation_folders WHERE workstation_id = ? ORDER BY user_id, folder",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| (r.get("user_id"), r.get("folder")))
            .collect())
    }

    /// Доступ пользователя к станции: станция готова и ему выдана хоть одна
    /// папка. Административный доступ агента-админа — вне этой модели.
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
        Ok(StationAccess::Folders(folders))
    }

    /// Записать переменную или секрет проекта в окружение станции (передан
    /// агентом-админом). Имя и значение хранятся в БД; на станцию их пишет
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
        let replaced = sqlx::query(
            "SELECT project_id FROM workstation_env WHERE workstation_id = ? AND name = ? \
             AND project_id <> ? AND value <> ?",
        )
        .bind(id)
        .bind(name)
        .bind(project_id)
        .bind(value)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| r.get("project_id"));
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
        .bind(is_secret as i64)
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

    /// Переменные всех станций с проектом, от которого они переданы.
    pub async fn stations_env(&self) -> Result<Vec<StationVar>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT workstation_id, project_id, name, value FROM workstation_env \
             ORDER BY workstation_id, name",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| StationVar {
                workstation_id: r.get("workstation_id"),
                project_id: r.get("project_id"),
                name: r.get("name"),
                value: r.get("value"),
            })
            .collect())
    }

    /// Окружение станции: (имя, значение) по порядку имён.
    pub async fn station_env(&self, id: i64) -> Result<Vec<(String, String)>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT name, value FROM workstation_env WHERE workstation_id = ? ORDER BY name",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| (r.get("name"), r.get("value")))
            .collect())
    }

    /// Значения секретов станции — чтобы закрыть их в выводе команд.
    pub async fn station_secret_values(&self, id: i64) -> Result<Vec<String>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT value FROM workstation_env WHERE workstation_id = ? AND is_secret = 1 ORDER BY name",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(|r| r.get("value")).collect())
    }

    /// Выдать доступ к ресурсам ядра команде агента пользователя `user_id`,
    /// работающего в чате `chat_id` (по нему — проект и чат файлов):
    /// случайный токен, действительный до отзыва и не дольше `ttl`.
    pub async fn issue_station_token(
        &self,
        user_id: i64,
        chat_id: Option<i64>,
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

    /// Чей доступ: пользователь действующего токена, иначе None.
    pub async fn station_token_user(&self, token: &str) -> Result<Option<i64>, sqlx::Error> {
        Ok(self.station_token(token).await?.map(|(user, _)| user))
    }

    /// Доступ команды: пользователь и чат, где работает агент.
    pub async fn station_token(
        &self,
        token: &str,
    ) -> Result<Option<(i64, Option<i64>)>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT user_id, chat_id FROM station_tokens WHERE token = ? AND expires_at > ?",
        )
        .bind(token)
        .bind(Utc::now())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| (r.get("user_id"), r.get("chat_id"))))
    }

    /// Отозвать все доступы (старт рантайма: команды прошлого процесса не
    /// продолжатся).
    pub async fn revoke_all_station_tokens(&self) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM station_tokens")
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
