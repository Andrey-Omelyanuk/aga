//! Что команды стенда (`make up`, `make station-add`, `make station-delete`) делают в
//! кластере: скрипты идут настоящие, а kubectl и docker — заглушки, до кластера не
//! доходит ничего.

use std::path::{Path, PathBuf};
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

/// В кластере кроме станций самого стенда (`ws`) есть поднятая отдельно: набор `ws-4`.
const KUBECTL: &str = r#"#!/bin/sh
dir=$(dirname "$0")
printf '%s\n' "$*" >> "$dir/kubectl.log"
case "$*" in
  *"apply -f -") cat > "$dir/applied.yaml"; echo done ;;
  *"get statefulset -l aga/station -o name") echo statefulset.apps/ws-4 ;;
  *"get statefulset ws -o json") cat "$dir/ws.json" ;;
  *"get statefulset,pvc -o json") cat "$dir/stations.json" ;;
  *"get pvc data-ws-2 "*) echo persistentvolumeclaim/data-ws-2 ;;
  *"get service aga-front-dev"*) exit 1 ;;
esac
"#;

/// Чем кончился скрипт и что он сделал в кластере.
struct Done {
    ok: bool,
    errors: String,
    /// Вызовы kubectl построчно.
    log: String,
    applied: Vec<Value>,
}

/// Скрипт стенда `deploy-test`: `script` — путь от корня репозитория и аргументы.
fn run(script: &[&str], env: &[(&str, &str)]) -> Done {
    let dir = crate::testing::temp_path("stand");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, script) in [("docker", DOCKER), ("kubectl", KUBECTL)] {
        let path = dir.join(name);
        std::fs::write(&path, script).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&path, mode).unwrap();
    }
    let core = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = core.join("..");
    write_stations(&root, &dir);
    let path = std::env::var("PATH").unwrap();
    let mut command = Command::new("bash");
    command
        .arg(root.join(script[0]))
        .args(&script[1..])
        .env("PATH", format!("{}:{path}", dir.display()))
        .env("STAND", "deploy-test")
        .env("XDG_CACHE_HOME", &dir)
        .env("AGA_ROLES_CONFIG", core.join("config.example.yml"))
        .env("SSO", "0");
    for name in ["YES", "WS", "MEMORY"] {
        command.env_remove(name);
    }
    for secret in [
        "AGA_CENTRIFUGO_API_KEY",
        "AGA_CENTRIFUGO_SECRET",
        "AGA_S3_ACCESS_KEY",
        "AGA_S3_SECRET_KEY",
    ] {
        command.env(secret, "test");
    }
    command.envs(env.iter().copied());
    let output = command.output().unwrap();
    let applied = std::fs::read_to_string(dir.join("applied.yaml")).unwrap_or_default();
    Done {
        ok: output.status.success(),
        errors: String::from_utf8_lossy(&output.stderr).into_owned(),
        log: std::fs::read_to_string(dir.join("kubectl.log")).unwrap_or_default(),
        applied: documents(&applied),
    }
}

/// Станции кластера, какими их отдал бы kubectl: набор стенда — из его манифеста.
fn write_stations(root: &Path, dir: &Path) {
    let manifest = root.join("infra/k8s/core/45-stations.yaml");
    let set = documents(&std::fs::read_to_string(manifest).unwrap()).remove(0);
    std::fs::write(dir.join("ws.json"), serde_json::to_string(&set).unwrap()).unwrap();
    let names = [
        "ws",
        "ws-4",
        "data-ws-1",
        "data-ws-2",
        "data-ws-3",
        "data-ws-4-0",
        // Набора уже нет, а том с файлами остался.
        "data-ws-5-0",
        "data-rustfs-0",
    ];
    let items = names.map(|name| serde_json::json!({"metadata": {"name": name}}));
    let items = serde_json::json!({ "items": items }).to_string();
    std::fs::write(dir.join("stations.json"), items).unwrap();
}

fn documents(yaml: &str) -> Vec<Value> {
    serde_yaml::Deserializer::from_str(yaml)
        .map(|doc| Value::deserialize(doc).unwrap())
        .filter(|doc| !doc.is_null())
        .collect()
}

