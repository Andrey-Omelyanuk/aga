//! # Станция = под
//!
//! Станция `ws-<id>` — под в namespace стенда, команды агента — `kubectl exec`.
//! Здесь — куда идти (kubectl, namespace, сетевой адрес пода) и как выглядит
//! новая станция. Имя пода — в самой станции (`Workstation::pod`).
//!
//! Первые станции поднимает стенд — StatefulSet `ws`
//! (`infra/k8s/core/45-stations.yaml`), остальные создаёт и удаляет суперадмин
//! (`runtime/superadmin.rs`): каждая — свой StatefulSet `ws-<id>`, копия
//! станций стенда (`station_set`). Отдельным набором, а не лишней репликой `ws`:
//! `make up` вернул бы ему число реплик из манифеста, а из середины набора
//! станцию не удалить. HTTP-роутов создания/удаления у `/workstations` нет. Под привилегированный (DinD) и без доступа к k8s API
//! (`automountServiceAccountToken: false`). Станция поднимается ПУСТОЙ:
//! entrypoint инициализирует пустое git-репо в `/work/project`. Проект на
//! станцию ставит агент-админ (клон в `/work/project` — там его показывают
//! файлы и изменения станции); изменения считаются от ветки по умолчанию
//! репозитория проекта в ядре — `origin` клона. SSH-ключа aga на станциях нет:
//! git проектов станции берут из ядра.

use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;

use crate::agent::BoxError;

/// Набор станций стенда: по его образцу создаются новые.
pub const STAND_STATIONS: &str = "ws";
/// Под-оболочка суперадмина (infra/k8s/core/37-deployment-superadmin.yaml).
pub const SHELL_POD: &str = "deploy/aga-cluster";
/// Метка набора и пода созданной станции — её имя. По ней `make up` находит
/// такие наборы (infra/k8s/deploy.sh).
pub const STATION_LABEL: &str = "aga/station";
/// Предел одного вызова kubectl: дольше всего ждут готовности новой станции.
const KUBECTL_TIMEOUT: Duration = Duration::from_secs(330);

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

    /// Сетевое имя пода станции: по нему ядро открывает опубликованные
    /// приложения. Его даёт headless-сервис `ws`
    /// (`infra/k8s/core/46-service-stations.yaml`).
    pub fn pod_host(&self, pod: &str) -> String {
        format!("{pod}.ws.{}.svc.cluster.local", self.namespace)
    }

    /// Вызов kubectl в namespace стенда (другой — свой `-n` в `args`): stdout
    /// или причина отказа.
    pub async fn kubectl(&self, args: &[&str], stdin: Option<&str>) -> Result<String, BoxError> {
        let mut command = tokio::process::Command::new(&self.kubectl);
        command
            .args(["-n", &self.namespace])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn()?;
        // stdin закрывается сразу после записи: kubectl читает его до конца.
        if let (Some(mut pipe), Some(text)) = (child.stdin.take(), stdin) {
            // Не дочитал — скажет сам: причина в его stderr, а не в обрыве трубы.
            let _ = pipe.write_all(text.as_bytes()).await;
        }
        let output = tokio::time::timeout(KUBECTL_TIMEOUT, child.wait_with_output())
            .await
            .map_err(|_| "kubectl не ответил вовремя")??;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
        }
        Err(String::from_utf8_lossy(&output.stderr).trim().into())
    }
}

/// Набор новой станции `name` по образцу набора стенда `stand`: тот же образ,
/// том и сеть, один под `<name>-0`. Своя метка в селекторе — иначе наборы
/// считали бы поды друг друга своими.
pub fn station_set(stand: &Value, name: &str) -> Value {
    let mut spec = stand["spec"].clone();
    if let Some(spec) = spec.as_object_mut() {
        spec.remove("ordinals");
    }
    spec["replicas"] = json!(1);
    spec["selector"]["matchLabels"][STATION_LABEL] = json!(name);
    spec["template"]["metadata"]["labels"][STATION_LABEL] = json!(name);
    json!({
        "apiVersion": "apps/v1",
        "kind": "StatefulSet",
        "metadata": {"name": name, "labels": {STATION_LABEL: name}},
        "spec": spec,
    })
}

#[cfg(test)]
mod deploy_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn cluster() -> Cluster {
        Cluster {
            kubectl: "kubectl".into(),
            namespace: "aga".into(),
        }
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

    /// Имена подов StatefulSet (`<имя>-<номер>`) совпадают с подами станций в БД:
    /// набор называется `ws`, нумерация — с 1, как id станций.
    #[tokio::test]
    async fn stand_station_pods_are_named_after_station_ids() {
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
        let store = crate::testing::chat_store().await;
        let station = store.create_workstation("build").await.unwrap();
        assert_eq!((station.id, station.pod), (1, first));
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

    pub(crate) fn manifest(name: &str) -> serde_yaml::Value {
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
            cluster().pod_host("ws-1"),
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

    #[test]
    fn new_station_is_a_copy_of_stand_stations_with_its_own_pod() {
        let stand = serde_json::to_value(manifest("45-stations.yaml")).unwrap();
        let set = station_set(&stand, "ws-4");
        let (old, new) = (&stand["spec"], &set["spec"]);
        assert_eq!(new["replicas"], 1);
        // Нумерация с нуля: под — `ws-4-0`.
        assert!(new["ordinals"].is_null());
        for same in ["serviceName", "volumeClaimTemplates"] {
            assert_eq!(new[same], old[same], "{same}");
        }
        assert_eq!(new["template"]["spec"], old["template"]["spec"]);
        // Своя метка в селекторе, а `app` прежний: по нему — сеть и имя в DNS.
        let labels = json!({"app": "aga-workstation", "aga/station": "ws-4"});
        assert_eq!(new["selector"]["matchLabels"], labels);
        assert_eq!(new["template"]["metadata"]["labels"], labels);
    }
}
