//! Станция для агента: способ исполнения команд (`kubectl exec` / `docker
//! exec`), место команды (станция и кем агент ей приходится) и инструменты
//! управления станциями. Сами станции (держатель, гости, описание) живут в
//! модели чата; рантайм даёт агенту `Stations` — агент про БД и чат не знает.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::agent::Executor;
use crate::chat::StationAccess;
use crate::cluster::Cluster;
use crate::scope::CoreAccess;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Где выполнить команду агента: способ исполнения (под станции), кем
/// агент станции приходится (держатель или гость — оба хозяева на станции)
/// и доступ команды к ресурсам ядра.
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
    /// Значения секретов проекта станции: в выводе команды они закрываются
    /// `***` — в чате, для модели и в трассе.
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

/// Станции агента. Реализует рантайм от имени пользователя, которого
/// обслуживает агент.
pub trait Stations: Send + Sync {
    /// Место команды на станции из вызова: агент должен быть на ней
    /// держателем или гостем, иначе — причина отказа.
    fn place(&self, station: String) -> BoxFuture<Result<Placement, String>>;
    /// Станция для stdio MCP-серверов агента — первая из его станций по
    /// номеру; нет своей станции — причина.
    fn mcp_place(&self) -> BoxFuture<Result<Placement, String>>;
    /// Инструмент управления станциями (`STATION_TOOLS`) → текст для модели.
    fn call(&self, tool: String, args: serde_json::Value) -> BoxFuture<String>;
}

/// Инструменты управления станциями (нативный режим).
pub const STATION_TOOLS: &[&str] = &[
    "stations",
    "take_station",
    "release_station",
    "hand_over_station",
    "describe_station",
    "restart_station",
    "invite_to_station",
    "remove_guest",
    "leave_station",
];

fn tool(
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

/// Описания инструментов управления станциями (OpenAI-compatible `tools`).
pub fn station_tool_specs() -> Vec<serde_json::Value> {
    let station = serde_json::json!({"type": "string", "description": "Станция: ws-<номер>"});
    vec![
        tool(
            "stations",
            "Список станций: имя (ws-<номер>), состояние, держатель, гости и описание. \
             Свободную готовую станцию выбирай по описанию.",
            serde_json::json!({}),
            &[],
        ),
        tool(
            "take_station",
            "Занять свободную готовую станцию под дело. Станция остаётся за тобой, пока ты её \
             не отпустишь или не передашь; на своей станции ты хозяин (root).",
            serde_json::json!({"station": station}),
            &["station"],
        ),
        tool(
            "release_station",
            "Отпустить свою станцию, когда дело сделано: она станет свободной для любого, гости \
             уйдут, файлы и описание останутся.",
            serde_json::json!({"station": station}),
            &["station"],
        ),
        tool(
            "hand_over_station",
            "Передать свою станцию участнику — продолжить дело там. Станция сразу станет его, \
             в чат уйдёт сообщение с его упоминанием и твоим текстом (что продолжить).",
            serde_json::json!({
                "station": station,
                "to": {"type": "string", "description": "Имя участника (@имя)"},
                "message": {"type": "string", "description": "Что продолжить на станции"}
            }),
            &["station", "to", "message"],
        ),
        tool(
            "describe_station",
            "Записать описание станции, где ты держатель или гость: что на ней стоит и для \
             чего она годится.",
            serde_json::json!({
                "station": station,
                "description": {"type": "string", "description": "Описание станции"}
            }),
            &["station", "description"],
        ),
        tool(
            "restart_station",
            "Перезапустить свою станцию с текущими переменными и секретами её проекта \
             (после сообщения об их изменении): процессы на станции остановятся, файлы и гости \
             останутся. Перед перезапуском предупреди гостей в чате (@имя) и дождись тех, \
             кому нужно закончить.",
            serde_json::json!({"station": station}),
            &["station"],
        ),
        tool(
            "invite_to_station",
            "Пустить участника на свою станцию гостем: он работает на ней наравне с тобой \
             (root, пишет куда угодно) одновременно с тобой, но гостей, отпускание и передачу \
             станции ведёшь только ты. В чат уйдёт сообщение с его упоминанием.",
            serde_json::json!({
                "station": station,
                "guest": {"type": "string", "description": "Имя участника (@имя)"},
                "message": {"type": "string", "description": "Что гостю делать"}
            }),
            &["station", "guest"],
        ),
        tool(
            "remove_guest",
            "Убрать гостя со своей станции.",
            serde_json::json!({
                "station": station,
                "guest": {"type": "string", "description": "Имя гостя (@имя)"}
            }),
            &["station", "guest"],
        ),
        tool(
            "leave_station",
            "Уйти со станции, где ты гость.",
            serde_json::json!({"station": station}),
            &["station"],
        ),
    ]
}

/// Разрешить способ исполнения команд для воркстейшна.
///
/// Воркстейшн — под в Kubernetes (`ws-<id>`) или контейнер в docker (dev,
/// `AGA_WS_BACKEND=docker`), команды выполняются внутри него через
/// `kubectl exec` / `docker exec`. Без воркстейшна — локальный `sh -c`.
pub fn executor_for_workstation(ws_id: Option<i64>, cluster: &Cluster) -> Executor {
    match ws_id {
        Some(id) => {
            let name = Cluster::pod_name(id);
            match cluster.backend {
                crate::cluster::Backend::K8s => Executor::KubectlExec {
                    kubectl: cluster.kubectl.clone(),
                    namespace: cluster.namespace.clone(),
                    pod: name,
                },
                crate::cluster::Backend::Docker => Executor::DockerExec { container: name },
            }
        }
        None => Executor::Sh,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cluster(backend: crate::cluster::Backend) -> Cluster {
        Cluster {
            backend,
            kubectl: "kubectl".into(),
            namespace: "aga".into(),
            template: "/nonexistent/workstation-pod.yaml".into(),
            image: "aga-workstation:test".into(),
            wait_timeout_secs: 1,
        }
    }

    #[test]
    fn workstation_executor_targets_its_pod() {
        match executor_for_workstation(Some(5), &cluster(crate::cluster::Backend::K8s)) {
            Executor::KubectlExec { namespace, pod, .. } => {
                assert_eq!(namespace, "aga");
                assert_eq!(pod, "ws-5");
            }
            _ => panic!("expected kubectl exec"),
        }
    }

    #[test]
    fn docker_backend_executor_targets_its_container() {
        match executor_for_workstation(Some(6), &cluster(crate::cluster::Backend::Docker)) {
            Executor::DockerExec { container } => {
                assert_eq!(container, "ws-6");
            }
            _ => panic!("expected docker exec"),
        }
    }

    #[test]
    fn without_workstation_executor_is_local_sh() {
        assert!(matches!(
            executor_for_workstation(None, &cluster(crate::cluster::Backend::K8s)),
            Executor::Sh
        ));
    }
}
