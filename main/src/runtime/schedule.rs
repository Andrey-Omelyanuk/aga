//! Задачи по расписанию (что хранится — `chat/schedule.rs`): инструменты любого
//! агента и суперадмина (`schedule_task`, `scheduled_tasks`,
//! `cancel_scheduled_task`), запуск в срок и отчёт о прогоне.
//!
//! # Постановка
//!
//! Кто попросил, выясняет рантайм (`ChatStore::request_of`), как у планов; время из
//! вызова — по часам этого человека, в UTC его переводит рантайм, а не модель. Что и
//! когда бот сделает, говорит первое сообщение нити — его тоже пишет рантайм. Сам
//! запуск — не просьба человека: ни по нему, ни по отчёту о нём новых задач не
//! ставят, иначе задача «каждый час проверяй» ставила бы себя заново при каждом
//! запуске.
//!
//! # Запуск
//!
//! Раз в `TICK_SECS` рантайм пишет сообщения задач, которым пора (`run_due`), —
//! каждый процесс в своих чатах. К агенту сообщение приходит обычным путём, событием
//! или догрузкой: приняв его сразу, рантайм сдвинул бы отметку мимо сообщений
//! людей, не дошедших при обрыве связи. Запуск пропускается, пока идёт прошлый
//! прогон и пока действует запрет (`access::task_blocked`); просроченный из-за
//! простоя aga — происходит один раз.
//!
//! # Отчёт
//!
//! Прогон кончился — ответ бота уходит в сам чат копией со ссылкой на нить
//! (`end_run`), а сорвался — туда же причина. Бот спросил человека — вопрос ждёт в
//! нити, а отчёт придёт, когда он ответит (`Job::run`).

use chrono::{DateTime, Datelike, Duration, NaiveDateTime, SubsecRound, Utc};
use serde_json::{json, Value};

use super::plans::number;
use super::stations::required;
use super::{AgentRuntime, Caller, Job};
use crate::access::{run_blocked, task_blocked, Blocked};
use crate::agent::BoxError;
use crate::chat::{Every, Message, NewMessage, NewTask, Run, ScheduledTask};
use crate::workstation::{str_arg, tool};

pub(super) const SCHEDULE_TOOLS: &[&str] =
    &["schedule_task", "scheduled_tasks", "cancel_scheduled_task"];

/// Как часто рантайм проверяет, не пора ли.
const TICK_SECS: u64 = 5;
const WEEKDAYS: [&str; 7] = [
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
    "воскресенье",
];
const SHORT_DAYS: [&str; 7] = ["пн", "вт", "ср", "чт", "пт", "сб", "вс"];

pub(super) fn schedule_tool_specs() -> Vec<Value> {
    vec![
        tool(
            "schedule_task",
            "Поставить задачу этого чата по расписанию или на назначенное время. В срок в нити от \
             просьбы появится сообщение с текстом задачи, ты сделаешь её, и твой ответ уйдёт \
             отчётом в чат.",
            json!({
                "title": {"type": "string", "description": "Короткое название словами людей"},
                "text": {
                    "type": "string",
                    "description": "Что сделать при каждом запуске, со всеми условиями, и каким \
                                    человек хочет отчёт"
                },
                "at": {
                    "type": "string",
                    "description": "Время первого запуска, «ГГГГ-ММ-ДД ЧЧ:ММ», по часам того, кто \
                                    попросил. Нужно всегда, кроме повтора через число минут: без \
                                    него первый запуск — через столько же минут"
                },
                "every": {
                    "type": "string",
                    "description": "Повтор: число минут (60 — каждый час), day — каждый день, дни \
                                    недели через запятую (по будням — mon,tue,wed,thu,fri) или \
                                    month. Не задан — задача на один раз"
                }
            }),
            &["title", "text"],
        ),
        tool(
            "scheduled_tasks",
            "Задачи этого чата по расписанию: номера, что и когда делается.",
            json!({}),
            &[],
        ),
        tool(
            "cancel_scheduled_task",
            "Отменить задачу по расписанию: больше она не запустится.",
            json!({"task": {"type": "integer", "description": "Номер задачи"}}),
            &["task"],
        ),
    ]
}

