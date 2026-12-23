//! Типы хранилища: задачи и трасса, human-запросы, проекты, наборы агентов,
//! каталог способностей, подключения к LLM и MCP-серверы. Поведение
//! (`impl TraceStore`) — в соседних файлах модуля, по доменам.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct TraceEntry {
    pub id: String,
    pub task_id: String,
    pub step: i32,
    pub entry_type: String,
    pub content: String,
    pub metadata: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TaskTrace {
    pub task_id: String,
    pub role: String,
    pub status: String,
    /// Токены LLM за задачу (сумма `usage` ответов; 0 — сервер их не отдал).
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub entries: Vec<TraceEntry>,
}

/// Pending-запрос человека, привязанный к сообщению-вопросу в чате: ответ —
/// «ответ на это сообщение», продолжение выполняет агент `agent_name` от
/// своего имени в чате `chat_id`.
#[derive(Debug, Clone, Serialize)]
pub struct HumanRequest {
    pub id: String,
    pub task_id: String,
    pub question: String,
    pub agent_name: String,
    pub chat_id: i64,
}

/// Проект: имя, команда, git-репозиторий в ядре (необязателен — проект
/// может состоять только из файлов и чатов) и необязательный внешний
/// репозиторий, который ведёт админ.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: i64,
    pub name: String,
    /// Команда проекта: её члены открывают сессии и пишут в чатах проекта.
    pub team_id: Option<i64>,
    /// Есть ли у проекта git-репозиторий в ядре (заводит админ).
    pub has_git: bool,
    /// Адрес внешнего репозитория (GitHub и т.п.).
    pub external_url: Option<String>,
    /// Ключ к внешнему репозиторию: наружу не отдаётся (write-only).
    pub external_key: Option<String>,
    /// Замороженный проект только читают: ничего в нём не меняется.
    pub frozen: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Агент — привязан к пользователю чата и отвечает на сообщения для него от
/// его имени. Пользователь про агента ничего не знает: связь живёт у агента
/// (`user_id`, у пользователя не больше одного агента). Способности — скиллы
/// из общего каталога (имя записи; агент всегда берёт последнее содержимое);
/// инструменты — список исполняемого в консоли станции, без версий; LLM —
/// выбранное подключение (llm_id), своей модели и температуры у агента нет.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentDef {
    pub id: i64,
    /// Пользователь, за которого отвечает агент.
    pub user_id: i64,
    pub description: String,
    pub tools: Vec<String>,
    pub max_iterations: u32,
    /// Подключение к LLM (см. llm_connections). Нет — дефолтная LLM.
    pub llm_id: Option<i64>,
    /// Данные агенту скиллы (имена записей каталога).
    pub skills: Vec<String>,
    /// MCP-серверы каталога, данные агенту (имена).
    pub mcp: Vec<String>,
    /// Выключенный агент не отвечает (замена человека, пока тот на месте).
    pub enabled: bool,
    /// Агент-админ: заходит на любую станцию от root и ведёт доступ к папкам.
    /// Флаг не зависит от прав пользователя агента.
    pub is_admin: bool,
}

/// Спек агента при создании/правке: всё, кроме id. Неизвестные имена скиллов
/// и MCP-серверов пропускаются.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSpec {
    pub user_id: i64,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tools: Vec<String>,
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
#[derive(Debug, PartialEq, Eq)]
pub enum AgentError {
    /// У пользователя уже есть агент (у пользователя не больше одного).
    UserTaken,
    Db(String),
}

impl From<sqlx::Error> for AgentError {
    fn from(e: sqlx::Error) -> Self {
        AgentError::Db(e.to_string())
    }
}

/// Член команды: пользователь чата. Ролей внутри команды нет — только
/// членство; состав ведёт глобальный админ.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamMember {
    pub user_id: i64,
}

/// Команда: её члены. У проекта одна команда, команда ведёт много проектов.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Team {
    pub id: i64,
    pub name: String,
    pub members: Vec<TeamMember>,
}

/// Отказ в правке состава команды.
#[derive(Debug, PartialEq, Eq)]
pub enum TeamError {
    /// Команды или члена команды нет.
    NotFound,
    /// Пользователь уже в команде.
    AlreadyMember,
    Db(String),
}

