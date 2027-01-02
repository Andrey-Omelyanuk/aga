//! Типы модели чата: пользователи, чаты, сообщения, станции,
//! команды чата и ошибки сессий и станций. Поведение (`impl ChatStore`) — в соседних
//! файлах модуля, по доменам.
//!
//! # Тип сообщения
//!
//! `messages.kind` — `text` или `step` (шаг работы агента: тело —
//! команда/вызов, `hidden` — вывод, `messages.tool_call` — вызов JSON-ом
//! `{"name","arguments"}`). Шаги никого не вызывают; по
//! ним контекст восстанавливает прошлые вызовы агента.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

use super::files::FileEntry;
use super::schedule::Run;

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

/// Что видно в чате вместо ключа или пароля, который человек ввёл в защищённое поле.
/// Звёздочки — кодом: одни они в Markdown — горизонтальная черта.
pub const HIDDEN_ANSWER: &str = "`***`";

/// Вид пользователя: человек из Keycloak, бот (заведён админом прямо в aga,
/// без своей учётки в Keycloak) или аноним-суперпользователь (без SSO).
pub const USER_HUMAN: &str = "human";
pub const USER_BOT: &str = "bot";

/// Пользователь aga. Имя уникально среди всех пользователей (люди и боты) —
/// по нему `@имя` находит адресата. Деактивированный (`active = false`)
/// входит и читает, но никуда не пишет — и его агент молчит. Забаненному (`banned`)
/// закрыт вход по паролю: его подряд вводили неверно (`MAX_FAILED_LOGINS`).
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ChatUser {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub is_super_user: bool,
    pub sso_subject: Option<String>,
    pub active: bool,
    pub banned: bool,
    pub created_at: DateTime<Utc>,
}

/// Отказ в заведении пользователя.
#[derive(Debug, thiserror::Error)]
pub enum UserError {
    #[error("имя занято другим пользователем")]
    NameTaken,
    #[error("база данных: {0}")]
    Db(sqlx::Error),
}

