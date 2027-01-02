//! # LLM — выбранное подключение и дефолтная LLM, env-дефолта нет
//!
//! Подключения к LLM (`llm_connections`: имя, url API, ключ доступа, модель,
//! режим инструментов `native_tools`) живут в БД и настраиваются через API
//! (`/llms`, правка — только админ). Агент ссылается на подключение
//! (`agents.llm_id`); своей модели и температуры у агента нет — модель
//! живёт в подключении, температура 0.7. url, ключ и модель агента берутся из
//! подключения в момент запуска (`PlatformStore::llm_config_for`); без
//! подключения (или при ссылке на удалённое) — из дефолтной LLM: одно
//! подключение отмечается дефолтным (`is_default`, уникальный частичный индекс
//! — дефолт один), выбор меняется на странице «LLM» (`POST
//! /settings/llm-default`, `null` — снять). Ни подключения, ни дефолта нет —
//! конфиг без url, запуск агента не проходит (LlmClient: «LLM не настроена»).
//! Правка подключения меняет url/ключ/модель сразу у всех агентов, что на него
//! ссылаются; удаление не ломает агентов — они падают на дефолтную LLM
//! (каскад `ON DELETE SET NULL`);
//! удаление дефолтного сбрасывает дефолт.
//!
//! Голос расшифровывает одно из тех же подключений (`speech_llm`, признак
//! `is_speech`; `POST /settings/llm-speech`, `null` — снять): его модель —
//! распознавание речи, сервис — с OpenAI-совместимым `/audio/transcriptions`.
//! Не выбрано или удалено — голос расшифровывает локальный сервис (`speech.rs`).
//!
//! Так же выбирают, чем озвучивать ответы в режиме «Общение» (`narrator_llm`;
//! `POST /settings/llm-narrator`), — сервис с `/audio/speech` и его голос. Без
//! подключения читает локальный голос: выбранный (`local_narrator`) или голос
//! стенда (`narration.rs`).
//!
//! Ключ наружу не отдаётся (`has_api_key`; админу — его последние символы). LLM из env не читается
//! вовсе (LLM_API_URL/LLM_API_KEY/LLM_MODEL и bootstrap нет): подключение на
//! стенде создаёт сид или админ вручную на странице «LLM».

use super::*;

/// Подключения с тем, что им поручено из голоса: `is_speech`, `narrator_voice`.
const CONNECTIONS: &str = "SELECT c.*, EXISTS (SELECT 1 FROM speech_llm s WHERE s.llm_id = c.id) \
     AS is_speech, (SELECT n.voice FROM narrator_llm n WHERE n.llm_id = c.id) \
     AS narrator_voice FROM llm_connections c";

impl PlatformStore {
    // === Методы для управления подключениями к LLM ===

