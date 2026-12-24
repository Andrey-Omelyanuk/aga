//! # Станция = под
//!
//! Станция `ws-<id>` — под в namespace стенда, команды агента — `kubectl exec`.
//! Здесь — только куда идти: kubectl, namespace, имя и сетевой адрес пода.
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

    /// Сетевое имя пода станции: по нему ядро открывает опубликованные
    /// приложения. Его даёт headless-сервис `ws`
    /// (`infra/k8s/core/46-service-stations.yaml`).
    pub fn pod_host(&self, ws_id: i64) -> String {
        format!(
            "{}.ws.{}.svc.cluster.local",
            self.pod_name(ws_id),
            self.namespace
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    fn manifest(name: &str) -> serde_yaml::Value {
        let path = format!("{}/../infra/k8s/core/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_yaml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// Снаружи к станции подключается только ядро: приложение без публикации
    /// не открыть ни соседним подам, ни ingress напрямую.
    #[test]
    fn only_core_connects_to_station_apps() {
        let policy = manifest("80-networkpolicy-workstation.yaml");
        let ingress = policy["spec"]["ingress"].as_sequence().unwrap();
        assert_eq!(ingress.len(), 1, "{ingress:?}");
        let from = ingress[0]["from"].as_sequence().unwrap();
        assert_eq!(from.len(), 1, "{from:?}");
        assert_eq!(
            serde_json::to_value(&from[0]).unwrap(),
            json!({"podSelector": {"matchLabels": {"app": "aga-core"}}})
        );
    }

    /// Имя, по которому ядро ходит на станцию, даёт headless-сервис набора.
    #[test]
    fn station_pod_host_is_served_by_headless_service() {
        let set = manifest("45-stations.yaml");
        let service = manifest("46-service-stations.yaml");
        let name = service["metadata"]["name"].as_str().unwrap();
        assert_eq!(set["spec"]["serviceName"], name);
        assert_eq!(service["spec"]["clusterIP"], "None");
        assert_eq!(service["spec"]["selector"]["app"], "aga-workstation");
        assert_eq!(
            cluster().pod_host(1),
            format!("ws-1.{name}.aga.svc.cluster.local")
        );
    }

    /// Все хосты зоны публикаций ingress отдаёт ядру — оно и решает, что по
    /// ним открыто.
    #[test]
    fn hosts_of_publication_zone_go_to_core() {
        let ingress = manifest("72-ingress-apps.yaml");
        let rules = ingress["spec"]["rules"].as_sequence().unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0]["host"], "*.__APPS_HOST__");
        let backend = &rules[0]["http"]["paths"][0]["backend"]["service"];
        assert_eq!(backend["name"], "aga");
    }
}
