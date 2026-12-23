//! # Агенты-админы (`agents.is_admin`, `POST /agents/:id/admin`)
//!
//! Флаг даёт root на станции и право выдавать/отзывать папки станций другим
//! агентам; агент-админ может быть привязан к пользователю, который не админ.
//! Назначает и снимает флаг только глобальный админ (`require_admin`).
//! Человек-админ станциями сам не управляет: настраивает секреты, ведёт команды
//! и просит агента-админа о работах (в чате).
//!
//! # Агент привязан к пользователю
//!
//! `agents.user_id` уникален — у пользователя не больше одного агента
//! (повторная привязка — 409). Агент пишет от имени пользователя, поэтому
//! настраивает его тот, за кого он пишет (`server/agents.rs::can_configure`):
//! человек — агента на себе (`POST /agents`, `PATCH /agents/:id` — настройки
//! целиком), агента бота — глобальный админ; агента человека админ не
//! привязывает и не настраивает (403). Перепривязать агента к другому
//! пользователю нельзя (400), удаления нет (`DELETE` — 405) — агента выключают.
//! Выключатель `POST /agents/:id/enabled`: пользователь агента; глобальный
//! админ выключает любого, а включает только агента бота (агента человека
//! включает сам человек — 403). Настройки агента — правила (`description`),
//! скиллы и MCP-серверы каталога по имени, инструменты, подключение к LLM
//! (любое из списка, ключи не видны), лимит шагов; от проекта и чата не зависят
//! (`runtime::resolve_agent`).

use super::*;
use crate::config::LlmConfig;
use sqlx::Row;

/// Нарушение UNIQUE(user_id) — у пользователя уже есть агент.
fn user_taken(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.is_unique_violation())
}

impl PlatformStore {
    // === Агенты: привязаны к пользователю, отвечают за него ===

