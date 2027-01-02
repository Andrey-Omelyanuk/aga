//! Задачи по расписанию: как их ставят, когда они запускаются и что приходит в чат.

use chrono::{DateTime, Duration, NaiveDateTime, Utc};

use super::external::{give_original, head};
use super::plans::{system_prompt, watched_llm};
use super::settings_chat::{calls, private};
use super::*;
use crate::access::{task_blocked, Blocked};
use crate::chat::{ScheduledTask, DEFAULT_MAX_AGENT_CHAIN, TASK_THREAD_SHOWN};

fn at(time: &str) -> DateTime<Utc> {
    let time = NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M");
    time.unwrap().and_utc()
}

/// Когда ставят задачи в этих тестах: вторник, 10:00 UTC.
fn now() -> DateTime<Utc> {
    at("2026-12-29 10:00")
}

fn hourly() -> Value {
    json!({"title": "Сайт", "text": "Проверь сайт", "every": "60"})
}

fn once(time: &str) -> Value {
    json!({"title": "Отчёт", "text": "Собери отчёт", "at": time})
}

impl Stand {
    /// Агент пользователя `agent` ставит задачу в ответ на сообщение.
    async fn schedule_as(
        &self,
        agent: i64,
        asked: &Message,
        args: Value,
    ) -> Result<String, String> {
        let caller = Caller {
            user_id: agent,
            chat_id: asked.chat_id,
            trigger_id: asked.id,
        };
        let scheduled = self.runtime.schedule(caller, &args, now()).await;
        scheduled.map_err(|e| e.to_string())
    }

    /// Задача, которую агент alice поставил по просьбе bob.
    async fn scheduled(&self, args: Value) -> ScheduledTask {
        let asked = self.say(self.bob, "@alice поставь задачу").await;
        self.schedule_as(self.alice, &asked, args).await.unwrap();
        self.tasks().await.pop().unwrap()
    }

    async fn tasks(&self) -> Vec<ScheduledTask> {
        self.chat.chat_tasks(self.chat_id).await.unwrap()
    }

    async fn next_run(&self) -> Option<DateTime<Utc>> {
        self.tasks().await[0].next_at
    }

    /// Сообщения, пришедшие по расписанию, когда наступило `time`.
    async fn due(&self, time: &str) -> Vec<Message> {
        let mut messages = Vec::new();
        for id in self.runtime.run_due(at(time)).await {
            messages.push(self.chat.get_message(id).await.unwrap().unwrap());
        }
        messages
    }

    /// Запуск в `time` и прогон до конца; возвращает сообщение по расписанию.
    async fn run_at(&self, time: &str) -> Message {
        let run = self.due(time).await.pop().unwrap();
        self.handle(run.id).await;
        run
    }

    async fn thread(&self, task: &ScheduledTask) -> Vec<Message> {
        self.chat.list_messages(task.chat_id).await.unwrap()
    }

    async fn blocked(&self) -> Option<Blocked> {
        let task = &self.tasks().await[0];
        task_blocked(&self.chat, &self.platform, task)
            .await
            .unwrap()
    }

    /// Команда проекта, где alice и bob.
    async fn only_team(&self) -> i64 {
        let project = self.platform.get_project(self.project).await.unwrap();
        project.unwrap().team_ids[0]
    }

    async fn leave_team(&self, user: i64) {
        let team = self.only_team().await;
        let removed = self.platform.remove_team_member(team, user, "x", by(1));
        removed.await.unwrap();
    }

    async fn join_team(&self, user: i64) {
        let team = self.only_team().await;
        let added = self.platform.add_team_member(team, user, "x", by(1)).await;
        added.unwrap();
    }

    async fn freeze(&self, frozen: bool) {
        let set = self.platform.set_project_frozen(self.project, frozen);
        set.await.unwrap();
    }

    async fn unread(&self, user: i64) -> i64 {
        let unread = self.chat.unread_counts(user).await.unwrap();
        unread.get(&self.chat_id).copied().unwrap_or(0)
    }
}

// === Постановка ===

#[tokio::test]
async fn on_request_bot_schedules_repeating_task() {
    let s = fixture_seq(vec![calls("schedule_task", hourly()), "Поставил"]).await;
    let asked = s.say(s.bob, "@alice каждый час проверяй сайт").await;
    assert!(s.handle(asked.id).await);
    let task = s.tasks().await.pop().unwrap();
    assert_eq!(
        (task.title.as_str(), task.text.as_str()),
        ("Сайт", "Проверь сайт")
    );
    // Первый запуск — через час, дальше — каждый час.
    let first = task.next_at.unwrap();
    let wait = first - Utc::now();
    assert!(
        wait > Duration::minutes(59) && wait <= Duration::minutes(60),
        "{wait}"
    );
    s.runtime.run_due(first).await;
    assert_eq!(s.next_run().await, Some(first + Duration::hours(1)));
    assert_eq!(s.last().await.body, "Поставил");
}

