//! Один прогон агента: контекст из чата, запуск, шаги и ответ в чат.

use std::sync::Arc;

use super::stations::RuntimeStations;
use super::{resolve_agent, AgentRuntime, Job};
use crate::agent::{Agent, AgentOutcome, Step, StepSender, ThreadStarter};

impl AgentRuntime {
    /// Запуск цикла агента по размеченной задаче и ответ в чат от имени автора.
    pub(super) async fn perform_job(&self, job: &Job) -> bool {
        let role_config = match resolve_agent(&self.platform, &job.agent).await {
            Ok(config) => config,
            Err(e) => {
                tracing::error!("runtime: агент {} не собран: {e}", job.agent.id);
                return false;
            }
        };
        let user_name = match self.chat_store.get_user(job.author_id).await {
            Ok(Some(user)) => user.name,
            _ => format!("#{}", job.author_id),
        };

        let native = role_config.llm.native_tools;
        let context = match crate::context::build_context(
            &self.chat_store,
            job.chat_id,
            job.author_id,
            job.trigger_id,
            native,
        )
        .await
        {
            Ok(context) => context,
            Err(e) => {
                tracing::error!("runtime: не собрать контекст чата {}: {e}", job.chat_id);
                return false;
            }
        };

        let stations = self.stations_for(job.author_id, job.chat_id, job.agent.is_admin);
        let note = self.note(job.chat_id, &stations, native).await;
        let runner = Agent::with_stations(
            role_config,
            // Разговор для провайдера LLM — агент этого пользователя в чате.
            self.llm_client
                .clone()
                .for_session(&format!("aga-{}-{}", job.chat_id, job.author_id)),
            self.trace_store.clone(),
            Arc::new(stations),
        )
        .with_thread_starter(self.thread_starter(job))
        .with_chat_name(&user_name)
        .with_note(note)
        .with_keep_going(self.keep_going(job.author_id));

        let _ = self
            .chat_store
            .ensure_participant(job.chat_id, job.author_id)
            .await;

        let (tx, poster) = self.step_poster(job);

        let task_id = uuid::Uuid::new_v4().to_string();
        let text = match runner.run(&task_id, context, Some(tx)).await {
            Ok(AgentOutcome::Question {
                request_id,
                question,
            }) => {
                let _ = poster.await;
                // В чат — сам текст вопроса; ответ — «ответ на это сообщение».
                let Some(question_id) = self.say(job, &question).await else {
                    return false;
                };
                let _ = self
                    .trace_store
                    .link_human_request_chat(&request_id, job.chat_id, question_id, &user_name)
                    .await;
                self.centrifuge
                    .publish_message(job.chat_id, question_id, job.author_id)
                    .await;
                return true;
            }
            // Пользователь деактивирован посреди работы: шаг доделан, ответа
            // в чат нет — писать он больше не может.
            Ok(AgentOutcome::Stopped) => {
                let _ = poster.await;
                return true;
            }
            Ok(AgentOutcome::Answer(text)) => text,
            Err(e) => {
                tracing::error!("runtime: агент {user_name} упал: {e}");
                // Задача не должна остаться `running` навсегда.
                let _ = self.trace_store.complete_task(&task_id, "failed").await;
                format!("Ошибка: {e}")
            }
        };
        // Шаги уже в чате — финальный ответ идёт после них.
        let _ = poster.await;

        let Some(reply_id) = self.say(job, &text).await else {
            return false;
        };
        let _ = self
            .chat_store
            .add_artifact(reply_id, "result", Some("Ответ агента"), &text)
            .await;
        self.centrifuge
            .publish_message(job.chat_id, reply_id, job.author_id)
            .await;
        true
    }

    /// Сообщение агента в чат от имени его пользователя: id или None, если
    /// чат его не принял. Событие публикует вызывающий — после того, как
    /// запишет связанное с сообщением.
    async fn say(&self, job: &Job, text: &str) -> Option<i64> {
        self.chat_store
            .send_message_with_origin(job.chat_id, job.author_id, text, "", None, None, "agent")
            .await
            .ok()
            .flatten()
            .map(|message| message.id)
    }

