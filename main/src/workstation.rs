//! Станция для агента: способ исполнения команд (`kubectl exec`), место команды (станция
//! и доступ к её папкам) и инструменты управления станциями. Сами станции (папки доступа, описание) живут в
//! модели чата; рантайм даёт агенту `Stations` — агент про БД и чат не знает.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::agent::Executor;
use crate::chat::StationAccess;
use crate::cluster::Cluster;
use crate::scope::CoreAccess;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Где выполнить команду агента: способ исполнения (под станции), доступ
/// агента (админ — root; обычный — только выданные папки) и доступ команды к
/// ресурсам ядра.
#[derive(Debug, Clone)]
pub struct Placement {
    pub executor: Executor,
    pub access: StationAccess,
    /// Доступ команды к ядру (git проектов) от имени пользователя агента;
    /// None — адрес ядра для станций не задан (`AGA_STATION_CORE_URL`).
    pub core: Option<CoreAccess>,
    /// Отзыв доступа: срабатывает, когда место команды отброшено — команда
    /// кончилась, и выданный ей доступ больше не действует. Поле не читают:
    /// оно держится ради `Drop`.
    #[allow(dead_code)]
    pub revoke: Option<Arc<OnDrop>>,
    /// Значения секретов, переданных на станцию: в выводе команды они
    /// закрываются `***` — в чате, для модели и в трассе.
    pub secrets: Vec<String>,
}

/// Действие при отбрасывании: отзыв доступа команды к ядру.
pub struct OnDrop(std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>);

impl OnDrop {
    pub fn new(action: impl FnOnce() + Send + 'static) -> Self {
        Self(std::sync::Mutex::new(Some(Box::new(action))))
    }
}

impl Drop for OnDrop {
    fn drop(&mut self) {
        if let Some(action) = self.0.lock().ok().and_then(|mut a| a.take()) {
            action();
        }
    }
}

impl std::fmt::Debug for OnDrop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OnDrop")
    }
}

/// Чем кончился вызов инструмента станций.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Результат (или отказ) — модели.
    Text(String),
    /// Дело начнётся только с согласия человека: вопрос уходит в чат, прогон
    /// ждёт ответа. Выполнит его рантайм тем же вызовом, а не модель.
    Confirm(String),
    /// Делу нужен ключ или пароль: человек введёт его в защищённое поле под
    /// вопросом. Выполнит тоже рантайм — модель значения не увидит.
    Secret(String),
}

/// Станции агента. Реализует рантайм от имени пользователя, которого
/// обслуживает агент.
pub trait Stations: Send + Sync {
    /// Место команды на станции из вызова: бот-админ — root на станциях команд проекта;
    /// обычный агент — только в выданных ему папках.
    fn place(&self, station: String) -> BoxFuture<Result<Placement, String>>;
    /// Станция для stdio MCP-серверов агента: первая готовая станция, где
    /// агент работает; нет — причина.
    fn mcp_place(&self) -> BoxFuture<Result<Placement, String>>;
    /// Инструменты для модели (нативный режим): `shell` и управление станциями.
    fn tools(&self) -> Vec<serde_json::Value> {
        agent_tool_specs()
    }
    /// Вызов инструмента из `tools`, кроме `shell`.
    fn call(&self, tool: String, args: serde_json::Value) -> BoxFuture<Reply>;
}

/// Инструменты станций (нативный режим). Инструменты выдачи доступа,
/// настройки и перезапуска доступны только боту-админу.
pub const STATION_TOOLS: &[&str] = &[
    "stations",
    "add_station",
    "install_project",
    "grant_station_folder",
    "revoke_station_folder",
    "describe_station",
    "apply_station_variable",
    "apply_station_secret",
    "restart_station",
    "publish_app",
    "unpublish_app",
    "published_apps",
];

/// Инструменты внешнего репозитория (оригинала) проекта. Только у бота-админа:
/// обычному агенту они не показываются — о внешнем репозитории он не знает.
pub const EXTERNAL_TOOLS: &[&str] = &["external_repo", "push_external", "pull_external"];

/// Строковый аргумент инструмента (обрезанный, непустой).
pub fn str_arg<'a>(args: &'a serde_json::Value, name: &str) -> Option<&'a str> {
    args.get(name)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// Описание инструмента для модели (OpenAI-compatible `tools`).
pub fn tool(
    name: &str,
    description: &str,
    props: serde_json::Value,
    required: &[&str],
) -> serde_json::Value {
    serde_json::json!({
        "type": "function",
        "function": {
            "name": name,
            "description": description,
            "parameters": {"type": "object", "properties": props, "required": required}
        }
    })
}

