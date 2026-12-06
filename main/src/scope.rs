use crate::shell::quote as shell_quote;

// === Станция: держатель и гости ===
//
// Держатель — хозяин станции: его команды идут от root без песочницы, он
// ставит системные пакеты и пишет куда угодно. Гость пишет только в папку,
// которую ему выдал держатель: команда гостя идёт в отдельном mount namespace
// станции — `/work` и `/home` смонтированы только на чтение, папка гостя — на
// запись, `/tmp` — своя пустая tmpfs (пишется, но станцию не меняет). Запись
// вне папки сразу падает с «Read-only file system»; читать гость может всё.
// Сама команда гостя — от пользователя станции `aga` (uid 1000): у root
// внутри namespace осталась бы возможность перемонтировать всё на запись.
// Не встала граница — команда не выполняется (`set -e`). Docker станции
// (DinD) — общий и границей не закрыт.

/// Рабочая область станции: проекты и папки гостей живут внутри неё.
pub const STATION_ROOT: &str = "/work";

/// Пользователь станции, от которого выполняются команды гостя.
pub const WORKSTATION_USER: &str = "aga";

/// Папка гостя — абсолютный путь внутри рабочей области станции. Принимает
/// `/work/x/y` или относительный `x/y` (от `/work`); сама `/work` и пути вне
/// неё не годятся — граница гостя держится на `/work` только на чтение.
pub fn guest_folder(input: &str) -> Result<String, String> {
    let trimmed = input.trim().trim_end_matches('/');
    let rel = match trimmed.strip_prefix(STATION_ROOT) {
        Some(rest) if rest.starts_with('/') => &rest[1..],
        Some("") => {
            return Err(format!(
                "нужна папка внутри {STATION_ROOT}, а не вся рабочая область"
            ))
        }
        _ if trimmed.starts_with('/') => {
            return Err(format!("папка `{trimmed}` вне {STATION_ROOT}"));
        }
        _ => trimmed,
    };
    validate_rel_path(rel).map_err(|e| format!("папка `{trimmed}`: {e}"))?;
    Ok(format!("{STATION_ROOT}/{rel}"))
}

/// Относительный путь без пустых сегментов, `.`, `..`, `\\` и управляющих
/// символов — иначе bind-mount песочницы ушёл бы за пределы папки.
fn validate_rel_path(rel: &str) -> Result<(), String> {
    if rel.is_empty() {
        return Err("путь пустой".into());
    }
    if rel.chars().any(|c| c == '\\' || c.is_control()) {
        return Err("недопустимые символы".into());
    }
    if rel
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err("пустой сегмент, `.` или `..` в пути".into());
    }
    Ok(())
}

/// Папки пересекаются: совпадают или одна вложена в другую. Двум гостям
/// пересекающиеся папки не выдаются — иначе они писали бы в одни файлы.
pub fn folders_overlap(a: &str, b: &str) -> bool {
    a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
}

/// git на станции работает с репозиторием любого владельца: держатель (root)
/// и пользователь станции (uid 1000: гости, просмотр изменений ядром)
/// создают репозитории друг для друга — иначе git отказался бы с ними
/// работать («dubious ownership»).
pub const GIT_ANY_OWNER: &str =
    "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0='*'";

/// Команда держателя: от root, без песочницы, cwd — рабочая область станции.
pub fn holder_command(root: &str, command: &str) -> String {
    format!("cd {} && {GIT_ANY_OWNER} && {command}", shell_quote(root))
}

/// Выдать гостю папку: создать её и отдать пользователю станции со всем
/// содержимым (держатель мог создать её от root). Выполняется от root.
pub fn grant_folder_command(folder: &str) -> String {
    let f = shell_quote(folder);
    format!("mkdir -p -- {f} && chown -R {WORKSTATION_USER}:{WORKSTATION_USER} -- {f}")
}

