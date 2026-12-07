//! Станции: поднимает человек (админ через API), занимают агенты. У станции
//! один держатель — пользователь, которого обслуживает занявший агент; он
//! пускает гостей. Гость на станции работает наравне с держателем, а доступ
//! (гости, отпускание, передача) ведёт только держатель. Отпускание и
//! передача ничего на станции не стирают: файлы и описание остаются
//! следующему.

use super::rows::*;
use super::*;
use chrono::Utc;

const WORKSTATION_SELECT: &str = "SELECT w.id, w.name, w.state, w.secret, w.description, \
     w.holder_id, u.name AS holder_name, u.kind AS holder_kind, w.taken_project_id, \
     w.taken_chat_id, w.created_at \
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
            "SELECT g.user_id, u.name, u.kind FROM workstation_guests g \
             JOIN chat_users u ON u.id = g.user_id WHERE g.workstation_id = ? ORDER BY u.name",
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

    /// Станция работает на проект чата, где её заняли (или передали): его
    /// переменные и секреты — в окружении станции, туда же — сообщения
    /// держателю об их изменении. Проекта нет — станция без проекта.
    pub async fn bind_station(
        &self,
        id: i64,
        project_id: Option<i64>,
        chat_id: i64,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE workstations SET taken_project_id = ?, taken_chat_id = ? WHERE id = ?")
            .bind(project_id)
            .bind(chat_id)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Чат, где станцию передали: проект станции не меняется.
    pub async fn set_station_chat(&self, id: i64, chat_id: i64) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE workstations SET taken_chat_id = ? WHERE id = ?")
            .bind(chat_id)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Занятые станции проекта (у них есть держатель).
    pub async fn project_stations(&self, project_id: i64) -> Result<Vec<Workstation>, sqlx::Error> {
        let rows = sqlx::query(&format!(
            "{WORKSTATION_SELECT} WHERE w.taken_project_id = ? AND w.holder_id IS NOT NULL ORDER BY w.id"
        ))
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            out.push(self.with_guests(workstation_from_row(r)).await?);
        }
        Ok(out)
    }

    /// Снять держателя и гостей: станция свободна, файлы и описание на месте.
    async fn free(&self, id: i64) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM workstation_guests WHERE workstation_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        // Отпущенная станция — без проекта: следующий займёт её под свой.
        sqlx::query(
            "UPDATE workstations SET holder_id = NULL, taken_project_id = NULL, \
             taken_chat_id = NULL WHERE id = ?",
        )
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

    /// Описание станции: что на ней стоит и для чего она годится. Меняет
    /// любой, кто на ней работает, — держатель или гость: гость ставит на
    /// станцию что угодно, значит, и описывать её должен уметь.
    pub async fn describe_workstation(
        &self,
        id: i64,
        user_id: i64,
        description: &str,
    ) -> Result<(), StationError> {
        let ws = self.station(id).await?;
        if ws.holder_id != Some(user_id) && !ws.guests.iter().any(|g| g.user_id == user_id) {
            return Err(StationError::NotYours);
        }
        sqlx::query("UPDATE workstations SET description = ? WHERE id = ?")
            .bind(description.trim())
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Пустить участника на свою станцию гостем: он работает на ней наравне
    /// с держателем. Повторное приглашение того же гостя ничего не меняет.
    pub async fn invite_guest(&self, id: i64, holder: i64, guest: i64) -> Result<(), StationError> {
        if holder == guest {
            return Err(StationError::SelfTarget);
        }
        self.held_station(id, holder).await?;
        sqlx::query(
            "INSERT INTO workstation_guests (workstation_id, user_id) VALUES (?, ?) \
             ON CONFLICT(workstation_id, user_id) DO NOTHING",
        )
        .bind(id)
        .bind(guest)
        .execute(&self.pool)
        .await?;
        Ok(())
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
        if ws.guests.iter().any(|g| g.user_id == user_id) {
            return Ok(StationAccess::Guest);
        }
        Err(StationError::NotYours)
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
