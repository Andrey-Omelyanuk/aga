//! Чарт `infra/chart`: с чем aga поднимется в чужом кластере и от каких настроек
//! установка откажется сразу, а не сломается потом.

use serde::Deserialize;
use serde_yaml::Value;

use crate::testing::{chart_with, helm_template};

const DOMAIN: &str = "--set=domain=aga.test";

/// Манифесты установки с настройками `set` сверх домена.
fn install(set: &[&str]) -> Vec<Value> {
    let args: Vec<_> = [DOMAIN].iter().chain(set).copied().collect();
    serde_yaml::Deserializer::from_str(&chart_with(&args).unwrap())
        .map(|doc| Value::deserialize(doc).unwrap())
        .filter(|doc| !doc.is_null())
        .collect()
}

fn find<'a>(docs: &'a [Value], kind: &str, name: &str) -> Option<&'a Value> {
    docs.iter()
        .find(|doc| doc["kind"] == kind && doc["metadata"]["name"] == name)
}

/// Переменная окружения первого контейнера.
fn env<'a>(workload: &'a Value, name: &str) -> &'a Value {
    let vars = &workload["spec"]["template"]["spec"]["containers"][0]["env"];
    let found = vars
        .as_sequence()
        .unwrap()
        .iter()
        .find(|v| v["name"] == name);
    found.unwrap_or_else(|| panic!("нет {name}"))
}

fn refusal(args: &[&str]) -> String {
    chart_with(args).unwrap_err()
}

#[test]
fn domain_alone_is_enough_to_install() {
    let docs = install(&[]);
    let core = find(&docs, "Deployment", "aga-core").unwrap();
    let front = find(&docs, "Deployment", "aga-front").unwrap();
    assert_eq!(env(core, "AGA_FRONT_URL")["value"], "https://aga.test");
    assert_eq!(env(front, "API_ENDPOINT")["value"], "https://api.aga.test");
    assert_eq!(
        env(front, "PUBSUB_ENDPOINT")["value"],
        "wss://pub-sub.aga.test/connection/websocket"
    );
    // Сертификат — на все три адреса; контроллер и класс дисков — кластера.
    let ingress = &find(&docs, "Ingress", "aga").unwrap()["spec"];
    let hosts = serde_json::to_value(&ingress["tls"][0]["hosts"]).unwrap();
    let all = serde_json::json!(["aga.test", "api.aga.test", "pub-sub.aga.test"]);
    assert_eq!(hosts, all);
    assert!(ingress["ingressClassName"].is_null());
    for claim in docs.iter().filter(|d| d["kind"] == "PersistentVolumeClaim") {
        assert!(claim["spec"]["storageClassName"].is_null());
    }
}

#[test]
fn install_without_domain_says_what_to_set() {
    assert!(refusal(&[]).contains("domain"));
}

/// Образов aga в общем реестре нет: без них поды ждали бы того, чего не бывает.
#[test]
fn install_without_images_says_how_to_get_them() {
    assert!(helm_template(&[DOMAIN])
        .unwrap_err()
        .contains("make install"));
}

#[test]
fn built_images_reach_their_workloads() {
    let docs = install(&[]);
    for (kind, name, image) in [
        ("Deployment", "aga-core", "core:1"),
        ("Deployment", "aga-agent", "core:1"),
        ("Deployment", "aga-front", "front:1"),
        ("StatefulSet", "ws", "ws:1"),
    ] {
        let workload = find(&docs, kind, name).unwrap();
        let container = &workload["spec"]["template"]["spec"]["containers"][0];
        assert_eq!(container["image"], image, "{name}");
    }
}