fn make_up() -> Done {
    let done = run(&["infra/k8s/deploy.sh"], &[]);
    assert!(done.ok, "{}", done.errors);
    done
}

fn station(command: &str, env: &[(&str, &str)]) -> Done {
    run(&["infra/stand.sh", command], env)
}

impl Done {
    fn kind(&self, kind: &str) -> Vec<&Value> {
        let docs = self.applied.iter();
        docs.filter(|doc| doc["kind"] == kind).collect()
    }

    /// Строка вызова kubectl, в которой есть `part`.
    fn call(&self, part: &str) -> usize {
        let found = self.log.lines().position(|line| line.contains(part));
        found.unwrap_or_else(|| panic!("нет вызова «{part}»:\n{}", self.log))
    }

    /// Ни одного вызова, который что-то меняет в кластере.
    fn assert_changed_nothing(&self) {
        for verb in [" delete ", " apply ", " scale ", " exec ", " set "] {
            assert!(!self.log.contains(verb), "{}", self.log);
        }
    }
}

#[test]
fn created_station_stays_after_make_up() {
    let stand = make_up();
    // Её набор манифесты не описывают и не убирают, а образ станции — обновляют.
    let sets = stand.kind("StatefulSet");
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0]["metadata"]["name"], "ws");
    let image = &sets[0]["spec"]["template"]["spec"]["containers"][0]["image"];
    let image = image.as_str().unwrap();
    stand.call(&format!(
        "set image statefulset.apps/ws-4 workstation={image}"
    ));
    // После `make down` поднимается вместе со стендом.
    stand.call("scale statefulset.apps/ws-4 --replicas=1");
}

#[test]
fn station_created_by_superadmin_keeps_its_files_and_memory_limit_after_update() {
    let stand = make_up();
    // Кроме образа и числа подов в наборе не меняется ничего, а том не трогает никто.
    let touched: Vec<_> = stand.log.lines().filter(|l| l.contains("ws-4")).collect();
    assert_eq!(touched.len(), 2, "{touched:?}");
    assert!(touched[0].contains(" set image "), "{touched:?}");
    assert!(touched[1].contains(" scale "), "{touched:?}");
    for line in stand.log.lines() {
        assert!(!line.contains("--prune") && !line.contains("pvc"), "{line}");
    }
}

#[test]
fn aga_pods_only_find_stations_and_run_commands_on_them() {
    let stand = make_up();
    let names = |kind| -> Vec<&str> {
        let docs = stand.kind(kind);
        docs.iter()
            .map(|doc| doc["metadata"]["name"].as_str().unwrap())
            .collect()
    };
    assert_eq!(names("Role"), ["aga-core", "aga-agent"]);
    assert_eq!(names("RoleBinding"), ["aga-core", "aga-agent"]);
    assert_eq!(names("ClusterRole"), [""; 0]);
    assert_eq!(names("ClusterRoleBinding"), [""; 0]);
    let allowed: Value = serde_yaml::from_str(
        r#"
        - {apiGroups: [""], resources: [pods], verbs: [get, list]}
        - {apiGroups: [""], resources: [pods/exec], verbs: [create]}
        "#,
    )
    .unwrap();
    for role in stand.kind("Role") {
        assert_eq!(role["rules"], allowed, "{:?}", role["metadata"]["name"]);
    }
    // Свои права только у ядра и рантайма: остальные поды — под учёткой без прав.
    for deployment in stand.kind("Deployment") {
        let name = deployment["metadata"]["name"].as_str().unwrap();
        let account = deployment["spec"]["template"]["spec"]["serviceAccountName"].as_str();
        let own = ["aga-core", "aga-agent"].contains(&name).then_some(name);
        assert_eq!(account, own, "{name}");
    }
}

