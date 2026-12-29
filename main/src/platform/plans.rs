//! Планы (`plans`): о чём договорились в чатах проекта, пунктами.
//!
//! План принадлежит проекту, а не чату: его дополняют из разных чатов, и он
//! остаётся, когда чат в архиве или удалён. Поэтому чат и сообщение у пункта и у
//! записи истории — id без внешнего ключа; чата больше нет — `chat_id` в ответе
//! пуст.
//!
//! Ведут план агенты (`runtime/plans.rs`): создают, меняют пункты, закрывают и
//! открывают снова. Человек может только отменить его (`server/plans.rs`). План
//! никого не зовёт и ничего не запускает: это запись о договорённости.
//!
//! # Состояния
//!
//! `open` → `done` или `cancelled`, обратно — `reopen_plan`. Пункты меняются
//! только у открытого. Закрыть как сделанный можно и с неотмеченными пунктами:
//! от мелочи отказываются на ходу.
//!
//! # Кто попросил
//!
//! `Request` — просьба человека, по которой агент меняет план: чья она, когда и
//! из какого сообщения. У отмены кнопкой просьбы нет: `asked_by_name` пусто, а
//! сделал её сам человек (`actor`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(rename_all = "lowercase")]
pub enum PlanState {
    Open,
    Done,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum PlanAction {
    Created,
    ItemAdded,
    ItemChanged,
    ItemRemoved,
    ItemDone,
    ItemUndone,
    Done,
    Cancelled,
    Reopened,
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    #[serde(flatten)]
    pub row: PlanRow,
    pub items: Vec<PlanItem>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct PlanRow {
    pub id: i64,
    pub project_id: i64,
    pub title: String,
    pub state: PlanState,
    pub created_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    /// Кто отменил план кнопкой; None — открыт или закрыт агентом.
    pub cancelled_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct PlanItem {
    pub id: i64,
    #[serde(skip)]
    pub plan_id: i64,
    pub text: String,
    pub done: bool,
    pub asked_by_name: String,
    pub asked_at: DateTime<Utc>,
    /// Корневой чат, откуда пункт; None — чат удалён.
    pub chat_id: Option<i64>,
    /// Сообщение, из которого он появился, — в самом чате или в его нити.
    pub message_id: i64,
}

/// Запись истории плана. `detail` — текст пункта или название плана.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct PlanEntry {
    pub id: i64,
    pub action: PlanAction,
    pub detail: String,
    pub actor_id: i64,
    pub actor_name: String,
    /// Кто попросил; None — человек сделал это сам, кнопкой.
    pub asked_by_name: Option<String>,
    /// Корневой чат; None — чат удалён или правка не из чата.
    pub chat_id: Option<i64>,
    pub chat_title: Option<String>,
    pub message_id: Option<i64>,
    pub created_at: DateTime<Utc>,
}

/// Просьба человека, по которой агент меняет план.
#[derive(Debug, Clone)]
pub struct Request {
    pub asked_by_name: String,
    pub asked_at: DateTime<Utc>,
    /// Чат или нить, где работает агент, и сообщение, которое его вызвало.
    pub chat_id: i64,
    pub message_id: i64,
}

/// Правки пунктов одним вызовом.
#[derive(Debug, Clone, Default)]
pub struct PlanChanges {
    pub add: Vec<String>,
    /// (пункт, новый текст)
    pub change: Vec<(i64, String)>,
    pub remove: Vec<i64>,
    pub done: Vec<i64>,
    /// Отметку о сделанном снять.
    pub undone: Vec<i64>,
}

/// Какие планы показать; None — любые.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlanFilter {
    pub id: Option<i64>,
    pub project: Option<i64>,
    pub state: Option<PlanState>,
    /// Корневой чат, где план создали или дополняли.
    pub chat: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("план закрыт: его пункты не меняются")]
    Closed,
    #[error("план уже открыт")]
    AlreadyOpen,
    #[error("пункта {0} в этом плане нет")]
    NoItem(i64),
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}

/// Условие `PlanFilter`: параметры ?1…?4.
const FILTER: &str = "(?1 IS NULL OR p.id = ?1) \
     AND (?2 IS NULL OR p.project_id = ?2) \
     AND (?3 IS NULL OR p.state = ?3) \
     AND (?4 IS NULL OR p.id IN (SELECT h.plan_id FROM plan_history h \
          JOIN chats c ON c.id = h.chat_id \
          WHERE c.root_id = ?4 AND h.action IN ('created', 'item_added')))";

type Db = sqlx::SqliteConnection;

