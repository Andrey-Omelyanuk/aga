//! # git на станции — с репозиторием любого владельца (`scope::GIT_ANY_OWNER`, `safe.directory=*`)
//!
//! Участники станции работают от root, ядро (Changes) — от uid 1000; без этого
//! git отказывал бы с «dubious ownership» в чужом репозитории. Живая проверка —
//! `station_live_changes_show_project_set_up_by_admin_agent`.

use crate::chat::StationAccess;
use crate::shell::quote as shell_quote;

// === Станция: агент-админ и папки ===
//
// На станции работают только агенты. Агент-админ заходит на любую станцию под
// root без песочницы: ставит системные пакеты и пишет куда угодно. Обычный
// агент получает от агента-админа доступ к папкам в любом месте станции и
// работает от пользователя станции `aga` (uid 1000, без sudo): видит только
// выданные папки (со всеми дочерними), пишет только в них. Песочница — chroot
// в отдельном mount namespace: системные каталоги только читаются, выданные
// папки примонтированы на запись, остальное скрыто.

/// Рабочая область станции по умолчанию: cwd команд агента-админа.
pub const STATION_ROOT: &str = "/work";

/// Пользователь станции, от которого работают обычные агенты.
pub const WORKSTATION_USER: &str = "aga";

/// Окружение проекта станции: переменные и секреты, переданные агентом-админом.
pub const STATION_ENV_FILE: &str = "/etc/aga/env";

/// Прочитать окружение станции, если оно есть.
const SOURCE_STATION_ENV: &str = "{ [ ! -r /etc/aga/env ] || . /etc/aga/env; }";

/// Признак конца перезапуска станции (`aga-restart` в образе станции).
pub const RESTART_DONE: &str = "/run/aga-restart.done";

/// git на станции работает с репозиторием любого владельца: агент-админ (root)
/// и пользователь станции (обычные агенты, просмотр изменений ядром) создают
/// репозитории друг для друга — иначе git отказался бы с ними работать.
pub const GIT_ANY_OWNER: &str =
    "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0='*'";

/// Папка станции для выдачи агенту: абсолютный путь в любом месте станции.
/// Корень `/`, относительные пути, `.`/`..`, пустые сегменты и управляющие
/// символы отклоняются. Хвостовой `/` снимается.
pub fn station_folder(input: &str) -> Result<String, String> {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "/" {
        return Err("нужна папка станции, а не весь корень".into());
    }
    if !trimmed.starts_with('/') {
        return Err(format!("папка `{input}` должна быть абсолютным путём"));
    }
    if trimmed.chars().any(|c| c == '\\' || c.is_control()) {
        return Err(format!("папка `{input}`: недопустимые символы"));
    }
    if trimmed
        .split('/')
        .skip(1)
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!(
            "папка `{input}`: пустой сегмент, `.` или `..` в пути"
        ));
    }
    Ok(trimmed.to_string())
}

/// Команда агента-админа: от root, без песочницы, cwd — рабочая область,
/// в окружении — переменные и секреты станции.
pub fn admin_command(root: &str, command: &str) -> String {
    format!(
        "cd {} && {SOURCE_STATION_ENV} && {GIT_ANY_OWNER} && {command}",
        shell_quote(root)
    )
}

/// Файл окружения станции: `export ИМЯ='значение'` построчно.
pub fn station_env_content(env: &[(String, String)]) -> String {
    env.iter()
        .map(|(name, value)| format!("export {name}={}\n", shell_quote(value)))
        .collect()
}

/// Записать окружение станции без перезапуска (только root).
pub fn station_env_command(env: &[(String, String)]) -> String {
    format!(
        "set -e; mkdir -p /etc/aga; umask 077; printf '%s' {} > /etc/aga/env.new; mv /etc/aga/env.new {STATION_ENV_FILE}",
        shell_quote(&station_env_content(env))
    )
}

/// Перезапуск станции с новым окружением: файл переписывается (только root),
/// затем `aga-restart` в фоне останавливает всё, кроме PID 1, и поднимает
/// Docker станции заново — файлы остаются. Конец перезапуска — файл
/// `RESTART_DONE`.
pub fn station_restart_command(env: &[(String, String)]) -> String {
    format!(
        "set -e; mkdir -p /etc/aga; umask 077; printf '%s' {} > /etc/aga/env.new; \
         mv /etc/aga/env.new {STATION_ENV_FILE}; rm -f {RESTART_DONE}; \
         nohup setsid /usr/local/bin/aga-restart >/var/log/aga-restart.log 2>&1 </dev/null &",
        shell_quote(&station_env_content(env))
    )
}

/// Коды `port_check_command`: порт молчит; отвечает, но только на loopback.
pub const PORT_SILENT: i32 = 3;
pub const PORT_LOOPBACK_ONLY: i32 = 4;