    /// Создать подключение к LLM: название, url API, ключ доступа и модель.
    pub async fn create_llm_connection(
        &self,
        spec: &LlmConnectionSpec,
    ) -> Result<i64, sqlx::Error> {
        let result = sqlx::query(
            "INSERT INTO llm_connections (name, api_url, api_key, model, native_tools, max_tokens, temperature) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&spec.name)
        .bind(&spec.api_url)
        .bind(&spec.api_key)
        .bind(&spec.model_name)
        .bind(spec.native_tools)
        .bind(spec.max_tokens)
        .bind(spec.temperature)
        .execute(&self.pool)
        .await?;
        Ok(result.last_insert_rowid())
    }

    /// Изменить подключение: название, url API, ключ, модель. Возвращает false,
    /// если подключения нет.
    pub async fn update_llm_connection(
        &self,
        id: i64,
        spec: &LlmConnectionSpec,
    ) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            "UPDATE llm_connections SET name = ?, api_url = ?, api_key = ?, model = ?, native_tools = ?, max_tokens = ?, temperature = ? WHERE id = ?",
        )
        .bind(&spec.name)
        .bind(&spec.api_url)
        .bind(&spec.api_key)
        .bind(&spec.model_name)
        .bind(spec.native_tools)
        .bind(spec.max_tokens)
        .bind(spec.temperature)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Удалить подключение. Агенты, ссылавшиеся на него, остаются без
    /// подключения (`ON DELETE SET NULL`) и ходят к дефолтной LLM. Было
    /// дефолтным — дефолт исчезает вместе с ним.
    pub async fn delete_llm_connection(&self, id: i64) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("DELETE FROM llm_connections WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn get_llm_connection(&self, id: i64) -> Result<Option<LlmConnection>, sqlx::Error> {
        sqlx::query_as(&format!("{CONNECTIONS} WHERE c.id = ?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    pub async fn list_llm_connections(&self) -> Result<Vec<LlmConnection>, sqlx::Error> {
        sqlx::query_as(&format!("{CONNECTIONS} ORDER BY c.id"))
            .fetch_all(&self.pool)
            .await
    }

    /// Сделать подключение дефолтной LLM: дефолт снимается с остальных (одна
    /// дефолтная LLM). Возвращает false, если подключения нет.
    pub async fn set_default_llm(&self, id: i64) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE llm_connections SET is_default = 0 WHERE is_default = 1")
            .execute(&mut *tx)
            .await?;
        let result = sqlx::query("UPDATE llm_connections SET is_default = 1 WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(result.rows_affected() > 0)
    }

    /// Снять выбор дефолтной LLM: ни одна LLM не дефолтная, агенты без своего
    /// подключения остаются без LLM.
    pub async fn clear_default_llm(&self) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE llm_connections SET is_default = 0 WHERE is_default = 1")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Дефолтная LLM (одна). None — дефолт не выбран.
    pub async fn default_llm_connection(&self) -> Result<Option<LlmConnection>, sqlx::Error> {
        sqlx::query_as(&format!("{CONNECTIONS} WHERE c.is_default = 1"))
            .fetch_optional(&self.pool)
            .await
    }

    /// Выбрать подключение, которое расшифровывает голос (None — снять выбор).
    /// Возвращает false, если подключения нет: прежний выбор остаётся.
    pub async fn set_speech_llm(&self, id: Option<i64>) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM speech_llm")
            .execute(&mut *tx)
            .await?;
        if let Some(id) = id {
            let chosen = sqlx::query(
                "INSERT INTO speech_llm (id, llm_id) SELECT 1, id FROM llm_connections WHERE id = ?",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            if chosen.rows_affected() == 0 {
                return Ok(false);
            }
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Подключение, которое расшифровывает голос. None — не выбрано.
    pub async fn speech_llm(&self) -> Result<Option<LlmConnection>, sqlx::Error> {
        sqlx::query_as(&format!(
            "{CONNECTIONS} JOIN speech_llm chosen ON chosen.llm_id = c.id"
        ))
        .fetch_optional(&self.pool)
        .await
    }

    /// Выбрать подключение и голос для озвучки (None — снять выбор). Возвращает
    /// false, если подключения нет: прежний выбор остаётся.
    pub async fn set_narrator_llm(&self, choice: Option<(i64, &str)>) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM narrator_llm")
            .execute(&mut *tx)
            .await?;
        if let Some((id, voice)) = choice {
            let chosen = sqlx::query(
                "INSERT INTO narrator_llm (id, llm_id, voice) \
                 SELECT 1, id, ? FROM llm_connections WHERE id = ?",
            )
            .bind(voice)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            if chosen.rows_affected() == 0 {
                return Ok(false);
            }
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Подключение и голос для озвучки. None — не выбраны.
    pub async fn narrator_llm(&self) -> Result<Option<NarratorLlm>, sqlx::Error> {
        let llm: Option<LlmConnection> = sqlx::query_as(&format!(
            "{CONNECTIONS} JOIN narrator_llm chosen ON chosen.llm_id = c.id"
        ))
        .fetch_optional(&self.pool)
        .await?;
        Ok(llm.and_then(|llm| {
            let voice = llm.narrator_voice.clone()?;
            Some(NarratorLlm { llm, voice })
        }))
    }

    /// Выбрать локальный голос; подключение для озвучки при этом снимается.
    pub async fn set_local_narrator(&self, voice: &str) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM narrator_llm")
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT OR REPLACE INTO local_narrator (id, voice) VALUES (1, ?)")
            .bind(voice)
            .execute(&mut *tx)
            .await?;
        tx.commit().await
    }

    /// Выбранный локальный голос. None — не выбран.
    pub async fn local_narrator(&self) -> Result<Option<String>, sqlx::Error> {
        sqlx::query_scalar("SELECT voice FROM local_narrator")
            .fetch_optional(&self.pool)
            .await
    }
}
