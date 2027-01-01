//! Что `make up` (infra/k8s/deploy.sh) применяет в кластере: скрипт идёт
//! настоящий, а kubectl и docker — заглушки, до кластера не доходит ничего.

use std::path::PathBuf;
use std::process::Command;

use serde::Deserialize;
use serde_yaml::Value;

const DOCKER: &str = r#"#!/bin/sh
case "$*" in
  *State.Running*) echo true ;;
  *IPAddress*) echo 192.0.2.1 ;;
  port*) echo 127.0.0.1:80 ;;
  *admin.conf) echo 'server: https://192.0.2.1' ;;
esac
"#;

/// В кластере уже есть станция, созданная суперадмином: набор `ws-4`.
const KUBECTL: &str = r#"#!/bin/sh
dir=$(dirname "$0")
printf '%s\n' "$*" >> "$dir/kubectl.log"
case "$*" in
  *"apply -f -") cat > "$dir/applied.yaml"; echo done ;;
  *"get statefulset -l aga/station -o name") echo statefulset.apps/ws-4 ;;
  *"get service aga-front-dev"*) exit 1 ;;
esac
"#;

struct Deployed {
    /// Вызовы kubectl построчно.
    log: String,
    applied: Vec<Value>,
}

/// `make up` стенда deploy-test; `whole_cluster` — значение явной настройки.
fn deploy(whole_cluster: Option<&str>) -> Deployed {
    let dir = crate::testing::temp_path("deploy");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, script) in [("docker", DOCKER), ("kubectl", KUBECTL)] {
        let path = dir.join(name);
        std::fs::write(&path, script).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&path, mode).unwrap();
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = std::env::var("PATH").unwrap();
    let mut command = Command::new("bash");
    command
        .arg(root.join("../infra/k8s/deploy.sh"))
        .env("PATH", format!("{}:{path}", dir.display()))
        .env("STAND", "deploy-test")
        .env("XDG_CACHE_HOME", &dir)
        .env("AGA_ROLES_CONFIG", root.join("config.example.yml"))
        .env("SSO", "0")
        .env_remove("AGA_SUPERADMIN_CLUSTER");
    for secret in [
        "AGA_CENTRIFUGO_API_KEY",
        "AGA_CENTRIFUGO_SECRET",
        "AGA_S3_ACCESS_KEY",
        "AGA_S3_SECRET_KEY",
    ] {
        command.env(secret, "test");
    }
    if let Some(value) = whole_cluster {
        command.env("AGA_SUPERADMIN_CLUSTER", value);
    }
    let output = command.output().unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    let applied = std::fs::read_to_string(dir.join("applied.yaml")).unwrap();
    Deployed {
        log: std::fs::read_to_string(dir.join("kubectl.log")).unwrap(),
        applied: serde_yaml::Deserializer::from_str(&applied)
            .map(|doc| Value::deserialize(doc).unwrap())
            .filter(|doc| !doc.is_null())
            .collect(),
    }
}

impl Deployed {
    fn kind(&self, kind: &str) -> Vec<&Value> {
        let docs = self.applied.iter();
        docs.filter(|doc| doc["kind"] == kind).collect()
    }
}

#[test]
fn created_station_stays_after_make_up() {
    let stand = deploy(None);
    // Её набор манифесты не описывают и не убирают, а образ станции — обновляют.
    let sets = stand.kind("StatefulSet");
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0]["metadata"]["name"], super::STAND_STATIONS);
    let image = &sets[0]["spec"]["template"]["spec"]["containers"][0]["image"];
    let image = image.as_str().unwrap();
    let updated = format!("set image statefulset.apps/ws-4 workstation={image}");
    assert!(stand.log.contains(&updated), "{}", stand.log);
    // После `make down` поднимается вместе со стендом.
    let raised = "scale statefulset.apps/ws-4 --replicas=1";
    assert!(stand.log.contains(raised), "{}", stand.log);
    for line in stand.log.lines() {
        assert!(!line.contains("--prune"), "{line}");
        assert!(!line.contains("delete") || !line.contains("ws-4"), "{line}");
    }
}