impl From<sqlx::Error> for TeamError {
    fn from(e: sqlx::Error) -> Self {
        TeamError::Db(e.to_string())
    }
}

/// Движение в составе команды: пользователя добавили или убрали.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TeamAction {
    Added,
    Removed,
}

impl TeamAction {
    pub fn as_str(self) -> &'static str {
        match self {
            TeamAction::Added => "added",
            TeamAction::Removed => "removed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "added" => Some(TeamAction::Added),
            "removed" => Some(TeamAction::Removed),
            _ => None,
        }
    }
}

/// Запись истории команды: кто (`actor`), когда и кого (`user`) добавил или
/// убрал. Имена фиксируются в момент правки — переименование учётки историю
/// не искажает.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamHistoryEntry {
    pub id: i64,
    pub action: TeamAction,
    pub user_id: i64,
    pub user_name: String,
    pub actor_id: i64,
    pub actor_name: String,
    pub created_at: DateTime<Utc>,
}

/// Что изменили в проекте (запись истории проекта).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProjectAction {
    Created,
    Renamed,
    Team,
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
}

impl ProjectAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Renamed => "renamed",
            Self::Team => "team",
            Self::Frozen => "frozen",
            Self::Unfrozen => "unfrozen",
            Self::GitCreated => "git_created",
            Self::External => "external",
            Self::Pushed => "pushed",
            Self::Pulled => "pulled",
            Self::VariableSet => "variable_set",
            Self::VariableDeleted => "variable_deleted",
            Self::SecretSet => "secret_set",
            Self::SecretDeleted => "secret_deleted",
        }
    }
}

/// Запись истории проекта: кто, когда и что изменил. `detail` — имя команды,
/// переменной, ветки и т.п.; значений переменных и секретов в истории нет.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectHistoryEntry {
    pub id: i64,
    pub action: String,
    pub detail: String,
    pub actor_id: i64,
    pub actor_name: String,
    pub created_at: DateTime<Utc>,
}

/// Подключение к LLM: название, url API, ключ доступа и модель. Агент набора
/// ссылается на подключение (llm_id); одно подключение отмечается дефолтным —
/// к нему ходят агенты без своего подключения. Имя поля model_name в API —
/// «model» зарезервировано базовым классом mobx-модели веб-клиента.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConnection {
    pub id: i64,
    pub name: String,
    pub api_url: String,
    pub api_key: Option<String>,
    pub model_name: String,
    pub is_default: bool,
    /// Нативный function calling (`tools` в API). false — запасной текстовый
    /// режим: команды в блоках ```bash, вопрос — маркер `[ASK_HUMAN]`.
    pub native_tools: bool,
    /// Предел токенов ответа (`max_tokens`); None — дефолт клиента.
    pub max_tokens: Option<i64>,
    /// Температура; None — дефолт клиента.
    pub temperature: Option<f64>,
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

pub(crate) fn default_native_tools() -> bool {
    true
}

/// MCP-сервер из каталога: агенты набора получают его инструменты по имени
/// (`agent_mcp_servers`). Транспорт `http` — Streamable HTTP по `url` (ключ —
/// `Authorization: Bearer`); `stdio` — процесс `command`, запускаемый в
/// воркстейшне агента (cwd — папка агента).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityKind {
    Skill,
    Shortcut,
}

impl CapabilityKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            CapabilityKind::Skill => "skill",
            CapabilityKind::Shortcut => "shortcut",
        }
    }
}

/// Действие в истории изменений записи каталога.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityAction {
    Create,
    Update,
    Rename,
    Delete,
}

impl CapabilityAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            CapabilityAction::Create => "create",
            CapabilityAction::Update => "update",
            CapabilityAction::Rename => "rename",
            CapabilityAction::Delete => "delete",
        }
    }
}

/// Одна запись истории изменения записи каталога: кто, когда и что сделал.
/// `content` — содержимое записи после действия: по соседним записям строится
/// дифф на странице истории.
#[derive(Debug, Clone, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityItem {
    pub id: i64,
    pub kind: CapabilityKind,
    pub name: String,
    pub content: String,
    /// Удалена ли запись (мягкое удаление): остаётся в списке «Удалённые».
    pub deleted: bool,
}
