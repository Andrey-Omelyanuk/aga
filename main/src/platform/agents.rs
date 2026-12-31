//! # Агенты-админы (`agents.is_admin`, `POST /agents/:id/admin`)
//!
//! Флаг даёт root на станции и право выдавать/отзывать папки станций другим
//! агентам; агент-админ может быть привязан к пользователю, который не админ.
//! Назначает и снимает флаг только глобальный админ (`server::user::Admin`).
//! Человек-админ станциями сам не управляет: настраивает секреты, ведёт команды
//! и просит агента-админа о работах (в чате).
//!
//! # Суперадмин кластера (`superadmin`, `POST /agents/:id/superadmin`)
//!
//! Агент с полным доступом к кластеру — один на стенд: назначение другого
//! снимает прежнего. Назначает его суперпользователь и только на боте: агент
//! человека настраивает сам человек, а суперадмина — суперпользователь.
//! Админом команды он быть не может: в чатах проектов он не отвечает
//! (`access::agent_answers`), и просьбы команды остались бы без ответа.
//!
//! # Дежурный (`duty_agents`, `POST /agents/:id/duty`)
//!
//! Бот, который отвечает на сообщения без обращения (`access::duty_agent`).
//! Назначает его глобальный админ и только на боте: агент человека писал бы от
//! его имени на каждое сообщение. Дежурных сколько угодно, админ команды может
//! быть и дежурным, а суперадмин — нет: в чатах проектов он молчит, а в чатах
//! кластера дежурит без назначения.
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
//! скиллы и MCP-серверы каталога по имени, подключение к LLM (любое из списка,
//! ключи не видны), лимит шагов; от проекта и чата не зависят
//! (`runtime::resolve_agent`). Разрешённых команд среди них нет: что агенту
//! можно на станции, решают его права там (`scope.rs`).

use super::*;
use crate::config::LlmConfig;

impl PlatformStore {
    // === Агенты: привязаны к пользователю, отвечают за него ===

    /// Завести агента пользователю. У пользователя уже есть агент —
    /// `AgentError::UserTaken`.
    pub async fn create_agent(&self, spec: &AgentSpec) -> Result<i64, AgentError> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query(
            "INSERT INTO agents (user_id, description, max_iterations, llm_id, enabled)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(spec.user_id)
        .bind(&spec.description)
        .bind(spec.max_iterations)
        .bind(spec.llm_id)
        .bind(spec.enabled)
        .execute(&mut *tx)
        .await?;
        let id = result.last_insert_rowid();
        Self::link_agent(&mut tx, id, spec).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Заменить настройки агента целиком (и пользователя). Агента нет —
    /// Ok(false); новый пользователь уже с агентом — `AgentError::UserTaken`.
    pub async fn update_agent(&self, id: i64, spec: &AgentSpec) -> Result<bool, AgentError> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query(
            "UPDATE agents SET user_id = ?, description = ?, max_iterations = ?,
                    llm_id = ?, enabled = ?
             WHERE id = ?",
        )
        .bind(spec.user_id)
        .bind(&spec.description)
        .bind(spec.max_iterations)
        .bind(spec.llm_id)
        .bind(spec.enabled)
        .bind(id)
        .execute(&mut *tx)
        .await?;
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
            .bind(CapabilityKind::Skill)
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
            .bind(is_admin)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Назначить агента дежурным или снять с дежурства.
    pub async fn set_agent_duty(&self, id: i64, on: bool) -> Result<(), sqlx::Error> {
        let sql = if on {
            "INSERT OR IGNORE INTO duty_agents (agent_id) VALUES (?)"
        } else {
            "DELETE FROM duty_agents WHERE agent_id = ?"
        };
        sqlx::query(sql).bind(id).execute(&self.pool).await?;
        Ok(())
    }

    /// Назначить агента суперадмином вместо прежнего или снять с него эту роль.
    /// Агента нет — false.
    pub async fn set_superadmin(&self, id: i64, on: bool) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM agents WHERE id = ?)")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        if !known {
            return Ok(false);
        }
        if on {
            sqlx::query("INSERT OR REPLACE INTO superadmin (id, agent_id) VALUES (1, ?)")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            for other_role in [
                "UPDATE agents SET is_admin = 0 WHERE id = ?",
                "DELETE FROM duty_agents WHERE agent_id = ?",
            ] {
                sqlx::query(other_role).bind(id).execute(&mut *tx).await?;
            }
        } else {
            sqlx::query("DELETE FROM superadmin WHERE agent_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Суперадмин кластера, если он назначен.
    pub async fn superadmin(&self) -> Result<Option<AgentDef>, sqlx::Error> {
        Ok(self.agents_where("is_superadmin = ?", 1).await?.pop())
    }

    /// Все агенты-админы.
    pub async fn list_admin_agents(&self) -> Result<Vec<AgentDef>, sqlx::Error> {
        self.agents_where("is_admin = ?", 1).await
    }

    /// Все дежурные, заведённые раньше — первыми.
    pub async fn list_duty_agents(&self) -> Result<Vec<AgentDef>, sqlx::Error> {
        self.agents_where("is_duty = ?", 1).await
    }

    pub async fn list_agents(&self) -> Result<Vec<AgentDef>, sqlx::Error> {
        self.agents_where("id > ?", 0).await
    }

    pub async fn get_agent(&self, id: i64) -> Result<Option<AgentDef>, sqlx::Error> {
        Ok(self.agents_where("id = ?", id).await?.pop())
    }

    /// Агент, привязанный к пользователю (включённый или нет). Использует
    /// рантайм (`runtime.rs`): спросили пользователя — отвечает его агент.
    pub async fn agent_for_user(&self, user_id: i64) -> Result<Option<AgentDef>, sqlx::Error> {
        Ok(self.agents_where("user_id = ?", user_id).await?.pop())
    }

    /// Агенты по условию с одним параметром — со скиллами и MCP-серверами.
    async fn agents_where(
        &self,
        condition: &str,
        value: i64,
    ) -> Result<Vec<AgentDef>, sqlx::Error> {
        let mut agents: Vec<AgentDef> = sqlx::query_as(&format!(
            "SELECT * FROM ( \
                SELECT id, user_id, description, max_iterations, llm_id, enabled, is_admin, \
                       EXISTS (SELECT 1 FROM superadmin s WHERE s.agent_id = agents.id) \
                           AS is_superadmin, \
                       EXISTS (SELECT 1 FROM duty_agents d WHERE d.agent_id = agents.id) \
                           AS is_duty \
                FROM agents \
             ) WHERE {condition} ORDER BY id"
        ))
        .bind(value)
        .fetch_all(&self.pool)
        .await?;
        for agent in &mut agents {
            agent.skills = sqlx::query_scalar(
                "SELECT c.name FROM agent_capabilities ac \
                 JOIN capabilities c ON c.id = ac.capability_id \
                 WHERE ac.agent_id = ? AND c.kind = 'skill' ORDER BY c.name",
            )
            .bind(agent.id)
            .fetch_all(&self.pool)
            .await?;
            agent.mcp = sqlx::query_scalar(
                "SELECT m.name FROM agent_mcp_servers am \
                 JOIN mcp_servers m ON m.id = am.server_id \
                 WHERE am.agent_id = ? ORDER BY m.name",
            )
            .bind(agent.id)
            .fetch_all(&self.pool)
            .await?;
        }
        Ok(agents)
    }

    /// Есть ли хоть один агент: без агентов рантайму слушать нечего.
    pub async fn has_agents(&self) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM agents) AS any")
            .fetch_one(&self.pool)
            .await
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
