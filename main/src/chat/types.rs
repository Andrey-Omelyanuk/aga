//! Типы модели чата: пользователи, чаты, сообщения, артефакты, станции,
//! команды чата и ошибки сессий и станций. Поведение (`impl ChatStore`) — в соседних
//! файлах модуля, по доменам.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Глубина дерева чатов (вложенность нитей) по умолчанию; env
/// `AGA_MAX_THREAD_DEPTH`.
pub const DEFAULT_MAX_CHAT_LEVEL: i32 = 10;
/// Сообщений в одной нити по умолчанию (корневые чаты не ограничены); env
/// `AGA_MAX_THREAD_MESSAGES`. Вместе с глубиной — предохранитель от
/// бесконечных переписок участников в нитях.
pub const DEFAULT_MAX_THREAD_MESSAGES: i64 = 100;
/// Сколько сообщений агентов подряд (без реплики человека) ещё вызывают
/// других агентов; env `AGA_MAX_AGENT_CHAIN`. Предохранитель от бесконечного
/// пинг-понга агентов — в том числе в корневом чате, где лимитов нитей нет.
pub const DEFAULT_MAX_AGENT_CHAIN: i64 = 20;

/// Положительное число из env-значения, иначе — дефолт (нет, пусто, мусор, ≤0).
pub(super) fn limit_from(value: Option<&str>, default: i64) -> i64 {
    value
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(default)
}

/// Предел вложенности нитей (`AGA_MAX_THREAD_DEPTH`, читается один раз).
pub fn max_chat_level() -> i32 {
    static LEVEL: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    *LEVEL.get_or_init(|| {
        let v = std::env::var("AGA_MAX_THREAD_DEPTH").ok();
        limit_from(v.as_deref(), DEFAULT_MAX_CHAT_LEVEL as i64).min(i32::MAX as i64) as i32
    })
}

/// Предел сообщений в нити (`AGA_MAX_THREAD_MESSAGES`, читается один раз).
pub fn max_thread_messages() -> i64 {
    static MESSAGES: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *MESSAGES.get_or_init(|| {
        let v = std::env::var("AGA_MAX_THREAD_MESSAGES").ok();
        limit_from(v.as_deref(), DEFAULT_MAX_THREAD_MESSAGES)
    })
}

/// Предел цепочки сообщений агентов без человека (`AGA_MAX_AGENT_CHAIN`,
/// читается один раз).
pub fn max_agent_chain() -> i64 {
    static CHAIN: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *CHAIN.get_or_init(|| {
        let v = std::env::var("AGA_MAX_AGENT_CHAIN").ok();
        limit_from(v.as_deref(), DEFAULT_MAX_AGENT_CHAIN)
    })
}

/// Вид сообщения: обычный текст или шаг работы (вызов инструмента: тело —
/// команда, скрытая часть — вывод, `tool_call` — вызов JSON-ом).
pub const KIND_TEXT: &str = "text";
pub const KIND_STEP: &str = "step";

/// Вид пользователя: человек из Keycloak, бот (заведён админом прямо в aga,
/// без своей учётки в Keycloak) или аноним-суперпользователь (без SSO).
pub const USER_HUMAN: &str = "human";
pub const USER_BOT: &str = "bot";

/// Пользователь aga. Имя уникально среди всех пользователей (люди и боты) —
/// по нему `@имя` находит адресата. Деактивированный (`active = false`)
/// входит и читает, но никуда не пишет — и его агент молчит.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatUser {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub is_super_user: bool,
    pub sso_subject: Option<String>,
    pub role: Option<String>,
    pub active: bool,
    pub created_at: DateTime<Utc>,
}

