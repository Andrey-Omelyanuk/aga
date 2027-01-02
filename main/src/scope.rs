//! # git на станции — с репозиторием любого владельца (`scope::GIT_ANY_OWNER`, `safe.directory=*`)
//!
//! Бот-админ работает от root, обычные агенты — каждый от своего
//! пользователя, ядро (Changes) — от uid 1000; без этого git отказывал бы с
//! «dubious ownership» в чужом репозитории. Живая проверка —
//! `station_live_changes_show_project_set_up_by_admin_agent`. Границы обычных
//! агентов проверяют живые тесты `runtime/tests/live.rs`.

use crate::chat::StationAccess;
use crate::shell::quote as shell_quote;

// === Станция: бот-админ и папки ===
//
// На станции работают только агенты. Бот-админ заходит на станции своих команд под
// root: ставит системные пакеты и пишет куда угодно, кроме кода проекта — его
// пишут боты команды. Обычный
// агент получает от бота-админа доступ к папкам в любом месте станции и
// работает от своего пользователя станции (`agent-<id>`, без root и sudo):
// видит только выданные папки (со всеми дочерними), пишет только в них.
// Держит это ОС станции: права на папку — ACL для этого пользователя, а
// песочница (chroot в отдельном mount namespace) прячет остальное — на станции
// много файлов, открытых на чтение всем.

/// Рабочая область станции по умолчанию: cwd команд бота-админа.
pub const STATION_ROOT: &str = "/work";

/// Пользователь станции, от которого ядро показывает людям её файлы и
/// изменения. Ему открыты все папки, выданные агентам.
pub const WORKSTATION_USER: &str = "aga";
/// Его uid в образе станции.
const WORKSTATION_UID: i64 = 1000;

/// Окружение проекта станции: переменные и секреты, переданные ботом-админом.
pub const STATION_ENV_FILE: &str = "/etc/aga/env";

/// Прочитать окружение станции, если оно есть.
const SOURCE_STATION_ENV: &str = "{ [ ! -r /etc/aga/env ] || . /etc/aga/env; }";

/// Признак конца перезапуска станции (`aga-restart` в образе станции).
pub const RESTART_DONE: &str = "/run/aga-restart.done";

/// git на станции работает с репозиторием любого владельца: бот-админ (root),
/// обычные агенты и просмотр изменений ядром работают с репозиториями друг
/// друга — иначе git отказался бы с ними работать.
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

/// Команда бота-админа: от root, cwd — рабочая область, в окружении — переменные и
/// секреты станции, код проекта (`<root>/project`) — только на чтение.
///
/// Запись закрывает монтирование в своём mount namespace команды: прав на файлы root не
/// замечает. Остальная станция команде открыта как есть, и Docker тоже — контейнеры
/// запускает `dockerd` вне этого namespace, и тома из папки проекта им доступны на
/// запись. Это защита от привычки «поправлю сам», а не граница: root обойдёт и её.
fn admin_command(root: &str, core: Option<&CoreAccess>, command: &str) -> String {
    let project = shell_quote(&project_folder(root));
    let access = match core {
        Some(core) => core_access_exports(core),
        None => GIT_ANY_OWNER.to_string(),
    };
    let script = format!(
        "[ ! -d {project} ] || {{ mount --bind {project} {project} \
         && mount -o remount,bind,ro none {project}; }} \
         || {{ echo 'код проекта не закрылся от записи, команда не выполнена' >&2; exit 1; }}\n\
         cd {} && {SOURCE_STATION_ENV} && {access} && {command}",
        shell_quote(root)
    );
    format!(
        "ns=; [ ! -d {project} ] || ns='unshare -m'; exec $ns sh -c {}",
        shell_quote(&script)
    )
}

/// Папка проекта в рабочей области станции: проект на станции один.
fn project_folder(root: &str) -> String {
    format!("{root}/project")
}

/// Что лежит в папке проекта на станции.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnStation {
    /// Ничего: папки нет или в ней пустой репозиторий, с которым станция поднимается.
    Nothing,
    /// Клон git проекта с этим номером.
    Project(i64),
    /// Код не из git ядра.
    Foreign,
}