#[tokio::test]
async fn on_request_bot_schedules_one_time_task() {
    let s = fixture("Готово").await;
    let task = s.scheduled(once("2026-12-30 09:00")).await;
    assert_eq!(task.next_at, Some(at("2026-12-30 09:00")));
    s.run_at("2026-12-30 09:00").await;
    assert!(s.due("2027-12-30 09:00").await.is_empty());
}

#[tokio::test]
async fn having_scheduled_task_bot_says_what_and_when_it_will_do() {
    let s = fixture("Готово").await;
    s.chat.set_utc_offset(s.bob, 180).await.unwrap();
    for (args, when) in [
        (
            json!({"title": "Т", "text": "Проверь сайт", "every": "day", "at": "2026-12-30 09:00"}),
            "Буду делать это каждый день в 09:00, первый раз — 2026-12-30 09:00 (UTC+3, часы bob).",
        ),
        (
            json!({"title": "Т", "text": "Проверь сайт", "every": 60}),
            "Буду делать это каждый час, первый раз — 2026-12-29 14:00 (UTC+3, часы bob).",
        ),
        (
            json!({"title": "Т", "text": "Проверь сайт", "at": "2026-12-29 15:30"}),
            "Сделаю это один раз — 2026-12-29 15:30 (UTC+3, часы bob).",
        ),
    ] {
        let asked = s.say(s.bob, "@alice поставь").await;
        let done = s.schedule_as(s.alice, &asked, args).await.unwrap();
        let (threads, chat) = (s.chat.list_threads(s.chat_id).await.unwrap(), &s.chat);
        let thread = threads.last().unwrap().id;
        let first = chat.list_messages(thread).await.unwrap().remove(0);
        assert_eq!((first.author_id, first.origin.as_str()), (s.alice, "agent"));
        assert!(first.body.starts_with(when), "{}", first.body);
        assert!(first.body.contains("Проверь сайт"), "{}", first.body);
        // И модель узнаёт, что сказать в ответе.
        assert!(done.contains("Скажи человеку"), "{done}");
    }
}

#[tokio::test]
async fn thread_of_task_starts_from_message_with_request() {
    let s = fixture("Готово").await;
    let asked = s.say(s.bob, "@alice каждый час проверяй сайт").await;
    s.schedule_as(s.alice, &asked, hourly()).await.unwrap();
    let task = s.tasks().await.pop().unwrap();
    let thread = s.chat.get_chat(task.chat_id).await.unwrap().unwrap();
    assert_eq!(thread.parent_id, Some(s.chat_id));
    assert_eq!(thread.start_message_id, Some(asked.id));
    assert_eq!(s.thread(&task).await[0].title.as_deref(), Some("Сайт"));
}

#[tokio::test]
async fn task_is_repeated_every_few_minutes_daily_on_weekdays_or_monthly() {
    let s = fixture("Готово").await;
    for (every, start, runs) in [
        (
            "15",
            "2026-12-29 10:15",
            ["2026-12-29 10:30", "2026-12-29 10:45"],
        ),
        (
            "day",
            "2026-12-30 09:00",
            ["2026-12-31 09:00", "2027-01-01 09:00"],
        ),
        // Среда и пятница.
        (
            "wed,fri",
            "2026-12-30 09:00",
            ["2027-01-01 09:00", "2027-01-06 09:00"],
        ),
        (
            "month",
            "2027-01-15 09:00",
            ["2027-02-15 09:00", "2027-03-15 09:00"],
        ),
    ] {
        let args = json!({"title": "Т", "text": "Т", "every": every, "at": start});
        let task = s.scheduled(args).await;
        assert_eq!(task.next_at, Some(at(start)), "{every}");
        let next = [start, runs[0]].map(|run| task.next_after(at(run)).unwrap());
        assert_eq!(next, runs.map(at), "{every}");
        s.chat.cancel_task(task.id).await.unwrap();
    }
    for every in ["0", "часто", "mon;tue", "-5"] {
        let asked = s.say(s.bob, "@alice поставь").await;
        let args = json!({"title": "Т", "text": "Т", "every": every, "at": "2026-12-30 09:00"});
        assert!(
            s.schedule_as(s.alice, &asked, args).await.is_err(),
            "{every}"
        );
    }
}

#[tokio::test]
async fn task_of_31st_runs_on_last_day_of_short_month() {
    let s = fixture("Готово").await;
    let args = json!({"title": "Т", "text": "Т", "every": "month", "at": "2026-12-31 09:00"});
    let task = s.scheduled(args).await;
    let mut run = task.next_at.unwrap();
    let mut days = Vec::new();
    for _ in 0..4 {
        run = task.next_after(run).unwrap();
        days.push(run.format("%m-%d").to_string());
    }
    assert_eq!(days, ["01-31", "02-28", "03-31", "04-30"]);
}

