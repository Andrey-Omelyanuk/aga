use serde::{Deserialize, Serialize};

use crate::shell::quote as shell_quote;
use crate::trace::{AgentDef, AgentSet};

/// Корень проекта в воркстейшне: относительно него живут папки агентов.
pub const PROJECT_ROOT: &str = "/work/project";

/// Территория агента в дереве набора: папка его узла (имя агента как путь) и
/// папки наследников, в которые агент писать не может. Чтение не ограничено:
/// граница только на изменения.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Territory {
    /// Папка узла агента. Пустая строка — корень проекта.
    pub folder: String,
    /// Папки наследников: территория агента заканчивается перед ними.
    pub excludes: Vec<String>,
}

/// Территория агента по его узлу в дереве набора: папка узла минус папки
/// наследников (имена агентов — пути папок проекта).
pub fn territory_for(set: &AgentSet, agent: &AgentDef) -> Territory {
    territory_for_list(&set.agents, agent)
}

/// То же по списку агентов набора (без заимствования всего набора).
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
/// символов. Иначе bind-mount песочницы ушёл бы за пределы проекта (имя `..`
/// у наследника перемонтировало бы на запись `/work` поверх проекта).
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

/// Границы территории валидны (папка и папки наследников — допустимые пути).
/// Старые БД могли сохранить имя вроде `..` до появления проверки — такой
/// агент не запускается.
pub fn territory_valid(territory: &Territory) -> bool {
    std::iter::once(&territory.folder)
        .filter(|f| !f.is_empty())
        .chain(territory.excludes.iter())
        .all(|p| validate_agent_name(p).is_ok())
}

/// Обёртка команды: cwd агента — его папка внутри проекта воркстейшна,
/// чтобы относительные записи ложились в его территорию.
pub fn wrap_command_in(root: &str, folder: &str, command: &str) -> String {
    let cwd = if folder.is_empty() {
        root.to_string()
    } else {
        format!("{root}/{folder}")
    };
    format!("cd {} && {command}", shell_quote(&cwd))
}

// === Граница территории — песочница владения ===
//
// Команда агента (и его stdio MCP-сервер) выполняется в отдельном mount
// namespace станции: весь проект смонтирован только на чтение, своя папка —
// на запись, папки наследников — снова только на чтение. Запись вне своей
// зоны сразу падает с «Read-only file system»; чтение не ограничено, чужие
// изменения видны сразу (файлы те же). `.git` лежит в корне — коммитит
// владелец корня, остальные просят его. Песочницу строит root (под станции
// привилегированный — DinD), сама команда идёт от пользователя станции `aga`
// (uid 1000). Вне `/tmp`/`$HOME` и проекта ФС не меняется. Не удалось
// смонтировать — команда не выполняется (`set -e`).

/// Пользователь станции, от которого выполняются команды агента.
pub const WORKSTATION_USER: &str = "aga";

/// Команда в песочнице владения: cwd — папка агента, запись — только в его
/// территории. Запускается от root (`docker exec -u 0` / `kubectl exec`).
pub fn sandbox_command(root: &str, territory: &Territory, command: &str) -> String {
    let path = |rel: &str| {
        if rel.is_empty() {
            root.to_string()
        } else {
            format!("{root}/{rel}")
        }
    };
    let own = path(&territory.folder);
    let excludes: Vec<String> = territory.excludes.iter().map(|e| path(e)).collect();
    let bind = |p: &str, mode: &str| {
        let q = shell_quote(p);
        format!("mount --bind {q} {q}; mount -o remount,{mode},bind {q} {q}")
    };

    // Папки, на которые вешаются монтирования, должны существовать: создаём
    // их от пользователя станции (владелец проекта), иначе граница не встанет.
    let mut dirs = vec![shell_quote(&own)];
    dirs.extend(excludes.iter().map(|e| shell_quote(e)));
    let mkdir = format!("mkdir -p -- {}", dirs.join(" "));
    let mut steps = vec![
        "set -e".to_string(),
        format!(
            "su -s /bin/sh {WORKSTATION_USER} -c {}",
            shell_quote(&mkdir)
        ),
    ];
    if !territory.folder.is_empty() {
        steps.push(bind(root, "ro"));
        steps.push(bind(&own, "rw"));
    }
    for e in &excludes {
        steps.push(bind(e, "ro"));
    }
    steps.push(format!("exec su -s /bin/sh {WORKSTATION_USER} -c \"$1\""));
    format!(
        "unshare -m sh -c {} aga-sandbox {}",
        shell_quote(&steps.join("\n")),
        shell_quote(&wrap_command_in(root, &territory.folder, command))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
