use serde::{Deserialize, Serialize};

use crate::shell::quote as shell_quote;
use crate::trace::AgentDef;

/// Территория агента в дереве набора: папка его узла (имя агента как путь) и
/// папки наследников. Справочно — для страницы набора: на станции она не
/// действует (там хозяин — держатель, гости пишут в папку от держателя).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Territory {
    /// Папка узла агента. Пустая строка — корень проекта.
    pub folder: String,
    /// Папки наследников: территория агента заканчивается перед ними.
    pub excludes: Vec<String>,
}

/// Территория агента по его узлу в дереве набора: папка узла минус папки
/// наследников (имена агентов — пути папок проекта).
pub fn territory_for_list(agents: &[AgentDef], agent: &AgentDef) -> Territory {
    // Корень дерева набора — корень проекта (папка ""), а не имя агента:
    // дерево повторяет иерархию папок проекта, а у корня папки-родителя нет.
    // Имя корня — метка слоя проекта (например, `ui` библиотеки), папкой в
    // репозитории оно не является; у наследников папка — их имя.
    let folder = if agent.parent_id.is_none() {
        String::new()
    } else {
        agent.name.clone()
    };
    // Территория заканчивается перед папками наследников — только ближайших
    // (у подпапок — свои наследники, их папка уже покрыта папкой ребёнка).
    let excludes: Vec<String> = agents
        .iter()
        .filter(|a| a.id != agent.id)
        .filter(|a| is_descendant(&folder, &a.name))
        .filter(|a| {
            !agents.iter().any(|other| {
                other.id != agent.id
                    && other.id != a.id
                    && is_descendant(&folder, &other.name)
                    && is_descendant(&other.name, &a.name)
            })
        })
        .map(|a| a.name.clone())
        .collect();
    Territory { folder, excludes }
}

fn is_descendant(folder: &str, other: &str) -> bool {
    folder.is_empty() || other.starts_with(&format!("{}/", folder))
}