#[tokio::test]
async fn bot_does_not_schedule_task_for_past_time() {
    let s = fixture("Готово").await;
    let asked = s.say(s.bob, "@alice в 9 собери отчёт").await;
    let refused = s
        .schedule_as(s.alice, &asked, once("2026-12-29 09:00"))
        .await;
    let refused = refused.unwrap_err();
    assert!(
        refused.contains("уже прошло: сейчас 2026-12-29 10:00"),
        "{refused}"
    );
    // Повторяющаяся начнётся с ближайшего раза.
    let args = json!({"title": "Т", "text": "Т", "every": "day", "at": "2026-12-29 09:00"});
    assert_eq!(
        s.scheduled(args).await.next_at,
        Some(at("2026-12-30 09:00"))
    );
}

#[tokio::test]
async fn bot_refuses_task_that_could_not_run_and_says_why() {
    let s = fixture("Готово").await;
    // Бот из другой команды попросившему не отвечает.
    let stranger = s.other_team_bot("stranger").await;
    s.chat.ensure_member(s.chat_id, stranger).await.unwrap();
    let asked = s.say(s.bob, "@duty каждый час проверяй").await;
    let refused = s.schedule_as(stranger, &asked, hourly()).await.unwrap_err();
    assert!(refused.contains("не отвечает"), "{refused}");
    assert!(s.tasks().await.is_empty());
    assert!(s.chat.list_threads(s.chat_id).await.unwrap().is_empty());
}

#[tokio::test]
async fn neither_run_nor_its_report_schedules_new_tasks() {
    let s = fixture("Всё хорошо").await;
    s.scheduled(hourly()).await;
    let run = s.run_at("2026-12-29 11:00").await;
    let report = s.last().await;
    for message in [run, report] {
        let refused = s
            .schedule_as(s.alice, &message, hourly())
            .await
            .unwrap_err();
        assert!(refused.contains("запуск по расписанию"), "{refused}");
    }
    assert_eq!(s.tasks().await.len(), 1);
}

// === Время ===

#[tokio::test]
async fn agent_knows_current_date_and_time() {
    let s = fixture("Готово").await;
    let bodies = watched_llm(&s).await;
    s.chat.set_utc_offset(s.bob, 180).await.unwrap();
    let before = Utc::now() + Duration::hours(3);
    let asked = s.say(s.bob, "@alice который час?").await;
    assert!(s.handle(asked.id).await);
    let after = Utc::now() + Duration::hours(3);
    let prompt = system_prompt(&bodies);
    let shown = |time: DateTime<Utc>| time.format("%Y-%m-%d %H:%M (UTC+3, часы bob)").to_string();
    assert!(
        prompt.contains(&shown(before)) || prompt.contains(&shown(after)),
        "{prompt}"
    );
}

#[tokio::test]
async fn nine_oclock_in_request_is_nine_of_person_who_asked() {
    let s = fixture("Готово").await;
    for (offset, utc) in [(180, "2026-12-30 06:00"), (-300, "2026-12-30 14:00")] {
        s.chat.set_utc_offset(s.bob, offset).await.unwrap();
        let task = s.scheduled(once("2026-12-30 09:00")).await;
        assert_eq!(task.next_at, Some(at(utc)));
        s.chat.cancel_task(task.id).await.unwrap();
    }
}

#[tokio::test]
async fn weekdays_in_request_are_weekdays_of_person_who_asked() {
    let s = fixture("Готово").await;
    // У bob в 9 утра по UTC ещё вчерашний вечер: понедельник начинается в воскресенье.
    s.chat.set_utc_offset(s.bob, 600).await.unwrap();
    let workdays = "mon,tue,wed,thu,fri";
    let args = json!({"title": "Т", "text": "Т", "every": workdays, "at": "2027-01-01 09:00"});
    let task = s.scheduled(args).await;
    // Пятница, 1 января, 9:00 (UTC+10).
    assert_eq!(task.next_at, Some(at("2026-12-31 23:00")));
    // Следующий запуск — понедельник, 4 января.
    let next = task.next_after(at("2026-12-31 23:00"));
    assert_eq!(next, Some(at("2027-01-03 23:00")));
}

#[tokio::test]
async fn without_known_time_zone_time_is_utc_and_bot_says_so() {
    let s = fixture("Готово").await;
    let task = s.scheduled(once("2026-12-30 09:00")).await;
    assert_eq!(task.next_at, Some(at("2026-12-30 09:00")));
    let said = &s.thread(&task).await[0].body;
    assert!(said.contains("UTC: часовой пояс bob неизвестен"), "{said}");
}

// === Запуск ===

#[tokio::test]
async fn at_scheduled_time_message_with_task_text_appears_in_thread() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    assert!(s.due("2026-12-29 10:59").await.is_empty());
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    assert_eq!(
        (run.chat_id, run.body.as_str()),
        (task.chat_id, "Проверь сайт")
    );
    // Второй раз за тот же срок сообщения нет.
    assert!(s.due("2026-12-29 11:00").await.is_empty());
}

#[tokio::test]
async fn scheduled_message_is_from_person_who_asked() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    assert_eq!((run.author_id, run.origin.as_str()), (s.bob, "user"));
}

