//! Внешний репозиторий (оригинал) проекта чата — инструменты агента-админа:
//! `external_repo` (адрес, есть ли ключ, ветки ядра и оригинала),
//! `push_external` (ветка ядра → та же ветка оригинала), `pull_external` (ветка
//! оригинала → ветка ядра, только перемоткой вперёд; `into` — в другую ветку,
//! чтобы свести разошедшиеся на станции).
//!
//! Правила — те же, что у кнопок админа на странице проекта
//! (`server/projects.rs`): git выполняет ядро своим процессом, ключ не попадает
//! ни на станцию, ни модели; принудительной отправки нет; замороженный проект
//! не подтягивает. Правки — в истории проекта от имени пользователя агента.
//! Обычный агент об оригинале не знает: инструменты ему не предлагаются, вызов
//! вслепую — «неизвестный инструмент», в отказах про оригинал ни слова.

use serde_json::Value;

use super::stations::{required, str_arg, RuntimeStations};
use crate::git_host::{check_branch, public_url, External, GitError};
use crate::platform::{Project, ProjectAction};
use crate::workstation::EXTERNAL_TOOLS;

/// Причина сбоя для модели: без токена из адреса и с тем, что делать дальше.
fn reason(external: External<'_>, error: GitError) -> String {
    let text = error
        .to_string()
        .replace(external.url, &public_url(external.url));
    let diverged = matches!(error, GitError::NotFastForward(_)) || text.contains("[rejected]");
    let advice = if diverged {
        "\nПодтяни ветку оригинала в новую ветку ядра (pull_external с into), сведи их на станции \
         и запушь в ядро; у веток нет общей истории — сначала спроси людей, какая из них верная."
    } else if external.key.is_none() {
        "\nКлюч к внешнему репозиторию не задан: его вводит человек-админ на странице проекта."
    } else {
        ""
    };
    format!("{text}{advice}")
}

impl RuntimeStations {
    /// Инструменты внешнего репозитория; None — это другой инструмент.
    pub(super) async fn external_tool(
        &self,
        tool: &str,
        args: &Value,
    ) -> Option<Result<String, String>> {
        if !EXTERNAL_TOOLS.contains(&tool) {
            return None;
        }
        if !self.is_admin {
            return Some(Err(format!("неизвестный инструмент `{tool}`")));
        }
        Some(match tool {
            "push_external" => self.push_external(args).await,
            "pull_external" => self.pull_external(args).await,
            _ => self.external_repo().await,
        })
    }

    /// Заметка агенту-админу: у проекта чата есть оригинал и чем с ним работать.
    pub(super) async fn external_note(&self) -> Option<String> {
        if !self.is_admin {
            return None;
        }
        let project = self.external_project().await.ok()?;
        let external = External::of(&project).ok()?;
        Some(format!(
            "Оригинал проекта — внешний репозиторий {}. Ветки между ядром и оригиналом переносишь \
             только ты и только по просьбе: `external_repo`, `push_external`, `pull_external`. \
             Со станции в оригинал не ходи: ключ хранит ядро. Обычные агенты об оригинале не \
             знают и пушат в ядро.",
            public_url(external.url)
        ))
    }

    async fn external_project(&self) -> Result<Project, String> {
        let id = self
            .chat_project("с внешним репозиторием работают в чате его проекта")
            .await?;
        self.platform
            .get_project(id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "проекта чата нет".to_string())
    }

    async fn external_repo(&self) -> Result<String, String> {
        let project = self.external_project().await?;
        let external = External::of(&project).map_err(|e| e.to_string())?;
        let theirs = self
            .git
            .external_branches(external)
            .await
            .map_err(|e| reason(external, e))?;
        let (_, ours) = self
            .git
            .branches(project.id)
            .await
            .map_err(|e| e.to_string())?;
        let mut lines = vec![format!(
            "Оригинал проекта «{}»: {} (ключ {}).",
            project.name,
            public_url(external.url),
            if external.key.is_some() {
                "задан"
            } else {
                "не задан"
            }
        )];
        for branch in &ours {
            let (name, commit) = (&branch.name, &branch.commit);
            lines.push(match theirs.iter().find(|(n, _)| n == name) {
                None => format!("- {name}: ядро {commit}, в оригинале нет"),
                Some((_, sha)) if sha.starts_with(commit.as_str()) => {
                    format!("- {name}: совпадает ({commit})")
                }
                Some((_, sha)) => format!(
                    "- {name}: различается — ядро {commit}, оригинал {}",
                    sha.get(..7).unwrap_or(sha)
                ),
            });
        }
        for (name, sha) in &theirs {
            if !ours.iter().any(|b| &b.name == name) {
                let sha = sha.get(..7).unwrap_or(sha);
                lines.push(format!("- {name}: оригинал {sha}, в ядре нет"));
            }
        }
        if ours.is_empty() && theirs.is_empty() {
            lines.push("Веток нет ни в ядре, ни в оригинале.".into());
        }
        Ok(lines.join("\n"))
    }

    async fn push_external(&self, args: &Value) -> Result<String, String> {
        let branch = required(args, "branch", "ветка ядра")?;
        check_branch(branch).map_err(|e| e.to_string())?;
        let project = self.external_project().await?;
        let external = External::of(&project).map_err(|e| e.to_string())?;
        self.git
            .push_external(project.id, external, branch)
            .await
            .map_err(|e| reason(external, e))?;
        self.log_project(project.id, ProjectAction::Pushed, branch)
            .await;
        Ok(format!(
            "Ветка {branch} отправлена в оригинал: {}.",
            public_url(external.url)
        ))
    }

    async fn pull_external(&self, args: &Value) -> Result<String, String> {
        let branch = required(args, "branch", "ветка оригинала")?;
        let into = str_arg(args, "into").unwrap_or(branch);
        for name in [branch, into] {
            check_branch(name).map_err(|e| e.to_string())?;
        }
        let project = self.external_project().await?;
        if project.frozen {
            return Err("проект заморожен — его git не меняется".into());
        }
        let external = External::of(&project).map_err(|e| e.to_string())?;
        self.git
            .pull_external(project.id, external, branch, into)
            .await
            .map_err(|e| reason(external, e))?;
        let detail = if into == branch {
            branch.to_string()
        } else {
            format!("{branch} → {into}")
        };
        self.log_project(project.id, ProjectAction::Pulled, &detail)
            .await;
        Ok(format!(
            "Ветка {branch} оригинала подтянута в ветку {into} ядра. На станции её видно после git \
             fetch."
        ))
    }
}
