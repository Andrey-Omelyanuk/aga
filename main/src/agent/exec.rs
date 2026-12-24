//! Исполнение команд в поде станции (`kubectl exec`).

use std::time::Duration;

use base64::Engine;
use tokio::process::Command;

use crate::scope::WORKSTATION_USER;

/// Ошибка, которую ловят только ради текста.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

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
#[derive(Debug, Clone)]
pub enum Executor {
    /// Локальное исполнение `sh -c` — вместо станции в тестах.
    #[cfg(test)]
    Sh,
    /// Исполнение внутри пода воркстейшна через `kubectl exec`.
    /// `kubectl` — путь к бинарю (`AGA_K8S_KUBECTL` кластера).
    KubectlExec {
        kubectl: String,
        namespace: String,
        pod: String,
    },
}

/// Аргументы для `kubectl exec` в под станции. Сам `kubectl exec` входит в под
/// от root; команда пользователя станции снижает права до `aga` через `su`
/// (как песочница обычного агента, `scope.rs`): от root читались бы и файлы,
/// закрытые от участников, — например окружение станции с секретами.
pub fn kubectl_exec_args(namespace: &str, pod: &str, command: &str, run_as: RunAs) -> Vec<String> {
    let shell: &[&str] = match run_as {
        RunAs::Root => &["sh", "-c"],
        RunAs::Station => &["su", "-s", "/bin/sh", WORKSTATION_USER, "-c"],
    };
    ["exec", "-n", namespace, pod, "--"]
        .iter()
        .chain(shell)
        .copied()
        .chain([command])
        .map(str::to_string)
        .collect()
}

/// От чьего имени идёт команда в воркстейшне: пользователь станции `aga` (файлы
/// и git для людей) или root (команды агентов: обычного в его пользователя
/// переводит песочница, `scope.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAs {
    Station,
    Root,
}

/// Процесс `command` executor'ом. `interactive` — stdin открыт (`exec -i`) для
/// долгоживущих stdio-серверов (MCP); пайпы и время жизни настраивает
/// вызывающий.
pub fn exec_command(
    executor: &Executor,
    command: &str,
    interactive: bool,
    run_as: RunAs,
) -> Command {
    match executor {
        #[cfg(test)]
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
            let mut args = kubectl_exec_args(namespace, pod, command, run_as);
            if interactive {
                args.insert(1, "-i".to_string());
            }
            let mut c = Command::new(kubectl);
            c.args(args);
            c
        }
    }
}

/// Исполнить `command` от пользователя станции и вернуть stdout строкой.
/// Общий путь для служебных команд ядра (просмотр файлов, git): ненулевой код
/// выхода — ошибка.
pub async fn execute_via_executor(executor: &Executor, command: &str) -> Result<String, BoxError> {
    let output = run_as(executor, command, RunAs::Station).await?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if output.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(format!("Command failed: {stderr}\n{stdout}").into())
}

/// Исполнить `command` от выбранного пользователя и вернуть процесс целиком
/// (код выхода, stdout, stderr). Ошибка — только если не удалось запустить сам
/// executor.
pub async fn run_as(
    executor: &Executor,
    command: &str,
    run_as: RunAs,
) -> Result<std::process::Output, BoxError> {
    Ok(exec_command(executor, command, false, run_as)
        .output()
        .await?)
}

/// Байты из вывода `base64` на станции: утилита переносит строки, а декодеру
/// нужна сплошная.
pub fn decode_base64(output: &str) -> Result<Vec<u8>, BoxError> {
    let compact: String = output.split_whitespace().collect();
    base64::engine::general_purpose::STANDARD
        .decode(compact)
        .map_err(|e| format!("base64 decode: {e}").into())
}
