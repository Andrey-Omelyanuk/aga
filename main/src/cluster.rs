//! # Станция = под
//!
//! Станция `ws-<id>` — под в namespace стенда, команды агента — `kubectl exec`.
//! Здесь — только куда идти: kubectl, namespace и имя пода.
//!
//! Ядро станции не создаёт и не удаляет: их поднимает стенд — StatefulSet `ws`
//! (`infra/k8s/core/45-stations.yaml`); HTTP-роутов создания/удаления у
//! `/workstations` нет. Под привилегированный (DinD) и без доступа к k8s API
//! (`automountServiceAccountToken: false`). Станция поднимается ПУСТОЙ:
//! entrypoint инициализирует пустое git-репо в `/work/project`. Проект на
//! станцию ставит агент-админ (клон в `/work/project` — там его показывают
//! файлы и изменения станции); изменения считаются от ветки по умолчанию
//! репозитория проекта в ядре — `origin` клона. SSH-ключа aga на станциях нет:
//! git проектов станции берут из ядра.

/// Где искать станции: kubectl и namespace стенда.
#[derive(Debug, Clone)]
pub struct Cluster {
    pub kubectl: String,
    pub namespace: String,
}

fn env(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

impl Cluster {
    pub fn from_env() -> Self {
        Self {
            kubectl: env("AGA_K8S_KUBECTL", "kubectl"),
            namespace: env("AGA_K8S_NAMESPACE", "default"),
        }
    }

    /// Имя пода станции. Производное от id: стабильно и уникально.
    pub fn pod_name(&self, ws_id: i64) -> String {
        format!("ws-{ws_id}")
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
    fn each_workstation_gets_its_own_pod() {
        let c = cluster();
        assert_ne!(c.pod_name(1), c.pod_name(2));
        assert_eq!(c.pod_name(1), "ws-1");
    }

    /// Манифест, которым стенд поднимает станции.
    #[test]
    fn workstation_pod_has_no_k8s_api_access() {
        let manifest = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../infra/k8s/core/45-stations.yaml"
        ))
        .unwrap();
        assert!(manifest.contains("automountServiceAccountToken: false"));
        assert!(!manifest.contains("serviceAccountName"));
    }

    /// Имена подов StatefulSet (`<имя>-<номер>`) совпадают с `pod_name`: набор
    /// называется `ws`, нумерация — с 1, как id станций в БД.
    #[test]
    fn stand_station_pods_are_named_after_station_ids() {
        let manifest = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../infra/k8s/core/45-stations.yaml"
        ))
        .unwrap();
        let set: serde_yaml::Value = serde_yaml::from_str(&manifest).unwrap();
        let first = format!(
            "{}-{}",
            set["metadata"]["name"].as_str().unwrap(),
            set["spec"]["ordinals"]["start"].as_u64().unwrap()
        );
        assert_eq!(first, cluster().pod_name(1));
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
