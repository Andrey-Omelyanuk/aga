//! `@team` и `@here`: человек обращается к людям, агенты молчат.

use super::settings_chat::private;
use super::*;

/// Оба обращения: ведут себя одинаково, пока речь об агентах.
const BOTH: [&str; 2] = ["@team, релиз сегодня", "@here, релиз сегодня"];

impl Stand {
    /// Бот команды, который уже в чате.
    async fn bot_in_chat(&self, name: &str) -> i64 {
        let bot = self.team_bot(name, "Работаю").await;
        self.chat.ensure_member(self.chat_id, bot).await.unwrap();
        bot
    }

    /// Агент пользователя `agent` спросил, какой порт открыть; id вопроса.
    async fn asked_port(&self, agent: &str) -> i64 {
        let task = self.say(self.bob, &format!("@{agent} подними API")).await;
        assert!(self.handle(task.id).await);
        self.last().await.id
    }

    pub(super) async fn is_pending(&self, question: i64) -> bool {
        let trace = &self.runtime.trace_store;
        let pending = trace.pending_for_question_message(question).await;
        pending.unwrap().is_some()
    }
}

#[tokio::test]
async fn duty_bot_does_not_answer_message_with_team_or_here() {
    let s = fixture("Готово").await;
    let duty = s.duty_bot("duty").await;
    for body in BOTH {
        let msg = s.say(s.bob, body).await;
        assert!(s.called_by(msg.id).await.is_empty(), "{body}");
    }
    let msg = s.say(s.bob, "релиз сегодня").await;
    assert_eq!(s.called_by(msg.id).await, [duty]);
}

#[tokio::test]
async fn agent_of_person_does_not_answer_message_with_team_or_here() {
    let s = fixture("Готово").await;
    let source = s.say(s.bob, "Нужен отчёт").await;
    let (thread, _) = start_thread(&s.chat, source.id, s.alice, "Отчёт", "за какой?").await;
    // И в самом чате, и в нити, начатой этим человеком.
    for chat in [s.chat_id, thread.id] {
        for body in BOTH {
            let msg = say(&s.chat, chat, s.bob, body).await;
            assert!(s.called_by(msg.id).await.is_empty(), "{body}");
        }
    }
}

#[tokio::test]
async fn agent_of_person_is_silent_even_when_person_is_named_next_to_team_or_here() {
    let s = fixture("Готово").await;
    for body in BOTH {
        let msg = s.say(s.bob, &format!("{body}, @alice")).await;
        assert!(s.called_by(msg.id).await.is_empty(), "{body}");
    }
}

#[tokio::test]
async fn in_thread_started_by_bot_it_does_not_answer_message_with_team_or_here() {
    let s = fixture("Готово").await;
    let bot = s.bot_in_chat("backend").await;
    let source = s.say(s.bob, "Нужен отчёт").await;
    let (thread, _) = start_thread(&s.chat, source.id, bot, "Отчёт", "за какой период?").await;
    for body in BOTH {
        let msg = say(&s.chat, thread.id, s.bob, body).await;
        assert!(s.called_by(msg.id).await.is_empty(), "{body}");
    }
    let msg = say(&s.chat, thread.id, s.bob, "за сентябрь").await;
    assert_eq!(s.called_by(msg.id).await, [bot]);
}

#[tokio::test]
async fn bot_named_next_to_team_or_here_answers() {
    let s = fixture("Готово").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    for body in BOTH {
        let msg = s.say(s.bob, &format!("{body}, @backend, собери")).await;
        assert_eq!(s.called_by(msg.id).await, [backend], "{body}");
    }
}

#[tokio::test]
async fn message_with_team_or_here_right_after_bot_question_does_not_answer_it() {
    let s = fixture_seq(vec![ASK_PORT]).await;
    s.team_bot("backend", "Бэкенд").await;
    for body in BOTH {
        let question = s.asked_port("backend").await;
        let msg = s.say(s.bob, body).await;
        assert!(!s.handle(msg.id).await, "{body}");
        assert!(s.is_pending(question).await, "{body}");
    }
}