/// Часы человека: сдвиг от UTC и его имя.
struct Clock {
    offset: i64,
    /// Пояса человека aga ещё не знает — время в UTC.
    known: bool,
    name: String,
}

impl Clock {
    fn local(&self, at: DateTime<Utc>) -> NaiveDateTime {
        at.naive_utc() + Duration::minutes(self.offset)
    }

    /// `UTC+3`, `UTC-3:30`.
    fn zone(&self) -> String {
        let (hours, minutes) = (self.offset.abs() / 60, self.offset.abs() % 60);
        let sign = if self.offset < 0 { '-' } else { '+' };
        match (self.offset, minutes) {
            (0, _) => "UTC".to_string(),
            (_, 0) => format!("UTC{sign}{hours}"),
            _ => format!("UTC{sign}{hours}:{minutes:02}"),
        }
    }

    /// Чьи это часы — для людей и модели.
    fn whose(&self) -> String {
        match self.known {
            true => format!("{}, часы {}", self.zone(), self.name),
            false => format!("UTC: часовой пояс {} неизвестен", self.name),
        }
    }

    fn time(&self, at: DateTime<Utc>) -> String {
        self.local(at).format("%Y-%m-%d %H:%M").to_string()
    }

    /// Время из вызова.
    fn parse(&self, text: &str) -> Result<DateTime<Utc>, String> {
        let text = text.trim().replace('T', " ");
        let formats = ["%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S"];
        let parsed = formats
            .iter()
            .find_map(|format| NaiveDateTime::parse_from_str(&text, format).ok());
        let local = parsed.ok_or_else(|| format!("время `{text}`: нужно «ГГГГ-ММ-ДД ЧЧ:ММ»"))?;
        Ok((local - Duration::minutes(self.offset)).and_utc())
    }
}

/// Когда делается задача: «каждый час», «по будням в 09:00».
fn rhythm(every: Every, first: NaiveDateTime) -> String {
    let at = first.format("в %H:%M");
    match every {
        Every::Minutes(60) => "каждый час".to_string(),
        Every::Minutes(n) if n % 60 == 0 => format!("каждые {} ч", n / 60),
        Every::Minutes(n) => format!("каждые {n} мин"),
        Every::Days([true, true, true, true, true, true, true]) => format!("каждый день {at}"),
        Every::Days([true, true, true, true, true, false, false]) => format!("по будням {at}"),
        Every::Days(days) => {
            let names = SHORT_DAYS.iter().zip(days).filter(|(_, on)| *on);
            let names: Vec<&str> = names.map(|(name, _)| *name).collect();
            format!("по дням {} {at}", names.join(", "))
        }
        Every::Month => format!("каждый месяц, {} числа {at}", first.day()),
    }
}

fn reason(blocked: Blocked) -> &'static str {
    match blocked {
        Blocked::Archived => "чат в архиве",
        Blocked::ProjectFrozen => "проект заморожен",
        Blocked::ChatFrozen => "чат заморожен",
        Blocked::AskerGone => "тот, кто попросил, в этот чат не пишет",
        Blocked::AgentSilent => "поставивший её бот тому, кто попросил, здесь не отвечает",
    }
}

impl AgentRuntime {
    /// Вызов одного из `SCHEDULE_TOOLS`.
    pub(super) async fn schedule_call(
        &self,
        caller: Caller,
        tool: &str,
        args: &Value,
    ) -> Result<String, BoxError> {
        match tool {
            "schedule_task" => self.schedule(caller, args, Utc::now()).await,
            "cancel_scheduled_task" => self.cancel_scheduled(caller, args).await,
            _ => self.list_scheduled(caller).await,
        }
    }

