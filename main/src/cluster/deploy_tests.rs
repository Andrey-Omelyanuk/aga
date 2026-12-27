//! Что `make up` (infra/k8s/deploy.sh) применяет в кластере: скрипт идёт
//! настоящий, а kubectl и docker — заглушки, до кластера не доходит ничего.

use std::path::PathBuf;
use std::process::Command;

use serde::Deserialize;
use serde_yaml::Value;

const NAMESPACE: &str = "aga-deploy-test";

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

    fn named(&self, kind: &str, name: &str) -> &Value {
        let found = self
            .kind(kind)
            .into_iter()
            .find(|doc| doc["metadata"]["name"] == name);
        found.unwrap_or_else(|| panic!("{kind} {name}"))
    }
}

/// Учётки суперадмина: оболочка и рантайм.
const ACCOUNTS: [&str; 2] = ["aga-cluster", "aga-superadmin"];

fn words(value: &Value) -> Vec<&str> {
    let words = value.as_sequence().unwrap().iter();
    words.map(|w| w.as_str().unwrap()).collect()
}

#[test]
fn without_explicit_setting_superadmin_does_not_reach_other_stands() {
    let stand = deploy(None);
    assert_eq!(stand.kind("ClusterRole").len(), 0);
    assert_eq!(stand.kind("ClusterRoleBinding").len(), 0);
    // Доступ, открытый раньше, забирается.
    let dropped =
        format!("delete clusterrole,clusterrolebinding {NAMESPACE}-superadmin {NAMESPACE}-cluster");
    assert!(stand.log.contains(&dropped), "{}", stand.log);
    // Свои права — роли namespace стенда: kubectl применяет их только туда.
    for account in ACCOUNTS {
        let binding = stand.named("RoleBinding", account);
        assert_eq!(binding["roleRef"]["kind"], "Role");
        assert_eq!(binding["subjects"][0]["namespace"], NAMESPACE);
    }
    let apply = stand.log.lines().find(|l| l.ends_with("apply -f -"));
    assert_eq!(apply, Some("-n aga-deploy-test apply -f -"));
}

#[test]
fn with_explicit_setting_superadmin_manages_whole_cluster() {
    let stand = deploy(Some("1"));
    for account in ACCOUNTS {
        let name = account.replace("aga", NAMESPACE);
        let binding = stand.named("ClusterRoleBinding", &name);
        assert_eq!(binding["roleRef"]["name"], name);
        assert_eq!(binding["subjects"][0]["name"], account);
        assert_eq!(binding["subjects"][0]["namespace"], NAMESPACE);
        // Права те же, что в своём стенде, — только шире охват.
        let whole = &stand.named("ClusterRole", &name)["rules"];
        assert_eq!(whole, &stand.named("Role", account)["rules"]);
    }
    assert!(!stand.log.contains("delete clusterrole"), "{}", stand.log);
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

#[test]
fn only_superadmin_pods_have_rights_in_cluster() {
    let stand = deploy(None);
    for pod in [stand.kind("Deployment"), stand.kind("StatefulSet")].concat() {
        let account = &pod["spec"]["template"]["spec"]["serviceAccountName"];
        if ACCOUNTS.iter().any(|a| account == a) {
            assert_eq!(&pod["metadata"]["name"], account);
        }
    }
    // Остальным — только команды на станциях.
    for role in stand.kind("Role") {
        let name = role["metadata"]["name"].as_str().unwrap();
        if ACCOUNTS.contains(&name) {
            continue;
        }
        for rule in role["rules"].as_sequence().unwrap() {
            let allowed = (words(&rule["resources"]), words(&rule["verbs"]));
            let expected = [
                (vec!["pods"], vec!["get", "list"]),
                (vec!["pods/exec"], vec!["create"]),
            ];
            assert!(expected.contains(&allowed), "{name}: {allowed:?}");
        }
    }
}

/// Репозиторий кластера: рантайм знает адрес ядра, оболочка — автора коммитов.
#[test]
fn superadmin_reaches_cluster_repo_and_signs_commits() {
    let stand = deploy(None);
    let env = |deployment: &str| {
        let pod = &stand.named("Deployment", deployment)["spec"]["template"]["spec"];
        let env = pod["containers"][0]["env"].as_sequence().unwrap().iter();
        env.map(|v| (v["name"].as_str().unwrap().to_string(), v.clone()))
            .collect::<std::collections::HashMap<_, _>>()
    };
    let core = &env("aga-superadmin")["AGA_STATION_CORE_URL"];
    let from = &core["valueFrom"]["configMapKeyRef"];
    assert_eq!(from["key"], "AGA_STATION_CORE_URL");
    let shell = env("aga-cluster");
    for name in ["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"] {
        assert_eq!(shell[name]["value"], "superadmin");
    }
    // Токен чата выдаётся на время команды, а не лежит в поде.
    assert!(!shell.contains_key("AGA_TOKEN"));
}

/// Данные из оболочки не удалить: запрещает кластер, а не разбор команд.
#[test]
fn cluster_shell_has_no_right_to_delete_data() {
    let stand = deploy(None);
    let rules = &stand.named("Role", "aga-cluster")["rules"];
    let rules = rules.as_sequence().unwrap();
    let everything = rules.iter().find(|r| words(&r["resources"]) == ["*"]);
    let verbs = words(&everything.unwrap()["verbs"]);
    for verb in ["get", "create", "update", "patch"] {
        assert!(verbs.contains(&verb), "{verb}");
    }
    let data = [
        "*",
        "persistentvolumeclaims",
        "persistentvolumes",
        "statefulsets",
        "secrets",
        "namespaces",
    ];
    for rule in rules {
        let verbs = words(&rule["verbs"]);
        if verbs.iter().any(|v| v.starts_with("delete") || *v == "*") {
            let deletable = words(&rule["resources"]);
            assert!(!data.iter().any(|d| deletable.contains(d)), "{deletable:?}");
        }
    }
}
