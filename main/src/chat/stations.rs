//! Станции: поднимает человек (админ через API), занимают агенты. У станции
//! один держатель — пользователь, которого обслуживает занявший агент; он
//! пускает гостей, каждому — свою папку. Отпускание и передача ничего на
//! станции не стирают: файлы и описание остаются следующему.

use super::rows::*;
use super::*;

const WORKSTATION_SELECT: &str = "SELECT w.id, w.name, w.state, w.secret, w.description, \
     w.holder_id, u.name AS holder_name, u.kind AS holder_kind, w.created_at \
     FROM workstations w LEFT JOIN chat_users u ON u.id = w.holder_id";

impl ChatStore {
    /// Создать запись о станции: свободной, пустой, без описания.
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
        match row {
            Some(r) => Ok(Some(self.with_guests(workstation_from_row(&r)).await?)),
            None => Ok(None),
        }
    }

    /// Все станции — с держателем, гостями и описанием.
    pub async fn list_workstations(&self) -> Result<Vec<Workstation>, sqlx::Error> {
        let rows = sqlx::query(&format!("{WORKSTATION_SELECT} ORDER BY w.id"))
            .fetch_all(&self.pool)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            out.push(self.with_guests(workstation_from_row(r)).await?);
        }
        Ok(out)
    }

    /// Станции, которые держит пользователь (по номеру).
    pub async fn held_workstations(&self, user_id: i64) -> Result<Vec<Workstation>, sqlx::Error> {
        let rows = sqlx::query(&format!(
            "{WORKSTATION_SELECT} WHERE w.holder_id = ? ORDER BY w.id"
        ))
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            out.push(self.with_guests(workstation_from_row(r)).await?);
        }
        Ok(out)
    }

    async fn with_guests(&self, mut ws: Workstation) -> Result<Workstation, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT g.user_id, u.name, u.kind, g.folder FROM workstation_guests g \
             JOIN chat_users u ON u.id = g.user_id WHERE g.workstation_id = ? ORDER BY g.folder",
        )
        .bind(ws.id)
        .fetch_all(&self.pool)
        .await?;
        ws.guests = rows
            .iter()
            .map(|r| StationGuest {
                user_id: r.get("user_id"),
                name: r.get("name"),
                kind: r.get("kind"),
                folder: r.get("folder"),
            })
            .collect();
        Ok(ws)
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

    /// Удалить станцию из списка (вместе с гостями).
    pub async fn delete_workstation(&self, id: i64) -> Result<bool, sqlx::Error> {
        sqlx::query("DELETE FROM workstation_guests WHERE workstation_id = ?")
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

    /// Отметить упавшую станцию недоступной (`down`): занять её нельзя.
    pub async fn mark_workstation_down(&self, id: i64) -> Result<(), sqlx::Error> {
        self.set_workstation_state(id, "down").await
    }

    /// Станция или отказ «не найдена».
    async fn station(&self, id: i64) -> Result<Workstation, StationError> {
        self.get_workstation(id)
            .await?
            .ok_or(StationError::NotFound)
    }

    /// Станция, где `user_id` — держатель, иначе отказ.
    async fn held_station(&self, id: i64, user_id: i64) -> Result<Workstation, StationError> {
        let ws = self.station(id).await?;
        if ws.holder_id != Some(user_id) {
            return Err(StationError::NotHolder);
        }
        Ok(ws)
    }

    /// Занять свободную готовую станцию. Условие проверяется одним UPDATE —
    /// двое одновременно одну станцию не займут.
    pub async fn take_workstation(&self, id: i64, user_id: i64) -> Result<(), StationError> {
        let taken = sqlx::query(
            "UPDATE workstations SET holder_id = ? \
             WHERE id = ? AND holder_id IS NULL AND state = 'ready'",
        )
        .bind(user_id)
        .bind(id)
        .execute(&self.pool)
        .await?
        .rows_affected()
            > 0;
        if taken {
            return Ok(());
        }
        let ws = self.station(id).await?;
        match (ws.holder_id, ws.holder_name) {
            (Some(_), Some(holder)) => Err(StationError::Busy { holder }),
            (Some(holder), None) => Err(StationError::Busy {
                holder: format!("#{holder}"),
            }),
            (None, _) => Err(StationError::NotReady(ws.state)),
        }
    }

    /// Снять держателя и гостей: станция свободна, файлы и описание на месте.
    async fn free(&self, id: i64) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM workstation_guests WHERE workstation_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE workstations SET holder_id = NULL WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await
    }

    /// Отпустить свою станцию: она свободна для любого, гостей на ней нет,
    /// файлы и описание остаются.
    pub async fn release_workstation(&self, id: i64, user_id: i64) -> Result<(), StationError> {
        self.held_station(id, user_id).await?;
        Ok(self.free(id).await?)
    }

    /// Освободить станцию по воле админа (агент застрял и не отпускает) —
    /// так же, как отпускание держателем.
    pub async fn free_workstation(&self, id: i64) -> Result<Workstation, StationError> {
        self.station(id).await?;
        self.free(id).await?;
        self.station(id).await
    }

    /// Передать свою станцию другому участнику: держатель меняется сразу, без
    /// момента «свободна» — между ними станцию никто не займёт. Гости остаются
    /// (дело продолжается); новый держатель, если был гостем, гостем быть
    /// перестаёт.
    pub async fn hand_over_workstation(
        &self,
        id: i64,
        from_user: i64,
        to_user: i64,
    ) -> Result<(), StationError> {
        if from_user == to_user {
            return Err(StationError::SelfTarget);
        }
        self.held_station(id, from_user).await?;
        let mut tx = self.pool.begin().await?;
        let moved =
            sqlx::query("UPDATE workstations SET holder_id = ? WHERE id = ? AND holder_id = ?")
                .bind(to_user)
                .bind(id)
                .bind(from_user)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        if moved == 0 {
            return Err(StationError::NotHolder); // гонка: станцию уже отдали
        }
        sqlx::query("DELETE FROM workstation_guests WHERE workstation_id = ? AND user_id = ?")
            .bind(id)
            .bind(to_user)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Описание своей станции: что на ней стоит и для чего она годится.
    pub async fn describe_workstation(
        &self,
        id: i64,
        user_id: i64,
        description: &str,
    ) -> Result<(), StationError> {
        self.held_station(id, user_id).await?;
        sqlx::query("UPDATE workstations SET description = ? WHERE id = ?")
            .bind(description.trim())
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Пустить участника на свою станцию в папку (абсолютный путь внутри
    /// `/work` или относительный от неё). Папка не должна пересекаться с
    /// папками других гостей; повторное приглашение того же гостя меняет его
    /// папку. Возвращает папку в нормальном виде.
    pub async fn invite_guest(
        &self,
        id: i64,
        holder: i64,
        guest: i64,
        folder: &str,
    ) -> Result<String, StationError> {
        if holder == guest {
            return Err(StationError::SelfTarget);
        }
        let ws = self.held_station(id, holder).await?;
        let folder = crate::scope::guest_folder(folder).map_err(StationError::BadFolder)?;
        if let Some(other) = ws
            .guests
            .iter()
            .find(|g| g.user_id != guest && crate::scope::folders_overlap(&g.folder, &folder))
        {
            return Err(StationError::FolderTaken {
                guest: other.name.clone(),
                folder: other.folder.clone(),
            });
        }
        sqlx::query(
            "INSERT INTO workstation_guests (workstation_id, user_id, folder) VALUES (?, ?, ?) \
             ON CONFLICT(workstation_id, user_id) DO UPDATE SET folder = excluded.folder",
        )
        .bind(id)
        .bind(guest)
        .bind(&folder)
        .execute(&self.pool)
        .await?;
        Ok(folder)
    }

    /// Убрать гостя со своей станции.
    pub async fn remove_guest(&self, id: i64, holder: i64, guest: i64) -> Result<(), StationError> {
        self.held_station(id, holder).await?;
        self.drop_guest(id, guest).await
    }

    /// Гость уходит со станции сам.
    pub async fn leave_workstation(&self, id: i64, guest: i64) -> Result<(), StationError> {
        self.station(id).await?;
        self.drop_guest(id, guest).await
    }

    async fn drop_guest(&self, id: i64, guest: i64) -> Result<(), StationError> {
        let removed =
            sqlx::query("DELETE FROM workstation_guests WHERE workstation_id = ? AND user_id = ?")
                .bind(id)
                .bind(guest)
                .execute(&self.pool)
                .await?
                .rows_affected();
        if removed == 0 {
            return Err(StationError::NotGuest);
        }
        Ok(())
    }

    /// Кем пользователь приходится станции: держатель, гость или отказ
    /// (не готова, не его). От этого зависит, как идут его команды.
    pub async fn station_access(
        &self,
        id: i64,
        user_id: i64,
    ) -> Result<StationAccess, StationError> {
        let ws = self.station(id).await?;
        if ws.state != "ready" {
            return Err(StationError::NotReady(ws.state));
        }
        if ws.holder_id == Some(user_id) {
            return Ok(StationAccess::Holder);
        }
        match ws.guests.into_iter().find(|g| g.user_id == user_id) {
            Some(g) => Ok(StationAccess::Guest { folder: g.folder }),
            None => Err(StationError::NotYours),
        }
    }
}