const AGENT_SHELL: &str = "Выполнить команду bash на станции: доступна любая программа, которая \
    там установлена. Работаешь ты в выданных тебе папках от своего пользователя станции, без root.";
const ADMIN_SHELL: &str = "Выполнить команду bash на станции команды этого проекта: от root, cwd \
    /work. Код проекта (/work/project) открыт только на чтение: пишут его боты команды.";

/// Инструмент `shell`: `what` — где и от кого идут команды этого агента.
pub fn shell_spec(what: &str, station: &str) -> serde_json::Value {
    tool(
        "shell",
        &format!(
            "{what} Каждый вызов — новый bash: cd и переменные прошлого не сохраняются. \
             Возвращает stdout, stderr и код выхода."
        ),
        serde_json::json!({
            "command": {"type": "string", "description": "Команда или скрипт bash"},
            "station": {"type": "string", "description": station}
        }),
        &["command", "station"],
    )
}

/// `shell` и инструменты станций обычного агента.
pub fn agent_tool_specs() -> Vec<serde_json::Value> {
    let mut specs = vec![shell_spec(AGENT_SHELL, "Станция: ws-<номер>")];
    specs.extend(station_tool_specs());
    specs
}

/// То же бота-админа в чате проекта: у него ещё установка проекта и свободные станции.
pub fn admin_tool_specs() -> Vec<serde_json::Value> {
    let mut specs = vec![shell_spec(ADMIN_SHELL, "Станция: ws-<номер>")];
    specs.extend(station_tool_specs());
    specs.push(tool(
        "install_project",
        "Поставить проект этого чата на станцию: код из его git — в /work/project, папка сразу \
         открыта ботам её команды. Уже стоит — доступ выдаётся заново, код не меняется. Стоит \
         другой проект — будет отказ с причиной. Сам не клонируй.",
        serde_json::json!({
            "station": {"type": "string", "description": "Станция: ws-<номер>"}
        }),
        &["station"],
    ));
    specs.push(tool(
        "add_station",
        "Выделить команде этого проекта свободную станцию. Только по просьбе администратора aga: \
         просьбу остальных aga отклонит. Свободных станций в списке не видно; занятую другой \
         командой отсюда не передать.",
        serde_json::json!({
            "station": {
                "type": "string",
                "description": "Свободная станция: ws-<номер>; не назвали — aga выберет сама"
            },
            "team": {
                "type": "string",
                "description": "Команда проекта; нужна, только если их несколько"
            }
        }),
        &[],
    ));
    specs
}