    pub(super) async fn schedule(
        &self,
        caller: Caller,
        args: &Value,
        now: DateTime<Utc>,
    ) -> Result<String, BoxError> {
        let (chats, now) = (&self.chat_store, now.trunc_subsecs(0));
        let title = required(args, "title", "")?;
        let text = required(args, "text", "что сделать")?;
        let every: Option<Every> = match &args["every"] {
            Value::Number(minutes) => Some(minutes.to_string().parse()?),
            _ => str_arg(args, "every").map(str::parse).transpose()?,
        };
        let asked = chats.request_of(caller.trigger_id).await?;
        let asked = asked.filter(|request| !request.scheduled).ok_or(
            "задачу ставят по просьбе человека, а это запуск по расписанию: он повторится сам",
        )?;
        let (agent, asker) = (caller.user_id, asked.author_id);
        let blocked = run_blocked(chats, &self.platform, caller.chat_id, agent, asker);
        if let Some(blocked) = blocked.await? {
            return Err(format!("задача не запускалась бы: {}", reason(blocked)).into());
        }

        let clock = self.clock_of(asker).await?;
        let first_at = match (str_arg(args, "at"), every) {
            (Some(at), _) => clock.parse(at)?,
            (None, Some(Every::Minutes(n))) => now + Duration::minutes(n.into()),
            _ => return Err("нужен аргумент at (время первого запуска)".into()),
        };
        let next_at = match every {
            Some(every) => every.next_after(first_at, clock.offset, now),
            None => Some(first_at).filter(|at| *at > now),
        };
        let next_at = next_at.ok_or_else(|| {
            let (at, now) = (clock.time(first_at), clock.time(now));
            format!("{at} уже прошло: сейчас {now} ({})", clock.whose())
        })?;

        let next = format!("{} ({})", clock.time(next_at), clock.whose());
        let when = match every {
            Some(every) => {
                let rhythm = rhythm(every, clock.local(first_at));
                format!("{rhythm}, первый раз — {next}")
            }
            None => format!("один раз — {next}"),
        };
        let promise = match every {
            Some(_) => format!("Буду делать это {when}."),
            None => format!("Сделаю это {when}."),
        };
        let promise = format!("{promise}\n\n{text}\n\nОтчёт пришлю в сам чат.");
        let task = NewTask {
            title,
            text,
            asked_by_id: asker,
            first_at,
            every,
            utc_offset: clock.offset,
            next_at,
        };
        let scheduled = chats.schedule_task(caller.trigger_id, agent, &promise, task);
        let (task, first) = scheduled.await?.ok_or_else(|| {
            let depth = crate::chat::max_chat_level();
            format!("нить задачи не начата: достигнута глубина нитей ({depth})")
        })?;
        self.remember_trigger(first.id, caller.trigger_id).await;
        let events = &self.centrifuge;
        events
            .publish_lifecycle(chats, "thread_started", caller.chat_id)
            .await;
        events.publish_message(chats, &first).await;
        Ok(format!(
            "Задача #{} «{title}» поставлена: {when}. Скажи человеку, что и когда ты сделаешь; саму \
             работу сейчас не начинай — в срок тебя позовут.",
            task.id
        ))
    }

    /// Действующие задачи чата, где работает агент.
    async fn tasks_here(&self, caller: Caller) -> Result<Vec<ScheduledTask>, BoxError> {
        let chat = self.chat_store.get_chat(caller.chat_id).await?;
        let root = chat.ok_or("чата нет")?.root_id;
        Ok(self.chat_store.chat_tasks(root).await?)
    }

