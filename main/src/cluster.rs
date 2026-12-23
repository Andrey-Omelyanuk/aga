//! # Воркстейшн = под/контейнер
//!
//! В стенде `ws-<id>` — под в неймспейсе кластера, команды агента — `kubectl
//! exec`; в dev (`AGA_WS_BACKEND=docker`) — контейнер `ws-<id>`, команды —
//! `docker exec`. Pod-манифест рендерит `cluster.rs` из шаблона (встроенный
//! дефолт совпадает с `infra/k8s/workstation-pod.yaml`); под привилегированный
//! (DinD) и без доступа к k8s API (`automountServiceAccountToken: false`). В
//! docker-режиме `create_workstation` переиспользует уже существующий контейнер
//! `ws-<id>` (compose-стенд поднимает их заранее), иначе запускает `docker run`
//! (локальный путь — бинд-маунт, git-URL — клонирование как в k8s).
//!
//! # Жизненный цикл воркстейшна
//!
//! При подъёме в ws может монтироваться именованный k8s-Secret (секреты для
//! сторонних CLI, `secret` у воркстейшна) — хранится только имя, в pod
//! рендерится volume+volumeMount; docker-бэкенд секрет игнорирует. SSH-ключа
//! aga на станциях нет (ни Secret'а, ни `/settings/ssh-key`): git проектов
//! станции берут из ядра. Станция поднимается ПУСТОЙ (её создают
//! админ/сид/стенд; HTTP-роутов создания/удаления/освобождения/`down` у
//! `/workstations` нет — только `GET /workstations`): `create_pod` с пустым
//! `GIT_URL`, entrypoint инициализирует пустое git-репо в `/work/project`.
//! Проект на станцию ставит агент-админ (клон в `/work/project` — там его
//! показывают файлы и изменения станции); изменения считаются от ветки по
//! умолчанию репозитория проекта в ядре — `origin` клона. Восстановления сессии
//! с упавшей станции нет — связи сессии и станции нет.

use std::process::Output;
use std::time::{Duration, Instant};

use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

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

/// Управление воркстейшнами: в Kubernetes — поды (kubectl), в dev — контейнеры
/// (docker). Кластером/контейнерами управляет только ядро; агент внутри
/// воркстейшна про него не знает.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Cluster {
    pub backend: Backend,
    pub kubectl: String,
    pub namespace: String,
    pub template: String,
    pub image: String,
    /// Префикс имён ws-контейнеров/подов (env `AGA_WS_PREFIX`). В k8s пуст;
    /// dev-стенд задаёт `aga-<user>-`, чтобы контейнеры разных пользователей на
    /// общем Docker-демоне не сталкивались.
    pub ws_prefix: String,
    pub wait_timeout_secs: u64,
}