/// Значения секретов — только в Secret: конфиг и манифесты подов читает каждый, кому
/// виден namespace.
#[test]
fn secrets_are_generated_and_live_only_in_secret() {
    let docs = install(&[]);
    let secret = &find(&docs, "Secret", "aga-secrets").unwrap()["data"];
    let secret = secret.as_mapping().unwrap();
    assert_eq!(secret.len(), 4);
    let others: Vec<_> = docs.iter().filter(|d| d["kind"] != "Secret").collect();
    let others = serde_yaml::to_string(&others).unwrap();
    for (key, value) in secret {
        use base64::Engine;
        let engine = base64::engine::general_purpose::STANDARD;
        let value = engine.decode(value.as_str().unwrap()).unwrap();
        assert_eq!(value.len(), 48, "{key:?}");
        assert!(!others.contains(std::str::from_utf8(&value).unwrap()));
    }
}

#[test]
fn own_secret_replaces_generated_one() {
    let docs = install(&["--set=secrets.existingSecret=mine"]);
    assert!(docs.iter().all(|doc| doc["kind"] != "Secret"));
    let core = find(&docs, "Deployment", "aga-core").unwrap();
    let from = &env(core, "AGA_S3_SECRET_KEY")["valueFrom"]["secretKeyRef"]["name"];
    assert_eq!(from, "mine");
}

/// `helm uninstall` не стирает чаты, файлы и ключи от них.
#[test]
fn uninstall_keeps_data() {
    let docs = install(&[]);
    for (kind, name) in [
        ("PersistentVolumeClaim", "aga-data"),
        ("PersistentVolumeClaim", "aga-s3-data"),
        ("Secret", "aga-secrets"),
    ] {
        let doc = find(&docs, kind, name).unwrap();
        let policy = &doc["metadata"]["annotations"]["helm.sh/resource-policy"];
        assert_eq!(policy, "keep", "{name}");
    }
}

#[test]
fn stations_go_to_their_own_node() {
    let docs = install(&[
        "--set=stations.nodeSelector.role=stations",
        "--set=stations.tolerations[0].key=stations",
    ]);
    let stations = find(&docs, "StatefulSet", "ws").unwrap();
    let stations = &stations["spec"]["template"]["spec"];
    assert_eq!(stations["nodeSelector"]["role"], "stations");
    assert_eq!(stations["tolerations"][0]["key"], "stations");
    let core = find(&docs, "Deployment", "aga-core").unwrap();
    assert!(core["spec"]["template"]["spec"]["nodeSelector"].is_null());
}

#[test]
fn sso_addresses_come_from_realm() {
    let docs = install(&[
        "--set=sso.enabled=true,sso.syncUsers=true,sso.clientSecret=s3cret",
        "--set=sso.issuer=https://sso.test/realms/aga",
    ]);
    let config = &find(&docs, "ConfigMap", "aga-config").unwrap()["data"]["roles.yaml"];
    let config: crate::config::Config = serde_yaml::from_str(config.as_str().unwrap()).unwrap();
    let sso = config.enabled_sso().unwrap();
    let oidc = "https://sso.test/realms/aga/protocol/openid-connect";
    assert_eq!(sso.jwks_url.clone().unwrap(), format!("{oidc}/certs"));
    assert_eq!(sso.token_url.clone().unwrap(), format!("{oidc}/token"));
    assert_eq!(
        sso.users_url.as_deref(),
        Some("https://sso.test/admin/realms/aga/users")
    );
    let core = find(&docs, "Deployment", "aga-core").unwrap();
    let key = &env(core, "AGA_SSO_CLIENT_SECRET")["valueFrom"]["secretKeyRef"]["key"];
    assert_eq!(key, "sso-client-secret");
}

#[test]
fn aga_open_to_everyone_is_not_installed() {
    let refused = refusal(&[DOMAIN, "--set=auth.local=false"]);
    assert!(refused.contains("без входа"), "{refused}");
}

/// Внутри зоны публикаций ядро отвечает только приложениями: aga бы не открылась.
#[test]
fn publication_zone_over_aga_address_is_refused() {
    let refused = refusal(&[DOMAIN, "--set=apps.url=https://aga.test"]);
    assert!(refused.contains("apps.url"), "{refused}");
}