#[tokio::test]
async fn scheduled_message_is_from_person_even_if_another_bot_passed_request() {
    let s = fixture("@backend каждый час проверяй сайт").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    s.duty_bot("duty").await;
    let asked = s.say(s.bob, "Каждый час проверяйте сайт").await;
    assert!(s.handle(asked.id).await);
    let passed = s.last().await;
    s.schedule_as(backend, &passed, hourly()).await.unwrap();
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    assert_eq!(run.author_id, s.bob);
}

#[tokio::test]
async fn scheduled_message_is_marked() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    s.run_at("2026-12-29 11:00").await;
    let marks: Vec<bool> = s.thread(&task).await.iter().map(|m| m.scheduled).collect();
    // Обещание бота, запуск, ответ.
    assert_eq!(marks, [false, true, false]);
}

#[tokio::test]
async fn bot_that_scheduled_task_answers_scheduled_message() {
    let s = fixture("Сайт работает").await;
    let task = s.scheduled(hourly()).await;
    let run = s.run_at("2026-12-29 11:00").await;
    let reply = s.thread(&task).await.pop().unwrap();
    assert!(reply.id > run.id);
    assert_eq!(
        (reply.author_id, reply.body.as_str()),
        (s.alice, "Сайт работает")
    );
}

#[tokio::test]
async fn names_in_task_text_call_nobody_at_run() {
    let s = fixture("Готово").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    let args = json!({"title": "Т", "text": "Проверь и позови @backend", "every": "60"});
    let task = s.scheduled(args).await;
    // Обещание бота с тем же текстом — тоже не просьба.
    let promise = s.thread(&task).await.remove(0);
    assert!(s.called_by(promise.id).await.is_empty());
    // И вышедшего из чата запуск не возвращает.
    let removed = s.chat.remove_member(s.chat_id, backend).await;
    removed.unwrap();
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    assert_eq!(s.called_by(run.id).await, [s.alice]);
    assert!(!s.chat.is_member(s.chat_id, backend).await.unwrap());
}

#[tokio::test]
async fn team_in_task_text_calls_nobody_at_run() {
    let s = fixture("Готово").await;
    s.scheduled(json!({"title": "Т", "text": "@team, созвон", "every": "60"}))
        .await;
    // carol в команде, но в чат её не звали.
    let carol = human(&s.chat, "carol").await;
    s.join_team(carol).await;
    s.due("2026-12-29 11:00").await;
    assert!(!s.chat.is_member(s.chat_id, carol).await.unwrap());
}

#[tokio::test]
async fn bot_of_task_answers_scheduled_message_with_team_or_here_in_text() {
    let s = fixture("Готово").await;
    s.scheduled(json!({"title": "Т", "text": "Напомни @team и @here о созвоне", "every": "60"}))
        .await;
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    assert_eq!(s.called_by(run.id).await, [s.alice]);
}

#[tokio::test]
async fn scheduled_message_brings_text_of_shortcut_from_task() {
    let s = fixture("Готово").await;
    let kind = CapabilityKind::Shortcut;
    let saved = s
        .platform
        .create_capability(kind, "review", "Проверь дифф", ALICE);
    saved.await.unwrap();
    let args = json!({"title": "Т", "text": "Выполни /review", "every": "60"});
    s.scheduled(args).await;
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    assert_eq!(run.hidden, "Проверь дифф");
}

#[tokio::test]
async fn run_is_skipped_while_bot_is_busy_with_previous_one() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    let first = s.due("2026-12-29 11:00").await.pop().unwrap();
    // Прогон ещё идёт.
    assert!(s.due("2026-12-29 12:00").await.is_empty());
    assert_eq!(s.next_run().await, Some(at("2026-12-29 13:00")));
    s.handle(first.id).await;
    assert_eq!(s.due("2026-12-29 13:00").await.len(), 1);
}

#[tokio::test]
async fn number_of_messages_in_task_thread_is_not_limited() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    for _ in 0..crate::chat::max_thread_messages() {
        agent_says(&s.chat, task.chat_id, s.alice, "шаг").await;
    }
    s.run_at("2026-12-29 11:00").await;
    assert_eq!(s.thread(&task).await.pop().unwrap().body, "Готово");
}

#[tokio::test]
async fn task_thread_shows_its_beginning_and_last_messages() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    for _ in 0..TASK_THREAD_SHOWN {
        agent_says(&s.chat, task.chat_id, s.alice, "шаг").await;
    }
    let last = agent_says(&s.chat, task.chat_id, s.alice, "последнее").await;
    let shown = s.thread(&task).await;
    assert_eq!(shown.len() as i64, TASK_THREAD_SHOWN + 1);
    assert_eq!(shown[0].title.as_deref(), Some("Сайт"));
    assert_eq!(shown.last().unwrap().id, last.id);
}

// === Отчёт ===

