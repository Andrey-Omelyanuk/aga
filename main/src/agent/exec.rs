//! Исполнение команд: локальный `sh`, под (`kubectl exec`) или контейнер
//! (`docker exec`) воркстейшна.

use std::time::Duration;
use tokio::process::Command;

/// Предел времени команды агента: env `AGA_COMMAND_TIMEOUT_SECS` (600 по
/// умолчанию). Зависшая команда (сервер, `watch`, ожидание ввода) иначе
/// держала бы прогон и очередь агента бесконечно.
pub fn command_timeout() -> Duration {
    static SECS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    Duration::from_secs(*SECS.get_or_init(|| {
        std::env::var("AGA_COMMAND_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(600)
    }))
}

/// Способ исполнения команд.
#[derive(Debug, Clone, Default)]
pub enum Executor {
    /// Локальное исполнение `sh -c` (dev-режим, без воркстейшна).
    #[default]
    Sh,
    /// Исполнение внутри пода воркстейшна через `kubectl exec`.
    /// `kubectl` — путь к бинарю (`AGA_K8S_KUBECTL` кластера).
    KubectlExec {
        kubectl: String,
        namespace: String,
        pod: String,
    },
    /// Исполнение внутри контейнера воркстейшна через `docker exec` (dev).
    DockerExec { container: String },
}

/// Аргументы для `kubectl exec` в под воркстейшна.
pub fn kubectl_exec_args(namespace: &str, pod: &str, command: &str) -> Vec<String> {
    vec![
        "exec".to_string(),
        "-n".to_string(),
        namespace.to_string(),
        pod.to_string(),
        "--".to_string(),
        "sh".to_string(),
        "-c".to_string(),
        command.to_string(),
    ]
}

/// Аргументы для `docker exec` в контейнер воркстейшна. В отличие от kubectl,
/// docker exec разделитель `--` не понимает — команда идёт сразу после имени.
/// Служебные команды ядра в станции выполняются от uid/gid 1000 (владелец
/// bind-mount на хосте dev), чтобы файлы проекта принадлежали хостовому
/// пользователю, а не root. uid 1000 в образе воркстейшна — пользователь
/// `aga` с home `/home/aga` (Dockerfile).
pub fn docker_exec_args(container: &str, command: &str) -> Vec<String> {
    vec![
        "exec".to_string(),
        "-u".to_string(),
        "1000:1000".to_string(),
        container.to_string(),
        "sh".to_string(),
        "-c".to_string(),
        command.to_string(),
    ]
}

/// От чьего имени идёт команда в воркстейшне: пользователь станции `aga`
/// (обычный агент в выданных папках) или root (агент-админ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAs {
    Station,
    Root,
}

/// Процесс `command` executor'ом. `interactive` — stdin открыт (`exec -i`) для
/// долгоживущих stdio-серверов (MCP); пайпы и время жизни настраивает
/// вызывающий. В k8s `kubectl exec` и так идёт от root пода; в docker
/// пользователь задаётся явно.
pub fn exec_command(
    executor: &Executor,
    command: &str,
    interactive: bool,
    run_as: RunAs,
) -> Command {
    match executor {
        Executor::Sh => {
            let mut c = Command::new("sh");
            c.arg("-c").arg(command);
            c
        }
        Executor::KubectlExec {
            kubectl,
            namespace,
            pod,
        } => {
            let mut args = kubectl_exec_args(namespace, pod, command);
            if interactive {
                args.insert(1, "-i".to_string());
            }
            let mut c = Command::new(kubectl);
            c.args(args);
            c
        }
        Executor::DockerExec { container } => {
            let mut args = docker_exec_args(container, command);
            if run_as == RunAs::Root {
                args[2] = "0:0".to_string();
            }
            if interactive {
                args.insert(1, "-i".to_string());
            }
            let mut c = Command::new("docker");
            c.args(args);
            c
        }
    }
}

/// Исполнить `command` выбранным executor'ом и вернуть stdout строкой.
/// Общий путь для служебных команд ядра (просмотр файлов, git, ws_ops):
/// ненулевой код выхода — ошибка.
pub async fn execute_via_executor(
    executor: &Executor,
    command: &str,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    collect_output(run_via_executor(executor, command).await?)
}

/// Исполнить `command` и вернуть процесс целиком (код выхода, stdout, stderr).
/// Ошибка — только если не удалось запустить сам executor.
pub async fn run_via_executor(
    executor: &Executor,
    command: &str,
) -> Result<std::process::Output, Box<dyn std::error::Error + Send + Sync>> {
    run_as(executor, command, RunAs::Station).await
}

/// То же от выбранного пользователя.
pub async fn run_as(
    executor: &Executor,
    command: &str,
    run_as: RunAs,
) -> Result<std::process::Output, Box<dyn std::error::Error + Send + Sync>> {
    Ok(exec_command(executor, command, false, run_as)
        .output()
        .await?)
}

fn collect_output(
    output: std::process::Output,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!("Command failed: {}\n{}", stderr, stdout).into())
    }
}