#[allow(dead_code)]
#[derive(Debug, Error)]
pub enum ClusterError {
    #[error("kubectl failed: {0}")]
    Kubectl(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Дефолтный манифест воркстейшн-пода. Реальный файл живёт в
/// `infra/k8s/workstation-pod.yaml`; этот текст — такой же, чтобы модуль был
/// самодостаточен и тестируем без файловой системы.
#[allow(dead_code)]
const DEFAULT_TEMPLATE: &str = r#"apiVersion: v1
kind: Pod
metadata:
  name: {{POD_NAME}}
  labels:
    app: aga-workstation
spec:
  automountServiceAccountToken: false
  containers:
    - name: workstation
      image: {{IMAGE}}
      imagePullPolicy: IfNotPresent
      command: ["/entrypoint.sh"]
      readinessProbe:
        exec:
          command: ["sh", "-c", "test -d /work/project/.git"]
        initialDelaySeconds: 2
        periodSeconds: 3
      env:
        - name: GIT_URL
          value: "{{GIT_URL}}"
        - name: BRANCH
          value: "{{BRANCH}}"
      securityContext:
        privileged: true
      resources:
        requests:
          cpu: "500m"
          memory: "512Mi"
        limits:
          cpu: "1"
          memory: "1Gi"
  restartPolicy: OnFailure
"#;

fn env(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

#[allow(dead_code)]
impl Cluster {
    pub fn from_env() -> Self {
        let wait_timeout_secs = std::env::var("AGA_K8S_WAIT_TIMEOUT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(120);
        Self {
            backend: Backend::from_env(),
            kubectl: env("AGA_K8S_KUBECTL", "kubectl"),
            namespace: env("AGA_K8S_NAMESPACE", "default"),
            template: env("AGA_K8S_TEMPLATE", "./infra/k8s/workstation-pod.yaml"),
            image: env("AGA_K8S_IMAGE", "aga-workstation:latest"),
            ws_prefix: env("AGA_WS_PREFIX", ""),
            wait_timeout_secs,
        }
    }

    /// Имя пода/контейнера воркстейшна. Производное от id: стабильно и уникально.
    /// Префикс — `ws_prefix` из env `AGA_WS_PREFIX` (dev: `aga-<user>-`; k8s: пуст).
    pub fn pod_name(&self, ws_id: i64) -> String {
        format!("{}ws-{ws_id}", self.ws_prefix)
    }

    /// Ветка, на которой воркстейшн работает в своём поде.
    pub fn branch_name(ws_id: i64) -> String {
        format!("ws-{ws_id}")
    }

    /// Аргументы `docker run` для контейнера воркстейшна. Абсолютный путь на
    /// хосте монтируется в `/work/project` (entrypoint клон пропускает, работа
    /// идёт с примонтированной копией); git-URL клонируется как в k8s
    /// (GIT_URL/BRANCH).
    pub fn docker_run_args(
        container: &str,
        image: &str,
        git_url: &str,
        branch: &str,
    ) -> Vec<String> {
        let mut args = vec![
            "run".to_string(),
            "-d".to_string(),
            "--name".to_string(),
            container.to_string(),
            "--privileged".to_string(),
        ];
        if git_url.starts_with('/') {
            args.extend(["-v".to_string(), format!("{git_url}:/work/project")]);
        } else {
            args.extend([
                "-e".to_string(),
                format!("GIT_URL={git_url}"),
                "-e".to_string(),
                format!("BRANCH={branch}"),
            ]);
        }
        args.extend([image.to_string(), "/entrypoint.sh".to_string()]);
        args
    }

    /// Собрать манифест воркстейшн-пода: под с собственным Docker (DinD),
    /// клоном проекта из git и работой на своей ветке. Опциональный
    /// `secret` — имя k8s-Secret из кластера, который монтируется в под
    /// (секреты для сторонних CLI: ssh-ключ и т.п.); без имени секрета нет.
    pub fn render_workstation_manifest(
        &self,
        pod_name: &str,
        git_url: &str,
        branch: &str,
        secret: Option<&str>,
    ) -> Result<String, ClusterError> {
        let template = std::fs::read_to_string(&self.template).unwrap_or_else(|_| {
            // Файл можно не класть рядом с бинарником — встроенный дефолт
            // совпадает с инфраструктурным шаблоном.
            DEFAULT_TEMPLATE.to_string()
        });
        let mut manifest = template
            .replace("{{POD_NAME}}", pod_name)
            .replace("{{GIT_URL}}", git_url)
            .replace("{{BRANCH}}", branch)
            .replace("{{IMAGE}}", &self.image);
        if let Some(secret) = secret {
            // Монтируем секрет как файлы в контейнер (read-only) — точки входа
            // стабильны в обоих шаблонах (встроенном и в `infra/k8s`).
            manifest = manifest.replace(
                "      securityContext:\n        privileged: true",
                &format!(
                    "      securityContext:\n        privileged: true\n\
                     \x20     volumeMounts:\n\
                     \x20       - name: {secret}\n\
                     \x20         mountPath: /etc/secrets/{secret}\n\
                     \x20         readOnly: true"
                ),
            );
            manifest = manifest.replace(
                "  restartPolicy: OnFailure",
                &format!(
                    "  volumes:\n\
                     \x20   - name: {secret}\n\
                     \x20     secret:\n\
                     \x20       secretName: {secret}\n  restartPolicy: OnFailure"
                ),
            );
        }
        Ok(manifest)
    }

    /// Создать воркстейшн (под в k8s или контейнер в docker по backend).
    pub async fn create_pod(
        &self,
        pod_name: &str,
        git_url: &str,
        branch: &str,
        secret: Option<&str>,
    ) -> Result<(), ClusterError> {
        match self.backend {
            Backend::Docker => self.create_container(pod_name, git_url, branch).await,
            Backend::K8s => self.create_k8s_pod(pod_name, git_url, branch, secret).await,
        }
    }

    /// Создать под воркстейшна в кластере (`kubectl apply -f -`).
    async fn create_k8s_pod(
        &self,
        pod_name: &str,
        git_url: &str,
        branch: &str,
        secret: Option<&str>,
    ) -> Result<(), ClusterError> {
        let manifest = self.render_workstation_manifest(pod_name, git_url, branch, secret)?;
        let mut child = Command::new(&self.kubectl)
            .args(["apply", "-f", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(manifest.as_bytes()).await?;
        }
        check_output(child.wait_with_output().await?)?;
        Ok(())
    }

    /// Создать/переиспользовать контейнер воркстейшна (docker). Уже
    /// существующий (compose-стенд) — переиспользуем: запущенный — без
    /// действий, остановленный — стартуем.
    async fn create_container(
        &self,
        container: &str,
        git_url: &str,
        branch: &str,
    ) -> Result<(), ClusterError> {
        let inspect = Command::new("docker")
            .args(["inspect", "-f", "{{.State.Running}}", container])
            .output()
            .await?;
        if inspect.status.success() {
            if String::from_utf8_lossy(&inspect.stdout).trim() == "true" {
                return Ok(());
            }
            let output = Command::new("docker")
                .args(["start", container])
                .output()
                .await?;
            check_output(output)?;
            return Ok(());
        }
        let output = Command::new("docker")
            .args(Self::docker_run_args(
                container,
                &self.image,
                git_url,
                branch,
            ))
            .output()
            .await?;
        check_output(output)?;
        Ok(())
    }

    /// Удалить воркстейшн (под в k8s или контейнер в docker).
    pub async fn delete_pod(&self, pod_name: &str) -> Result<(), ClusterError> {
        match self.backend {
            Backend::Docker => {
                let output = Command::new("docker")
                    .args(["rm", "-f", pod_name])
                    .output()
                    .await?;
                check_output(output)?;
                Ok(())
            }
            Backend::K8s => {
                let output = Command::new(&self.kubectl)
                    .args([
                        "delete",
                        "pod",
                        pod_name,
                        "-n",
                        &self.namespace,
                        "--ignore-not-found",
                    ])
                    .output()
                    .await?;
                check_output(output)?;
                Ok(())
            }
        }
    }

    /// Ждать готовности воркстейшна: под — Ready (проект склонирован,
    /// readinessProbe в манифесте), контейнер — `test -d /work/project/.git`.
    /// Возвращает false по таймауту или при падении (образ ещё тянется /
    /// контейнер не готов).
    pub async fn wait_ready(&self, pod_name: &str) -> Result<bool, ClusterError> {
        match self.backend {
            Backend::Docker => self.wait_container_ready(pod_name).await,
            Backend::K8s => self.wait_k8s_pod_ready(pod_name).await,
        }
    }

    async fn wait_container_ready(&self, container: &str) -> Result<bool, ClusterError> {
        let deadline = Instant::now() + Duration::from_secs(self.wait_timeout_secs);
        loop {
            let output = Command::new("docker")
                .args(["exec", container, "sh", "-c", "test -d /work/project/.git"])
                .output()
                .await?;
            if output.status.success() {
                return Ok(true);
            }
            if Instant::now() > deadline {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    async fn wait_k8s_pod_ready(&self, pod_name: &str) -> Result<bool, ClusterError> {
        let deadline = Instant::now() + Duration::from_secs(self.wait_timeout_secs);
        loop {
            let output = Command::new(&self.kubectl)
                .args([
                    "get",
                    "pod",
                    pod_name,
                    "-n",
                    &self.namespace,
                    "-o",
                    "jsonpath={.status.conditions[?(@.type==\"Ready\")].status}",
                ])
                .output()
                .await?;
            let ready = String::from_utf8_lossy(&output.stdout).trim().to_string();
            match ready.as_str() {
                "True" => return Ok(true),
                "False" => {
                    if Instant::now() > deadline {
                        return Ok(false);
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                _ => {
                    if Instant::now() > deadline {
                        return Ok(false);
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    }
}

#[allow(dead_code)]
fn check_output(output: Output) -> Result<(), ClusterError> {
    if output.status.success() {
        Ok(())
    } else {
        Err(ClusterError::Kubectl(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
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
            template: "/nonexistent/workstation-pod.yaml".into(),
            image: "aga-workstation:test".into(),
            ws_prefix: String::new(),
            wait_timeout_secs: 1,
        }
    }

    #[test]
    fn workstation_renders_pod_with_git_url_and_branch() {
        let c = cluster();
        let m = c
            .render_workstation_manifest("ws-3", "https://example.com/proj.git", "ws-3", None)
            .unwrap();
        assert!(m.contains("name: ws-3"));
        assert!(m.contains("https://example.com/proj.git"));
        assert!(m.contains("value: \"ws-3\""));
        assert!(m.contains("aga-workstation:test"));
    }

    #[test]
    fn workstation_pod_mounts_named_secret() {
        let c = cluster();
        let m = c
            .render_workstation_manifest("ws-3", "https://x.git", "ws-3", Some("creds"))
            .unwrap();
        // Секрет из кластера монтируется в под по имени, только когда задан.
        assert!(m.contains("secretName: creds"));
        assert!(m.contains("volumeMounts:"));
        assert!(m.contains("mountPath: /etc/secrets/creds"));
        assert!(m.contains("readOnly: true"));
        let plain = c
            .render_workstation_manifest("ws-3", "https://x.git", "ws-3", None)
            .unwrap();
        assert!(!plain.contains("secretName"));
        assert!(!plain.contains("volumeMounts"));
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

    #[test]
    fn workstation_pod_has_no_k8s_api_access() {
        let c = cluster();
        let m = c
            .render_workstation_manifest("ws-1", "https://x.git", "ws-1", None)
            .unwrap();
        assert!(m.contains("automountServiceAccountToken: false"));
        assert!(!m.contains("serviceAccountName"));
    }

    #[test]
    fn docker_run_clones_git_url_like_k8s() {
        assert_eq!(
            Cluster::docker_run_args(
                "ws-3",
                "aga-workstation:dev",
                "https://example.com/proj.git",
                "ws-3"
            ),
            vec![
                "run",
                "-d",
                "--name",
                "ws-3",
                "--privileged",
                "-e",
                "GIT_URL=https://example.com/proj.git",
                "-e",
                "BRANCH=ws-3",
                "aga-workstation:dev",
                "/entrypoint.sh"
            ]
        );
    }

    #[test]
    fn docker_run_mounts_local_project_path() {
        assert_eq!(
            Cluster::docker_run_args(
                "ws-4",
                "aga-workstation:dev",
                "/home/dev/examples/game-xo",
                "ws-4"
            ),
            vec![
                "run",
                "-d",
                "--name",
                "ws-4",
                "--privileged",
                "-v",
                "/home/dev/examples/game-xo:/work/project",
                "aga-workstation:dev",
                "/entrypoint.sh"
            ]
        );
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