#[tokio::test]
async fn when_run_ends_its_report_comes_to_chat() {
    let s = fixture("Сайт упал в 10:58").await;
    let task = s.scheduled(hourly()).await;
    s.run_at("2026-12-29 11:00").await;
    let report = s.last().await;
    assert_eq!(
        (report.author_id, report.body.as_str()),
        (s.alice, "Сайт упал в 10:58")
    );
    // Ссылка на нить, где видно, что бот делал.
    assert_eq!(report.thread_of_id, Some(task.start_message_id));
    assert_eq!(report.report_thread_id, Some(task.chat_id));
}

#[tokio::test]
async fn task_asked_for_in_thread_reports_to_chat_itself() {
    let s = fixture("Всё хорошо").await;
    let start = s.say(s.bob, "обсудим").await;
    let (thread, _) = start_thread(&s.chat, start.id, s.bob, "Сайт", "как он?").await;
    let asked = say(&s.chat, thread.id, s.bob, "@alice проверяй каждый час").await;
    s.chat.ensure_member(s.chat_id, s.alice).await.unwrap();
    s.schedule_as(s.alice, &asked, hourly()).await.unwrap();
    s.run_at("2026-12-29 11:00").await;
    assert_eq!(s.last().await.body, "Всё хорошо");
}

#[tokio::test]
async fn report_comes_even_when_run_found_nothing() {
    let s = fixture("всё хорошо").await;
    s.scheduled(hourly()).await;
    for time in ["2026-12-29 11:00", "2026-12-29 12:00"] {
        let before = s.messages().await.len();
        s.run_at(time).await;
        let messages = s.messages().await;
        assert_eq!(messages.len(), before + 1);
        assert_eq!(messages.last().unwrap().body, "всё хорошо");
    }
}

#[test]
fn shared_instructions_tell_to_write_report_as_task_asks() {
    for prompt in [
        include_str!("../../../prompts/all-agents.md"),
        include_str!("../../../prompts/settings.md"),
    ] {
        assert!(prompt.contains("`schedule_task`"));
        assert!(prompt.contains("пиши его так, как просит задание"));
    }
}

#[tokio::test]
async fn run_tells_bot_that_its_answer_is_report() {
    let s = fixture("Готово").await;
    let bodies = watched_llm(&s).await;
    s.scheduled(hourly()).await;
    s.run_at("2026-12-29 11:00").await;
    let prompt = system_prompt(&bodies);
    assert!(
        prompt.contains("Ты выполняешь задачу по расписанию"),
        "{prompt}"
    );
    // Человек, написавший в той же нити, отчёта не ждёт.
    let task = &s.tasks().await[0];
    let reports = s.messages().await.len();
    let asked = say(&s.chat, task.chat_id, s.bob, "а почему?").await;
    assert!(s.handle(asked.id).await);
    assert!(!system_prompt(&bodies).contains("Ты выполняешь задачу"));
    assert_eq!(s.messages().await.len(), reports);
}

#[tokio::test]
async fn files_bot_sent_during_run_come_with_report() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    // Бот дважды прислал файл командой со станции.
    for size in [1, 2] {
        let upload = s
            .chat
            .upload(s.chat_id, s.alice, "отчёт.md", size, "text/plain");
        let message = NewMessage {
            by_agent: true,
            uploads: &[upload.await.unwrap().id],
            ..NewMessage::from("📎 отчёт.md")
        };
        let sent = s.chat.send_message(task.chat_id, s.alice, message).await;
        sent.unwrap().unwrap();
    }
    s.handle(run.id).await;
    let files = s.last().await.files;
    let files: Vec<_> = files.iter().map(|f| (f.name.as_str(), f.size)).collect();
    assert_eq!(files, [("отчёт.md", 1), ("отчёт-2.md", 2)]);
    // У следующего отчёта — только свои.
    s.run_at("2026-12-29 12:00").await;
    assert!(s.last().await.files.is_empty());
}

#[tokio::test]
async fn when_run_fails_reason_comes_to_chat() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    use_llm(&s.platform, "broken", "http://127.0.0.1:1/v1".into()).await;
    s.run_at("2026-12-29 11:00").await;
    let report = s.last().await;
    assert!(report.body.starts_with("Ошибка:"), "{}", report.body);
    // Задача не встала.
    assert_eq!(s.due("2026-12-29 12:00").await.len(), 1);
}

#[tokio::test]
async fn run_interrupted_by_restart_ends_with_report_about_it() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    s.due("2026-12-29 11:00").await;
    s.runtime.close_interrupted_runs().await;
    assert_eq!(s.last().await.body, "Прогон прерван: aga перезапустилась.");
    assert_eq!(s.due("2026-12-29 12:00").await.len(), 1);
}

#[tokio::test]
async fn bot_mentioned_in_report_starts_work_once() {
    let s = fixture("Сайт упал, @backend почини").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    let task = s.scheduled(hourly()).await;
    s.run_at("2026-12-29 11:00").await;
    let in_thread = s.thread(&task).await.pop().unwrap();
    let report = s.last().await;
    assert_eq!(in_thread.body, report.body);
    assert!(s.called_by(in_thread.id).await.is_empty());
    assert_eq!(s.called_by(report.id).await, [backend]);
}