    /// Ход работы: каждый шаг публикуем в чат — вызов инструмента шагом
    /// (`kind='step'`: команда в теле, вывод в скрытой части — обрезанный,
    /// полный в трассе; вызов JSON-ом), пояснение модели — обычным
    /// сообщением. Шаги никого не вызывают. Постер живёт, пока работает
    /// прогон: канал закроется вместе с отправителем по выходе из run().
    fn step_poster(&self, job: &Job) -> (StepSender, tokio::task::JoinHandle<()>) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Step>();
        let chat_store = self.chat_store.clone();
        let centrifuge = self.centrifuge.clone();
        let (chat_id, author_id) = (job.chat_id, job.author_id);
        let poster = tokio::spawn(async move {
            while let Some(step) = rx.recv().await {
                let sent = match &step.tool_call {
                    Some(call) => {
                        chat_store
                            .send_step(
                                chat_id,
                                author_id,
                                &step.body,
                                &truncate_output(&step.hidden),
                                &call.to_string(),
                                "agent",
                            )
                            .await
                    }
                    None => {
                        chat_store
                            .send_message_with_origin(
                                chat_id, author_id, &step.body, "", None, None, "agent",
                            )
                            .await
                    }
                };
                if let Ok(Some(step)) = sent {
                    centrifuge
                        .publish_message(chat_id, step.id, author_id)
                        .await;
                }
            }
        });
        (tx, poster)
    }

    /// Заметка агенту на прогон: проект чата и станции с описаниями — чтобы он
    /// с первого шага знал, где что есть, и не искал сам. Агенту-админу — ещё и
    /// внешний репозиторий проекта, если есть чем с ним работать (`native`).
    async fn note(&self, chat_id: i64, stations: &RuntimeStations, native: bool) -> Option<String> {
        let external = if native {
            stations.external_note().await
        } else {
            None
        };
        let list = match stations.list_stations().await {
            Ok(list) => Some(format!("Станции сейчас:\n{list}")),
            Err(e) => {
                tracing::warn!("runtime: список станций для агента: {e}");
                None
            }
        };
        let notes: Vec<String> = self
            .project_note(chat_id)
            .await
            .into_iter()
            .chain(external)
            .chain(list)
            .collect();
        (!notes.is_empty()).then(|| notes.join("\n"))
    }

    /// Заметка агенту о проекте чата: где его git-репозиторий в ядре. Нет
    /// проекта, git или адреса ядра для станций — заметки нет.
    async fn project_note(&self, chat_id: i64) -> Option<String> {
        self.station_core_url.as_ref()?;
        let project_id = self.chat_store.project_id_for_chat(chat_id).await.ok()??;
        let project = self.platform.get_project(project_id).await.ok()??;
        if !project.has_git {
            return None;
        }
        Some(format!(
            "Проект этого чата — «{}». Его git-репозиторий хранит ядро: \
             $AGA_URL/git/{}.git — клонируй его на станцию (в /work/project), тяни и пушь \
             туда; в командах на станции AGA_URL и доступ к git ядра уже заданы.",
            project.name, project.id
        ))
    }

    /// Перед каждым шагом: активен ли ещё пользователь агента. Деактивировали
    /// посреди работы — агент доделывает текущий шаг и новый не начинает.
    fn keep_going(&self, user_id: i64) -> crate::agent::KeepGoing {
        let chat_store = self.chat_store.clone();
        Arc::new(move || {
            let chat_store = chat_store.clone();
            Box::pin(async move { chat_store.is_active(user_id).await.unwrap_or(false) })
        })
    }

    /// Инструмент `start_thread` агента: нить от сообщения, на которое он
    /// отвечает, первым сообщением — от имени его пользователя. Ответы в нити
    /// вызовут агента снова (нить начата его пользователем).
    fn thread_starter(&self, job: &Job) -> ThreadStarter {
        let chat_store = self.chat_store.clone();
        let centrifuge = self.centrifuge.clone();
        let (chat_id, trigger_id, author_id) = (job.chat_id, job.trigger_id, job.author_id);
        Arc::new(move |title: String, message: String| {
            let chat_store = chat_store.clone();
            let centrifuge = centrifuge.clone();
            Box::pin(async move {
                match chat_store
                    .start_thread(chat_id, trigger_id, &title, &message, "", author_id)
                    .await
                {
                    Ok(Some((thread, first))) => {
                        centrifuge
                            .publish_message(chat_id, first.id, author_id)
                            .await;
                        centrifuge
                            .publish_message(thread.id, first.id, author_id)
                            .await;
                        Ok(format!(
                            "Нить «{title}» начата. Ответы в ней придут тебе отдельно — \
                             сейчас закончи текущий ответ."
                        ))
                    }
                    Ok(None) => Err(format!(
                        "нить не начата: чат закрыт или достигнута глубина нитей ({})",
                        crate::chat::max_chat_level()
                    )),
                    Err(e) => Err(e.to_string()),
                }
            })
        })
    }
}

/// Скрытая часть сообщения-шага: длинный вывод команды обрезается с
/// сохранением начала и конца — человеку достаточно обзора, полная трасса в БД.
pub(super) fn truncate_output(output: &str) -> String {
    crate::agent::truncate_middle(
        output,
        3000,
        2000,
        1000,
        "…(вывод обрезан, полное — в трассе задачи)…",
    )
}
