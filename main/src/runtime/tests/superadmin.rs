//! Суперадмин кластера: кому и где он отвечает.

use super::*;

/// Стенд с суперадмином `root-bot`, суперпользователем `boss` и их закрытым
/// чатом. `runtime` — процесс суперадмина, `agents` — `aga agent` рядом с ним.
struct Private {
    stand: Stand,
    agents: AgentRuntime,
    boss: i64,
    bot: i64,
    chat_id: i64,
}

async fn private(answers: Vec<&'static str>) -> Private {
    let mut stand = fixture_seq(answers).await;
    let agents = stand.runtime.clone();
    stand.runtime = stand.runtime.for_superadmin();
    // Свой диспетчер, как у отдельного процесса.
    stand.runtime.state = Arc::default();
    let chat = &stand.chat;
    let boss = chat.insert_user("boss", "human", true, None).await.unwrap();
    let bot = chat.create_bot("root-bot").await.unwrap();
    let agent = stand.platform.create_agent(&agent_spec(bot)).await.unwrap();
    assert!(stand.platform.set_superadmin(agent, true).await.unwrap());
    let chat_id = chat.open_private_chat(None, boss).await.unwrap().id;
    Private {
        stand,
        agents,
        boss,
        bot,
        chat_id,
    }
}

impl Private {
    async fn last(&self) -> Message {
        let messages = self.stand.chat.list_messages(self.chat_id).await;
        messages.unwrap().pop().unwrap()
    }
}

#[tokio::test]
async fn superadmin_answers_superuser_in_private_chat() {
    let p = private(vec!["Сделано"]).await;
    // Звать по имени не нужно: в закрытом чате собеседник один.
    let asked = say(&p.stand.chat, p.chat_id, p.boss, "что в кластере?").await;
    assert!(p.stand.handle(asked.id).await);
    let reply = p.last().await;
    assert_eq!((reply.author_id, reply.body.as_str()), (p.bot, "Сделано"));
    // На свой ответ он не отвечает.
    assert!(!p.stand.handle(reply.id).await);
    // И в нити — тоже без обращения.
    let (_, first) = start_thread(&p.stand.chat, asked.id, p.boss, "Базы", "а базы?").await;
    assert!(p.stand.handle(first.id).await);
}

#[tokio::test]
async fn superadmin_answers_nobody_in_project_chats() {
    let p = private(vec!["Сделано"]).await;
    // Бот состоит в команде проекта, и писать в его чат мог бы.
    let team = p.stand.platform.create_team("ops", by(p.bot)).await;
    let platform = &p.stand.platform;
    let added = platform.add_project_team(p.stand.project, team.unwrap());
    assert!(added.await.unwrap());
    for author in [p.boss, p.stand.bob] {
        let asked = p.stand.say(author, "@root-bot удали станцию").await;
        // Ни его процесс, ни процесс остальных агентов.
        assert!(!p.stand.handle(asked.id).await);
        assert!(!p.agents.handle_message(asked.id).await);
    }
}

#[tokio::test]
async fn in_private_chat_only_superadmin_answers() {
    let p = private(vec!["Сделано"]).await;
    // Агент самого суперпользователя писать сюда мог бы, но не отвечает.
    let platform = &p.stand.platform;
    platform.create_agent(&agent_spec(p.boss)).await.unwrap();
    let chat = &p.stand.chat;
    let other = chat.insert_user("chief", "human", true, None);
    let other = other.await.unwrap();
    let asked = say(chat, p.chat_id, other, "@boss @alice посмотрите").await;
    assert!(!p.agents.handle_message(asked.id).await);
    assert!(p.stand.handle(asked.id).await);
    assert_eq!(p.last().await.author_id, p.bot);
}

#[tokio::test]
async fn superadmin_listens_to_private_chats_only() {
    let p = private(vec!["Сделано"]).await;
    let channels = p.stand.runtime.listen_channels().await.unwrap();
    assert_eq!(channels, ["common-private"]);
    assert_eq!(p.agents.listen_channels().await.unwrap(), ["common"]);
}
