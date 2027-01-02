//! Один прогон агента: контекст из чата, запуск, шаги и ответ в чат.

use std::sync::Arc;

use super::stations::RuntimeStations;
use super::{resolve_agent, AgentRuntime, Consent, Given, Job};
use crate::access::{agent_answers, duty_agent, in_project_team};
use crate::agent::{Agent, AgentOutcome, Instructions, Step, StepSender, ThreadStarter};
use crate::chat::{Message, NewMessage, USER_BOT};
use crate::platform::AgentDef;
use crate::workstation::Stations;

/// Сколько правил бота видят дежурный и бот-админ: о занятии говорит их начало.
const BOT_ABOUT_CHARS: usize = 300;

impl AgentRuntime {
    /// Запуск цикла агента по размеченной задаче и ответ в чат от имени автора.
    /// Возвращает этот ответ; None — агент спросил и ждёт или его пользователя
    /// деактивировали. Ошибка — почему ответа нет.
    pub(super) async fn perform_job(&self, job: &Job) -> Result<Option<String>, String> {
        // Чат настроек: там бот-админ настраивает aga, а на станциях не работает.
        let private = self.chat_store.is_private(job.chat_id).await;
        let role_config = match resolve_agent(&self.platform, &job.agent, private).await {
            Ok(config) => config,
            Err(e) => {
                tracing::error!("runtime: агент {} не собран: {e}", job.agent.id);
                return Err(format!("агент не собран: {e}"));
            }
        };
        let user_name = self.user_name(job.author_id).await;

        // Согласованный вызов — до прогона: агент продолжит с его итога.
        let mut asked = job.asked.clone();
        if let Some(consent) = &job.consent {
            let step = self.settle(job, consent, private).await;
            let step = step.ok_or("чат не принял итог согласованного действия")?;
            asked = vec![step];
        }

        let listeners = self.listeners(job).await;
        let native = role_config.llm.native_tools;
        let context = match crate::context::build_context(
            &self.chat_store,
            job.chat_id,
            job.author_id,
            &asked,
            native,
        )
        .await
        {
            Ok(context) => context,
            Err(e) => {
                tracing::error!("runtime: не собрать контекст чата {}: {e}", job.chat_id);
                return Err(format!("чат не прочитан: {e}"));
            }
        };

        let stations: Arc<dyn Stations>;
        let (note, instructions);
        if private {
            let all = self.settings_chat(job.caller());
            let plans = self.plans_note(job.chat_id).await;
            let mut notes = vec![all.note().await];
            notes.extend(plans);
            notes.push(self.clock_note(job).await);
            notes.extend(self.voice_note(&listeners).await);
            note = Some(notes.join("\n"));
            instructions = Instructions::SETTINGS;
            stations = Arc::new(all);
        } else {
            let own = self.stations_for(job.caller(), job.agent.is_admin);
            note = Some(self.note(job, &own, native, &listeners).await);
            instructions = match job.agent.is_admin {
                true => Instructions::PROJECT_ADMIN,
                false => Instructions::AGENTS,
            };
            stations = Arc::new(own);
        }
        let runner = Agent::new(
            role_config,
            // Разговор для провайдера LLM — агент этого пользователя в чате.
            self.llm_client
                .clone()
                .for_session(&format!("aga-{}-{}", job.chat_id, job.author_id)),
            self.trace_store.clone(),
            stations,
        )
        .with_instructions(instructions)
        .with_thread_starter(self.thread_starter(job))
        .with_chat_name(&user_name)
        .with_note(note)
        .with_keep_going(self.keep_going(job.author_id));

        // Дежурного в чат не звали: раз он отвечает, он в нём участник.
        let _ = self
            .chat_store
            .ensure_member(job.chat_id, job.author_id)
            .await;

        let (tx, poster) = self.step_poster(job);

        let task_id = uuid::Uuid::new_v4().to_string();
        // Без записи о чате трасса закрытого чата была бы видна всем.
        if let Err(e) = self.trace_store.link_task_chat(&task_id, job.chat_id).await {
            tracing::error!("runtime: чат задачи не записан: {e}");
            return Err(format!("трасса не начата: {e}"));
        }
        let text = match runner.run(&task_id, context, Some(tx)).await {
            Ok(AgentOutcome::Question {
                request_id,
                question,
                call,
                secret,
            }) => {
                let _ = poster.await;
                // До вопроса в чате: ответ «да» не должен опередить запись.
                if let Some(call) = call {
                    if let Err(e) = self.suspend(&request_id, &call, secret).await {
                        tracing::error!("runtime: вызов на согласование не записан: {e}");
                        return Err(format!("вопрос не записан: {e}"));
                    }
                }
                // В чат — сам текст вопроса; ответ — «ответ на это сообщение».
                let message = self.say(job, &question, &listeners).await;
                let message = message.ok_or("чат не принял вопрос")?;
                let _ = self
                    .trace_store
                    .link_human_request_chat(&request_id, job.chat_id, message.id, &user_name)
                    .await;
                self.centrifuge
                    .publish_message(&self.chat_store, &message)
                    .await;
                return Ok(None);
            }
            // Пользователь деактивирован посреди работы: шаг доделан, ответа
            // в чат нет — писать он больше не может.
            Ok(AgentOutcome::Stopped) => {
                let _ = poster.await;
                return Ok(None);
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

        let reply = self.say(job, &text, &listeners).await;
        let reply = reply.ok_or("чат не принял ответ")?;
        self.centrifuge
            .publish_message(&self.chat_store, &reply)
            .await;
        Ok(Some(text))
    }

    /// Отложить вызов до ответа человека: согласия или (`secret`) значения.
    async fn suspend(
        &self,
        request_id: &str,
        call: &serde_json::Value,
        secret: bool,
    ) -> Result<(), sqlx::Error> {
        let trace = &self.trace_store;
        trace.await_confirmation(request_id, call).await?;
        if secret {
            trace.await_secret(request_id).await?;
        }
        Ok(())
    }

    /// Выполнить вызов, на который человек ответил согласием или дал ему
    /// значение, — или не выполнять. Итог — шагом в чате (его увидит и агент) и в трассе задачи,
    /// которая спрашивала. Возвращает id шага.
    async fn settle(&self, job: &Job, consent: &Consent, private: bool) -> Option<i64> {
        let name = consent.call["name"].as_str().unwrap_or_default();
        let arguments = &consent.call["arguments"];
        let output = match &consent.given {
            Given::Refused => {
                "Не выполнено: суперпользователь не согласился, всё осталось на месте.".to_string()
            }
            Given::NoSecret => "Не выполнено: защищённое поле закрыли без значения, ничего не \
                                изменилось."
                .to_string(),
            given if private => {
                let settings = self.settings_chat(job.caller());
                settings.confirmed(name, arguments, given).await
            }
            given => {
                let stations = self.stations_for(job.caller(), job.agent.is_admin);
                stations.confirmed(name, arguments, given).await
            }
        };
        let trace =
            self.trace_store
                .add_entry(&consent.task_id, 0, "command_output", &output, None);
        if let Err(e) = trace.await {
            tracing::warn!("runtime: итог согласованного вызова не в трассе: {e}");
        }
        let call = consent.call.to_string();
        let step = NewMessage {
            body: &format!("{name} {arguments}"),
            hidden: &output,
            by_agent: true,
            tool_call: Some(&call),
            ..Default::default()
        };
        let sent = self
            .chat_store
            .send_message(job.chat_id, job.author_id, step);
        let step = sent.await.ok().flatten()?;
        self.centrifuge
            .publish_message(&self.chat_store, &step)
            .await;
        Some(step.id)
    }

    /// Сообщение агента в чат от имени его пользователя; None — чат его не
    /// принял. Событие публикует вызывающий — после того, как
    /// запишет связанное с сообщением. Слышат его `listeners`.
    async fn say(&self, job: &Job, text: &str, listeners: &[i64]) -> Option<Message> {
        let message = NewMessage {
            by_agent: true,
            heard_by: listeners,
            ..text.into()
        };
        let sent = self
            .chat_store
            .send_message(job.chat_id, job.author_id, message)
            .await;
        let sent = sent.ok().flatten()?;
        self.remember_trigger(sent.id, job.cause()).await;
        Some(sent)
    }

    /// Кто услышит ответ: спросившие из режима «Общение», которым в этом чате
    /// отвечает по умолчанию именно этот агент. Остальные боты, как и все в нитях,
    /// отвечают текстом: режим — разговор с дежурным.
    async fn listeners(&self, job: &Job) -> Vec<i64> {
        let (chats, platform) = (&self.chat_store, &self.platform);
        let askers = chats.talk_askers(&job.asked).await;
        let askers = askers.unwrap_or_else(|e| {
            tracing::warn!("runtime: кто спросил из «Общения», не узнать: {e}");
            Vec::new()
        });
        let mut listeners = Vec::new();
        if askers.is_empty() {
            return listeners;
        }
        let Ok(Some(chat)) = chats.get_chat(job.chat_id).await else {
            return listeners;
        };
        for asker in askers {
            let duty = duty_agent(chats, platform, &chat, asker).await;
            if duty.is_some_and(|agent| agent.id == job.agent.id) {
                listeners.push(asker);
            }
        }
        listeners
    }

    /// Запомнить, на что агент отвечал: по этому видно, кто попросил
    /// (`ChatStore::request_of`). Сбой записи ответа не отменяет.
    pub(super) async fn remember_trigger(&self, message_id: i64, trigger_id: i64) {
        if let Err(e) = self.chat_store.set_trigger(message_id, trigger_id).await {
            tracing::warn!("runtime: повод сообщения {message_id} не записан: {e}");
        }
    }

    /// Ход работы: каждый шаг публикуем в чат — вызов инструмента шагом
    /// (`kind='step'`: команда в теле, вывод в скрытой части — обрезанный,
    /// полный в трассе; вызов JSON-ом), пояснение модели — обычным
    /// сообщением. Шаги никого не вызывают. Постер живёт, пока работает
    /// прогон: канал закроется вместе с отправителем по выходе из run().
    fn step_poster(&self, job: &Job) -> (StepSender, tokio::task::JoinHandle<()>) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Step>();
        let runtime = self.clone();
        let (chat_id, author_id, trigger_id) = (job.chat_id, job.author_id, job.cause());
        let poster = tokio::spawn(async move {
            while let Some(step) = rx.recv().await {
                let call = step.tool_call.as_ref().map(ToString::to_string);
                let message = NewMessage {
                    body: &step.body,
                    hidden: &truncate_output(&step.hidden),
                    by_agent: true,
                    tool_call: call.as_deref(),
                    ..Default::default()
                };
                let chats = &runtime.chat_store;
                let sent = chats.send_message(chat_id, author_id, message).await;
                if let Ok(Some(step)) = sent {
                    if call.is_none() {
                        runtime.remember_trigger(step.id, trigger_id).await;
                    }
                    runtime.centrifuge.publish_message(chats, &step).await;
                }
            }
        });
        (tx, poster)
    }

    /// Заметка агенту на прогон: проект чата, его открытые планы и станции с
    /// описаниями — чтобы он с первого шага знал, где что есть, и не искал сам.
    /// Боту-админу вместо планов — боты команд проекта, которым он передаёт просьбы о
    /// разработке, и внешний репозиторий, если есть чем с ним работать (`native`).
    /// Дежурному — ещё и боты его команды. Время и то, что ответ услышат
    /// `listeners`, — последними: до них заметка у соседних прогонов одинакова, и
    /// провайдер LLM берёт её из кеша.
    async fn note(
        &self,
        job: &Job,
        stations: &RuntimeStations,
        native: bool,
        listeners: &[i64],
    ) -> String {
        let others = if job.agent.is_admin {
            Some(self.project_bots_note(job.chat_id).await)
        } else if job.agent.is_duty {
            Some(self.duty_note(job).await)
        } else {
            None
        };
        let external = if native {
            stations.external_note().await
        } else {
            None
        };
        let plans = match job.agent.is_admin {
            true => None,
            false => self.plans_note(job.chat_id).await,
        };
        let list = match stations.list_stations().await {
            Ok(list) => Some(format!("Станции сейчас:\n{list}")),
            Err(e) => {
                tracing::warn!("runtime: список станций для агента: {e}");
                None
            }
        };
        let notes: Vec<String> = self
            .project_note(job)
            .await
            .into_iter()
            .chain(others)
            .chain(external)
            .chain(plans)
            .chain(list)
            .chain([self.clock_note(job).await])
            .chain(self.voice_note(listeners).await)
            .collect();
        notes.join("\n")
    }

    /// Предупреждение: этот ответ будут слушать. Не слушает никто — None.
    async fn voice_note(&self, listeners: &[i64]) -> Option<String> {
        let mut names = Vec::new();
        for user_id in listeners {
            names.push(format!("@{}", self.user_name(*user_id).await));
        }
        (!names.is_empty()).then(|| {
            format!(
                "Этот ответ aga прочитает вслух — его слушают: {}. Пиши его для голоса.",
                names.join(", ")
            )
        })
    }

    /// Заметка дежурному: каким ботам в этом чате можно передать работу и чем
    /// каждый занимается — начало его правил.
    async fn duty_note(&self, job: &Job) -> String {
        let (chats, platform) = (&self.chat_store, &self.platform);
        let mut bots = String::new();
        for agent in platform.list_agents().await.unwrap_or_default() {
            let user = chats.get_user(agent.user_id).await.ok().flatten();
            let Some(bot) = user.filter(|u| u.kind == USER_BOT && u.id != job.author_id) else {
                continue;
            };
            if agent_answers(chats, platform, job.chat_id, &agent, job.author_id).await {
                bots.push_str(&bot_line(&bot.name, &agent));
            }
        }
        let bots = match bots.is_empty() {
            true => "Других ботов твоей команды здесь нет: работу делай сам.".to_string(),
            false => format!("Боты твоей команды, которым можно передать работу:{bots}"),
        };
        format!("Ты дежурный: сообщения людей без @имени в этом чате достаются тебе. {bots}")
    }

    /// Заметка боту-админу: кто в проекте занимается разработкой и чем именно — по ней
    /// он называет, кому поручить работу, о которой попросили его.
    async fn project_bots_note(&self, chat_id: i64) -> String {
        let (chats, platform) = (&self.chat_store, &self.platform);
        let project = self.chat_project(chat_id).await.ok();
        let mut bots = String::new();
        for agent in platform.list_agents().await.unwrap_or_default() {
            let user = chats.get_user(agent.user_id).await.ok().flatten();
            let Some(bot) = user.filter(|u| u.kind == USER_BOT && u.active) else {
                continue;
            };
            let ours = match &project {
                Some(project) => in_project_team(platform, project.id, bot.id).await,
                None => false,
            };
            if agent.enabled && !agent.is_admin && ours {
                bots.push_str(&bot_line(&bot.name, &agent));
            }
        }
        match bots.is_empty() {
            true => "Ботов в командах этого проекта нет: разработку поручить некому — так и \
                     скажи людям."
                .to_string(),
            false => format!("Боты команд проекта — разработкой занимаются они:{bots}"),
        }
    }

    /// Заметка агенту о проекте чата: где его git-репозиторий в ядре и откуда он берётся
    /// на станции. Нет git или адреса ядра для станций — заметки нет.
    async fn project_note(&self, job: &Job) -> Option<String> {
        self.station_core_url.as_ref()?;
        let project = self.chat_project(job.chat_id).await.ok()?;
        if !project.has_git {
            return None;
        }
        let (name, id) = (&project.name, project.id);
        let note = match job.agent.is_admin {
            true => "на станцию его код ставит `install_project`.".to_string(),
            false => format!(
                "$AGA_URL/git/{id}.git — тяни и пушь туда; в командах на станции AGA_URL и доступ \
                 к git ядра уже заданы. На станцию его ставит бот-админ, в /work/project: стоит \
                 там именно он, если `git -C /work/project remote get-url origin` кончается на \
                 /git/{id}.git."
            ),
        };
        Some(format!(
            "Проект этого чата — «{name}». Его git-репозиторий хранит ядро: {note}"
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
        let runtime = self.clone();
        let (chat_id, trigger_id, author_id) = (job.chat_id, job.trigger_id(), job.author_id);
        Arc::new(move |title: String, message: String| {
            let runtime = runtime.clone();
            Box::pin(async move {
                let (chat_store, centrifuge) = (&runtime.chat_store, &runtime.centrifuge);
                let first = NewMessage {
                    title: Some(&title),
                    by_agent: true,
                    ..message.as_str().into()
                };
                match chat_store
                    .start_thread(trigger_id, author_id, first)
                    .await
                {
                    Ok(Some((_, first))) => {
                        runtime.remember_trigger(first.id, trigger_id).await;
                        centrifuge
                            .publish_lifecycle(chat_store, "thread_started", chat_id)
                            .await;
                        centrifuge.publish_message(chat_store, &first).await;
                        Ok(format!(
                            "Нить «{title}» начата. Ответы в ней придут тебе отдельно — \
                             сейчас закончи текущий ответ."
                        ))
                    }
                    Ok(None) => Err(format!(
                        "нить не начата: чат в архиве или заморожен либо достигнута глубина нитей ({})",
                        crate::chat::max_chat_level()
                    )),
                    Err(e) => Err(e.to_string()),
                }
            })
        })
    }
}

/// Бот в заметке: имя и начало его правил — о занятии говорят они.
fn bot_line(name: &str, agent: &AgentDef) -> String {
    let rules = agent.description.split_whitespace();
    let rules = rules.collect::<Vec<_>>().join(" ");
    let about: String = rules.chars().take(BOT_ABOUT_CHARS).collect();
    format!("\n- @{name} — {about}")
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
