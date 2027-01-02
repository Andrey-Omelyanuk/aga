//! Платформа (`PlatformStore`): проекты, команды, агенты и их настройки.
//! Разбито по доменам:
//! - `types` — публичные типы;
//! - `projects` — проекты: имя, команды, git в ядре, внешний репозиторий;
//! - `env` — переменные окружения и секреты проекта;
//! - `plans` — планы проекта: пункты, состояние, история;
//! - `publications` — опубликованные приложения: субдомен → станция и порт;
//! - `teams` — команды: члены, история состава;
//! - `agents` — агенты, привязанные к пользователям: настройки, промпт и
//!   LLM-конфиг агента, выключатель;
//! - `capabilities` — каталог способностей (скиллы и сокращения) и история;
//! - `llm` — подключения к LLM и дефолтная LLM;
//! - `mcp` — каталог MCP-серверов.
//!
//! Пользователи — в `chat` (`chat_users`): здесь их id без внешнего ключа.
//! Схема БД — `migrations/`.

use sqlx::SqlitePool;

mod agents;
mod capabilities;
mod env;
mod llm;
mod mcp;
mod plans;
mod projects;
mod publications;
mod teams;
mod types;

pub use env::{valid_env_name, EnvError};
#[cfg(test)]
pub use plans::PlanAction;
pub use plans::{Plan, PlanChanges, PlanEntry, PlanError, PlanFilter, PlanState, Request};
pub use publications::{Publication, PublishError, Published};
pub use teams::{Actor, Editor};
pub use types::*;

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub struct PlatformStore {
    pool: SqlitePool,
}

impl PlatformStore {
    pub async fn new(db_path: &str) -> Result<Self, sqlx::Error> {
        let pool = crate::db::open(db_path).await?;
        Ok(Self { pool })
    }
}