    async fn list_scheduled(&self, caller: Caller) -> Result<String, BoxError> {
        let mut lines = Vec::new();
        for task in self.tasks_here(caller).await? {
            let clock = Clock {
                offset: task.utc_offset,
                known: true,
                name: task.asked_by_name.clone(),
            };
            let rhythm = match task.every {
                Some(every) => rhythm(every, clock.local(task.first_at)),
                None => "один раз".to_string(),
            };
            let blocked = task_blocked(&self.chat_store, &self.platform, &task).await?;
            let next = match (blocked, task.next_at) {
                (Some(blocked), _) => format!("не запускается: {}", reason(blocked)),
                (None, Some(at)) => format!("следующий запуск {}", clock.time(at)),
                (None, None) if task.missed() => "запуск пропущен".to_string(),
                (None, None) => "сейчас выполняется".to_string(),
            };
            lines.push(format!(
                "#{} «{}» — {rhythm}, {next} ({}); поставил {}: {}",
                task.id,
                task.title,
                clock.whose(),
                task.agent_name,
                task.text
            ));
        }
        Ok(match lines.is_empty() {
            true => "Задач по расписанию в этом чате нет.".to_string(),
            false => lines.join("\n"),
        })
    }

    async fn cancel_scheduled(&self, caller: Caller, args: &Value) -> Result<String, BoxError> {
        let id = number(&args["task"]).ok_or("нужен аргумент task (номер задачи)")?;
        let tasks = self.tasks_here(caller).await?;
        let task = tasks.iter().find(|task| task.id == id);
        let task = task.ok_or_else(|| {
            format!("задачи #{id} по расписанию в этом чате нет (список — scheduled_tasks)")
        })?;
        self.chat_store.cancel_task(id).await?;
        self.schedule_changed(task).await;
        Ok(format!("Задача #{id} «{}» отменена.", task.title))
    }

    async fn schedule_changed(&self, task: &ScheduledTask) {
        self.centrifuge
            .publish_lifecycle(&self.chat_store, "schedule_changed", task.root_id)
            .await;
    }

    async fn clock_of(&self, user_id: i64) -> Result<Clock, sqlx::Error> {
        let offset = self.chat_store.utc_offset(user_id).await?;
        Ok(Clock {
            offset: offset.unwrap_or(0),
            known: offset.is_some(),
            name: self.user_name(user_id).await,
        })
    }

    /// Заметка агенту о времени: сейчас, по часам того, по чьей просьбе он работает.
    /// В прогоне по расписанию — ещё и что станет с его ответом.
    pub(super) async fn clock_note(&self, job: &Job) -> String {
        let asked = self.chat_store.request_of(job.trigger_id()).await;
        let asker = asked.ok().flatten().map(|request| request.author_id);
        let clock = match asker {
            Some(asker) => self.clock_of(asker).await.ok(),
            None => None,
        };
        let now = Utc::now();
        let mut note = match clock {
            Some(clock) => {
                let day = WEEKDAYS[clock.local(now).weekday().num_days_from_monday() as usize];
                format!("Сейчас {day}, {} ({}).", clock.time(now), clock.whose())
            }
            None => format!("Сейчас {} (UTC).", now.format("%Y-%m-%d %H:%M")),
        };
        if job.run.is_some() {
            note.push_str(
                " Ты выполняешь задачу по расписанию: она уже стоит, заново её не ставь. Твой ответ \
                 уйдёт отчётом в сам чат — пиши его так, как просит задание.",
            );
        }
        note
    }

