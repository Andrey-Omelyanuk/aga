//! Инструменты публикации приложений — только агент-админ (зачем и как —
//! `apps.rs`): `publish_app` (станция, порт, имя субдомена; ответ — ссылка),
//! `unpublish_app` (имя), `published_apps` (список). Проект публикации —
//! проект чата, где попросили: снять её или перевести имя на другую версию
//! можно только оттуда же. Замороженный проект публикаций не меняет.
//! Приложение должно отвечать на своём порту по адресу пода: слушающее только
//! `127.0.0.1` ядру не открыть. Правки — в истории проекта, от имени
//! пользователя агента.

use serde_json::Value;

use super::stations::{required, station_handle, RuntimeStations};
use crate::platform::{Actor, Project, ProjectAction, Publication, PublishError, Published};
use crate::workstation::executor_for_workstation;

/// Порт из вызова: число или строка с числом.
fn port_arg(args: &Value) -> Result<u16, String> {
    let port = match args.get("port") {
        Some(Value::String(s)) => s.trim().parse::<u64>().ok(),
        Some(v) => v.as_u64(),
        None => return Err("нужен аргумент port (порт приложения на станции)".into()),
    };
    port.and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p > 0)
        .ok_or_else(|| "port — число от 1 до 65535".to_string())
}

/// Где запущено приложение — для модели и истории: `ws-1:3001`.
fn place(app: &Publication) -> String {
    format!("{}:{}", station_handle(app.workstation_id), app.port)
}

impl RuntimeStations {
    /// Инструменты публикаций; None — это другой инструмент.
    pub(super) async fn app_tool(
        &self,
        tool: &str,
        args: &Value,
    ) -> Option<Result<String, String>> {
        if !matches!(tool, "publish_app" | "unpublish_app" | "published_apps") {
            return None;
        }
        if let Err(e) = self.admin_only() {
            return Some(Err(format!("{e} — попроси его сообщением в чате")));
        }
        Some(match tool {
            "publish_app" => self.publish_app(args).await,
            "unpublish_app" => self.unpublish_app(args).await,
            _ => self.published_apps().await,
        })
    }