#[tokio::test]
async fn bot_mentioned_in_report_answers_however_many_reports_came_in_row() {
    let s = fixture("Сайт упал, @backend почини").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    s.scheduled(hourly()).await;
    let start = at("2026-12-29 11:00");
    for hour in 0..=DEFAULT_MAX_AGENT_CHAIN {
        let time = start + Duration::hours(hour);
        s.run_at(&time.format("%Y-%m-%d %H:%M").to_string()).await;
    }
    assert_eq!(s.called_by(s.last().await.id).await, [backend]);
}

#[tokio::test]
async fn question_of_run_waits_in_thread_and_report_comes_after_answer() {
    let s = fixture_seq(vec![ASK_PORT, ASK_PORT_SHORT, "Порт 8080 открыт"]).await;
    let task = s.scheduled(hourly()).await;
    let before = s.messages().await.len();
    s.run_at("2026-12-29 11:00").await;
    for answer in ["8080", "да, 8080"] {
        let question = s.thread(&task).await.pop().unwrap();
        assert!(question.body.contains("Порт") || question.body.contains("порт"));
        assert_eq!(s.messages().await.len(), before);
        let answer = answer_to(question.id, answer);
        let answer = s.chat.send_message(task.chat_id, s.bob, answer).await;
        assert!(s.handle(answer.unwrap().unwrap().id).await);
    }
    assert_eq!(s.last().await.body, "Порт 8080 открыт");
    assert_eq!(s.messages().await.len(), before + 1);
}

#[tokio::test]
async fn messages_of_run_do_not_make_chat_unread_but_report_does() {
    let step = calls("scheduled_tasks", json!({}));
    let s = fixture_seq(vec![step, "Готово"]).await;
    s.scheduled(hourly()).await;
    let ivan = human(&s.chat, "ivan").await;
    s.chat.ensure_member(s.chat_id, ivan).await.unwrap();
    let seen = s.chat.max_message_id().await.unwrap();
    for user in [s.bob, ivan] {
        s.chat.mark_read(s.chat_id, user, seen).await.unwrap();
    }
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    assert_eq!(s.unread(ivan).await, 0);
    s.handle(run.id).await;
    for user in [s.bob, ivan] {
        assert_eq!(s.unread(user).await, 1);
    }
    // Разговор с людьми в той же нити непрочитан, как обычно.
    let task = &s.tasks().await[0];
    say(&s.chat, task.chat_id, s.bob, "спасибо").await;
    assert_eq!(s.unread(ivan).await, 2);
}

// === Отмена ===

#[tokio::test]
async fn at_request_bot_cancels_task() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    let cancel = calls("cancel_scheduled_task", json!({"task": task.id}));
    let (url, _) = mock_llm(vec![calls("scheduled_tasks", json!({})), cancel, "Отменил"]).await;
    use_llm(&s.platform, "cancel", url).await;
    let asked = s.say(s.bob, "@alice больше не проверяй").await;
    assert!(s.handle(asked.id).await);
    assert!(s.tasks().await.is_empty());
    // Номер агент узнаёт из списка.
    let listed = s.messages().await.into_iter().find(|m| m.kind == KIND_STEP);
    let listed = listed.unwrap().hidden;
    assert!(
        listed.contains(&format!("#{} «Сайт» — каждый час", task.id)),
        "{listed}"
    );
}

#[tokio::test]
async fn bot_does_not_cancel_task_of_another_chat() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    let other = s.chat.open_session(s.project, None, s.bob).await.unwrap();
    let args = json!({"task": task.id});
    let caller = caller(s.alice, other.id);
    let refused = s
        .runtime
        .schedule_call(caller, "cancel_scheduled_task", &args);
    let refused = refused.await.unwrap_err().to_string();
    assert!(refused.contains("в этом чате нет"), "{refused}");
    assert_eq!(s.tasks().await.len(), 1);
}

#[tokio::test]
async fn cancelled_task_does_not_run_again() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    s.run_at("2026-12-29 11:00").await;
    assert!(s.chat.cancel_task(task.id).await.unwrap());
    assert!(s.due("2026-12-29 12:00").await.is_empty());
}

#[tokio::test]
async fn cancelling_does_not_stop_run_that_has_started() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    s.chat.cancel_task(task.id).await.unwrap();
    assert!(s.handle(run.id).await);
    assert_eq!(s.last().await.body, "Готово");
}

#[tokio::test]
async fn finished_one_time_task_leaves_list() {
    let s = fixture("Готово").await;
    s.scheduled(once("2026-12-30 09:00")).await;
    let run = s.due("2026-12-30 09:00").await.pop().unwrap();
    // Пока бот работает, задача видна.
    assert_eq!(s.tasks().await.len(), 1);
    s.handle(run.id).await;
    assert!(s.tasks().await.is_empty());
}

// === Когда задачи не запускаются ===