    /// Следить за расписанием, пока работает процесс.
    pub(super) async fn keep_schedule(&self) {
        self.close_interrupted_runs().await;
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(TICK_SECS));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            self.run_due(Utc::now()).await;
        }
    }

    /// Прогоны прошлого процесса оборвались вместе с ним: сказать об этом в чатах,
    /// иначе их задачи считались бы занятыми.
    pub(super) async fn close_interrupted_runs(&self) {
        let running = match self.chat_store.running_tasks().await {
            Ok(running) => running,
            Err(e) => return tracing::warn!("runtime: прерванные прогоны не прочитаны: {e}"),
        };
        for task in running {
            let Some(run) = task.run_message_id else {
                continue;
            };
            if self.serves(&task).await {
                let report = "Прогон прерван: aga перезапустилась.";
                self.end_run(run, Some(report)).await;
                self.schedule_changed(&task).await;
            }
        }
    }

    /// Чат задачи — из тех, что обслуживает этот процесс.
    async fn serves(&self, task: &ScheduledTask) -> bool {
        self.chat_store.is_private(task.chat_id).await == self.serves_private()
    }

    /// Написать сообщения задач, которым к `now` пора; возвращает их id.
    pub(super) async fn run_due(&self, now: DateTime<Utc>) -> Vec<i64> {
        let due = match self.chat_store.due_tasks(now).await {
            Ok(due) => due,
            Err(e) => {
                tracing::warn!("runtime: расписание не прочитано: {e}");
                return Vec::new();
            }
        };
        let mut started = Vec::new();
        for task in due {
            if !self.serves(&task).await {
                continue;
            }
            match self.start_due(&task, now).await {
                Ok(message) => started.extend(message.map(|m| m.id)),
                Err(e) => tracing::warn!("runtime: задача {} не запущена: {e}", task.id),
            }
        }
        started
    }

    /// Запустить задачу или пропустить запуск; сообщение — если запущена.
    async fn start_due(
        &self,
        task: &ScheduledTask,
        now: DateTime<Utc>,
    ) -> Result<Option<Message>, sqlx::Error> {
        let Some(due_at) = task.next_at else {
            return Ok(None);
        };
        let chats = &self.chat_store;
        let run = Run {
            task_id: task.id,
            due_at,
            next_at: task.next_after(now),
        };
        let busy = task.run_message_id.is_some();
        let mut sent = None;
        if !busy && task_blocked(chats, &self.platform, task).await?.is_none() {
            let message = NewMessage {
                hidden: &self.platform.hidden_from_shortcuts(&task.text).await,
                run: Some(run),
                ..task.text.as_str().into()
            };
            let written = chats.send_message(task.chat_id, task.asked_by_id, message);
            sent = written.await?;
        }
        match &sent {
            Some(message) => self.centrifuge.publish_message(chats, message).await,
            None => chats.skip_run(run).await?,
        }
        self.schedule_changed(task).await;
        Ok(sent)
    }

    /// Прогон по сообщению расписания: отвечает только бот, который поставил
    /// задачу, кого бы ни упомянул её текст. Ответить он уже не может — прогона нет.
    pub(super) async fn scheduled_job(&self, msg: &Message) -> Option<Job> {
        let task = self.chat_store.task_of_run(msg.id).await.ok()??;
        let answering = self.answering_agent(task.agent_user_id, msg.chat_id, msg.author_id);
        let Some(agent) = answering.await else {
            self.end_run(msg.id, None).await;
            self.schedule_changed(&task).await;
            return None;
        };
        Some(Job {
            chat_id: msg.chat_id,
            author_id: task.agent_user_id,
            agent,
            asked: vec![msg.id],
            duty: false,
            run: Some(msg.id),
            consent: None,
        })
    }

    /// Прогон `run` кончился: отчёт, если он есть, — в сам чат, а задачу снова
    /// можно запускать.
    pub(super) async fn end_run(&self, run: i64, report: Option<&str>) {
        if let Some(text) = report {
            match self.report(run, text).await {
                Ok(Some(report)) => {
                    let events = &self.centrifuge;
                    events.publish_message(&self.chat_store, &report).await;
                }
                Ok(None) => tracing::warn!("runtime: чат не принял отчёт о прогоне {run}"),
                Err(e) => tracing::warn!("runtime: отчёт о прогоне {run} не записан: {e}"),
            }
        }
        if let Err(e) = self.chat_store.finish_run(run).await {
            tracing::warn!("runtime: прогон {run} не закрыт: {e}");
        }
    }

    async fn report(&self, run: i64, text: &str) -> Result<Option<Message>, sqlx::Error> {
        let Some(task) = self.chat_store.task_of_run(run).await? else {
            return Ok(None);
        };
        self.chat_store.post_report(&task, run, text).await
    }
}
