//! Типы платформы: проекты, команды, агенты, каталог способностей, подключения
//! к LLM и MCP-серверы. Поведение (`impl PlatformStore`) — в соседних файлах.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

/// Проект: имя, команды, git-репозиторий в ядре (необязателен — проект
/// может состоять только из файлов и чатов) и необязательный внешний
/// репозиторий, который ведёт админ.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Project {
    pub id: i64,
    pub name: String,
    /// Команды проекта: их члены открывают сессии и пишут в чатах проекта.
    #[sqlx(skip)]
    pub team_ids: Vec<i64>,
    /// Есть ли у проекта git-репозиторий в ядре (заводит админ).
    pub has_git: bool,
    /// Адрес внешнего репозитория (GitHub и т.п.).
    pub external_url: Option<String>,
    /// Ключ к внешнему репозиторию: наружу не отдаётся (write-only).
    pub external_key: Option<String>,
    /// Замороженный проект только читают: ничего в нём не меняется.
    pub frozen: bool,
    /// Проект настроек: команд у него нет, видят его только суперпользователи и
    /// бот-админ (`access::can_read_project`).
    pub is_settings: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Агент — привязан к пользователю чата и отвечает на сообщения для него от
/// его имени. Пользователь про агента ничего не знает: связь живёт у агента
/// (`user_id`, у пользователя не больше одного агента). Способности — скиллы
/// из общего каталога (имя записи; агент всегда берёт последнее содержимое);
/// LLM — выбранное подключение (llm_id), своей модели и температуры у агента
/// нет. Что агенту можно на станции, решают его права там, а не настройки.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AgentDef {
    pub id: i64,
    /// Пользователь, за которого отвечает агент.
    pub user_id: i64,
    pub description: String,
    pub max_iterations: u32,
    /// Подключение к LLM (см. llm_connections). Нет — дефолтная LLM.
    pub llm_id: Option<i64>,
    /// Данные агенту скиллы (имена записей каталога).
    #[sqlx(skip)]
    pub skills: Vec<String>,
    /// MCP-серверы каталога, данные агенту (имена).
    #[sqlx(skip)]
    pub mcp: Vec<String>,
    /// Выключенный агент не отвечает (замена человека, пока тот на месте).
    pub enabled: bool,
    /// Бот-админ — один на стенд, всегда на боте. Что ему можно, зависит от чата
    /// (`access.rs`).
    pub is_admin: bool,
    /// Дежурный: отвечает на сообщения без обращения; всегда на боте.
    pub is_duty: bool,
}

/// Спек агента при создании/правке: всё, кроме id. Неизвестные имена скиллов
/// и MCP-серверов пропускаются.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSpec {
    pub user_id: i64,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_max_iterations")]
    pub max_iterations: u32,
    #[serde(default)]
    pub llm_id: Option<i64>,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub mcp: Vec<String>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_max_iterations() -> u32 {
    3
}

fn default_enabled() -> bool {
    true
}

/// Отказ в сохранении агента.
#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("у пользователя уже есть агент")]
    UserTaken,
    #[error("база данных: {0}")]
    Db(sqlx::Error),
}

/// Уникален у агента только пользователь.
impl From<sqlx::Error> for AgentError {
    fn from(e: sqlx::Error) -> Self {
        match e.as_database_error() {
            Some(db) if db.is_unique_violation() => Self::UserTaken,
            _ => Self::Db(e),
        }
    }
}

/// Команда. Ведёт много проектов, у проекта — одна или несколько команд.
#[derive(Debug, Clone, FromRow)]
pub struct Team {
    pub id: i64,
    pub name: String,
    /// Пользователи — члены команды: ролей внутри неё нет, состав ведёт
    /// глобальный админ.
    #[sqlx(skip)]
    pub members: Vec<i64>,
}

/// Отказ в правке состава команды.
#[derive(Debug, thiserror::Error)]
pub enum TeamError {
    #[error("команды или её члена нет")]
    NotFound,
    #[error("пользователь уже в команде")]
    AlreadyMember,
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}

/// Движение в составе команды: пользователя добавили или убрали.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(rename_all = "lowercase")]
pub enum TeamAction {
    Added,
    Removed,
}

/// Запись истории команды: кто (`actor`), когда и кого (`user`) добавил или
/// убрал. Имена фиксируются в момент правки — переименование учётки историю
/// не искажает.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct TeamHistoryEntry {
    pub id: i64,
    pub action: TeamAction,
    pub user_id: i64,
    pub user_name: String,
    pub actor_id: i64,
    pub actor_name: String,
    /// Кто попросил, если правил бот-админ.
    pub asked_by_name: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Что изменили в проекте (запись истории проекта).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum ProjectAction {
    Created,
    Renamed,
    TeamAdded,
    TeamRemoved,
    Frozen,
    Unfrozen,
    GitCreated,
    External,
    Pushed,
    Pulled,
    VariableSet,
    VariableDeleted,
    SecretSet,
    SecretDeleted,
    AppPublished,
    AppUnpublished,
}

/// Запись истории проекта: кто, когда и что изменил. `detail` — имя команды,
/// переменной, ветки и т.п.; значений переменных и секретов в истории нет.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct ProjectHistoryEntry {
    pub id: i64,
    pub action: ProjectAction,
    pub detail: String,
    pub actor_id: i64,
    pub actor_name: String,
    /// Кто попросил, если правил бот-админ.
    pub asked_by_name: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Подключение к LLM: название, url API, ключ доступа и модель. Агент набора
