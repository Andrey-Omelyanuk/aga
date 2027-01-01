//! Бот-админ в чатах проектов: кому он отвечает, на каких станциях работает и что
//! просьба из одного проекта не дотягивается до другого.

use super::stations::{ready_station, st, text, OtherProject};
use super::*;
use crate::chat::StationAccess;
use crate::workstation::Stations;

impl Stand {
    /// Место команды бота-админа `bot`, которого попросили в чате `chat_id`.
    async fn admin_place(
        &self,
        bot: i64,
        chat_id: i64,
        ws: i64,
    ) -> Result<crate::workstation::Placement, String> {
        let stations = self.runtime.stations_for(caller(bot, chat_id), true);
        stations.place(st(ws)).await
    }

    async fn in_chat(&self, chat_id: i64, user: i64) -> bool {
        self.chat.is_member(chat_id, user).await.unwrap()
    }
}

// === Кому отвечает ===

#[tokio::test]
async fn mention_of_admin_bot_calls_it_to_chat_of_any_project_though_it_is_in_no_team() {
    let s = fixture("Готово").await;
    let bot = s.admin_bot("ops").await;
    let other = s.other_project("shop").await;
    for (chat_id, asker) in [(s.chat_id, s.bob), (other.chat_id, other.owner)] {
        assert!(!s.in_chat(chat_id, bot).await);
        let asked = say(&s.chat, chat_id, asker, "@ops поставь node").await;
        assert!(s.in_chat(chat_id, bot).await);
        assert!(s.handle(asked.id).await);
        let answer = s.chat.list_messages(chat_id).await.unwrap().pop().unwrap();
        assert_eq!((answer.author_id, answer.body.as_str()), (bot, "Готово"));
    }
    // Позвать его можно и кнопкой.
    let (_, third) = s.fresh_chat(&other).await;
    let chat = s.chat.get_chat(third).await.unwrap().unwrap();
    let people = s.chat.invitable(&chat).await.unwrap();
    assert!(people.iter().any(|p| p.id == bot), "{people:?}");
    assert!(s.chat.invite(&chat, bot).await.unwrap());
}

impl Stand {
    /// Ещё один чат второго проекта; возвращает автора и чат.
    async fn fresh_chat(&self, other: &OtherProject) -> (i64, i64) {
        let chat = self.chat.open_session(other.project, None, other.owner);
        (other.owner, chat.await.unwrap().id)
    }
}

#[tokio::test]
async fn in_project_chat_admin_bot_answers_everyone_who_writes_there_people_and_bots() {
    let s = fixture("Готово").await;
    let bot = s.admin_bot("ops").await;
    let helper = s.other_team_bot("helper").await;
    let root = s.chat.insert_user("root", "human", true, None).await;
    for asker in [s.alice, s.bob, root.unwrap()] {
        let asked = s.say(asker, "@ops поставь node").await;
        assert!(s.handle(asked.id).await, "{asker}");
        assert_eq!(s.last().await.author_id, bot);
    }
    let asked = agent_says(&s.chat, s.chat_id, helper, "@ops дай папку").await;
    assert!(s.handle(asked.id).await);
    assert_eq!(s.last().await.author_id, bot);
}

#[tokio::test]
async fn admin_bot_does_not_answer_message_without_mention_in_project_chat() {
    let s = fixture("Готово").await;
    let bot = s.admin_bot("ops").await;
    // И когда он уже в чате.
    s.chat.ensure_member(s.chat_id, bot).await.unwrap();
    for body in ["поставь node", "кто-нибудь?"] {
        let asked = s.say(s.bob, body).await;
        assert!(!s.handle(asked.id).await, "{body}");
    }
    assert_eq!(s.messages().await.len(), 2);
}

// === Станции команд проекта чата ===

#[tokio::test]
async fn in_project_chat_admin_bot_works_as_root_on_stations_of_project_teams() {
    let s = fixture("Готово").await;
    let bot = s.admin_bot("ops").await;
    let ws = s.station("build").await;
    // Вторая команда проекта — тоже его.
    s.other_team_bot("helper").await;
    let teams = s.platform.get_project(s.project).await.unwrap().unwrap();
    let second = ready_station(&s.chat, "docs").await;
    s.give(second, teams.team_ids[1]).await;
    for ws in [ws, second] {
        let place = s.admin_place(bot, s.chat_id, ws).await.unwrap();
        assert_eq!(place.access, StationAccess::Admin);
    }
    let list = s.admin("stations", Value::Null).await;
    assert!(
        list.contains(&st(ws)) && list.contains(&st(second)),
        "{list}"
    );
}

