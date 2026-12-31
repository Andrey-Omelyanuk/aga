//! Дежурный бот: кто отвечает на сообщение без обращения в чате проекта.

use super::*;
use crate::testing::Bodies;

impl Stand {
    /// Бот с агентом в команде проекта, где alice и bob.
    pub(super) async fn team_bot(&self, name: &str, rules: &str) -> i64 {
        let bot = self.chat.create_bot(name).await.unwrap();
        let spec = AgentSpec {
            description: rules.into(),
            ..agent_spec(bot)
        };
        self.platform.create_agent(&spec).await.unwrap();
        let project = self.platform.get_project(self.project).await.unwrap();
        let team = project.unwrap().team_ids[0];
        let added = self.platform.add_team_member(team, bot, name, by(1)).await;
        added.unwrap();
        bot
    }

    pub(super) async fn put_on_duty(&self, bot: i64) {
        let agent = self.platform.agent_for_user(bot).await.unwrap().unwrap();
        let set = self.platform.set_agent_duty(agent.id, true).await;
        set.unwrap();
    }

    /// Дежурный бот в команде проекта.
    pub(super) async fn duty_bot(&self, name: &str) -> i64 {
        let bot = self.team_bot(name, "Дежурю").await;
        self.put_on_duty(bot).await;
        bot
    }

    async fn reply(&self, author: i64, to: i64, body: &str) -> Message {
        let reply = answer_to(to, body);
        let sent = self.chat.send_message(self.chat_id, author, reply).await;
        sent.unwrap().unwrap()
    }

    /// Кого вызывает сообщение.
    pub(super) async fn called_by(&self, message: i64) -> Vec<i64> {
        let jobs = self.runtime.route(message).await;
        jobs.iter().map(|job| job.author_id).collect()
    }

    /// Дальше отвечает LLM, запросы к которой видны.
    pub(super) async fn spy_llm(&self) -> Bodies {
        let (url, bodies) = mock_llm(vec!["Готово"]).await;
        use_llm(&self.platform, "spy", url).await;
        bodies
    }
}

/// Тексты сообщений запроса к LLM с ролью `role`.
pub(super) fn texts(body: &Value, role: &str) -> Vec<String> {
    let messages = body["messages"].as_array().unwrap().iter();
    messages
        .filter(|m| m["role"] == role)
        .map(|m| m["content"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test]
async fn duty_bot_answers_person_message_addressed_to_nobody_in_project_chat() {
    let s = fixture("Готово").await;
    let duty = s.duty_bot("duty").await;
    let msg = s.say(s.bob, "Что с входом?").await;
    assert!(s.handle(msg.id).await);
    let last = s.last().await;
    assert_eq!((last.author_id, last.body.as_str()), (duty, "Готово"));
}

#[tokio::test]
async fn duty_bot_is_silent_when_message_mentions_someone_else() {
    let s = fixture("Готово").await;
    let duty = s.duty_bot("duty").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    for (body, called) in [
        ("@backend почини вход", vec![backend]),
        // За bob никто не отвечает, но обратились к нему.
        ("@bob глянь", vec![]),
        // Такого пользователя нет — не позвали никого.
        ("@nobody глянь", vec![duty]),
    ] {
        let msg = s.say(s.alice, body).await;
        assert_eq!(s.called_by(msg.id).await, called, "{body}");
    }
}

#[tokio::test]
async fn duty_bot_is_silent_when_message_replies_to_person() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    let said = s.say(s.alice, "Вход сломан").await;
    let reply = s.reply(s.bob, said.id, "у меня работает").await;
    assert!(!s.handle(reply.id).await);
}

#[tokio::test]
async fn duty_bot_answers_reply_to_own_message() {
    let s = fixture("Готово").await;
    let duty = s.duty_bot("duty").await;
    let said = s.say(s.bob, "Вход сломан").await;
    let reply = s.reply(s.bob, said.id, "ну что?").await;
    assert_eq!(s.called_by(reply.id).await, [duty]);
}

#[tokio::test]
async fn reply_to_plain_text_of_bot_goes_to_duty_bot() {
    let s = fixture("Готово").await;
    let duty = s.duty_bot("duty").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    let done = agent_says(&s.chat, s.chat_id, backend, "Вход починен").await;
    let reply = s.reply(s.bob, done.id, "покажи").await;
    assert_eq!(s.called_by(reply.id).await, [duty]);
}

#[tokio::test]
async fn reply_to_file_of_bot_goes_to_that_bot_not_to_duty() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    let editor = s.team_bot("editor", "Монтаж").await;
    s.chat.ensure_member(s.chat_id, editor).await.unwrap();
    let video = with_file(&s, editor, true).await;
    let remark = s.reply(s.bob, video.id, "0:07 — темно").await;
    assert_eq!(s.called_by(remark.id).await, [editor]);
}