impl PlatformStore {
    /// Создать открытый план с пунктами.
    pub async fn create_plan(
        &self,
        project_id: i64,
        title: &str,
        items: &[String],
        agent: Actor<'_>,
        request: &Request,
    ) -> Result<i64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let id = sqlx::query("INSERT INTO plans (project_id, title) VALUES (?, ?)")
            .bind(project_id)
            .bind(title)
            .execute(&mut *tx)
            .await?
            .last_insert_rowid();
        let log = Log {
            plan: id,
            actor: agent,
            request: Some(request),
        };
        log.add(&mut tx, PlanAction::Created, title).await?;
        for text in items {
            add_item(&mut tx, &log, text, request).await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    /// Изменить пункты открытого плана — все правки вызова или ни одной.
    pub async fn change_plan(
        &self,
        id: i64,
        changes: &PlanChanges,
        agent: Actor<'_>,
        request: &Request,
    ) -> Result<(), PlanError> {
        let mut tx = self.pool.begin().await?;
        // Запись, а не чтение: она держит план открытым до конца правок.
        let open = "UPDATE plans SET state = 'open' WHERE id = ? AND state = 'open'";
        let open = sqlx::query(open).bind(id).execute(&mut *tx).await?;
        if open.rows_affected() == 0 {
            return Err(PlanError::Closed);
        }
        let log = Log {
            plan: id,
            actor: agent,
            request: Some(request),
        };
        for text in &changes.add {
            add_item(&mut tx, &log, text, request).await?;
        }
        for (item, text) in &changes.change {
            let (old, _) = plan_item(&mut tx, id, *item).await?;
            if old != *text {
                sqlx::query("UPDATE plan_items SET text = ? WHERE id = ?")
                    .bind(text)
                    .bind(item)
                    .execute(&mut *tx)
                    .await?;
                let detail = format!("{old} → {text}");
                log.add(&mut tx, PlanAction::ItemChanged, &detail).await?;
            }
        }
        for (items, done, action) in [
            (&changes.done, true, PlanAction::ItemDone),
            (&changes.undone, false, PlanAction::ItemUndone),
        ] {
            for item in items {
                let (text, was) = plan_item(&mut tx, id, *item).await?;
                if was != done {
                    sqlx::query("UPDATE plan_items SET done = ? WHERE id = ?")
                        .bind(done)
                        .bind(item)
                        .execute(&mut *tx)
                        .await?;
                    log.add(&mut tx, action, &text).await?;
                }
            }
        }
        for item in &changes.remove {
            let (text, _) = plan_item(&mut tx, id, *item).await?;
            sqlx::query("DELETE FROM plan_items WHERE id = ?")
                .bind(item)
                .execute(&mut *tx)
                .await?;
            log.add(&mut tx, PlanAction::ItemRemoved, &text).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Закрыть открытый план: сделан (`done`) или отменён. Без `request` — человек
    /// отменил его кнопкой.
    pub async fn close_plan(
        &self,
        id: i64,
        done: bool,
        actor: Actor<'_>,
        request: Option<&Request>,
    ) -> Result<(), PlanError> {
        let (state, action) = match done {
            true => (PlanState::Done, PlanAction::Done),
            false => (PlanState::Cancelled, PlanAction::Cancelled),
        };
        let mut tx = self.pool.begin().await?;
        let closed = sqlx::query(
            "UPDATE plans SET state = ?, closed_at = CURRENT_TIMESTAMP \
             WHERE id = ? AND state = 'open'",
        )
        .bind(state)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if closed.rows_affected() == 0 {
            return Err(PlanError::Closed);
        }
        let log = Log {
            plan: id,
            actor,
            request,
        };
        log.add(&mut tx, action, "").await?;
        tx.commit().await?;
        Ok(())
    }

    /// Снова открыть закрытый план: отметки у пунктов остаются.
    pub async fn reopen_plan(
        &self,
        id: i64,
        agent: Actor<'_>,
        request: &Request,
    ) -> Result<(), PlanError> {
        let mut tx = self.pool.begin().await?;
        let opened = sqlx::query(
            "UPDATE plans SET state = 'open', closed_at = NULL WHERE id = ? AND state != 'open'",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if opened.rows_affected() == 0 {
            return Err(PlanError::AlreadyOpen);
        }
        let log = Log {
            plan: id,
            actor: agent,
            request: Some(request),
        };
        log.add(&mut tx, PlanAction::Reopened, "").await?;
        tx.commit().await?;
        Ok(())
    }

    /// Планы с пунктами: открытые первыми, новые выше старых.
    pub async fn plans(&self, filter: PlanFilter) -> Result<Vec<Plan>, sqlx::Error> {
        let rows = format!(
            "SELECT p.*, (SELECT h.actor_name FROM plan_history h \
               WHERE p.state = 'cancelled' AND h.asked_by_name IS NULL AND h.id = \
               (SELECT MAX(id) FROM plan_history WHERE plan_id = p.id)) AS cancelled_by \
             FROM plans p WHERE {FILTER} \
             ORDER BY p.state != 'open', p.closed_at DESC, p.id DESC"
        );
        let rows: Vec<PlanRow> = sqlx::query_as(&rows)
            .bind(filter.id)
            .bind(filter.project)
            .bind(filter.state)
            .bind(filter.chat)
            .fetch_all(&self.pool)
            .await?;
        let items = format!(
            "SELECT i.id, i.plan_id, i.text, i.done, i.asked_by_name, i.asked_at, i.message_id, \
             c.root_id AS chat_id FROM plan_items i JOIN plans p ON p.id = i.plan_id \
             LEFT JOIN chats c ON c.id = i.chat_id WHERE {FILTER} ORDER BY i.id"
        );
        let items: Vec<PlanItem> = sqlx::query_as(&items)
            .bind(filter.id)
            .bind(filter.project)
            .bind(filter.state)
            .bind(filter.chat)
            .fetch_all(&self.pool)
            .await?;
        let mut plans: Vec<Plan> = rows
            .into_iter()
            .map(|row| Plan { row, items: vec![] })
            .collect();
        for item in items {
            if let Some(plan) = plans.iter_mut().find(|p| p.row.id == item.plan_id) {
                plan.items.push(item);
            }
        }
        Ok(plans)
    }

    pub async fn plan(&self, id: i64) -> Result<Option<Plan>, sqlx::Error> {
        let filter = PlanFilter {
            id: Some(id),
            ..Default::default()
        };
        Ok(self.plans(filter).await?.pop())
    }

    /// История плана, последние правки — первыми.
    pub async fn plan_history(&self, id: i64) -> Result<Vec<PlanEntry>, sqlx::Error> {
        sqlx::query_as(
            "SELECT h.id, h.action, h.detail, h.actor_id, h.actor_name, h.asked_by_name, \
             h.message_id, h.created_at, root.id AS chat_id, root.title AS chat_title \
             FROM plan_history h LEFT JOIN chats c ON c.id = h.chat_id \
             LEFT JOIN chats root ON root.id = c.root_id \
             WHERE h.plan_id = ? ORDER BY h.id DESC",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
    }

    /// Корневые чаты, где план создали или дополняли: в них он и показан.
    pub async fn plan_chats(&self, id: i64) -> Result<Vec<i64>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT DISTINCT c.root_id FROM plan_history h JOIN chats c ON c.id = h.chat_id \
             WHERE h.plan_id = ? AND h.action IN ('created', 'item_added')",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
    }
}

/// Текст и отметка пункта этого плана.
async fn plan_item(db: &mut Db, plan: i64, item: i64) -> Result<(String, bool), PlanError> {
    let found = sqlx::query_as("SELECT text, done FROM plan_items WHERE id = ? AND plan_id = ?")
        .bind(item)
        .bind(plan)
        .fetch_optional(db)
        .await?;
    found.ok_or(PlanError::NoItem(item))
}

async fn add_item(
    db: &mut Db,
    log: &Log<'_>,
    text: &str,
    request: &Request,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO plan_items \
         (plan_id, text, asked_by_name, asked_at, chat_id, message_id) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(log.plan)
    .bind(text)
    .bind(&request.asked_by_name)
    .bind(request.asked_at)
    .bind(request.chat_id)
    .bind(request.message_id)
    .execute(&mut *db)
    .await?;
    log.add(db, PlanAction::ItemAdded, text).await
}

/// Кто и по чьей просьбе правит план — для записей истории.
struct Log<'a> {
    plan: i64,
    actor: Actor<'a>,
    request: Option<&'a Request>,
}

impl Log<'_> {
    async fn add(&self, db: &mut Db, action: PlanAction, detail: &str) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO plan_history \
             (plan_id, action, detail, actor_id, actor_name, asked_by_name, chat_id, message_id) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(self.plan)
        .bind(action)
        .bind(detail)
        .bind(self.actor.id)
        .bind(self.actor.name)
        .bind(self.request.map(|r| &r.asked_by_name))
        .bind(self.request.map(|r| r.chat_id))
        .bind(self.request.map(|r| r.message_id))
        .execute(db)
        .await?;
        Ok(())
    }
}