/// Команда гостя в песочнице: `root` (рабочая область) и `/home` — только
/// чтение, папка гостя — запись, `/tmp` — своя tmpfs; cwd — папка гостя.
/// Запускается от root (`docker exec -u 0` / `kubectl exec`), сама команда —
/// от пользователя станции.
pub fn guest_sandbox_command(root: &str, folder: &str, command: &str) -> String {
    let bind = |p: &str, mode: &str| {
        let q = shell_quote(p);
        format!("mount --bind {q} {q}; mount -o remount,{mode},bind {q} {q}")
    };
    let f = shell_quote(folder);
    let r = shell_quote(root);
    let steps = [
        "set -e".to_string(),
        // Точка монтирования должна существовать и принадлежать гостю.
        format!("mkdir -p -- {f}"),
        format!("chown {WORKSTATION_USER}:{WORKSTATION_USER} -- {f}"),
        // Рабочая область — рекурсивно (в dev /work/project — отдельный
        // volume: простой bind его бы не взял, и папки гостя внутри не было
        // бы) и только на чтение — каждая точка монтирования под ней. Список
        // собирается присваиванием: сбой awk остановит `set -e`, пустой список
        // — проверка; иначе область осталась бы на запись.
        format!("mount --rbind {r} {r}"),
        format!(
            "mounts=$(awk -v r={r} '$5 == r || index($5, r \"/\") == 1 {{ print $5 }}' /proc/self/mountinfo)"
        ),
        "[ -n \"$mounts\" ]".to_string(),
        "for m in $mounts; do mount -o remount,ro,bind \"$m\" \"$m\"; done".to_string(),
        bind(folder, "rw"),
        bind("/home", "ro"),
        "mount -t tmpfs -o mode=1777 aga-tmp /tmp".to_string(),
        format!("exec su -s /bin/sh {WORKSTATION_USER} -c \"$1\""),
    ];
    format!(
        "unshare -m sh -c {} aga-sandbox {}",
        shell_quote(&steps.join("\n")),
        shell_quote(&format!("cd {f} && {GIT_ANY_OWNER} && {command}"))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // === Живые проверки на образе станции: нужны docker и образ
    // `aga-workstation:dev` (`cargo test -- --ignored station_live`). ===

    /// Станция с проектом: README в корне, папка гостя docs/, всё — от
    /// пользователя станции (как после клона агентом).
    const STATION_SETUP: &str = "set -e; mkdir -p /work/project/docs && cd /work/project \
         && git init -q && echo orig > README.md && chown -R 1000:1000 /work /home/aga";

    /// Скрипт в контейнере образа станции (privileged — как под станции).
    fn run_in_station(script: &str) -> String {
        run_in_station_with(&[], script)
    }

    /// То же с дополнительными аргументами `docker run` (тома и т. п.).
    fn run_in_station_with(extra: &[&str], script: &str) -> String {
        let image =
            std::env::var("AGA_WS_IMAGE").unwrap_or_else(|_| "aga-workstation:dev".to_string());
        let setup = format!("{STATION_SETUP}\nset +e\n{script}");
        let mut args = vec!["run", "--rm", "--privileged"];
        args.extend_from_slice(extra);
        args.extend_from_slice(&["--entrypoint", "sh", &image, "-c", &setup]);
        let out = std::process::Command::new("docker")
            .args(&args)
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

    #[test]
    #[ignore]
    fn station_live_guest_reads_any_file_of_station() {
        let out = run_in_station(&as_root(&guest_sandbox_command(
            STATION_ROOT,
            "/work/project/docs",
            "cat /work/project/README.md && ls /home/aga >/dev/null && head -c 0 /etc/hostname && echo read-ok",
        )));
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
        let guest = guest_sandbox_command(
            STATION_ROOT,
            "/work/project/docs",
            &format!("touch guest-up; {}", wait_for("/work/holder-up", "guest")),
        );
        let out = run_in_station(&format!(
            "{} > /tmp/h.out & {} > /tmp/g.out & wait; cat /tmp/h.out /tmp/g.out",
            as_root(&holder),
            as_root(&guest)
        ));
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec!["holder-met", "guest-met"],
            "{out}"
        );
    }
}