#[tokio::test]
async fn in_archived_chat_tasks_do_not_run_and_after_restore_go_on() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    s.chat.archive_chat(s.chat_id, s.alice).await.unwrap();
    assert!(s.due("2026-12-29 11:00").await.is_empty());
    assert_eq!(s.blocked().await, Some(Blocked::Archived));
    s.chat.restore_chat(s.chat_id, s.alice).await.unwrap();
    assert_eq!(s.blocked().await, None);
    assert_eq!(s.due("2026-12-29 12:00").await.len(), 1);
}

#[tokio::test]
async fn tasks_of_deleted_chat_are_gone_with_it() {
    let s = fixture("Готово").await;
    let task = s.scheduled(hourly()).await;
    s.run_at("2026-12-29 11:00").await;
    s.chat.archive_chat(s.chat_id, s.alice).await.unwrap();
    s.chat.delete_chat(s.chat_id, s.alice).await.unwrap();
    assert!(s.chat.scheduled_task(task.id).await.unwrap().is_none());
    assert!(s.due("2026-12-29 12:00").await.is_empty());
}

#[tokio::test]
async fn in_frozen_project_tasks_do_not_run_and_after_unfreeze_go_on() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    s.freeze(true).await;
    assert!(s.due("2026-12-29 11:00").await.is_empty());
    assert_eq!(s.blocked().await, Some(Blocked::ProjectFrozen));
    s.freeze(false).await;
    assert_eq!(s.due("2026-12-29 12:00").await.len(), 1);
}

#[tokio::test]
async fn in_frozen_chat_tasks_do_not_run_and_after_unfreeze_go_on() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    // Автора чата убрали из команд проекта.
    s.leave_team(s.alice).await;
    assert!(s.due("2026-12-29 11:00").await.is_empty());
    assert_eq!(s.blocked().await, Some(Blocked::ChatFrozen));
    s.join_team(s.alice).await;
    assert_eq!(s.due("2026-12-29 12:00").await.len(), 1);
}

#[tokio::test]
async fn task_does_not_run_if_person_who_asked_cannot_write_to_chat() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    s.chat.remove_member(s.chat_id, s.bob).await.unwrap();
    assert!(s.due("2026-12-29 11:00").await.is_empty());
    assert_eq!(s.blocked().await, Some(Blocked::AskerGone));
    s.chat.ensure_member(s.chat_id, s.bob).await.unwrap();
    s.leave_team(s.bob).await;
    assert!(s.due("2026-12-29 12:00").await.is_empty());
    assert_eq!(s.blocked().await, Some(Blocked::AskerGone));
}

#[tokio::test]
async fn task_does_not_run_if_its_bot_no_longer_answers_person_who_asked() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    let agent = s.agent().await;
    s.platform.set_agent_enabled(agent, false).await.unwrap();
    assert!(s.due("2026-12-29 11:00").await.is_empty());
    assert_eq!(s.blocked().await, Some(Blocked::AgentSilent));
    s.platform.set_agent_enabled(agent, true).await.unwrap();
    assert_eq!(s.due("2026-12-29 12:00").await.len(), 1);
}

#[tokio::test]
async fn run_whose_bot_was_switched_off_meanwhile_does_not_hold_task() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    let run = s.due("2026-12-29 11:00").await.pop().unwrap();
    let agent = s.agent().await;
    s.platform.set_agent_enabled(agent, false).await.unwrap();
    assert!(!s.handle(run.id).await);
    s.platform.set_agent_enabled(agent, true).await.unwrap();
    assert_eq!(s.due("2026-12-29 12:00").await.len(), 1);
}

#[tokio::test]
async fn run_missed_while_aga_was_down_happens_once() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    // Пять часов рантайм не работал.
    s.run_at("2026-12-29 16:20").await;
    assert!(s.due("2026-12-29 16:21").await.is_empty());
    assert_eq!(s.next_run().await, Some(at("2026-12-29 17:00")));
}

#[tokio::test]
async fn runs_missed_in_archive_and_freeze_are_not_caught_up() {
    let s = fixture("Готово").await;
    s.scheduled(hourly()).await;
    s.chat.archive_chat(s.chat_id, s.alice).await.unwrap();
    assert!(s.due("2026-12-29 11:00").await.is_empty());
    s.chat.restore_chat(s.chat_id, s.alice).await.unwrap();
    assert!(s.due("2026-12-29 11:30").await.is_empty());
    s.freeze(true).await;
    assert!(s.due("2026-12-29 12:00").await.is_empty());
    s.freeze(false).await;
    assert!(s.due("2026-12-29 12:30").await.is_empty());
    assert_eq!(s.next_run().await, Some(at("2026-12-29 13:00")));
}

#[tokio::test]
async fn one_time_task_missed_while_blocked_stays_in_list_as_missed() {
    let s = fixture("Готово").await;
    s.scheduled(once("2026-12-30 09:00")).await;
    s.freeze(true).await;
    assert!(s.due("2026-12-30 09:00").await.is_empty());
    s.freeze(false).await;
    assert!(s.due("2026-12-30 09:05").await.is_empty());
    let task = s.tasks().await.pop().unwrap();
    assert!(task.missed());
}