#[tokio::test]
async fn reply_to_bot_question_answers_it_even_with_team_or_here() {
    for body in ["8080, @team, учтите", "8080, @here, учтите"] {
        let s = fixture_seq(vec![ASK_PORT, "Порт 8080"]).await;
        let backend = s.team_bot("backend", "Бэкенд").await;
        let question = s.asked_port("backend").await;
        let reply = answer_to(question, body);
        let answer = s.chat.send_message(s.chat_id, s.bob, reply).await;
        assert!(s.handle(answer.unwrap().unwrap().id).await, "{body}");
        assert!(!s.is_pending(question).await, "{body}");
        assert_eq!(s.last().await.author_id, backend);
    }
}

#[tokio::test]
async fn reply_to_file_of_bot_with_team_or_here_does_not_call_it() {
    let s = fixture("Готово").await;
    let editor = s.bot_in_chat("editor").await;
    let video = with_file(&s, editor, true).await;
    for (body, called) in [
        (BOTH[0], vec![]),
        (BOTH[1], vec![]),
        ("0:07 — темно", vec![editor]),
    ] {
        let reply = answer_to(video.id, body);
        let sent = s.chat.send_message(s.chat_id, s.bob, reply).await;
        let sent = sent.unwrap().unwrap();
        assert_eq!(s.called_by(sent.id).await, called, "{body}");
    }
}

#[tokio::test]
async fn team_and_here_in_message_of_bot_or_agent_of_person_stay_plain_text() {
    let start = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"t1","type":"function","function":{"name":"start_thread","arguments":"{\"title\":\"Релиз\",\"message\":\"@team, релиз сегодня\"}"}}]}"#;
    let s = fixture_seq(vec![start, "Написал"]).await;
    let backend = s.bot_in_chat("backend").await;
    let nobody_came = || async { !s.chat.is_member(s.chat_id, s.bob).await.unwrap() };
    for author in [backend, s.alice] {
        for body in BOTH {
            // Остальное в сообщении работает как обычно: названный бот отвечает.
            let text = format!("{body}, @backend @alice, собери");
            let msg = agent_says(&s.chat, s.chat_id, author, &text).await;
            let other = if author == backend { s.alice } else { backend };
            assert_eq!(s.called_by(msg.id).await, [other], "{body}");
            assert!(nobody_came().await, "{body}");
        }
    }
    // И в нити, которую агент начинает сам.
    let mate = s.bot_in_chat("mate").await;
    let asked = agent_says(&s.chat, s.chat_id, mate, "@backend объяви релиз").await;
    assert!(s.handle(asked.id).await);
    assert_eq!(s.chat.list_threads(s.chat_id).await.unwrap().len(), 1);
    assert!(nobody_came().await);
}

#[tokio::test]
async fn admin_bot_does_not_answer_message_with_team_or_here_in_settings_project_chat() {
    let p = private(vec!["Сделано"]).await;
    for body in BOTH {
        assert!(!p.ask(body).await, "{body}");
        // Назвали — отвечает, как любой бот.
        assert!(p.ask(&format!("{body}, @root-bot, готовь")).await, "{body}");
    }
    assert!(p.ask("какие есть проекты?").await);
}

#[tokio::test]
async fn message_with_team_or_here_right_after_admin_bot_question_does_not_answer_it() {
    for body in BOTH {
        let p = private(vec![ASK_PORT]).await;
        assert!(p.ask("открой порт").await);
        let messages = p.stand.chat.list_messages(p.chat_id).await.unwrap();
        let question = messages.last().unwrap().id;
        assert!(!p.ask(body).await, "{body}");
        assert!(p.stand.is_pending(question).await, "{body}");
    }
}