#[test]
fn stand_update_removes_superadmin_pod_its_shell_and_their_rights() {
    let stand = make_up();
    let removed =
        stand.call("delete deploy,serviceaccount,role,rolebinding aga-superadmin aga-cluster");
    stand.call(
        "delete clusterrole,clusterrolebinding \
         aga-deploy-test-superadmin aga-deploy-test-cluster",
    );
    // До нового рантайма: вдвоём они ответили бы на одно сообщение дважды.
    assert!(removed < stand.call("apply -f -"), "{}", stand.log);
    for doc in &stand.applied {
        let name = doc["metadata"]["name"].as_str().unwrap();
        assert!(!["aga-superadmin", "aga-cluster"].contains(&name), "{name}");
    }
}

#[test]
fn cluster_owner_raises_one_more_station_by_stand_command() {
    let done = station("station-add", &[]);
    assert!(done.ok, "{}", done.errors);
    let [set] = &done.applied[..] else {
        panic!("{:?}", done.applied);
    };
    assert_eq!(set["kind"], "StatefulSet");
    assert_eq!(set["metadata"]["name"], "ws-6");
    assert_eq!(set["metadata"]["labels"]["aga/station"], "ws-6");
    let spec = &set["spec"];
    assert_eq!(spec["replicas"], 1);
    assert!(spec["ordinals"].is_null());
    // Поды двух наборов различает только своя метка; по общей станцию находит aga.
    for labels in [
        &spec["selector"]["matchLabels"],
        &spec["template"]["metadata"]["labels"],
    ] {
        assert_eq!(labels["aga/station"], "ws-6");
        assert_eq!(labels["app"], "aga-workstation");
    }
    // Остальное — как у станций стенда.
    assert_eq!(spec["serviceName"], "ws");
    assert_eq!(memory_limit(set), "2Gi");
    assert_eq!(spec["volumeClaimTemplates"][0]["metadata"]["name"], "data");
    done.call("rollout status statefulset/ws-6");
}

#[test]
fn new_station_gets_neither_files_nor_team_of_former_one() {
    let done = station("station-add", &[]);
    assert!(done.ok, "{}", done.errors);
    // Набора `ws-5` нет, но том с файлами от него остался: номер пропускается.
    assert_eq!(done.applied[0]["metadata"]["name"], "ws-6");
    // А запись о шестой могла остаться в aga: её убирают раньше, чем появится под.
    let forgotten = done.call("/app/aga forget-station ws-6");
    assert!(forgotten < done.call("apply -f -"), "{}", done.log);
}

fn memory_limit(set: &Value) -> &str {
    let container = &set["spec"]["template"]["spec"]["containers"][0];
    container["resources"]["limits"]["memory"].as_str().unwrap()
}

#[test]
fn new_station_can_be_given_memory_limit() {
    let done = station("station-add", &[("MEMORY", "6Gi")]);
    assert!(done.ok, "{}", done.errors);
    assert_eq!(memory_limit(&done.applied[0]), "6Gi");

    let refused = station("station-add", &[("MEMORY", "много")]);
    assert!(!refused.ok);
    assert!(refused.errors.contains("MEMORY"), "{}", refused.errors);
    refused.assert_changed_nothing();
}

#[test]
fn stand_command_does_not_delete_station_without_confirmation() {
    let refused = station("station-delete", &[("WS", "ws-4")]);
    assert!(!refused.ok);
    assert!(refused.errors.contains("YES=1"), "{}", refused.errors);
    refused.assert_changed_nothing();
}

#[test]
fn stand_command_deletes_station_with_its_files_and_tells_aga_to_forget_it() {
    let done = station("station-delete", &[("WS", "ws-4"), ("YES", "1")]);
    assert!(done.ok, "{}", done.errors);
    let set = done.call("delete statefulset ws-4 ");
    let files = done.call("delete pvc data-ws-4-0 ");
    // Последней: пока под жив, aga нашла бы станцию и записала её заново.
    let forgotten = done.call("/app/aga forget-station ws-4");
    assert!(set < files && files < forgotten, "{}", done.log);
}

#[test]
fn stand_own_station_is_not_deleted_by_stand_command() {
    let refused = station("station-delete", &[("WS", "ws-2"), ("YES", "1")]);
    assert!(!refused.ok);
    assert!(refused.errors.contains("ws-2"), "{}", refused.errors);
    refused.assert_changed_nothing();
}