/// Имя агента — путь его папки в проекте (у корня дерева — метка слоя):
/// относительный, сегменты непустые и не `.`/`..`, без `\\` и управляющих
/// символов — дерево набора повторяет иерархию папок проекта.
pub fn validate_agent_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("имя агента пустое".into());
    }
    if name.starts_with('/') || name.ends_with('/') {
        return Err(format!(
            "имя агента `{name}`: путь не должен начинаться или заканчиваться `/`"
        ));
    }
    if name.chars().any(|c| c == '\\' || c.is_control()) {
        return Err(format!("имя агента `{name}`: недопустимые символы"));
    }
    if name
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!(
            "имя агента `{name}`: пустой сегмент, `.` или `..` в пути"
        ));
    }
    Ok(())
}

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

    #[test]
    fn guest_folder_is_normalized_inside_work() {
        assert_eq!(
            guest_folder("/work/project/docs/").unwrap(),
            "/work/project/docs"
        );
        assert_eq!(guest_folder("project/docs").unwrap(), "/work/project/docs");
        for bad in [
            "/work",
            "/work/",
            "/etc",
            "/workx/a",
            "../etc",
            "/work/a/../b",
            "",
            "a//b",
        ] {
            assert!(guest_folder(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn folders_overlap_when_equal_or_nested() {
        assert!(folders_overlap("/work/a", "/work/a"));
        assert!(folders_overlap("/work/a", "/work/a/b"));
        assert!(folders_overlap("/work/a/b", "/work/a"));
        assert!(!folders_overlap("/work/a", "/work/ab"));
        assert!(!folders_overlap("/work/a", "/work/b"));
    }

    #[test]
    fn guest_sandbox_mounts_work_read_only_and_folder_writable() {
        let script = guest_sandbox_command("/work", "/work/project/docs", "touch x");
        assert!(script.starts_with("unshare -m sh -c "));
        // /work — рекурсивно (вложенные volume'ы), каждая точка под ней — ro.
        let rbind = "mount --rbind '\\''/work'\\'' '\\''/work'\\''";
        let ro_work = "do mount -o remount,ro,bind \"$m\" \"$m\"; done";
        assert!(script.contains("/proc/self/mountinfo)"), "{script}");
        assert!(
            script.find(rbind).unwrap() < script.find(ro_work).unwrap(),
            "{script}"
        );
        let rw_own = "mount -o remount,rw,bind '\\''/work/project/docs'\\'' ";
        let ro_home = "mount -o remount,ro,bind '\\''/home'\\'' ";
        let (a, b, c) = (
            script.find(ro_work).unwrap(),
            script.find(rw_own).unwrap(),
            script.find(ro_home).unwrap(),
        );
        assert!(a < b && b < c, "{script}");
        assert!(script.contains("mount -t tmpfs"));
        // Команда — отдельным аргументом, от пользователя станции, в папке гостя.
        assert!(script.contains("exec su -s /bin/sh aga -c \"$1\""));
        assert!(
            script.ends_with("GIT_CONFIG_VALUE_0='\\''*'\\'' && touch x'"),
            "{script}"
        );
        assert!(script.contains(" aga-sandbox 'cd '\\''/work/project/docs'\\'' && export "));
    }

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
    fn station_live_guest_writes_only_into_given_folder() {
        let guest = guest_sandbox_command(
            STATION_ROOT,
            "/work/project/docs",
            "echo g > note.txt && pwd && id -u",
        );
        let out = run_in_station(&format!(
            "{}\ncat /work/project/docs/note.txt",
            as_root(&guest)
        ));
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec!["/work/project/docs", "1000", "g"],
            "{out}"
        );
    }

    #[test]
    #[ignore]
    fn station_live_guest_write_outside_folder_fails_immediately() {
        let guest = guest_sandbox_command(
            STATION_ROOT,
            "/work/project/docs",
            "echo y > /work/project/README.md 2>/dev/null || echo readme-denied; \
             touch /work/x 2>/dev/null || echo work-denied; \
             echo h > /home/aga/x 2>/dev/null || echo home-denied; \
             echo t > /tmp/t && echo tmp-own",
        );
        let out = run_in_station(&format!(
            "{}\ncat /work/project/README.md; [ -e /tmp/t ] || echo tmp-untouched",
            as_root(&guest)
        ));
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec![
                "readme-denied",
                "work-denied",
                "home-denied",
                "tmp-own",
                "orig",
                "tmp-untouched"
            ],
            "{out}"
        );
    }

    #[test]
    #[ignore]
    fn station_live_guest_boundary_holds_when_project_is_separate_volume() {
        // Как в dev-стенде: /work/project — отдельная точка монтирования
        // (named volume). Папка гостя внутри неё видна и пишется, остальное
        // проекта и /work — только чтение.
        let guest = guest_sandbox_command(
            STATION_ROOT,
            "/work/project/docs",
            "echo g > note.txt && echo docs-ok; \
             echo y > /work/project/README.md 2>/dev/null || echo readme-denied; \
             touch /work/x 2>/dev/null || echo work-denied",
        );
        let out = run_in_station_with(
            &["--mount", "type=tmpfs,destination=/work/project"],
            &format!(
                "{}\ncat /work/project/docs/note.txt /work/project/README.md",
                as_root(&guest)
            ),
        );
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec!["docs-ok", "readme-denied", "work-denied", "g", "orig"],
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

    #[test]
    fn agent_name_is_a_safe_relative_path() {
        for ok in ["ui", "src", "src/backend", "web-app/ui_kit", "docs.v2"] {
            assert!(validate_agent_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            " ",
            "..",
            ".",
            "../x",
            "src/../..",
            "/etc",
            "src/",
            "a//b",
            "a\\b",
            "a\nb",
        ] {
            assert!(validate_agent_name(bad).is_err(), "{bad:?}");
        }
    }
}