/// Отвечает ли порт по адресу пода — так к приложению придёт ядро. Отдельный
/// код для слушающих только `127.0.0.1`: изнутри станции они открываются, и без
/// подсказки причину не понять.
pub fn port_check_command(port: u16) -> String {
    format!(
        "nc -z -w 3 \"$(hostname -i | cut -d' ' -f1)\" {port} && exit 0; \
         nc -z -w 3 127.0.0.1 {port} && exit {PORT_LOOPBACK_ONLY}; exit {PORT_SILENT}"
    )
}

/// Доступ команды к ресурсам ядра (git проектов): адрес ядра, как его видят
/// станции, и токен, выданный на эту команду от имени пользователя агента.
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

/// Команда обычного агента в папках станции: chroot в отдельном mount
/// namespace, системные каталоги только читаются, выданные папки — на запись,
/// всё остальное скрыто. Команда идёт от пользователя станции `aga`.
fn folders_sandbox_command(folders: &[String], core: Option<&CoreAccess>, command: &str) -> String {
    let first = folders
        .first()
        .cloned()
        .unwrap_or_else(|| STATION_ROOT.to_string());
    let mut inner = format!(
        "cd {} && {SOURCE_STATION_ENV} && {GIT_ANY_OWNER}",
        shell_quote(&first)
    );
    if let Some(core) = core {
        inner.push_str(" && ");
        inner.push_str(&core_access_exports(core));
    }
    inner.push_str(&format!(
        " && exec su -s /bin/sh {WORKSTATION_USER} -c {}",
        shell_quote(command)
    ));
    let readonly = ["bin", "sbin", "usr", "lib", "lib64", "etc", "dev", "proc"]
        .iter()
        .map(|d| format!("d=/{d}; [ ! -e \"$d\" ] || {{ mkdir -p \"$jail$d\"; mount --rbind \"$d\" \"$jail$d\"; }}"))
        .collect::<Vec<_>>()
        .join("\n");
    let writable = folders
        .iter()
        .map(|f| {
            let q = shell_quote(f);
            format!("mkdir -p \"$jail\"{q}; mount --bind {q} \"$jail\"{q}")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let steps = [
        "set -e".to_string(),
        "jail=/tmp/aga-jail.$$; rm -rf \"$jail\"; mkdir -p \"$jail\"".to_string(),
        readonly,
        writable,
        "mkdir -p \"$jail/tmp\"; mount -t tmpfs -o mode=1777 aga-tmp \"$jail/tmp\"".to_string(),
        format!("chroot \"$jail\" /bin/sh -c {}", shell_quote(&inner)),
    ];
    format!(
        "unshare -m sh -c {} aga-sandbox",
        shell_quote(&steps.join("\n"))
    )
}

/// Команда агента на станции: агент-админ — root без песочницы; обычный агент —
/// только в выданных папках от пользователя станции.
pub fn station_command(
    access: &StationAccess,
    root: &str,
    core: Option<&CoreAccess>,
    command: &str,
) -> String {
    match access {
        StationAccess::Admin => match core {
            Some(core) => format!(
                "cd {} && {SOURCE_STATION_ENV} && {} && {command}",
                shell_quote(root),
                core_access_exports(core)
            ),
            None => admin_command(root, command),
        },
        StationAccess::Folders(folders) => folders_sandbox_command(folders, core, command),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(path: &str) -> StationAccess {
        StationAccess::Folders(vec![path.to_string()])
    }

    #[test]
    fn station_folder_can_be_anywhere_on_station() {
        assert_eq!(station_folder("/var/log/app/").unwrap(), "/var/log/app");
        assert_eq!(station_folder("/work/project").unwrap(), "/work/project");
        for bad in ["", "/", "relative", "/work/../etc", "/work//a", "/a/./b"] {
            assert!(station_folder(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn admin_agent_enters_any_station_as_root() {
        let cmd = station_command(&StationAccess::Admin, "/work", None, "id -u");
        assert!(cmd.contains("id -u"));
        assert!(!cmd.contains("unshare"), "{cmd}");
        assert!(!cmd.contains("su -s"), "{cmd}");
    }

    #[test]
    fn ordinary_agent_works_as_station_user_aga_without_root_or_sudo() {
        let cmd = station_command(&folder("/work/project"), "/work", None, "id -u");
        assert!(cmd.contains("su -s /bin/sh aga -c"), "{cmd}");
        assert!(!cmd.contains("sudo"), "{cmd}");
        // Песочница — отдельный mount namespace и chroot.
        assert!(cmd.starts_with("unshare -m sh -c"), "{cmd}");
        assert!(cmd.contains("chroot \"$jail\""), "{cmd}");
    }

    #[test]
    fn ordinary_agent_reads_only_granted_folders() {
        let cmd = station_command(&folder("/work/project"), "/work", None, "ls");
        assert!(cmd.contains("/work/project"), "{cmd}");
        // Невыданная рабочая область не монтируется в chroot — её не видно.
        assert!(!cmd.contains("mkdir -p \"$jail\"/work;"), "{cmd}");
        assert!(!cmd.contains("mkdir -p \"$jail\"/home"), "{cmd}");
    }

    #[test]
    fn ordinary_agent_cannot_read_files_outside_granted_folders() {
        let cmd = station_command(&folder("/var/log/app"), "/work", None, "cat /work/secret");
        assert!(cmd.contains("/var/log/app"), "{cmd}");
        assert!(!cmd.contains("mkdir -p \"$jail\"/work;"), "{cmd}");
    }

    #[test]
    fn ordinary_agent_writes_only_in_granted_folders() {
        let cmd = station_command(&folder("/work/project"), "/work", None, "touch x");
        assert!(
            cmd.contains("mount --bind") && cmd.contains("/work/project"),
            "{cmd}"
        );
    }

    #[test]
    fn ordinary_agent_write_outside_granted_folders_fails() {
        // В chroot монтируется только выданная папка; соседние пути отсутствуют.
        let cmd = station_command(&folder("/work/project/docs"), "/work", None, "touch x");
        assert_eq!(cmd.matches("mount --bind").count(), 1, "{cmd}");
        assert!(cmd.contains("/work/project/docs"), "{cmd}");
    }

    #[test]
    fn granted_folder_gives_access_to_child_folders() {
        // Папка монтируется целиком (--bind), значит и все вложенные доступны.
        let cmd = station_command(&folder("/work/project"), "/work", None, "ls docs");
        assert!(
            cmd.contains("mount --bind") && cmd.contains("/work/project"),
            "{cmd}"
        );
        assert!(cmd.contains("ls docs"), "{cmd}");
    }

    #[test]
    fn ordinary_agent_runs_git_in_granted_folder() {
        let cmd = station_command(
            &folder("/work/project"),
            "/work",
            Some(&CoreAccess {
                url: "http://core:8080".into(),
                token: "t0ken".into(),
            }),
            "git status",
        );
        assert!(
            cmd.contains("AGA_URL=") && cmd.contains("http://core:8080"),
            "{cmd}"
        );
        assert!(cmd.contains("git status"), "{cmd}");
        assert!(cmd.contains("su -s /bin/sh aga -c"), "{cmd}");
    }

    #[test]
    fn multiple_folders_are_writable_in_sandbox() {
        let access = StationAccess::Folders(vec!["/work/project".into(), "/var/log/app".into()]);
        let cmd = station_command(&access, "/work", None, "ls");
        assert_eq!(cmd.matches("mount --bind").count(), 2, "{cmd}");
        assert!(
            cmd.contains("/work/project") && cmd.contains("/var/log/app"),
            "{cmd}"
        );
    }

    #[test]
    fn admin_agent_installs_packages_on_station_on_request() {
        let cmd = station_command(
            &StationAccess::Admin,
            "/work",
            None,
            "apk add --no-cache jq",
        );
        assert!(cmd.contains("apk add --no-cache jq"), "{cmd}");
        assert!(!cmd.contains("su -s /bin/sh aga"), "{cmd}");
    }

    #[test]
    fn admin_agent_sets_up_project_on_station_on_request() {
        let cmd = station_command(
            &StationAccess::Admin,
            "/work",
            None,
            "git clone http://core:8080/git/1.git /work/project",
        );
        assert!(
            cmd.contains("git clone http://core:8080/git/1.git /work/project"),
            "{cmd}"
        );
        assert!(!cmd.contains("chroot"), "{cmd}");
    }

    #[test]
    fn admin_agent_sets_up_git_and_mcp_on_station_on_request() {
        let cmd = station_command(
            &StationAccess::Admin,
            "/work",
            None,
            "git config --global user.name aga && docker run -i --rm node:22",
        );
        assert!(cmd.contains("git config --global user.name aga"), "{cmd}");
        assert!(cmd.contains("docker run -i --rm node:22"), "{cmd}");
        assert!(cmd.contains("GIT_CONFIG_KEY_0=safe.directory"), "{cmd}");
    }

    #[test]
    fn station_env_command_writes_file() {
        let cmd = station_env_command(&[("MODE".into(), "dev".into())]);
        assert!(cmd.contains("export MODE=") && cmd.contains("dev"), "{cmd}");
        assert!(cmd.contains(STATION_ENV_FILE), "{cmd}");
        assert!(!cmd.contains("aga-restart"), "{cmd}");
    }

    #[test]
    fn short_secrets_are_not_masked_and_longer_ones_win() {
        let masked = crate::agent::mask_secrets(
            "a=12 b=abcd c=abcdef",
            &["12".into(), "abcd".into(), "abcdef".into()],
        );
        assert_eq!(masked, "a=12 b=*** c=***");
    }
}