/// Описания инструментов станций (OpenAI-compatible `tools`).
fn station_tool_specs() -> Vec<serde_json::Value> {
    let station = serde_json::json!({"type": "string", "description": "Станция: ws-<номер>"});
    vec![
        tool(
            "stations",
            "Свежий список станций твоих команд: имя (ws-<номер>), состояние, описание и \
             выданные тебе папки. На начало работы он уже есть в инструкции.",
            serde_json::json!({}),
            &[],
        ),
        tool(
            "grant_station_folder",
            "Только бот-админ: выдать агенту участника доступ к папке станции (все дочерние \
             папки тоже). Участник — член команды, которой выделена станция. Папка — абсолютный путь в любом месте станции, она уже должна там быть. \
             Повторная выдача чинит права на файлы, которые перенесли в папку.",
            serde_json::json!({
                "station": station,
                "agent": {"type": "string", "description": "Имя участника (@имя)"},
                "folder": {"type": "string", "description": "Абсолютный путь папки станции"}
            }),
            &["station", "agent", "folder"],
        ),
        tool(
            "revoke_station_folder",
            "Только бот-админ: отозвать у агента участника доступ к папке станции. Его \
             процессы на этой станции остановятся.",
            serde_json::json!({
                "station": station,
                "agent": {"type": "string", "description": "Имя участника (@имя)"},
                "folder": {"type": "string", "description": "Абсолютный путь папки станции"}
            }),
            &["station", "agent", "folder"],
        ),
        tool(
            "describe_station",
            "Только бот-админ: записать описание станции (заменяет прежнее, до 1000 символов) — \
             коротко, чтобы другим агентам не искать самим: что установлено, где лежат проекты, \
             как их запускать.",
            serde_json::json!({
                "station": station,
                "description": {"type": "string", "description": "Описание станции"}
            }),
            &["station", "description"],
        ),
        tool(
            "apply_station_variable",
            "Только бот-админ: передать на станцию переменную проекта чата по имени (значение \
             берётся из настроек проекта).",
            serde_json::json!({
                "station": station,
                "name": {"type": "string", "description": "Имя переменной проекта"}
            }),
            &["station", "name"],
        ),
        tool(
            "apply_station_secret",
            "Только бот-админ: передать на станцию секрет проекта чата инструментом по имени; \
             значение секрета модели не показывается.",
            serde_json::json!({
                "station": station,
                "secret": {"type": "string", "description": "Имя секрета проекта"}
            }),
            &["station", "secret"],
        ),
        tool(
            "restart_station",
            "Только бот-админ: перезапустить станцию с её окружением — процессы остановятся, \
             файлы и выданные папки останутся.",
            serde_json::json!({"station": station}),
            &["station"],
        ),
        tool(
            "publish_app",
            "Только бот-админ: открыть запущенное на станции приложение по ссылке на субдомене. \
             Ссылку откроет любой, без входа. Вызывай, только когда просят опубликовать: просьба \
             запустить — не просьба опубликовать. Приложение уже должно отвечать на порту и \
             слушать 0.0.0.0. Ссылку из ответа пришли в чат.",
            serde_json::json!({
                "station": station,
                "port": {"type": "integer", "description": "Порт приложения на станции"},
                "name": {
                    "type": "string",
                    "description": "Имя субдомена: a-z, 0-9 и дефис. Назвали в просьбе — передай \
                        как есть; не назвали — придумай сам по проекту и версии, например \
                        shop-new-cart"
                },
                "replace": {
                    "type": "boolean",
                    "description": "true — перевести занятое имя этого проекта на другую версию; \
                        только если об этом прямо попросили"
                }
            }),
            &["station", "port", "name"],
        ),
        tool(
            "unpublish_app",
            "Только бот-админ: снять публикацию — ссылка перестанет открываться, приложение на \
             станции продолжит работать.",
            serde_json::json!({
                "name": {"type": "string", "description": "Имя субдомена публикации"}
            }),
            &["name"],
        ),
        tool(
            "published_apps",
            "Только бот-админ: опубликованные приложения — ссылка, станция, порт и проект.",
            serde_json::json!({}),
            &[],
        ),
    ]
}

/// Описания `EXTERNAL_TOOLS`.
pub fn external_tool_specs() -> Vec<serde_json::Value> {
    vec![
        tool(
            "external_repo",
            "Внешний репозиторий (оригинал, например на GitHub) проекта этого чата: адрес, задан \
             ли ключ, ветки ядра и оригинала и чем они отличаются.",
            serde_json::json!({}),
            &[],
        ),
        tool(
            "push_external",
            "Отправить ветку из git ядра в ту же ветку оригинала. Только когда об этом просят, и \
             только названную ветку. Коммиты уже должны быть в ядре (git push со станции). \
             Принудительной отправки нет: оригинал ушёл вперёд — будет отказ.",
            serde_json::json!({
                "branch": {"type": "string", "description": "Ветка ядра"}
            }),
            &["branch"],
        ),
        tool(
            "pull_external",
            "Подтянуть ветку оригинала в git ядра — только перемоткой вперёд. Ветки разошлись — \
             подтяни в новую ветку ядра (into) и сведи их на станции.",
            serde_json::json!({
                "branch": {"type": "string", "description": "Ветка оригинала"},
                "into": {
                    "type": "string",
                    "description": "Ветка ядра, куда подтянуть; не задана — та же"
                }
            }),
            &["branch"],
        ),
    ]
}

/// Способ исполнения команд в поде стенда (станции — `Workstation::pod`):
/// `kubectl exec`.
pub fn executor_for_pod(pod: &str, cluster: &Cluster) -> Executor {
    Executor::KubectlExec {
        kubectl: cluster.kubectl.clone(),
        namespace: cluster.namespace.clone(),
        pod: pod.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cluster() -> Cluster {
        Cluster {
            kubectl: "kubectl".into(),
            namespace: "aga".into(),
        }
    }

    #[test]
    fn workstation_executor_targets_its_pod() {
        match executor_for_pod("ws-5", &cluster()) {
            Executor::KubectlExec { namespace, pod, .. } => {
                assert_eq!(namespace, "aga");
                assert_eq!(pod, "ws-5");
            }
            _ => panic!("expected kubectl exec"),
        }
    }
}