/// Отказ в заведении бота.
#[derive(Debug, thiserror::Error)]
pub enum UserError {
    #[error("имя занято другим пользователем")]
    NameTaken,
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chat {
    pub id: i64,
    pub root_id: i64,
    pub parent_id: Option<i64>,
    pub level: i32,
    pub title: Option<String>,
    /// Сообщение, от которого началась нить (дочерний чат). У корневых чатов
    /// (сессий, общих чатов) — None; заголовок нити живёт не здесь, а на её
    /// первом сообщении.
    pub start_message_id: Option<i64>,
    pub created_by_id: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub state: String,
    /// Проект корневого чата-сессии (в БД живёт в `sessions`). У общих чатов
    /// и нитей — 0. Станции у сессии нет: станции под работу занимают агенты.
    pub project_id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct ChatParticipant {
    pub chat_id: i64,
    pub chat_user_id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: i64,
    pub chat_id: i64,
    pub parent_id: Option<i64>,
    pub author_id: i64,
    pub shared_by_id: Option<i64>,
    pub share_of_id: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub last_message_id: Option<i64>,
    /// Заголовок нити: задаётся на первом сообщении нити при её начале.
    /// Обычные сообщения заголовка не несут.
    pub title: Option<String>,
    /// Сообщение в родительском чате, отправленное из нити в родителя: копия
    /// сообщения нити со ссылкой на сообщение, от которого нить началась.
    pub thread_of_id: Option<i64>,
    pub body: String,
    /// Скрытая часть сообщения — заметка, которую не видно в ленте, пока её не
    /// развернут. Заполняется не вводом, а сокращениями: при отправке каждое
    /// слово `/имя` добавляет в `hidden` текст, привязанный к имени. В контекст
    /// агентов (LLM) не уходит.
    pub hidden: String,
    /// Источник сообщения: 'user' — набрано человеком, иначе — кем сообщение
    /// записано (ответ агент-процесса пишет 'agent'). Чат это поле не
    /// интерпретирует — оно нейтральное; различает источники подписчик
    /// (`runtime.rs`), чтобы не реагировать на записи, сделанные не человеком.
    pub origin: String,
    /// Вид сообщения: `text` или `step` (шаг работы с инструментом).
    pub kind: String,
    /// Вызов инструмента шага JSON-ом (`{"name", "arguments"}`); у текста — None.
    pub tool_call: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: i64,
    pub message_id: i64,
    pub kind: String,
    pub title: Option<String>,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

/// Станция (воркстейшн): под/контейнер, который поднимает человек. Агенты
/// занимают её под дело: у станции один держатель (хозяин — команды от root,
/// пишет куда угодно), он пускает гостей — каждому свою папку на запись.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Workstation {
    pub id: i64,
    pub name: String,
    pub state: String,
    /// Имя k8s-Secret, который при подъёме монтируется в ws (секреты для
    /// сторонних CLI). Живёт в кластере, в БД храним только имя.
    pub secret: Option<String>,
    /// Что на станции стоит и для чего она годится — пишет держатель, по
    /// описанию станцию выбирают следующие.
    pub description: String,
    /// Держатель — пользователь, которого обслуживает занявший агент; None —
    /// станция свободна.
    pub holder_id: Option<i64>,
    pub holder_name: Option<String>,
    /// Вид держателя (`human`/`bot`): интерфейс помечает ботов значком.
    pub holder_kind: Option<String>,
    /// Гости держателя: работают на станции наравне с ним.
    pub guests: Vec<StationGuest>,
    /// Проект, под который станцию заняли (проект чата, где агент её занял):
    /// его переменные и секреты — в окружении станции. Нет — станция без
    /// проекта (занята в чате без проекта или свободна).
    pub project_id: Option<i64>,
    /// Имя проекта станции — подставляет тот, кто знает проекты (сервер,
    /// рантайм); из БД чата не читается.
    pub project_name: Option<String>,
    /// Чат, где станцию заняли (или куда её передали): туда держателю
    /// приходит сообщение об изменении переменных и секретов проекта.
    pub taken_chat_id: Option<i64>,
    pub created_at: DateTime<Utc>,
}

/// Гость станции: работает на ней наравне с держателем, папок нет.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StationGuest {
    pub user_id: i64,
    pub name: String,
    /// Вид гостя (`human`/`bot`).
    pub kind: String,
}

/// Кем пользователь приходится станции: от этого зависит, как идут его команды.
#[derive(Debug, Clone, PartialEq)]
pub enum StationAccess {
    /// Держатель — хозяин станции и ведёт доступ к ней.
    Holder,
    /// Гость — тоже хозяин на станции, но доступ к ней не ведёт.
    Guest,
}

/// Команда, распознанная в теле сообщения. Команды — это обычные сообщения,
/// на которые есть дополнительная реакция.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatCommand {
    Invite(String),
    Kick(String),
    End,
}

/// Ошибки закрытия сессии.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("сессия не найдена")]
    NotFound,
    #[error("закрыть сессию может только её владелец")]
    Forbidden,
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}

/// Отказы в действиях со станцией. Текст уходит агенту результатом
/// инструмента — он должен понять причину и что делать дальше.
#[derive(Debug, thiserror::Error)]
pub enum StationError {
    #[error("станция не найдена")]
    NotFound,
    #[error("станция не готова (состояние: {0})")]
    NotReady(String),
    #[error("станция занята: держатель @{holder}")]
    Busy { holder: String },
    #[error("это не твоя станция: действие доступно только держателю")]
    NotHolder,
    #[error("на этой станции ты не держатель и не гость")]
    NotYours,
    #[error("ты не гость этой станции")]
    NotGuest,
    #[error("участник @{0} не найден")]
    UnknownUser(String),
    #[error("нельзя передать или выдать станцию самому себе")]
    SelfTarget,
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}
