//! # Воркстейшн = под/контейнер
//!
//! В стенде `ws-<id>` — под в неймспейсе кластера, команды агента — `kubectl
//! exec`; в dev (`AGA_WS_BACKEND=docker`) — контейнер `ws-<id>`, команды —
//! `docker exec`. Здесь — только куда идти: способ запуска и имя станции.
//!
//! Ядро станции не создаёт и не удаляет: их поднимает стенд — compose в dev,
//! `kubectl apply` манифеста `infra/k8s/workstation-pod.yaml` в кластере;
//! HTTP-роутов создания/удаления у `/workstations` нет. Под привилегированный
//! (DinD) и без доступа к k8s API (`automountServiceAccountToken: false`).
//! Станция поднимается ПУСТОЙ: entrypoint инициализирует пустое git-репо в
//! `/work/project`. Проект на станцию ставит агент-админ (клон в
//! `/work/project` — там его показывают файлы и изменения станции); изменения
//! считаются от ветки по умолчанию репозитория проекта в ядре — `origin`
//! клона. SSH-ключа aga на станциях нет: git проектов станции берут из ядра.

/// Способ запуска воркстейшнов: под в Kubernetes или контейнер в Docker (dev).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    K8s,
    Docker,
}

impl Backend {
    fn from_env() -> Self {
        match std::env::var("AGA_WS_BACKEND").as_deref() {
            Ok("docker") => Backend::Docker,
            _ => Backend::K8s,
        }
    }
}

/// Где искать воркстейшны: поды Kubernetes (kubectl) или, в dev, контейнеры
/// (docker).
#[derive(Debug, Clone)]
pub struct Cluster {
    pub backend: Backend,
    pub kubectl: String,
    pub namespace: String,
    /// Префикс имён ws-контейнеров/подов (env `AGA_WS_PREFIX`). В k8s пуст;
    /// dev-стенд задаёт `aga-<user>-`, чтобы контейнеры разных пользователей на
    /// общем Docker-демоне не сталкивались.
    pub ws_prefix: String,
}

fn env(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

impl Cluster {
    pub fn from_env() -> Self {
        Self {
            backend: Backend::from_env(),
            kubectl: env("AGA_K8S_KUBECTL", "kubectl"),
            namespace: env("AGA_K8S_NAMESPACE", "default"),
            ws_prefix: env("AGA_WS_PREFIX", ""),
        }
    }

    /// Имя пода/контейнера воркстейшна. Производное от id: стабильно и уникально.
    /// Префикс — `ws_prefix` из env `AGA_WS_PREFIX` (dev: `aga-<user>-`; k8s: пуст).
    pub fn pod_name(&self, ws_id: i64) -> String {
        format!("{}ws-{ws_id}", self.ws_prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cluster() -> Cluster {
        Cluster {
            backend: Backend::K8s,
            kubectl: "kubectl".into(),
            namespace: "aga".into(),
            ws_prefix: String::new(),
        }
    }

    #[test]
    fn each_workstation_gets_its_own_pod() {
        let c = cluster();
        assert_ne!(c.pod_name(1), c.pod_name(2));
        assert_eq!(c.pod_name(1), "ws-1");
    }

    #[test]
    fn pod_name_carries_ws_prefix() {
        let mut c = cluster();
        c.ws_prefix = "aga-alice-".into();
        assert_eq!(c.pod_name(1), "aga-alice-ws-1");
    }

    /// Манифест, которым стенд поднимает станции.
    #[test]
    fn workstation_pod_has_no_k8s_api_access() {
        let manifest = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../infra/k8s/workstation-pod.yaml"
        ))
        .unwrap();
        assert!(manifest.contains("automountServiceAccountToken: false"));
        assert!(!manifest.contains("serviceAccountName"));
    }

    /// NetworkPolicy станций (`infra/k8s/core/80-networkpolicy-workstation.yaml`):
    /// из приватных сетей открыто только ядро — поды `app=aga-core` на порт
    /// 8080 (git проектов); Keycloak и Centrifugo закрыты.
    #[test]
    fn station_in_k8s_reaches_core_git_but_not_keycloak_or_centrifugo() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../infra/k8s/core/80-networkpolicy-workstation.yaml"
        );
        let policy: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(
            policy["spec"]["podSelector"]["matchLabels"]["app"],
            "aga-workstation"
        );
        let egress = policy["spec"]["egress"].as_sequence().unwrap();
        let pod_rules: Vec<&serde_yaml::Value> = egress
            .iter()
            .filter(|r| {
                r["to"]
                    .as_sequence()
                    .unwrap()
                    .iter()
                    .any(|t| !t["podSelector"].is_null())
            })
            .collect();
        assert_eq!(pod_rules.len(), 1, "{pod_rules:?}");
        let core = pod_rules[0];
        assert_eq!(
            core["to"][0]["podSelector"]["matchLabels"]["app"],
            "aga-core"
        );
        assert_eq!(core["ports"][0]["port"], 8080);
        // Остальные приватные сети (там Keycloak и Centrifugo) закрыты.
        let internet = egress
            .iter()
            .find(|r| !r["to"][0]["ipBlock"].is_null())
            .unwrap();
        let except: Vec<&str> = internet["to"][0]["ipBlock"]["except"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for net in ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"] {
            assert!(except.contains(&net), "{net}");
        }
        let text = std::fs::read_to_string(path).unwrap();
        for app in ["keycloak", "centrifugo"] {
            assert!(!text.contains(&format!("app: {app}")), "{app}");
        }
    }
}