#[tokio::test]
async fn duty_bot_does_not_answer_agent_message_addressed_to_nobody() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    // И боту, и агенту человека, который пишет от его имени.
    for author in [backend, s.alice] {
        let report = agent_says(&s.chat, s.chat_id, author, "Вход починен").await;
        assert!(!s.handle(report.id).await, "{author}");
    }
}

#[tokio::test]
async fn duty_bot_does_not_answer_in_thread() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    let source = s.say(s.bob, "@bob вход").await;
    let (thread, first) = start_thread(&s.chat, source.id, s.bob, "Вход", "обсудим").await;
    let next = say(&s.chat, thread.id, s.bob, "что с ним?").await;
    for message in [first, next] {
        assert!(!s.handle(message.id).await);
    }
}

#[tokio::test]
async fn duty_bot_answers_in_chat_it_was_not_invited_to() {
    let s = fixture("Готово").await;
    let duty = s.duty_bot("duty").await;
    assert!(!s.chat.is_member(s.chat_id, duty).await.unwrap());
    let msg = s.say(s.alice, "Что с входом?").await;
    assert!(s.handle(msg.id).await);
    assert_eq!(s.last().await.author_id, duty);
    // Раз ответил — он в чате: его видно среди участников.
    assert!(s.chat.is_member(s.chat_id, duty).await.unwrap());
}

#[tokio::test]
async fn mention_of_person_outside_project_teams_leaves_message_to_duty_bot() {
    let s = fixture("Готово").await;
    let duty = s.duty_bot("duty").await;
    let stranger = s.chat.create_bot("stranger").await.unwrap();
    let agent = agent_spec(stranger);
    s.platform.create_agent(&agent).await.unwrap();
    let msg = s.say(s.alice, "@stranger глянь").await;
    assert_eq!(s.called_by(msg.id).await, [duty]);
}

#[tokio::test]
async fn duty_bot_does_not_answer_message_that_archived_chat() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    let msg = s.say(s.alice, "#конец").await;
    // Сервер убирает чат в архив раньше, чем событие дойдёт до рантайма.
    s.chat.archive_chat(s.chat_id, s.alice).await.unwrap();
    assert!(!s.handle(msg.id).await);
}

#[tokio::test]
async fn duty_bot_does_not_answer_member_of_another_team() {
    let s = fixture("Готово").await;
    let foreign = s.other_team_bot("foreign").await;
    s.put_on_duty(foreign).await;
    let msg = s.say(s.bob, "Что с входом?").await;
    assert!(!s.handle(msg.id).await);
    // Свой дежурный отвечает, хотя чужого завели раньше.
    let duty = s.duty_bot("duty").await;
    assert_eq!(s.called_by(msg.id).await, [duty]);
}

#[tokio::test]
async fn one_of_several_duty_bots_answers() {
    let s = fixture("Готово").await;
    let first = s.duty_bot("first").await;
    let second = s.duty_bot("second").await;
    let msg = s.say(s.bob, "Что с входом?").await;
    assert_eq!(s.called_by(msg.id).await, [first]);
    // Первый отвечать не может — берёт второй.
    s.chat.set_user_active(first, false).await.unwrap();
    assert_eq!(s.called_by(msg.id).await, [second]);
}

