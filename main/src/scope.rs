use crate::chat::StationAccess;
use crate::shell::quote as shell_quote;

// === Станция: держатель и гости ===
//
// На станции работают только агенты; люди лишь смотрят её файлы и изменения.
// Держатель и гости на станции равны: оба хозяева — команды от root без
// песочницы, ставят системное и пишут куда угодно. Различаются они только
// правом вести доступ (пускать и убирать гостей, отпускать и передавать
// станцию — `chat/stations.rs`). Кто работает на одной станции, доверяет
// остальным на ней: границы между держателем и гостями нет.

/// Рабочая область станции: cwd команд участников станции.
pub const STATION_ROOT: &str = "/work";

/// git на станции работает с репозиторием любого владельца: участники
/// станции (root) и служебные команды ядра (uid 1000: просмотр изменений)
/// создают репозитории друг для друга — иначе git отказался бы с ними
/// работать («dubious ownership»).
pub const GIT_ANY_OWNER: &str =
    "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0='*'";

/// Команда хозяина станции: от root, без песочницы, cwd — рабочая область.
pub fn holder_command(root: &str, command: &str) -> String {
    format!("cd {} && {GIT_ANY_OWNER} && {command}", shell_quote(root))
}

/// Доступ команды к ресурсам ядра (git проектов): адрес ядра, как его видят
/// станции, и токен, выданный на эту команду от имени пользователя агента.
/// На станции он живёт только в окружении команды — на диск не пишется.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreAccess {
    pub url: String,
    pub token: String,
}

/// Окружение команды с доступом к ядру: `AGA_URL`, `AGA_TOKEN` и заголовок
/// авторизации для git ядра (`http.<AGA_URL>/git/.extraHeader`) — только для
/// адресов ядра, во внешние репозитории токен не уходит.
fn core_access_exports(core: &CoreAccess) -> String {
    let url = core.url.trim_end_matches('/');
    format!(
        "export GIT_CONFIG_COUNT=2 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0='*' \
         GIT_CONFIG_KEY_1={} GIT_CONFIG_VALUE_1={} AGA_URL={} AGA_TOKEN={}",
        shell_quote(&format!("http.{url}/git/.extraHeader")),
        shell_quote(&format!("Authorization: Bearer {}", core.token)),
        shell_quote(url),
        shell_quote(&core.token)
    )
}