/// Узнать, что в папке проекта; ответ разбирает `on_station`. Идёт от пользователя
/// станции: содержимым папки распоряжаются боты, root их git-настроек не читает.
pub const PROJECT_CHECK: &str = "cd /work/project 2>/dev/null || exit 0\n\
    url=$(git config --file .git/config remote.origin.url 2>/dev/null)\n\
    if [ -n \"$url\" ]; then echo \"$url\"\n\
    elif [ -n \"$(ls -A | grep -vxF .git)\" ]; then echo -; fi";

/// Ответ `PROJECT_CHECK`. Адрес ядра в клоне мог быть прежним, поэтому проект узнаём
/// по концу адреса — `/git/<номер>.git`.
pub fn on_station(answer: &str) -> OnStation {
    let origin = answer.trim();
    if origin.is_empty() {
        return OnStation::Nothing;
    }
    let id = origin
        .strip_suffix(".git")
        .and_then(|url| url.rsplit_once("/git/"))
        .and_then(|(_, id)| id.parse().ok());
    id.map_or(OnStation::Foreign, OnStation::Project)
}

/// Поставить проект `project_id` в папку проекта станции (root). Клон готовится рядом:
/// сорвался — на станции ничего не изменилось. Пуста ли папка, проверяем ещё раз прямо
/// перед заменой: боты могли начать в ней работу, пока шёл клон.
pub fn install_project_command(core: &CoreAccess, project_id: i64) -> String {
    format!(
        "set -e; {}; export GIT_TERMINAL_PROMPT=0; cd {STATION_ROOT}\n\
         new=$(mktemp -d .aga-project.XXXXXX); trap 'rm -rf \"$new\"' EXIT\n\
         git clone -q \"$AGA_URL/git/{project_id}.git\" \"$new/project\"\n\
         [ -z \"$(ls -A project 2>/dev/null | grep -vxF .git)\" ] \
         || {{ echo 'в папке проекта уже появились файлы' >&2; exit 1; }}\n\
         rm -rf project; mv \"$new/project\" project",
        core_access_exports(core)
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

/// Общая часть скриптов папок, исполняются от root в своём mount namespace.
/// Содержимым папок распоряжаются агенты, поэтому root не ходит по их путям
/// напрямую: подложенная ссылка на `/etc` дала бы агенту права на него.
/// - `enter` — встать в папку; путь через ссылку отклоняется. Дальше работаем с
///   `.`: папку уже не подменить.
/// - `boxed` — команда в chroot, где на запись есть только эта папка
///   (`/folder`): ссылка из неё не ведёт никуда.
/// - `grant` — права агенту `$uid` и пользователю станции (просмотр людьми) на
///   всё, что в папке есть и появится (ACL по умолчанию).
const FOLDER_FUNCTIONS: &str = r#"
die() { echo "$1" >&2; exit 1; }
enter() {
  cd -P -- "$1" 2>/dev/null || die "папки $1 на станции нет"
  [ "$(pwd -P)" = "$1" ] || die "путь $1 ведёт через ссылку, на деле это $(pwd -P)"
}
boxed() {
  box=/run/aga-box; mkdir -p "$box"; mount -t tmpfs -o mode=755 aga-box "$box"
  for d in bin usr lib; do
    mkdir "$box/$d"; mount --bind "/$d" "$box/$d"; mount -o remount,bind,ro none "$box/$d"
  done
  mkdir "$box/folder"; mount --bind . "$box/folder"
  chroot "$box" "$@" 2>/dev/null || true
  umount "$box/folder" "$box/lib" "$box/usr" "$box/bin" "$box"
}
granted() {
  acl=$(getfacl -cpn . 2>/dev/null) || return 1
  for rule in "user:$uid:rwx" "default:user:$uid:rwx"; do
    printf '%s\n' "$acl" | grep -qxF "$rule" || return 1
  done
}
grant() {
  boxed setfacl -R -P -m "u:$uid:rwX,u:$viewer:rwX,d:u:$uid:rwX,d:u:$viewer:rwX" /folder
  granted || die "права на папку $1 не выданы: её файловая система не хранит ACL"
}
"#;

/// Имя и uid пользователя станции, под которым работает обычный агент
/// пользователя `user_id`. uid одинаков на всех станциях и выше тех, что
/// встречаются в образах: процесс контейнера станции не совпадёт с агентом.
fn agent_user(user_id: i64) -> (String, i64) {
    (format!("agent-{user_id}"), 100_000 + user_id)
}

/// Скрипт папок агента `user_id` от root: в отдельном mount namespace,
/// с функциями `FOLDER_FUNCTIONS`. Пользователь станции заводится по надобности:
/// список пользователей пода не переживает его пересоздания.
fn folders_script(user_id: i64, steps: &str) -> String {
    let (name, uid) = agent_user(user_id);
    let exists = format!("id -u {name} >/dev/null 2>&1");
    let script = format!(
        "set -e\nuid={uid} viewer={WORKSTATION_UID}{FOLDER_FUNCTIONS}\
         {exists} || flock /run/aga-agents.lock sh -c \
         '{exists} || adduser -D -H -h /tmp -s /bin/bash -u {uid} {name}'\n{steps}"
    );
    format!("unshare -m sh -c {} aga-sandbox", shell_quote(&script))
}

/// Выдать агенту права на папку станции (root). Повторная выдача заново
/// проставляет права на всё содержимое: файлы, перенесённые в папку через `mv`,
/// её прав не получают.
pub fn grant_folder_command(user_id: i64, folder: &str) -> String {
    let folder = shell_quote(folder);
    folders_script(user_id, &format!("enter {folder}\ngrant {folder}"))
}

/// Отобрать у агента права на папку станции (root). Процессы агента на станции
/// останавливаются: у запущенных до отзыва папка осталась бы открытой. Файлы
/// агента в папке переходят пользователю станции. Папки уже нет — отзывать
/// нечего.
pub fn revoke_folder_command(user_id: i64, folder: &str) -> String {
    let (name, uid) = agent_user(user_id);
    let folder = shell_quote(folder);
    folders_script(
        user_id,
        &format!(
            "pkill -KILL -u {name} || true\n\
             [ -d {folder} ] || exit 0\n\
             enter {folder}\n\
             boxed find /folder -user {uid} -exec chown -h \"$viewer:$viewer\" {{}} +\n\
             boxed setfacl -R -P -x \"u:$uid,d:u:$uid\" /folder"
        ),
    )
}

/// Папки без вложенных в другие из списка: их открывает внешняя.
pub fn outer_folders(folders: &[String]) -> Vec<&String> {
    folders
        .iter()
        .filter(|f| !folders.iter().any(|outer| inside(f, outer)))
        .collect()
}

/// Лежит ли папка внутри другой (сама в себе — нет).
pub fn inside(folder: &str, outer: &str) -> bool {
    folder
        .strip_prefix(outer)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Команда обычного агента в папках станции: chroot в отдельном mount
/// namespace, где есть системные каталоги и выданные папки, а остального нет.
/// Команда идёт от своего пользователя станции, поэтому чужие файлы, процессы и
/// доступ к ядру закрывает сама ОС; чужих процессов в `/proc` не видно
/// (`hidepid`): в их командных строках бывает доступ к ядру. Права на папку
/// проверяются перед каждой командой: выдача могла быть до появления своих
/// пользователей, а папку могли пересоздать.
fn folders_sandbox_command(
    user_id: i64,
    folders: &[String],
    core: Option<&CoreAccess>,
    command: &str,
) -> String {
    let (name, _) = agent_user(user_id);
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
        " && exec su -s /bin/bash {name} -c {}",
        shell_quote(command)
    ));
    // Вложенная папка отдельно не монтируется: место для неё лежало бы внутри
    // папки, которой распоряжается агент, и ссылка увела бы его из песочницы.
    let writable = outer_folders(folders)
        .iter()
        .map(|f| {
            let q = shell_quote(f);
            format!(
                "enter {q}; granted || grant {q}; mkdir -p \"$jail\"{q}; mount --bind . \"$jail\"{q}"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let steps = format!(
        r#"jail=/run/aga-jail; mkdir -p "$jail"; mount -t tmpfs -o mode=755 aga-jail "$jail"
for d in bin sbin usr lib lib64 etc dev; do
  [ ! -e "/$d" ] || {{ mkdir "$jail/$d"; mount --rbind "/$d" "$jail/$d"; }}
done
mkdir "$jail/proc" "$jail/tmp"
mount -t proc -o hidepid=2 proc "$jail/proc"
mount -t tmpfs -o mode=1777 aga-tmp "$jail/tmp"
{writable}
exec chroot "$jail" /bin/sh -c {}"#,
        shell_quote(&inner)
    );
    folders_script(user_id, &steps)
}

/// Команда агента на станции: бот-админ — root, но код проекта ему только на чтение;
/// обычный агент — только в выданных папках от пользователя станции.
pub fn station_command(
    access: &StationAccess,
    root: &str,
    core: Option<&CoreAccess>,
    command: &str,
) -> String {
    match access {
        StationAccess::Admin => admin_command(root, core, command),
        StationAccess::Folders { user_id, folders } => {
            folders_sandbox_command(*user_id, folders, core, command)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_files::PROJECT_ROOT;

    fn folder(path: &str) -> StationAccess {
        folders(&[path])
    }

    fn folders(paths: &[&str]) -> StationAccess {
        StationAccess::Folders {
            user_id: 7,
            folders: paths.iter().map(|p| p.to_string()).collect(),
        }
    }

    /// Папки, примонтированные в песочницу на запись.
    fn mounted(cmd: &str) -> Vec<&str> {
        cmd.split("mount --bind . \"$jail\"")
            .skip(1)
            .map(|rest| {
                rest.split(['\n', '\''])
                    .find(|p| !p.is_empty() && *p != "\\")
                    .unwrap()
            })
            .collect()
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
    fn admin_agent_command_runs_as_root() {
        let cmd = station_command(&StationAccess::Admin, "/work", None, "id -u");
        assert!(cmd.contains("id -u"));
        assert!(!cmd.contains("su -s"), "{cmd}");
    }

    /// «код проекта на станции бот-админ из командной строки не меняет»: закрыта
    /// только папка проекта, и только если она есть. Запись на деле запрещает ОС —
    /// живой тест с тем же именем в `runtime/tests/live.rs`.
    #[test]
    fn admin_bot_does_not_change_project_code_on_station_from_command_line() {
        let cmd = station_command(&StationAccess::Admin, "/work", None, "id -u");
        assert!(
            cmd.starts_with("ns=; [ ! -d '/work/project' ] || ns='unshare -m'; exec $ns sh -c"),
            "{cmd}"
        );
        assert_eq!(cmd.matches("remount,bind,ro").count(), 1, "{cmd}");
        assert_eq!(project_folder(STATION_ROOT), PROJECT_ROOT);
    }

    #[test]
    fn project_on_station_is_told_by_end_of_its_origin() {
        for (answer, found) in [
            ("", OnStation::Nothing),
            ("http://aga-core:8080/git/5.git\n", OnStation::Project(5)),
            ("http://old-core/git/12.git", OnStation::Project(12)),
            ("https://github.com/acme/shop.git", OnStation::Foreign),
            ("-", OnStation::Foreign),
        ] {
            assert_eq!(on_station(answer), found, "{answer}");
        }
    }

    #[test]
    fn ordinary_agent_works_as_its_own_station_user_without_root_or_sudo() {
        let cmd = station_command(&folder("/work/project"), "/work", None, "id -u");
        assert!(cmd.contains("exec su -s /bin/bash agent-7 -c"), "{cmd}");
        assert!(!cmd.contains("sudo"), "{cmd}");
        // Песочница — отдельный mount namespace и chroot.
        assert!(cmd.starts_with("unshare -m sh -c"), "{cmd}");
        assert!(cmd.contains("exec chroot \"$jail\""), "{cmd}");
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
    fn ordinary_agent_writes_only_in_granted_folders() {
        let cmd = station_command(&folder("/work/project"), "/work", None, "touch x");
        assert!(mounted(&cmd) == ["/work/project"], "{cmd}");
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
        assert!(cmd.contains("su -s /bin/bash agent-7 -c"), "{cmd}");
    }

    #[test]
    fn multiple_folders_are_writable_in_sandbox() {
        let access = folders(&["/work/project", "/var/log/app"]);
        let cmd = station_command(&access, "/work", None, "ls");
        assert_eq!(mounted(&cmd), ["/work/project", "/var/log/app"], "{cmd}");
    }

    /// Место для вложенной папки лежало бы в папке, которой распоряжается агент:
    /// ссылка на этом месте увела бы монтирование из песочницы.
    #[test]
    fn folder_inside_another_granted_one_is_not_mounted_separately() {
        let access = folders(&["/work/a", "/work/a/b", "/work/ab"]);
        let cmd = station_command(&access, "/work", None, "ls");
        assert_eq!(mounted(&cmd), ["/work/a", "/work/ab"], "{cmd}");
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
}
