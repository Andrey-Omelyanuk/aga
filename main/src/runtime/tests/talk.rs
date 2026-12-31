//! Режим «Общение»: кому слышен ответ дежурного и что об этом знает модель.

use super::duty::texts;
use super::*;

impl Stand {
    /// Сообщение `author` из режима.
    async fn talk(&self, author: i64, body: &str) -> Message {
        let message = NewMessage {
            talk: true,
            ..body.into()
        };
        let sent = self.chat.send_message(self.chat_id, author, message).await;
        sent.unwrap().unwrap()
    }

    /// Ответ агента на сообщение.
    async fn answer(&self, message: i64) -> Message {
        assert!(self.handle(message).await);
        self.last().await
    }
}

/// Говорит ли модели запрос, что ответ озвучат.
fn warned(body: &Value) -> bool {
    texts(body, "system")[0].contains("прочитает вслух")
}

#[tokio::test]
async fn message_from_talk_mode_gets_duty_answer_as_text_and_voice() {
    let s = fixture("Вход починен").await;
    let duty = s.duty_bot("duty").await;
    let answer = s.answer(s.talk(s.bob, "Что с входом?").await.id).await;
    assert_eq!(
        (answer.author_id, answer.body.as_str()),
        (duty, "Вход починен")
    );
    assert_eq!(answer.heard_by, [s.bob]);
    // Обращение к нему по имени — тот же разговор.
    let answer = s.answer(s.talk(s.bob, "@duty а почта?").await.id).await;
    assert_eq!(answer.heard_by, [s.bob]);
}

#[tokio::test]
async fn message_outside_talk_mode_gets_only_text() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    let answer = s.answer(s.say(s.bob, "Что с входом?").await.id).await;
    assert_eq!(answer.body, "Готово");
    assert!(answer.heard_by.is_empty());
}

#[tokio::test]
async fn answer_to_several_people_is_heard_by_each_who_asked_from_talk_mode() {
    let s = fixture("Готово").await;
    let duty = s.duty_bot("duty").await;
    let carol = human(&s.chat, "carol").await;
    let project = s.platform.get_project(s.project).await.unwrap().unwrap();
    let team = project.team_ids[0];
    let added = s.platform.add_team_member(team, carol, "carol", by(1));
    added.await.unwrap();
    // Дежурный был занят, и вопросы накопились.
    let asked = [
        s.talk(s.bob, "Что с входом?").await.id,
        s.say(carol, "И с почтой?").await.id,
        s.talk(s.alice, "И с поиском?").await.id,
        s.talk(s.bob, "Ау").await.id,
    ];
    let mut job = s.runtime.route(asked[3]).await.remove(0);
    assert_eq!(job.author_id, duty);
    job.asked = asked.into();
    s.runtime.perform_job(&job).await.unwrap();
    let mut heard_by = s.last().await.heard_by;
    heard_by.sort();
    assert_eq!(heard_by, [s.alice, s.bob]);
}

#[tokio::test]
async fn duty_bot_knows_that_answer_to_message_from_talk_mode_is_voiced() {
    let s = fixture("Готово").await;
    s.duty_bot("duty").await;
    let bodies = s.spy_llm().await;
    s.answer(s.talk(s.bob, "Что с входом?").await.id).await;
    s.answer(s.say(s.bob, "А с почтой?").await.id).await;
    let bodies = bodies.lock().unwrap().clone();
    let prompt = texts(&bodies[0], "system").remove(0);
    assert!(prompt.contains("прочитает вслух"), "{prompt}");
    assert!(prompt.contains("его слушают: @bob."), "{prompt}");
    assert!(!warned(&bodies[1]), "следующий ответ — только текст");
}

#[tokio::test]
async fn question_of_duty_bot_is_voiced_too() {
    let s = fixture_seq(vec![ASK_PORT, "Открыл"]).await;
    s.duty_bot("duty").await;
    let question = s.answer(s.talk(s.bob, "Подними API").await.id).await;
    assert_eq!(question.body, "Какой порт открыть?");
    assert_eq!(question.heard_by, [s.bob]);
    // Ответили на вопрос тоже из режима — разговор продолжается голосом.
    let answer = s.answer(s.talk(s.bob, "8080").await.id).await;
    assert_eq!(
        (answer.body.as_str(), answer.heard_by),
        ("Открыл", vec![s.bob])
    );
}

#[tokio::test]
async fn steps_and_explanations_of_work_are_not_voiced() {
    let step = r#"{"role":"assistant","content":"Сейчас посмотрю станции","tool_calls":[{"id":"s1","type":"function","function":{"name":"stations","arguments":"{}"}}]}"#;
    let s = fixture_seq(vec![step, "Готово"]).await;
    s.duty_bot("duty").await;
    let asked = s.talk(s.bob, "Где проект?").await.id;
    s.answer(asked).await;
    let said = s.messages().await.into_iter().filter(|m| m.id > asked);
    let said = said
        .map(|m| (m.body, !m.heard_by.is_empty()))
        .collect::<Vec<_>>();
    assert_eq!(said.len(), 3, "{said:?}");
    assert_eq!(said[0], ("Сейчас посмотрю станции".into(), false));
    assert!(!said[1].1, "{said:?}");
    assert_eq!(said[2], ("Готово".into(), true));
}

#[tokio::test]
async fn bot_that_got_work_from_duty_answers_with_text() {
    let s = fixture("@backend почини вход").await;
    s.duty_bot("duty").await;
    let backend = s.team_bot("backend", "Бэкенд").await;
    let handed = s.answer(s.talk(s.bob, "Почини вход").await.id).await;
    let done = s.answer(handed.id).await;
    assert_eq!(done.author_id, backend);
    assert!(done.heard_by.is_empty());
    // И когда человек зовёт его из режима сам.
    let done = s.answer(s.talk(s.bob, "@backend ну что?").await.id).await;
    assert_eq!(done.author_id, backend);
    assert!(done.heard_by.is_empty());
}

#[tokio::test]
async fn answer_in_thread_is_not_voiced() {
    let s = fixture("Готово").await;
    let duty = s.duty_bot("duty").await;
    let source = s.say(s.bob, "@bob вход").await;
    let (thread, _) = start_thread(&s.chat, source.id, s.bob, "Вход", "обсудим").await;
    let asked = NewMessage {
        talk: true,
        ..NewMessage::from("@duty что с ним?")
    };
    let asked = s.chat.send_message(thread.id, s.bob, asked).await;
    assert!(s.handle(asked.unwrap().unwrap().id).await);
    let answer = s.chat.list_messages(thread.id).await.unwrap().pop();
    let answer = answer.unwrap();
    assert_eq!(answer.author_id, duty);
    assert!(answer.heard_by.is_empty());
}