    /// Завести агента пользователю. У пользователя уже есть агент —
    /// `AgentError::UserTaken`.
    pub async fn create_agent(&self, spec: &AgentSpec) -> Result<i64, AgentError> {
        let mut tx = self.pool.begin().await?;
        let tools = serde_json::to_string(&spec.tools).unwrap_or_else(|_| "[]".into());
        let result = sqlx::query(
            "INSERT INTO agents (user_id, description, tools, max_iterations, llm_id, enabled)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(spec.user_id)
        .bind(&spec.description)
        .bind(&tools)
        .bind(spec.max_iterations as i64)
        .bind(spec.llm_id)
        .bind(spec.enabled)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            if user_taken(&e) {
                AgentError::UserTaken
            } else {
                e.into()
            }
        })?;
        let id = result.last_insert_rowid();
        Self::link_agent(&mut tx, id, spec).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Заменить настройки агента целиком (и пользователя). Агента нет —
    /// Ok(false); новый пользователь уже с агентом — `AgentError::UserTaken`.
    pub async fn update_agent(&self, id: i64, spec: &AgentSpec) -> Result<bool, AgentError> {
        let mut tx = self.pool.begin().await?;
        let tools = serde_json::to_string(&spec.tools).unwrap_or_else(|_| "[]".into());
        let result = sqlx::query(
            "UPDATE agents SET user_id = ?, description = ?, tools = ?, max_iterations = ?,
                    llm_id = ?, enabled = ?
             WHERE id = ?",
        )
        .bind(spec.user_id)
        .bind(&spec.description)
        .bind(&tools)
        .bind(spec.max_iterations as i64)
        .bind(spec.llm_id)
        .bind(spec.enabled)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            if user_taken(&e) {
                AgentError::UserTaken
            } else {
                e.into()
            }
        })?;
        if result.rows_affected() == 0 {
            tx.rollback().await?;
            return Ok(false);
        }
        sqlx::query("DELETE FROM agent_capabilities WHERE agent_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM agent_mcp_servers WHERE agent_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        Self::link_agent(&mut tx, id, spec).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Скиллы и MCP-серверы агента по именам каталога; неизвестные имена
    /// пропускаются (агент сохраняется и с отложенными ссылками).
    async fn link_agent(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        agent_id: i64,
        spec: &AgentSpec,
    ) -> Result<(), sqlx::Error> {
        for name in &spec.skills {
            sqlx::query(
                "INSERT OR IGNORE INTO agent_capabilities (agent_id, capability_id)
                 SELECT ?, id FROM capabilities WHERE kind = ? AND name = ?",
            )
            .bind(agent_id)
            .bind(CapabilityKind::Skill.as_str())
            .bind(name)
            .execute(&mut **tx)
            .await?;
        }
        for name in &spec.mcp {
            sqlx::query(
                "INSERT OR IGNORE INTO agent_mcp_servers (agent_id, server_id)
                 SELECT ?, id FROM mcp_servers WHERE name = ?",
            )
            .bind(agent_id)
            .bind(name)
            .execute(&mut **tx)
            .await?;
        }
        Ok(())
    }

    /// Включить или выключить агента. Агента нет — false.
    pub async fn set_agent_enabled(&self, id: i64, enabled: bool) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("UPDATE agents SET enabled = ? WHERE id = ?")
            .bind(enabled)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Назначить или снять с агента флаг админа. Агента нет — false.
    pub async fn set_agent_admin(&self, id: i64, is_admin: bool) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("UPDATE agents SET is_admin = ? WHERE id = ?")
            .bind(is_admin as i64)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Все агенты-админы.
    pub async fn list_admin_agents(&self) -> Result<Vec<AgentDef>, sqlx::Error> {
        let rows = sqlx::query(&format!(
            "SELECT {} FROM agents WHERE is_admin = 1 ORDER BY id",
            Self::AGENT_COLUMNS
        ))
        .fetch_all(&self.pool)
        .await?;
        let mut agents = Vec::new();
        for r in &rows {
            agents.push(self.load_agent(r).await?);
        }
        Ok(agents)
    }

    async fn load_agent(&self, row: &sqlx::sqlite::SqliteRow) -> Result<AgentDef, sqlx::Error> {
        let id: i64 = row.get("id");
        let tools_json: String = row.get("tools");
        let skills = sqlx::query(
            "SELECT c.name FROM agent_capabilities ac JOIN capabilities c ON c.id = ac.capability_id
             WHERE ac.agent_id = ? AND c.kind = 'skill' ORDER BY c.name",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
        let mcp = sqlx::query(
            "SELECT m.name FROM agent_mcp_servers am JOIN mcp_servers m ON m.id = am.server_id
             WHERE am.agent_id = ? ORDER BY m.name",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| r.get::<String, _>("name"))
        .collect();
        Ok(AgentDef {
            id,
            user_id: row.get("user_id"),
            description: row.get("description"),
            tools: serde_json::from_str(&tools_json).unwrap_or_default(),
            max_iterations: row.get::<i64, _>("max_iterations") as u32,
            llm_id: row.get("llm_id"),
            skills,
            mcp,
            enabled: row.get("enabled"),
            is_admin: row.get::<i64, _>("is_admin") != 0,
        })
    }

    const AGENT_COLUMNS: &'static str =
        "id, user_id, description, tools, max_iterations, llm_id, enabled, is_admin";

    pub async fn list_agents(&self) -> Result<Vec<AgentDef>, sqlx::Error> {
        let rows = sqlx::query(&format!(
            "SELECT {} FROM agents ORDER BY id",
            Self::AGENT_COLUMNS
        ))
        .fetch_all(&self.pool)
        .await?;
        let mut agents = Vec::new();
        for r in &rows {
            agents.push(self.load_agent(r).await?);
        }
        Ok(agents)
    }

    pub async fn get_agent(&self, id: i64) -> Result<Option<AgentDef>, sqlx::Error> {
        let row = sqlx::query(&format!(
            "SELECT {} FROM agents WHERE id = ?",
            Self::AGENT_COLUMNS
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(r) => Ok(Some(self.load_agent(&r).await?)),
            None => Ok(None),
        }
    }

    /// Агент, привязанный к пользователю (включённый или нет). Использует
    /// рантайм (`runtime.rs`): спросили пользователя — отвечает его агент.
    pub async fn agent_for_user(&self, user_id: i64) -> Result<Option<AgentDef>, sqlx::Error> {
        let row = sqlx::query(&format!(
            "SELECT {} FROM agents WHERE user_id = ?",
            Self::AGENT_COLUMNS
        ))
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(r) => Ok(Some(self.load_agent(&r).await?)),
            None => Ok(None),
        }
    }

    /// Есть ли хоть один агент: без агентов рантайму слушать нечего.
    pub async fn has_agents(&self) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT EXISTS (SELECT 1 FROM agents) AS any")
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get::<bool, _>("any"))
    }

    /// LLM-конфиг агента: url, ключ и модель берутся из выбранного подключения,
    /// а без него — из дефолтной LLM (выбранной на странице «LLM»). Своей
    /// модели и температуры у агента нет — модель живёт в подключении,
    /// температура 0.7. Ни подключения, ни дефолтной LLM нет — конфиг без url:
    /// запуск агента не пройдёт (LlmClient ответит, что LLM не настроена).
    pub async fn llm_config_for(&self, agent: &AgentDef) -> Result<LlmConfig, sqlx::Error> {
        let mut llm = LlmConfig {
            model: None,
            temperature: 0.7,
            api_url: None,
            api_key: None,
            native_tools: true,
            max_tokens: None,
        };
        // Своё подключение важнее дефолта; ссылка на удалённое — как отсутствие.
        let conn = match agent.llm_id {
            Some(id) => self.get_llm_connection(id).await?,
            None => None,
        };
        let conn = conn.or(self.default_llm_connection().await?);
        if let Some(conn) = conn {
            llm.model = Some(conn.model_name);
            llm.api_url = Some(conn.api_url);
            llm.api_key = conn.api_key;
            llm.native_tools = conn.native_tools;
            llm.max_tokens = conn.max_tokens;
            if let Some(t) = conn.temperature {
                llm.temperature = t as f32;
            }
        }
        Ok(llm)
    }

    /// Промпт агента: его правила плюс данные ему скиллы, раскрытые в их
    /// единственном текущем содержимом.
    pub async fn agent_prompt(&self, agent: &AgentDef) -> Result<String, sqlx::Error> {
        let mut parts = vec![agent.description.clone()];
        for name in &agent.skills {
            if let Some(content) = self.resolve_capability(CapabilityKind::Skill, name).await? {
                parts.push(format!("Скилл «{name}»: {content}"));
            }
        }
        Ok(parts.join("\n\n"))
    }
}
