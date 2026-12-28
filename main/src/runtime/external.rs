//! Внешний репозиторий (оригинал) проекта — инструменты агента-админа для
//! проекта его чата и суперадмина для любого, по имени (`project`):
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

use super::stations::{required, RuntimeStations};
use super::AgentRuntime;
use crate::agent::BoxError;
use crate::git_host::{check_branch, public_url, External, GitError};
use crate::platform::{Project, ProjectAction};
use crate::workstation::{str_arg, EXTERNAL_TOOLS};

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
    ) -> Option<Result<String, BoxError>> {
        if !EXTERNAL_TOOLS.contains(&tool) {
            return None;
        }
        if !self.is_admin {
            return Some(Err(format!("неизвестный инструмент `{tool}`").into()));
        }
        Some(match self.chat_project().await {
            Ok(project) => {
                let done = self
                    .runtime
                    .external_call(tool, &project, self.caller.user_id, args);
                done.await
            }
            Err(e) => Err(e),
        })
    }

    /// Заметка агенту-админу: у проекта чата есть оригинал и чем с ним работать.
    pub(super) async fn external_note(&self) -> Option<String> {
        if !self.is_admin {
            return None;
        }
        let project = self.chat_project().await.ok()?;
        let external = External::of(&project).ok()?;
        Some(format!(
            "Оригинал проекта — внешний репозиторий {}. Ветки между ядром и оригиналом переносишь \
             только ты и только по просьбе: `external_repo`, `push_external`, `pull_external`. \
             Со станции в оригинал не ходи: ключ хранит ядро. Обычные агенты об оригинале не \
             знают и пушат в ядро.",
            public_url(external.url)
        ))
    }
}

impl AgentRuntime {
    /// Вызов одного из `EXTERNAL_TOOLS` для проекта от имени пользователя агента.
    pub(super) async fn external_call(
        &self,
        tool: &str,
        project: &Project,
        user_id: i64,
        args: &Value,
    ) -> Result<String, BoxError> {
        match tool {
            "push_external" => self.push_external(project, user_id, args).await,
            "pull_external" => self.pull_external(project, user_id, args).await,
            _ => self.external_repo(project).await,
        }
    }

    async fn external_repo(&self, project: &Project) -> Result<String, BoxError> {
        let external = External::of(project)?;
        let git = &self.git;
        let theirs = git
            .external_branches(external)
            .await
            .map_err(|e| reason(external, e))?;
        let (_, ours) = git.branches(project.id).await?;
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

    async fn push_external(
        &self,
        project: &Project,
        user_id: i64,
        args: &Value,
    ) -> Result<String, BoxError> {
        let branch = required(args, "branch", "ветка ядра")?;
        check_branch(branch)?;
        let external = External::of(project)?;
        self.git
            .push_external(project.id, external, branch)
            .await
            .map_err(|e| reason(external, e))?;
        self.log_project(user_id, project.id, ProjectAction::Pushed, branch)
            .await;
        Ok(format!(
            "Ветка {branch} отправлена в оригинал: {}.",
            public_url(external.url)
        ))
    }

    async fn pull_external(
        &self,
        project: &Project,
        user_id: i64,
        args: &Value,
    ) -> Result<String, BoxError> {
        let branch = required(args, "branch", "ветка оригинала")?;
        let into = str_arg(args, "into").unwrap_or(branch);
        for name in [branch, into] {
            check_branch(name)?;
        }
        if project.frozen {
            return Err("проект заморожен — его git не меняется".into());
        }
        let external = External::of(project)?;
        self.git
            .pull_external(project.id, external, branch, into)
            .await
            .map_err(|e| reason(external, e))?;
        let detail = if into == branch {
            branch.to_string()
        } else {
            format!("{branch} → {into}")
        };
        self.log_project(user_id, project.id, ProjectAction::Pulled, &detail)
            .await;
        Ok(format!(
            "Ветка {branch} оригинала подтянута в ветку {into} ядра. На станции её видно после git \
             fetch."
        ))
    }
}