/// Уникально у пользователя только имя.
impl From<sqlx::Error> for UserError {
    fn from(e: sqlx::Error) -> Self {
        match e.as_database_error() {
            Some(db) if db.is_unique_violation() => Self::NameTaken,
            _ => Self::Db(e),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Chat {
    pub id: i64,
    pub root_id: i64,
    pub parent_id: Option<i64>,
    pub level: i32,
    pub title: Option<String>,
    /// Сообщение, от которого началась нить (дочерний чат). У корневых чатов
    /// (сессий) — None; заголовок нити живёт не здесь, а на её
    /// первом сообщении.
    pub start_message_id: Option<i64>,
    pub created_by_id: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// `OPEN` или `CLOSED` — в архиве.
    pub state: String,
    /// Проект чата (в БД — у сессии корневого чата); None — закрытый чат прежней
    /// версии, который ещё не перенесён в проект настроек.
    pub project_id: Option<i64>,
    /// Закрытый чат — чат проекта настроек: его видят только суперпользователи
    /// (`access::can_read`). Не путать с архивом (`state`): он
    /// запрещает писать, а не читать.
    pub is_private: bool,
    /// Автора чата убрали из всех команд проекта: чат только читают, пока его не
    /// вернут (`chats.rs`).
    pub frozen: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Message {
    pub id: i64,
    pub chat_id: i64,
    pub parent_id: Option<i64>,
    pub author_id: i64,
    pub created_at: DateTime<Utc>,
    /// Заголовок нити: задаётся на первом сообщении нити при её начале.
    /// Обычные сообщения заголовка не несут.
    pub title: Option<String>,
    /// Сообщение в родительском чате, отправленное из нити в родителя: копия
    /// сообщения нити со ссылкой на сообщение, от которого нить началась.
    pub thread_of_id: Option<i64>,
    pub body: String,
    /// Скрытая часть сообщения — заметка, которую не видно в ленте, пока её не
    /// развернут. Заполняется не вводом, а сокращениями: при отправке каждое
    /// слово `/имя` добавляет в `hidden` текст, привязанный к имени. Агент получает
    /// его вместе с сообщением, кроме бота-админа в закрытом чате (`context.rs`).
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
    /// Появилось по расписанию (`chat/schedule.rs`), а не набрано автором.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scheduled: bool,
    /// Отчёт о прогоне по расписанию: нить задачи. По `thread_of_id` её не узнать —
    /// от одной просьбы бывает несколько задач.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_thread_id: Option<i64>,
    /// Кому слышна запись этого ответа (`chat/talk.rs`).
    #[sqlx(skip)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heard_by: Vec<i64>,
    /// Прикреплённые файлы, в порядке прикрепления (`chat/files.rs`).
    #[sqlx(skip)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileEntry>,
}

/// Сообщение для отправки. Просто текст человека — `"текст".into()`, остальное
/// задаётся полями поверх `..Default::default()`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NewMessage<'a> {
    pub body: &'a str,
    pub hidden: &'a str,
    /// Сообщение, на которое это отвечает.
    pub parent_id: Option<i64>,
    /// Пишет агент, а не человек (`origin`).
    pub by_agent: bool,
    /// Вызов инструмента JSON-ом: с ним сообщение — шаг работы (`kind`).
    pub tool_call: Option<&'a str>,
    /// Заголовок нити — у её первого сообщения.
    pub title: Option<&'a str>,
    /// Сообщение, от которого началась нить, — у копии из нити в родителе.
    pub thread_of_id: Option<i64>,
    /// Файлы, загруженные к этому сообщению (`ChatStore::upload`).
    pub uploads: &'a [i64],
    /// Какие из `uploads` — записи голоса, чей текст уже в `body`: агент их не видит.
    pub voices: &'a [i64],
    /// Отправлено из режима «Общение»: ответ дежурного автор услышит.
    pub talk: bool,
    /// Кому слышен этот ответ агента.
    pub heard_by: &'a [i64],
    /// Сообщения, чьи файлы несёт и это, — у копии из нити в родителе.
    pub files_of: &'a [i64],
    /// Запуск задачи по расписанию: отмечается вместе с сообщением.
    pub run: Option<Run>,
}

impl<'a> From<&'a str> for NewMessage<'a> {
    fn from(body: &'a str) -> Self {
        Self {
            body,
            ..Self::default()
        }
    }
}

/// Станция (воркстейшн): под/контейнер. Держателя и гостей нет; работают на ней
/// агенты команды, которой она выделена, — в выданных папках, от своего пользователя
/// станции — и бот-админ от root, когда его зовут в чате её проекта.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Workstation {
    pub id: i64,
    pub name: String,
    pub state: String,
    /// Что на станции стоит и для чего она годится.
    pub description: String,
    pub created_at: DateTime<Utc>,
    /// Команда, которой станция выделена; None — ничья.
    pub team_id: Option<i64>,
    /// Имя её пода: в наборе стенда — `ws-<id>`, у поднятой отдельно — `ws-<id>-0`.
    pub pod: String,
}

/// Чем пользователь-агент работает на станции: от этого зависит, как идут его
/// команды.
#[derive(Debug, Clone, PartialEq)]
pub enum StationAccess {
    /// Бот-админ — полный доступ через root.
    Admin,
    /// Обычный агент — только в выданных папках, от своего пользователя станции
    /// (по нему — `user_id`, пользователь агента).
    Folders { user_id: i64, folders: Vec<String> },
}

/// Команда, распознанная в теле сообщения. Команды — это обычные сообщения,
/// на которые есть дополнительная реакция.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatCommand {
    End,
}

/// Ошибки архива, возврата и удаления чата.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("чат не найден")]
    NotFound,
    #[error("чатом распоряжается его владелец или админ, замороженным — только админ")]
    Forbidden,
    #[error("удалить можно только чат из архива")]
    NotArchived,
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}

/// Предел описания станции, символов: оно уходит модели при каждом запуске
/// каждого агента.
pub const MAX_STATION_DESCRIPTION: usize = 1000;

/// Отказы в действиях со станцией. Текст уходит агенту результатом
/// инструмента — он должен понять причину и что делать дальше.
#[derive(Debug, thiserror::Error)]
pub enum StationError {
    #[error("станция не найдена")]
    NotFound,
    #[error("станция не готова (состояние: {0})")]
    NotReady(String),
    #[error("станция не выделена твоей команде")]
    OtherTeam,
    #[error("нет выданного доступа к папкам этой станции")]
    NotYours,
    #[error("недопустимая папка: {0}")]
    BadFolder(String),
    #[error("участник @{0} не найден")]
    UnknownUser(String),
    #[error(
        "описание не записано: в нём {0} символов, а можно не больше {max} — его читает каждый \
         агент при каждом запуске",
        max = MAX_STATION_DESCRIPTION
    )]
    LongDescription(usize),
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}

/// Переменная в окружении станции. `project_id` — проект, от которого она
/// передана.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct StationVar {
    pub workstation_id: i64,
    pub project_id: i64,
    pub name: String,
    pub value: String,
}