// === Бот-админ ===

#[tokio::test]
async fn admin_bot_schedules_tasks_in_settings_project_chats() {
    let p = private(vec![
        calls("schedule_task", hourly()),
        "Поставил",
        "Всё хорошо",
    ])
    .await;
    assert!(p.ask("каждый час проверяй станции").await);
    let task = p.stand.chat.chat_tasks(p.chat_id).await.unwrap().remove(0);
    assert_eq!(task.agent_user_id, p.bot);
    let first = task.next_at.unwrap();
    let run = p.stand.runtime.run_due(first).await.pop().unwrap();
    assert!(p.stand.handle(run).await);
    let report = p.stand.chat.list_messages(p.chat_id).await.unwrap().pop();
    assert_eq!(report.unwrap().body, "Всё хорошо");
}

#[tokio::test]
async fn scheduled_message_is_not_answer_to_admin_bot_question() {
    let p = private(vec![calls("schedule_task", hourly()), "Поставил", ASK_PORT]).await;
    p.ask("каждый час проверяй станции").await;
    let task = p.stand.chat.chat_tasks(p.chat_id).await.unwrap().remove(0);
    let first = task.next_at.unwrap();
    let run = p.stand.runtime.run_due(first).await.pop().unwrap();
    p.stand.handle(run).await;
    let question = p
        .stand
        .chat
        .list_messages(task.chat_id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(question.body, "Какой порт открыть?");
    // Следующий запуск — сразу после вопроса.
    let next = first + Duration::hours(1);
    let run = p.stand.runtime.run_due(next).await.pop().unwrap();
    p.stand.handle(run).await;
    let trace = &p.stand.runtime.trace_store;
    let pending = trace.pending_for_question_message(question.id).await;
    assert!(pending.unwrap().is_some());
}

/// Чат, где бот-админ `ops` по просьбе bob поставил задачу «каждый день отправляй
/// main»; пути git проекта в ядре и его внешнего репозитория.
async fn daily_push() -> (Stand, std::path::PathBuf, std::path::PathBuf) {
    let tomorrow = (Utc::now() + Duration::days(1)).format("%Y-%m-%d 20:00");
    let task = json!({
        "title": "Отправка main",
        "text": "Отправь main во внешний репозиторий",
        "every": "day",
        "at": tomorrow.to_string(),
    });
    let s = fixture_seq(vec![
        calls("schedule_task", task),
        "Буду отправлять каждый день в 20:00",
        calls("push_external", json!({"branch": "main"})),
        "main отправлен",
    ])
    .await;
    let (core, original) = give_original(&s).await;
    s.admin_bot("ops").await;
    let asked = "@ops каждый день в 20:00 отправляй main во внешний репозиторий";
    let asked = s.say(s.bob, asked).await;
    assert!(s.handle(asked.id).await);
    (s, core, original)
}

impl Stand {
    /// Запустить единственную задачу чата в её срок и дождаться конца прогона.
    async fn run_in_time(&self) {
        let time = self.next_run().await.unwrap();
        let run = self.runtime.run_due(time).await.pop().unwrap();
        self.handle(run).await;
    }
}

#[tokio::test]
async fn on_request_in_project_chat_admin_bot_schedules_task() {
    let (s, _, original) = daily_push().await;
    let task = s.tasks().await.pop().unwrap();
    assert_eq!((task.agent_name.as_str(), task.asked_by_id), ("ops", s.bob));
    assert_eq!(task.title, "Отправка main");
    assert!(task.every.is_some());
    // До срока ничего не уходит.
    assert_eq!(head(&original, "main"), "");
}

#[tokio::test]
async fn in_time_admin_bot_itself_sends_main_to_external_repository() {
    let (s, core, original) = daily_push().await;
    s.run_in_time().await;
    assert!(!head(&core, "main").is_empty());
    assert_eq!(head(&original, "main"), head(&core, "main"));
    // Задача остаётся: завтра — снова.
    assert!(s.next_run().await.is_some());
}

#[tokio::test]
async fn report_about_scheduled_push_comes_to_project_chat() {
    let (s, _, _) = daily_push().await;
    s.run_in_time().await;
    let report = s.last().await;
    let author = s.chat.user_name(report.author_id).await.unwrap();
    assert_eq!(
        (author.as_str(), report.body.as_str()),
        ("ops", "main отправлен")
    );
    assert!(report.report_thread_id.is_some());
}

#[tokio::test]
async fn on_request_in_project_chat_admin_bot_cancels_task() {
    let (s, _, _) = daily_push().await;
    let cancel = json!({"task": s.tasks().await[0].id});
    let (url, _) = mock_llm(vec![calls("cancel_scheduled_task", cancel), "Отменил"]).await;
    use_llm(&s.platform, "cancel", url).await;
    let asked = s.say(s.bob, "@ops больше не отправляй").await;
    assert!(s.handle(asked.id).await);
    assert!(s.tasks().await.is_empty());
}
