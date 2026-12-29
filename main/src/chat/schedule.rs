//! # Задачи по расписанию
//!
//! Задача — часть чата: нить от сообщения с просьбой, куда в назначенное время
//! приходит сообщение с её текстом (`Message::scheduled`) от имени человека,
//! который попросил. Автор — человек, а не бот: на свои сообщения бот не отвечает,
//! и `request_of` видит, чья это просьба. Ставит и запускает задачи рантайм
//! (`runtime/schedule.rs`), здесь — что хранится и когда следующий запуск.
//!
//! Время — UTC. Повторы считаются по часам попросившего (`utc_offset` — такой,
//! каким был при постановке): «по будням» и «каждое число» в UTC могли бы прийтись
//! на соседний день. Перевод часов не учитывается.
//!
//! `next_at` — следующий запуск; пусто — запусков не будет: разовая задача уже
//! запущена (тогда идёт прогон, `run_message_id`) или её время прошло, пока
//! запускать было нельзя. Прогон кончился — разовая задача выполнена.
//!
//! # Нить задачи
//!
//! Предела сообщений у неё нет, иначе ежечасная задача встала бы через неделю;
//! поэтому показываются (и читает агент) её начало и последние
//! `TASK_THREAD_SHOWN` сообщений. Всё, что бот пишет в ней по ходу прогона, — ход
//! работы: непрочитанным оно чат не делает и никого не зовёт. Люди и другие боты
//! узнают итог из отчёта в самом чате (`scheduled_runs.report_id`).

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Datelike, Days, Duration, Months, NaiveDateTime, Utc, Weekday};
use serde::{Serialize, Serializer};
use sqlx::sqlite::{SqliteTypeInfo, SqliteValueRef};
use sqlx::{FromRow, Sqlite};

use super::messages::insert_thread;
use super::*;

/// Сколько последних сообщений нити задачи отдаётся.
pub const TASK_THREAD_SHOWN: i64 = 200;
/// Часовые пояса Земли, минут от UTC.
const OFFSETS: std::ops::RangeInclusive<i64> = -12 * 60..=14 * 60;
const WEEK: [(&str, Weekday); 7] = [
    ("mon", Weekday::Mon),
    ("tue", Weekday::Tue),
    ("wed", Weekday::Wed),
    ("thu", Weekday::Thu),
    ("fri", Weekday::Fri),
    ("sat", Weekday::Sat),
    ("sun", Weekday::Sun),
];

/// Как повторяется задача. Текстом (в БД, вызове инструмента и API) — число минут,
/// дни недели через запятую (`mon,wed`) или `month`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Every {
    Minutes(u32),
    /// По дням недели, с понедельника.
    Days([bool; 7]),
    /// Раз в месяц, в то же число; в коротком месяце — в последний его день.
    Month,
}

impl FromStr for Every {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let text = text.trim().to_lowercase();
        match text.as_str() {
            "month" => return Ok(Self::Month),
            "day" => return Ok(Self::Days([true; 7])),
            _ => {}
        }
        if let Ok(minutes) = text.parse() {
            return match minutes {
                0 => Err("повтор — не чаще раза в минуту".into()),
                minutes => Ok(Self::Minutes(minutes)),
            };
        }
        let mut days = [false; 7];
        for name in text.split(',') {
            let day = WEEK.iter().position(|(day, _)| *day == name.trim());
            days[day.ok_or_else(|| {
                format!(
                    "повтор `{text}` непонятен: число минут, day, дни недели (mon,wed) или month"
                )
            })?] = true;
        }
        Ok(Self::Days(days))
    }
}

impl fmt::Display for Every {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Minutes(minutes) => write!(f, "{minutes}"),
            Self::Days(days) => {
                let names = WEEK.iter().zip(days).filter(|(_, on)| **on);
                let names: Vec<&str> = names.map(|((name, _), _)| *name).collect();
                f.write_str(&names.join(","))
            }
            Self::Month => f.write_str("month"),
        }
    }
}

