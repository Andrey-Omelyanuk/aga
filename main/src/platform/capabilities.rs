//! # Способности агента — каталог с единственным содержимым и историей
//!
//! Скиллы живут в общем каталоге (`capabilities` с `kind='skill'` и полем
//! `content`), агент получает их по имени и всегда использует последнее
//! содержимое — версий и фиксации нет (`agent_capabilities` хранит только имя).
//! Каждая правка каталога (создание, изменение содержимого, переименование,
//! удаление) пишется в отдельную сущность `capability_history` — «кто (имя
//! фиксируется в момент правки, чтобы историю не исказили переименования
//! учёток), когда и что сделал». Запись хранит содержимое после действия
//! (`content`) — по соседним записям страница истории строит дифф. Удаление — мягкое
//! (`deleted=1`): запись остаётся в списке «Удалённые» (`?deleted=1`) и её
//! историю можно открыть; имя уникально в пределах вида (`UNIQUE(kind, name)` —
//! удалённая запись имя занимает). Занятое имя при создании/переименовании —
//! `409 CONFLICT` (`PlatformStore::capability_name_taken`), переименование
//! выполняется только если имя реально изменилось (правка содержимого с тем же
//! именем не пишет в историю «переименовал»).
//! Промпт агента = его `description` + раскрытые данные скиллы (см.
//! `PlatformStore::agent_prompt`).
//!
//! # Сокращения — второй вид каталога (`kind='shortcut'`), скрытая часть сообщения — снимок
//!
//! Сокращение живёт в том же `capabilities` с той же историей
//! (`capability_history`), что скиллы, но в промпт агентов не входит — это
//! глобальный перечень текста, его вызывают в сообщении. При отправке
//! (`send_message` и первое сообщение нити `start_thread`) слово `/имя` добавляет `content` сокращения в
//! `messages.hidden` (одно имя — один раз, порядок появления; неизвестные имена
//! пропускаются). Скрытая часть пишется снимком на момент отправки:
//! правка/удаление сокращения задним числом не меняет уже отправленные. Задать
//! `hidden` вводом нельзя (в `SendMessageRequest` его нет) и после отправки он
//! не меняется. Агент получает `hidden` вместе с сообщением (`context.rs`), кроме
//! бота-админа в закрытом чате. Имя сокращения — непустое, без пробелов (слово
//! `/имя` не набрать иначе), уникально среди сокращений без учёта регистра;
//! нарушение — `400`, занятое имя — `409`.

use super::*;
use crate::names;

impl PlatformStore {
    // === Каталог способностей (скиллы и сокращения) ===

    /// Записи каталога одного вида, по порядку id: активные или удалённые.
    pub async fn list_capabilities(
        &self,
        kind: CapabilityKind,
        deleted: bool,
    ) -> Result<Vec<CapabilityItem>, sqlx::Error> {
        sqlx::query_as(
            "SELECT * FROM capabilities \
             WHERE kind = ? AND deleted = ? ORDER BY id",
        )
        .bind(kind)
        .bind(deleted)
        .fetch_all(&self.pool)
        .await
    }