/// Команда участника станции: держатель и гость идут одинаково — хозяевами
/// (см. шапку модуля); с доступом к ядру — в окружении команды.
pub fn station_command(
    access: &StationAccess,
    root: &str,
    core: Option<&CoreAccess>,
    command: &str,
) -> String {
    match (access, core) {
        (StationAccess::Holder | StationAccess::Guest, None) => holder_command(root, command),
        (StationAccess::Holder | StationAccess::Guest, Some(core)) => format!(
            "cd {} && {} && {command}",
            shell_quote(root),
            core_access_exports(core)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_command_runs_as_root_without_sandbox_like_holder() {
        assert_eq!(
            station_command(&StationAccess::Guest, STATION_ROOT, None, "touch x"),
            holder_command(STATION_ROOT, "touch x")
        );
        assert!(
            !station_command(&StationAccess::Guest, STATION_ROOT, None, "x").contains("unshare")
        );
    }

    // === Живые проверки на образе станции: нужны docker и образ
    // `aga-workstation:dev` (`cargo test -- --ignored station_live`). ===

    /// Станция с проектом: README в корне и docs/, всё — от пользователя
    /// станции (как после клона агентом).
    const STATION_SETUP: &str = "set -e; mkdir -p /work/project/docs && cd /work/project \
         && git init -q && echo orig > README.md && chown -R 1000:1000 /work /home/aga";

    /// Скрипт в контейнере образа станции (privileged — как под станции).
    fn run_in_station(script: &str) -> String {
        let image =
            std::env::var("AGA_WS_IMAGE").unwrap_or_else(|_| "aga-workstation:dev".to_string());
        let setup = format!("{STATION_SETUP}\nset +e\n{script}");
        let args = [
            "run",
            "--rm",
            "--privileged",
            "--entrypoint",
            "sh",
            &image,
            "-c",
            &setup,
        ];
        let out = std::process::Command::new("docker")
            .args(args)
            .output()
            .expect("docker недоступен");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(
            out.status.success(),
            "{text}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        text
    }

    /// Команда как её запускает агент: строка для `sh -c` от root.
    fn as_root(command: &str) -> String {
        format!("sh -c {}", shell_quote(command))
    }

    #[test]
    #[ignore]
    fn station_live_agent_installs_system_packages_on_own_station() {
        let out = run_in_station(&as_root(&holder_command(
            STATION_ROOT,
            "apk add --no-cache -q jq >/dev/null && jq --version && id -u",
        )));
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[0].starts_with("jq-"), "{out}");
        assert_eq!(lines[1], "0", "{out}");
    }

    #[test]
    #[ignore]
    fn station_live_agent_writes_anywhere_on_own_station() {
        let out = run_in_station(&as_root(&holder_command(
            STATION_ROOT,
            "echo etc > /etc/aga-holder && echo opt > /opt/aga-holder \
             && echo mine > project/README.md && echo docs > project/docs/d.txt \
             && cat /etc/aga-holder /opt/aga-holder project/README.md project/docs/d.txt \
             && git -C project status --short",
        )));
        // git от root в репозитории пользователя станции не отказывает.
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec!["etc", "opt", "mine", "docs", "?? README.md", "?? docs/"],
            "{out}"
        );
    }

    /// Команда гостя — как её строит агент на станции, где он гость.
    fn guest(command: &str) -> String {
        as_root(&station_command(
            &StationAccess::Guest,
            STATION_ROOT,
            None,
            command,
        ))
    }

    #[test]
    #[ignore]
    fn station_live_guest_installs_system_packages_on_station() {
        let out = run_in_station(&guest(
            "apk add --no-cache -q jq >/dev/null && jq --version && id -u",
        ));
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[0].starts_with("jq-"), "{out}");
        assert_eq!(lines[1], "0", "{out}");
    }

    #[test]
    #[ignore]
    fn station_live_guest_writes_anywhere_on_station() {
        let out = run_in_station(&guest(
            "echo etc > /etc/aga-guest && echo home > /home/aga/g.txt \
             && echo mine > project/README.md && echo work > /work/g.txt \
             && cat /etc/aga-guest /home/aga/g.txt project/README.md /work/g.txt",
        ));
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec!["etc", "home", "mine", "work"],
            "{out}"
        );
    }

    #[test]
    #[ignore]
    fn station_live_guest_reads_any_file_of_station() {
        let out = run_in_station(&guest(
            "cat /work/project/README.md && ls /home/aga >/dev/null && head -c 0 /etc/hostname && echo read-ok",
        ));
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec!["orig", "read-ok"],
            "{out}"
        );
    }

    #[test]
    #[ignore]
    fn station_live_guest_runs_commands_on_station_alongside_holder() {
        // Встреча: каждый ставит свою метку и ждёт чужую. Встретиться оба
        // могут, только если команды идут одновременно.
        let wait_for = |path: &str, me: &str| {
            format!(
                "i=0; while [ ! -e {path} ] && [ $i -lt 100 ]; do sleep 0.1; i=$((i+1)); done; \
                 [ -e {path} ] && echo {me}-met || echo {me}-alone"
            )
        };
        let holder = holder_command(
            STATION_ROOT,
            &format!(
                "touch /work/holder-up; {}",
                wait_for("/work/project/docs/guest-up", "holder")
            ),
        );
        let guest = guest(&format!(
            "touch project/docs/guest-up; {}",
            wait_for("/work/holder-up", "guest")
        ));
        let out = run_in_station(&format!(
            "{} > /tmp/h.out & {guest} > /tmp/g.out & wait; cat /tmp/h.out /tmp/g.out",
            as_root(&holder),
        ));
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec!["holder-met", "guest-met"],
            "{out}"
        );
    }
}