    /// Проект чата, чьи публикации можно менять: есть и не заморожен.
    async fn apps_project(&self) -> Result<Project, String> {
        let id = self
            .chat_project("публикуют и снимают приложения в чате их проекта")
            .await?;
        let project = self
            .platform
            .get_project(id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("проекта чата нет")?;
        if project.frozen {
            return Err("проект заморожен — его публикации не меняются".into());
        }
        Ok(project)
    }

    async fn publish_app(&self, args: &Value) -> Result<String, String> {
        let project = self.apps_project().await?;
        let name = required(args, "name", "имя субдомена")?;
        crate::apps::check_name(name)?;
        let port = port_arg(args)?;
        let ws = self
            .station(required(args, "station", "ws-<номер>")?)
            .await?;
        let replace = args.get("replace").and_then(Value::as_bool) == Some(true);
        let app = Publication {
            name: name.to_string(),
            project_id: project.id,
            workstation_id: ws.id,
            port,
        };
        self.answers(&app).await?;
        let published = match self.platform.publish(&app, replace).await {
            Ok(published) => published,
            Err(PublishError::Taken(by)) => return Err(self.taken(&by, project.id).await),
            Err(e) => return Err(e.to_string()),
        };
        if published != Published::Same {
            self.log_app(project.id, ProjectAction::AppPublished, &app)
                .await;
        }
        let link = self.apps_zone.link(name);
        let what = match published {
            Published::New => "Опубликовано",
            Published::Moved => "Имя переведено, ссылка прежняя",
            Published::Same => "Уже опубликовано",
        };
        let mut text = format!(
            "{what}: {link} — приложение {}. Пришли эту ссылку в чат.",
            place(&app)
        );
        if self.apps_zone.local_only() {
            text.push_str(
                " Предупреди: ссылка открывается только на машине, где стоит стенд, — внешний \
                 домен публикаций не задан (AGA_APPS_URL).",
            );
        }
        Ok(text)
    }

    /// Отказ «имя занято»: чем занято и что с этим можно сделать.
    async fn taken(&self, by: &Publication, project: i64) -> String {
        let owner = match self.platform.get_project(by.project_id).await {
            Ok(Some(p)) => p.name,
            _ => format!("#{}", by.project_id),
        };
        let advice = if by.project_id == project {
            "Предложи другое имя; перевести это на новую версию (replace: true) — только если об \
             этом прямо попросили"
        } else {
            "Предложи другое имя: чужое снимают и переводят в чате его проекта"
        };
        format!(
            "имя `{}` занято: {} проекта «{owner}». {advice}.",
            by.name,
            place(by)
        )
    }

    async fn unpublish_app(&self, args: &Value) -> Result<String, String> {
        let project = self.apps_project().await?;
        let name = required(args, "name", "имя субдомена")?;
        let app = match self.platform.publication(name).await {
            Ok(Some(app)) => app,
            Ok(None) => {
                return Err(format!(
                    "публикации `{name}` нет (список — инструмент published_apps)"
                ))
            }
            Err(e) => return Err(e.to_string()),
        };
        if app.project_id != project.id {
            return Err(self.taken(&app, project.id).await);
        }
        if self
            .platform
            .unpublish(name)
            .await
            .map_err(|e| e.to_string())?
        {
            self.log_app(project.id, ProjectAction::AppUnpublished, &app)
                .await;
        }
        Ok(format!(
            "Публикация снята: {} больше не открывается. Приложение {} продолжает работать.",
            self.apps_zone.link(name),
            place(&app)
        ))
    }

    async fn published_apps(&self) -> Result<String, String> {
        let apps = self
            .platform
            .publications()
            .await
            .map_err(|e| e.to_string())?;
        if apps.is_empty() {
            return Ok("Опубликованных приложений нет.".into());
        }
        let projects = self
            .platform
            .get_all_projects()
            .await
            .map_err(|e| e.to_string())?;
        let lines: Vec<String> = apps
            .iter()
            .map(|app| {
                let project = projects
                    .iter()
                    .find(|p| p.id == app.project_id)
                    .map_or("—", |p| p.name.as_str());
                format!(
                    "{} — {} проекта «{project}»",
                    self.apps_zone.link(&app.name),
                    place(app)
                )
            })
            .collect();
        Ok(lines.join("\n"))
    }

    /// Приложение отвечает на своём порту — так, как его увидит ядро.
    async fn answers(&self, app: &Publication) -> Result<(), String> {
        let executor = executor_for_workstation(Some(app.workstation_id), &self.cluster);
        let out = crate::agent::run_as(
            &executor,
            &crate::scope::port_check_command(app.port),
            crate::agent::RunAs::Station,
        )
        .await
        .map_err(|e| format!("порт не проверен: {e}"))?;
        let at = place(app);
        match out.status.code() {
            Some(0) => Ok(()),
            Some(crate::scope::PORT_SILENT) => Err(format!(
                "{at} не отвечает — сначала запусти приложение на этом порту"
            )),
            Some(crate::scope::PORT_LOOPBACK_ONLY) => Err(format!(
                "{at} отвечает только на 127.0.0.1 — запусти приложение так, чтобы оно слушало \
                 0.0.0.0"
            )),
            _ => Err(format!(
                "{at} не проверен: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )),
        }
    }

    /// История проекта; сбой записи публикацию не отменяет.
    async fn log_app(&self, project: i64, action: ProjectAction, app: &Publication) {
        let name = match self.chat_store.get_user(self.user_id).await {
            Ok(Some(user)) => user.name,
            _ => format!("#{}", self.user_id),
        };
        let actor = Actor {
            id: self.user_id,
            name: &name,
        };
        let detail = format!("{} ({})", app.name, place(app));
        if let Err(e) = self
            .platform
            .log_project(project, action, &detail, actor)
            .await
        {
            tracing::warn!("история проекта {project}: {e}");
        }
    }
}