#[tokio::test]
async fn admin_bot_does_not_enter_other_stations_from_project_chat() {
    let s = fixture("Готово").await;
    let bot = s.admin_bot("ops").await;
    let ours = s.station("build").await;
    let other = s.other_project("shop").await;
    let nobodys = ready_station(&s.chat, "spare").await;
    for (chat_id, closed) in [
        (s.chat_id, [other.ws, nobodys]),
        (other.chat_id, [ours, nobodys]),
    ] {
        let list = s.admin_in(chat_id, "stations", Value::Null).await;
        for ws in closed {
            let refused = s.admin_place(bot, chat_id, ws).await.err().unwrap();
            assert!(refused.contains("командам проекта этого чата"), "{refused}");
            assert!(!list.contains(&st(ws)), "{list}");
            // И никаким другим инструментом станций.
            for tool in crate::workstation::STATION_TOOLS {
                // Эти говорят о самом проекте, а не о станции.
                if ["stations", "published_apps"].contains(tool) {
                    continue;
                }
                let args = json!({
                    "station": st(ws), "agent": "bob", "folder": "/work", "name": "MODE",
                    "description": "моё", "port": 3000
                });
                let refused = s.admin_in(chat_id, tool, args).await;
                assert!(refused.starts_with("Отказ"), "{tool}: {refused}");
            }
        }
    }
    assert_eq!(s.station_log(), "");
}

/// Ничья станция появляется в списке раньше, чем её кому-то выделят.
#[tokio::test]
async fn no_agent_works_on_station_without_team() {
    let s = fixture("Готово").await;
    let bot = s.admin_bot("ops").await;
    let ws = ready_station(&s.chat, "spare").await;
    // Даже если папка на ней осталась от прежних времён.
    s.chat.grant_folder(ws, s.bob, "/work").await.unwrap();
    for (user, is_admin) in [(s.alice, false), (s.bob, false), (bot, true)] {
        let stations = s.runtime.stations_for(caller(user, s.chat_id), is_admin);
        assert!(stations.place(st(ws)).await.is_err(), "{user}");
        assert!(stations.mcp_place().await.is_err(), "{user}");
        let list = text(stations.call("stations".into(), Value::Null).await);
        assert!(!list.contains(&st(ws)), "{list}");
    }
    assert_eq!(s.station_log(), "");
}

#[tokio::test]
async fn admin_bot_publishes_project_apps_only_from_stations_of_its_teams() {
    let s = fixture("Готово").await;
    let ours = s.station("build").await;
    let other = s.other_project("shop").await;
    let app = |ws: i64| json!({"station": st(ws), "port": 3001, "name": "demo"});
    let refused = s.admin("publish_app", app(other.ws)).await;
    assert!(refused.contains("командам проекта этого чата"), "{refused}");
    assert_eq!(s.platform.publications().await.unwrap(), []);
    let done = s.admin("publish_app", app(ours)).await;
    assert!(done.contains("http://demo.app.localhost"), "{done}");
    let published = s.platform.publications().await.unwrap();
    assert_eq!(
        (published[0].project_id, published[0].workstation_id),
        (s.project, ours)
    );
}

// === Скиллы ===

#[tokio::test]
async fn in_project_chat_admin_bot_uses_skills_assigned_to_it() {
    let s = fixture("Готово").await;
    let bot = s.admin_bot("ops").await;
    let text = "Ставь node через nvm";
    let skill = s
        .platform
        .create_capability(CapabilityKind::Skill, "node", text, ALICE);
    skill.await.unwrap();
    let agent = s.platform.admin_bot().await.unwrap().unwrap();
    let spec = AgentSpec {
        skills: vec!["node".into()],
        ..agent_spec(bot)
    };
    s.platform.update_agent(agent.id, &spec).await.unwrap();
    let (api_url, bodies) = mock_llm(vec!["Готово"]).await;
    use_llm(&s.platform, "seen", api_url).await;
    let asked = s.say(s.bob, "@ops поставь node").await;
    assert!(s.handle(asked.id).await);
    let prompt = bodies.lock().unwrap()[0]["messages"][0]["content"].to_string();
    assert!(prompt.contains(text), "{prompt}");
}

// === Занятый бот-админ ===

/// Два проекта, и на каждый ответ LLM уходит `delay_ms`; возвращает счётчик пика
/// одновременных запросов.
async fn slow_admin_bot(delay_ms: u64) -> (Stand, OtherProject, Arc<AtomicUsize>) {
    let s = fixture("Готово").await;
    let (api_url, peak) = mock_llm_slow(delay_ms).await;
    use_llm(&s.platform, "slow", api_url).await;
    s.admin_bot("ops").await;
    let other = s.other_project("shop").await;
    (s, other, peak)
}

#[tokio::test]
async fn while_admin_bot_is_busy_in_one_project_it_answers_in_another() {
    let (s, other, peak) = slow_admin_bot(150).await;
    let here = s.say(s.bob, "@ops поставь node").await;
    let there = say(&s.chat, other.chat_id, other.owner, "@ops что со станцией?").await;
    let (a, b) = tokio::join!(s.handle(here.id), s.handle(there.id));
    assert!(a && b);
    assert_eq!(peak.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn admin_bot_does_requests_of_one_project_one_by_one() {
    let (s, _, peak) = slow_admin_bot(100).await;
    // Из разных чатов проекта: станции у них общие.
    let another = s.chat.open_session(s.project, None, s.alice).await;
    let first = s.say(s.bob, "@ops поставь node").await;
    let second = say(&s.chat, another.unwrap().id, s.alice, "@ops убери node").await;
    let (a, b) = tokio::join!(s.handle(first.id), s.handle(second.id));
    assert!(a && b);
    assert_eq!(peak.load(Ordering::SeqCst), 1);
}