#[tokio::test]
async fn messages_sent_while_duty_bot_is_busy_get_one_answer() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    // LLM молчит, пока тест не разрешит ответить.
    let gate = Arc::new(Semaphore::new(0));
    let closed = gate.clone();
    let (url, bodies) = mock_llm_with(move |_| {
        let gate = closed.clone();
        async move {
            gate.acquire().await.unwrap().forget();
            json!({"role": "assistant", "content": "Готово"})
        }
    })
    .await;
    use_llm(&s.platform, "gated", url).await;
    let send = |message: i64| {
        let runtime = s.runtime.clone();
        tokio::spawn(async move { runtime.handle_message(message).await })
    };
    let until = |ready: Box<dyn Fn() -> bool>| async move {
        while !ready() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };

    let first = send(s.say(s.bob, "Почини вход").await.id);
    let asked = bodies.clone();
    until(Box::new(move || asked.lock().unwrap().len() == 1)).await;
    let second = send(s.say(s.bob, "на странице логина").await.id);
    let third = send(s.say(s.alice, "и регистрацию").await.id);
    let state = s.runtime.state.clone();
    let queued = move || {
        state
            .duty_waiting
            .lock()
            .unwrap()
            .values()
            .flatten()
            .count()
            == 2
    };
    until(Box::new(queued)).await;
    gate.add_permits(10);

    assert!(first.await.unwrap());
    let answered = [second.await.unwrap(), third.await.unwrap()];
    assert_eq!(answered.iter().filter(|ok| **ok).count(), 1);
    let bodies = bodies.lock().unwrap().clone();
    assert_eq!(bodies.len(), 2);
    // Отвечать надо на оба сообщения, но не на первое снова.
    assert_eq!(
        texts(&bodies[1], "user"),
        [
            "bob: Почини вход",
            "bob → тебе: на странице логина",
            "alice → тебе: и регистрацию"
        ]
    );
}

#[tokio::test]
async fn message_addressed_to_nobody_right_after_bot_question_answers_it() {
    let s = fixture_seq(vec![ASK_PORT, "Порт 8080"]).await;
    s.duty_bot("duty").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    let task = s.say(s.bob, "@backend подними API").await;
    assert!(s.handle(task.id).await);
    let question = s.last().await;
    let answer = s.say(s.bob, "8080").await;
    assert!(s.handle(answer.id).await);
    let last = s.last().await;
    assert_eq!((last.author_id, last.body.as_str()), (backend, "Порт 8080"));
    let trace = &s.runtime.trace_store;
    let pending = trace.pending_for_question_message(question.id).await;
    assert!(pending.unwrap().is_none());
}

#[tokio::test]
async fn duty_bot_sees_bots_of_its_team_and_what_each_does() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    let long = format!("Разработчик\nбэкенда на Rust. {}", "Х".repeat(500));
    s.team_bot("backend", &long).await;
    // Чужому и выключенному работу не передать.
    s.other_team_bot("foreign").await;
    let off = s.team_bot("sleeping", "Сплю").await;
    let agent = s.platform.agent_for_user(off).await.unwrap().unwrap();
    let disabled = s.platform.set_agent_enabled(agent.id, false).await;
    assert!(disabled.unwrap());

    let bodies = s.spy_llm().await;
    let msg = s.say(s.bob, "Почини вход").await;
    assert!(s.handle(msg.id).await);
    let msg = s.say(s.bob, "@backend почини вход").await;
    assert!(s.handle(msg.id).await);
    let bodies = bodies.lock().unwrap().clone();
    let prompt = texts(&bodies[0], "system").remove(0);
    assert!(prompt.contains("Ты дежурный"), "{prompt}");
    let backend = prompt.lines().find(|l| l.starts_with("- @backend"));
    let backend = backend.unwrap_or_else(|| panic!("{prompt}"));
    assert!(backend.starts_with("- @backend — Разработчик бэкенда на Rust. ХХ"));
    assert!(backend.chars().count() < 350, "{backend}");
    for name in ["- @duty", "- @foreign", "- @sleeping", "- @alice"] {
        assert!(!prompt.contains(name), "{name}: {prompt}");
    }
    // Остальным эту заметку не показывают.
    let ordinary = texts(&bodies[1], "system").remove(0);
    assert!(!ordinary.contains("Ты дежурный"), "{ordinary}");
}

#[tokio::test]
async fn duty_bot_sees_whose_message_was_replied_to() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    let bodies = s.spy_llm().await;
    let done = agent_says(&s.chat, s.chat_id, backend, "Вход починен").await;
    let reply = s.reply(s.bob, done.id, "покажи").await;
    assert!(s.handle(reply.id).await);
    let bodies = bodies.lock().unwrap().clone();
    let said = texts(&bodies[0], "user").pop().unwrap();
    assert_eq!(said, "bob → тебе (в ответ backend): покажи");
}