    pub async fn get_capability(
        &self,
        capability_id: i64,
    ) -> Result<Option<CapabilityItem>, sqlx::Error> {
        sqlx::query_as("SELECT * FROM capabilities WHERE id = ?")
            .bind(capability_id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Занято ли имя в пределах вида (активными или удалёнными записями);
    /// у сокращений регистр не важен: их имена набирают руками.
    /// Исключает сам id — правка с тем же именем не конфликтует. Удалённые
    /// записи имя занимают (UNIQUE(kind, name)), поэтому переименование в имя
    /// удалённой записи тоже запрещено.
    pub async fn capability_name_taken(
        &self,
        kind: CapabilityKind,
        name: &str,
        exclude_id: i64,
    ) -> Result<bool, sqlx::Error> {
        let others: Vec<String> =
            sqlx::query_scalar("SELECT name FROM capabilities WHERE kind = ? AND id != ?")
                .bind(kind)
                .bind(exclude_id)
                .fetch_all(&self.pool)
                .await?;
        Ok(others.iter().any(|other| match kind {
            CapabilityKind::Shortcut => names::same(other, name),
            CapabilityKind::Skill => other == name,
        }))
    }

    /// Создать запись каталога с единственным текущим содержимым и записать
    /// создание в историю. Возвращает id записи.
    pub async fn create_capability(
        &self,
        kind: CapabilityKind,
        name: &str,
        content: &str,
        actor: Actor<'_>,
    ) -> Result<i64, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("INSERT INTO capabilities (kind, name, content) VALUES (?, ?, ?)")
            .bind(kind)
            .bind(name)
            .bind(content)
            .execute(&mut *tx)
            .await?;
        let id = result.last_insert_rowid();
        log(&mut tx, id, CapabilityAction::Create, actor, None).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Изменить содержимое записи: новое содержимое становится текущим, правка
    /// записывается в историю. Возвращает false, если записи нет.
    pub async fn update_capability_content(
        &self,
        id: i64,
        content: &str,
        actor: Actor<'_>,
    ) -> Result<bool, sqlx::Error> {
        let update = sqlx::query("UPDATE capabilities SET content = ? WHERE id = ?")
            .bind(content)
            .bind(id);
        let mut tx = self.pool.begin().await?;
        if update.execute(&mut *tx).await?.rows_affected() == 0 {
            return Ok(false);
        }
        log(&mut tx, id, CapabilityAction::Update, actor, None).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Переименование записи каталога. Возвращает false, если записи нет.
    pub async fn rename_capability(
        &self,
        id: i64,
        name: &str,
        actor: Actor<'_>,
    ) -> Result<bool, sqlx::Error> {
        let rename = sqlx::query("UPDATE capabilities SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id);
        let mut tx = self.pool.begin().await?;
        if rename.execute(&mut *tx).await?.rows_affected() == 0 {
            return Ok(false);
        }
        log(&mut tx, id, CapabilityAction::Rename, actor, Some(name)).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Мягкое удаление записи: остаётся в списке «Удалённые», история
    /// сохраняется. Возвращает false, если записи нет или она уже удалена.
    pub async fn delete_capability(&self, id: i64, actor: Actor<'_>) -> Result<bool, sqlx::Error> {
        let delete =
            sqlx::query("UPDATE capabilities SET deleted = 1 WHERE id = ? AND deleted = 0")
                .bind(id);
        let mut tx = self.pool.begin().await?;
        if delete.execute(&mut *tx).await?.rows_affected() == 0 {
            return Ok(false);
        }
        log(&mut tx, id, CapabilityAction::Delete, actor, None).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// История изменений записи: кто, когда и что сделал, по порядку.
    pub async fn capability_history(
        &self,
        capability_id: i64,
    ) -> Result<Vec<CapabilityHistoryEntry>, sqlx::Error> {
        sqlx::query_as("SELECT * FROM capability_history WHERE capability_id = ? ORDER BY id")
            .bind(capability_id)
            .fetch_all(&self.pool)
            .await
    }

    /// Текст сокращения, вызванного словом `/имя`: регистр не важен. Нет такого
    /// или оно удалено — None.
    pub async fn shortcut_text(&self, name: &str) -> Result<Option<String>, sqlx::Error> {
        let shortcuts = self
            .list_capabilities(CapabilityKind::Shortcut, false)
            .await?;
        Ok(names::pick(shortcuts, name, |s| &s.name).map(|s| s.content))
    }

    /// Скрытая часть сообщения из сокращений: каждое слово `/имя` в тексте
    /// добавляет текст привязанного сокращения (одно имя — один раз). Неизвестные
    /// имена и пустой текст пропускаются.
    pub async fn hidden_from_shortcuts(&self, body: &str) -> String {
        let mut parts: Vec<String> = Vec::new();
        for name in crate::chat::shortcut_names(body) {
            if let Ok(Some(content)) = self.shortcut_text(&name).await {
                if !content.is_empty() {
                    parts.push(content);
                }
            }
        }
        parts.join("\n")
    }

    /// Содержимое записи каталога: единственное текущее содержимое (версий
    /// нет — агент всегда берёт последнее). Удалённая запись агенту не даётся.
    pub async fn resolve_capability(
        &self,
        kind: CapabilityKind,
        name: &str,
    ) -> Result<Option<String>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT content FROM capabilities WHERE kind = ? AND name = ? AND deleted = 0",
        )
        .bind(kind)
        .bind(name)
        .fetch_optional(&self.pool)
        .await
    }
}

/// Запись истории после действия `action` — с содержимым, каким оно стало.
async fn log(
    tx: &mut sqlx::SqliteConnection,
    id: i64,
    action: CapabilityAction,
    actor: Actor<'_>,
    detail: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO capability_history \
         (capability_id, action, actor_id, actor_name, detail, content) \
         SELECT id, ?, ?, ?, ?, content FROM capabilities WHERE id = ?",
    )
    .bind(action)
    .bind(actor.id)
    .bind(actor.name)
    .bind(detail)
    .bind(id)
    .execute(tx)
    .await?;
    Ok(())
}