impl Serialize for Every {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl sqlx::Type<Sqlite> for Every {
    fn type_info() -> SqliteTypeInfo {
        <str as sqlx::Type<Sqlite>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, Sqlite> for Every {
    fn decode(value: SqliteValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        Ok(<&str as sqlx::Decode<Sqlite>>::decode(value)?.parse()?)
    }
}

impl Every {
    /// Первый запуск позже `after`, считая от `first` по часам со сдвигом `offset`.
    pub fn next_after(
        self,
        first: DateTime<Utc>,
        offset: i64,
        after: DateTime<Utc>,
    ) -> Option<DateTime<Utc>> {
        let shift = Duration::minutes(offset);
        let local = |at: DateTime<Utc>| at.naive_utc() + shift;
        let utc = |at: NaiveDateTime| (at - shift).and_utc();
        let (day, time) = (local(first).date(), local(first).time());
        let later = |at: &DateTime<Utc>| *at > after && *at >= first;
        match self {
            Self::Minutes(minutes) => {
                let step = i64::from(minutes) * 60;
                let passed = (after - first).num_seconds();
                let steps = if after < first { 0 } else { passed / step + 1 };
                Some(first + Duration::seconds(steps * step))
            }
            // Подходящий день найдётся за неделю, а сегодня время могло пройти.
            Self::Days(days) => (0..=7)
                .map(|n| local(after).date().max(day) + Days::new(n))
                .filter(|d| days[d.weekday().num_days_from_monday() as usize])
                .map(|d| utc(d.and_time(time)))
                .find(later),
            // От первого числа, а не от прошлого запуска: 31-е не сползёт на 28-е.
            Self::Month => (0..)
                .map_while(|n| day.checked_add_months(Months::new(n)))
                .map(|d| utc(d.and_time(time)))
                .find(later),
        }
    }
}

#[derive(Debug, Clone, FromRow)]
pub struct ScheduledTask {
    pub id: i64,
    /// Нить задачи.
    pub chat_id: i64,
    /// Чат, которому она принадлежит: туда идут отчёты.
    pub root_id: i64,
    /// Сообщение с просьбой: от него начата нить.
    pub start_message_id: i64,
    pub title: String,
    pub text: String,
    pub asked_by_id: i64,
    pub asked_by_name: String,
    pub agent_user_id: i64,
    pub agent_name: String,
    pub first_at: DateTime<Utc>,
    pub every: Option<Every>,
    pub utc_offset: i64,
    pub next_at: Option<DateTime<Utc>>,
    pub run_message_id: Option<i64>,
}

impl ScheduledTask {
    /// Когда запускать после `now`; разовую — больше никогда.
    pub fn next_after(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.every?.next_after(self.first_at, self.utc_offset, now)
    }

    /// Разовая, чьё время прошло, пока запускать её было нельзя.
    pub fn missed(&self) -> bool {
        self.next_at.is_none() && self.run_message_id.is_none()
    }
}

/// Задача, которую ставят. Когда первый запуск — `next_at`.
#[derive(Debug, Clone, Copy)]
pub struct NewTask<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub asked_by_id: i64,
    pub first_at: DateTime<Utc>,
    pub every: Option<Every>,
    pub utc_offset: i64,
    pub next_at: DateTime<Utc>,
}

/// Запуск задачи, чьё время пришло (`due_at`); следующий — `next_at`.
#[derive(Debug, Clone, Copy)]
pub struct Run {
    pub task_id: i64,
    pub due_at: DateTime<Utc>,
    pub next_at: Option<DateTime<Utc>>,
}

const SELECT_TASK: &str = "SELECT t.*, c.root_id, c.start_message_id, \
     asked.name AS asked_by_name, agent.name AS agent_name \
     FROM scheduled_tasks t JOIN chats c ON c.id = t.chat_id \
     JOIN chat_users asked ON asked.id = t.asked_by_id \
     JOIN chat_users agent ON agent.id = t.agent_user_id";

/// Сообщение `m` — ход прогона: само сообщение по расписанию или то, что по нему
/// написал бот. О файле, который прислала команда со станции, повода не записано.
pub(super) const RUN_LOG: &str = "EXISTS (SELECT 1 FROM scheduled_tasks t \
     LEFT JOIN message_triggers g ON g.message_id = m.id \
     WHERE t.chat_id = m.chat_id AND ( \
         m.id IN (SELECT message_id FROM scheduled_runs) \
         OR (m.author_id = t.agent_user_id AND m.origin = 'agent' \
             AND (g.trigger_id IS NULL \
                  OR g.trigger_id IN (SELECT message_id FROM scheduled_runs)))))";

impl ChatStore {
    /// Поставить задачу: нить от сообщения с просьбой `message_id`, где бот
    /// `agent_user_id` первым сообщением говорит, что и когда сделает. Нить начать
    /// нельзя (`start_thread`) — None.
    pub async fn schedule_task(
        &self,
        message_id: i64,
        agent_user_id: i64,
        promise: &str,
        task: NewTask<'_>,
    ) -> Result<Option<(ScheduledTask, Message)>, sqlx::Error> {
        let Some(parent) = self.thread_parent(message_id).await? else {
            return Ok(None);
        };
        let first = NewMessage {
            title: Some(task.title),
            by_agent: true,
            ..promise.into()
        };
        let mut tx = self.pool.begin().await?;
        let started = insert_thread(&mut tx, &parent, message_id, agent_user_id, first).await?;
        let (thread_id, first_id) = started;
        sqlx::query(
            "INSERT INTO scheduled_tasks (chat_id, title, text, asked_by_id, agent_user_id, \
             first_at, every, utc_offset, next_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(thread_id)
        .bind(task.title)
        .bind(task.text)
        .bind(task.asked_by_id)
        .bind(agent_user_id)
        .bind(task.first_at)
        .bind(task.every.map(|every| every.to_string()))
        .bind(task.utc_offset)
        .bind(task.next_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.touch(&parent).await?;
        let task = self.task_where("t.chat_id = ?", thread_id).await?;
        Ok(task.zip(self.get_message(first_id).await?))
    }

    async fn task_where(
        &self,
        condition: &str,
        id: i64,
    ) -> Result<Option<ScheduledTask>, sqlx::Error> {
        sqlx::query_as(&format!("{SELECT_TASK} WHERE {condition}"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    pub async fn scheduled_task(&self, id: i64) -> Result<Option<ScheduledTask>, sqlx::Error> {
        self.task_where("t.id = ?", id).await
    }

    /// Задача, по которой пришло сообщение; None — оно не по расписанию.
    pub async fn task_of_run(&self, run: i64) -> Result<Option<ScheduledTask>, sqlx::Error> {
        let of_run = "t.id = (SELECT task_id FROM scheduled_runs WHERE message_id = ?)";
        self.task_where(of_run, run).await
    }

    /// Действующие задачи корневого чата и его нитей, ближайшие — первыми.
    pub async fn chat_tasks(&self, root_id: i64) -> Result<Vec<ScheduledTask>, sqlx::Error> {
        sqlx::query_as(&format!(
            "{SELECT_TASK} WHERE c.root_id = ? AND t.state = 'active' \
             ORDER BY t.next_at IS NULL, t.next_at, t.id"
        ))
        .bind(root_id)
        .fetch_all(&self.pool)
        .await
    }

    /// Задачи, которым пора.
    pub async fn due_tasks(&self, now: DateTime<Utc>) -> Result<Vec<ScheduledTask>, sqlx::Error> {
        sqlx::query_as(&format!(
            "{SELECT_TASK} WHERE t.state = 'active' AND t.next_at <= ? ORDER BY t.next_at, t.id"
        ))
        .bind(now)
        .fetch_all(&self.pool)
        .await
    }

    /// Задачи, чей прогон ещё не закончен.
    pub async fn running_tasks(&self) -> Result<Vec<ScheduledTask>, sqlx::Error> {
        sqlx::query_as(&format!("{SELECT_TASK} WHERE t.run_message_id IS NOT NULL"))
            .fetch_all(&self.pool)
            .await
    }

    /// Запустить нельзя: запуск `run` пропустить.
    pub async fn skip_run(&self, run: Run) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE scheduled_tasks SET next_at = ? WHERE id = ? AND next_at = ?")
            .bind(run.next_at)
            .bind(run.task_id)
            .bind(run.due_at)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Прогон по сообщению кончился, чем бы ни кончился: задачу снова можно
    /// запускать, а разовая выполнена.
    pub async fn finish_run(&self, run: i64) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE scheduled_tasks SET run_message_id = NULL, \
             state = CASE WHEN state = 'active' AND next_at IS NULL THEN 'done' ELSE state END \
             WHERE run_message_id = ?",
        )
        .bind(run)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Отменить задачу; false — она уже не действует. Начатый прогон это не
    /// обрывает.
    pub async fn cancel_task(&self, id: i64) -> Result<bool, sqlx::Error> {
        let cancelled = sqlx::query(
            "UPDATE scheduled_tasks SET state = 'cancelled', next_at = NULL \
             WHERE id = ? AND state = 'active'",
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(cancelled.rows_affected() > 0)
    }

    /// Прогон, по ходу которого написано сообщение бота; None — не по расписанию.
    pub async fn run_of(&self, message_id: i64) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT r.message_id FROM message_triggers g \
             JOIN scheduled_runs r ON r.message_id = g.trigger_id WHERE g.message_id = ?",
        )
        .bind(message_id)
        .fetch_optional(&self.pool)
        .await
    }

    /// Говорит ли этим сообщением бот в нити своей задачи о ней самой: первым
    /// сообщением или по ходу прогона.
    pub async fn is_run_log(&self, message: &Message) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(&format!(
            "SELECT EXISTS (SELECT 1 FROM messages m WHERE m.id = ? AND ({RUN_LOG} \
                 OR (m.title IS NOT NULL AND m.origin = 'agent' \
                     AND m.chat_id IN (SELECT chat_id FROM scheduled_tasks))))"
        ))
        .bind(message.id)
        .fetch_one(&self.pool)
        .await
    }

    /// Отчёт о прогоне `run` в сам чат: ответ бота вместе с файлами, которые он
    /// прислал по ходу. Чат его не принял — None.
    pub async fn post_report(
        &self,
        task: &ScheduledTask,
        run: i64,
        body: &str,
    ) -> Result<Option<Message>, sqlx::Error> {
        let files: Vec<i64> = sqlx::query_scalar(
            "SELECT DISTINCT m.id FROM messages m JOIN file_nodes f ON f.message_id = m.id \
             WHERE m.chat_id = ? AND m.id > ? AND m.author_id = ? AND m.origin = 'agent' \
             ORDER BY m.id",
        )
        .bind(task.chat_id)
        .bind(run)
        .bind(task.agent_user_id)
        .fetch_all(&self.pool)
        .await?;
        let report = NewMessage {
            by_agent: true,
            thread_of_id: Some(task.start_message_id),
            files_of: &files,
            ..body.into()
        };
        let sent = self.send_message(task.root_id, task.agent_user_id, report);
        let Some(report) = sent.await? else {
            return Ok(None);
        };
        self.set_trigger(report.id, run).await?;
        sqlx::query("UPDATE scheduled_runs SET report_id = ? WHERE message_id = ?")
            .bind(report.id)
            .bind(run)
            .execute(&self.pool)
            .await?;
        // Заново: теперь оно знает свою нить.
        self.get_message(report.id).await
    }

    /// Запомнить часовой пояс пользователя (минут от UTC). Такого не бывает —
    /// остаётся прежний.
    pub async fn set_utc_offset(&self, user_id: i64, minutes: i64) -> Result<(), sqlx::Error> {
        if !OFFSETS.contains(&minutes) {
            return Ok(());
        }
        sqlx::query(
            "INSERT INTO user_offsets (user_id, minutes) VALUES (?, ?) \
             ON CONFLICT (user_id) DO UPDATE SET minutes = excluded.minutes",
        )
        .bind(user_id)
        .bind(minutes)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Часовой пояс пользователя; None — браузер его ещё не присылал.
    pub async fn utc_offset(&self, user_id: i64) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar("SELECT minutes FROM user_offsets WHERE user_id = ?")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
    }
}

/// Отметить запуск задачи сообщением; false — её тем временем отменили.
pub(super) async fn start_run(
    db: &mut sqlx::SqliteConnection,
    message_id: i64,
    run: Run,
) -> Result<bool, sqlx::Error> {
    let started = sqlx::query(
        "UPDATE scheduled_tasks SET run_message_id = ?, next_at = ? \
         WHERE id = ? AND state = 'active' AND next_at = ?",
    )
    .bind(message_id)
    .bind(run.next_at)
    .bind(run.task_id)
    .bind(run.due_at)
    .execute(&mut *db)
    .await?;
    sqlx::query("INSERT INTO scheduled_runs (message_id, task_id) VALUES (?, ?)")
        .bind(message_id)
        .bind(run.task_id)
        .execute(db)
        .await?;
    Ok(started.rows_affected() > 0)
}