/// ссылается на подключение (llm_id); одно подключение отмечается дефолтным —
/// к нему ходят агенты без своего подключения. Имя поля model_name в API —
/// «model» зарезервировано базовым классом mobx-модели веб-клиента.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct LlmConnection {
    pub id: i64,
    pub name: String,
    pub api_url: String,
    pub api_key: Option<String>,
    #[sqlx(rename = "model")]
    pub model_name: String,
    pub is_default: bool,
    /// Расшифровывает голос (`speech_llm`).
    pub is_speech: bool,
    /// Озвучивает ответы этим голосом (`narrator_llm`); None — не выбрано.
    pub narrator_voice: Option<String>,
    /// Нативный function calling (`tools` в API). false — запасной текстовый
    /// режим: команды в блоках ```bash, вопрос — маркер `[ASK_HUMAN]`.
    pub native_tools: bool,
    /// Предел токенов ответа (`max_tokens`); None — сколько может модель.
    pub max_tokens: Option<i64>,
    /// Температура; None — дефолт клиента.
    pub temperature: Option<f64>,
}

/// Чем озвучивать ответы в режиме «Общение».
#[derive(Debug, Clone)]
pub struct NarratorLlm {
    pub llm: LlmConnection,
    pub voice: String,
}

/// Спек подключения при создании/обновлении: название, url API, ключ, модель.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConnectionSpec {
    pub name: String,
    pub api_url: String,
    pub api_key: Option<String>,
    pub model_name: String,
    #[serde(default = "default_native_tools")]
    pub native_tools: bool,
    #[serde(default)]
    pub max_tokens: Option<i64>,
    #[serde(default)]
    pub temperature: Option<f64>,
}

impl LlmConnectionSpec {
    /// Ошибка заполнения: пределы ответа и температуры.
    pub fn validate(&self) -> Result<(), String> {
        let tokens_ok = self.max_tokens.is_none_or(|t| (1..=1_000_000).contains(&t));
        let temperature_ok = self.temperature.is_none_or(|t| (0.0..=2.0).contains(&t));
        match tokens_ok && temperature_ok {
            true => Ok(()),
            false => Err("max_tokens — от 1 до 1000000, temperature — от 0 до 2".into()),
        }
    }
}

pub(crate) fn default_native_tools() -> bool {
    true
}

/// Ключ без середины (`sk-proj-9f3c…a1b2`): по нему админ и бот-админ узнают, какой
/// ключ задан. Видны оба края: одни сервисы показывают в своей панели начало ключа,
/// другие — конец. Чем ключ короче, тем меньше видно: края выдали бы заметную его часть.
pub fn key_hint(key: Option<&str>) -> Option<String> {
    let key: Vec<char> = key?.trim().chars().collect();
    let (start, end) = match key.len() {
        0..=11 => return None,
        12..=31 => (0, 4),
        _ => (12, 4),
    };
    let text = |part: &[char]| part.iter().collect::<String>();
    let (start, end) = (&key[..start], &key[key.len() - end..]);
    Some(format!("{}…{}", text(start), text(end)))
}

/// MCP-сервер из каталога: агенты набора получают его инструменты по имени
/// (`agent_mcp_servers`). Транспорт `http` — Streamable HTTP по `url` (ключ —
/// `Authorization: Bearer`); `stdio` — процесс `command`, запускаемый в
/// воркстейшне агента (cwd — папка агента).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, FromRow)]
pub struct McpServer {
    pub id: i64,
    pub name: String,
    pub transport: String,
    pub url: String,
    pub command: String,
    pub api_key: Option<String>,
}

/// Спек MCP-сервера при создании/обновлении.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerSpec {
    pub name: String,
    pub transport: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub api_key: Option<String>,
}

impl McpServerSpec {
    /// Ошибка заполнения: имя непустое, транспорт `http` (нужен url) или
    /// `stdio` (нужна команда).
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("имя MCP-сервера пустое".into());
        }
        match self.transport.as_str() {
            "http" if self.url.trim().is_empty() => Err("у http-сервера нет url".into()),
            "stdio" if self.command.trim().is_empty() => Err("у stdio-сервера нет команды".into()),
            "http" | "stdio" => Ok(()),
            other => Err(format!("неизвестный транспорт `{other}` (http или stdio)")),
        }
    }
}

/// Вид записи каталога: скилл или сокращение. Скиллы даются агентам;
/// сокращения агентам не даются — это текст, который вставляется
/// в скрытую часть сообщения по слову `/имя`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(rename_all = "lowercase")]
pub enum CapabilityKind {
    Skill,
    Shortcut,
}

/// Действие в истории изменений записи каталога.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(rename_all = "lowercase")]
pub enum CapabilityAction {
    Create,
    Update,
    Rename,
    Delete,
}

/// Одна запись истории изменения записи каталога: кто, когда и что сделал.
/// `content` — содержимое записи после действия: по соседним записям строится
/// дифф на странице истории.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CapabilityHistoryEntry {
    pub id: i64,
    pub action: CapabilityAction,
    pub actor_id: i64,
    pub actor_name: String,
    pub created_at: DateTime<Utc>,
    pub detail: Option<String>,
    pub content: String,
}

/// Запись каталога способностей с единственным текущим содержимым.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CapabilityItem {
    pub id: i64,
    pub kind: CapabilityKind,
    pub name: String,
    pub content: String,
    /// Удалена ли запись (мягкое удаление): остаётся в списке «Удалённые».
    pub deleted: bool,
}
