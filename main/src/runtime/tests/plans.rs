//! Планы: что с ними делает агент, кто попросил и что видно в следующих прогонах.

use super::settings_chat::{calls, private};
use super::stations::text;
use super::*;
use crate::platform::{Plan, PlanAction, PlanEntry, PlanFilter, PlanState};
use crate::testing::Bodies;
use crate::workstation::Stations;

impl Stand {
    /// Инструмент планов, который агент alice вызвал в ответ на сообщение.
    async fn plan_tool(&self, asked: &Message, tool: &str, args: Value) -> String {
        let caller = Caller {
            user_id: self.alice,
            chat_id: asked.chat_id,
            trigger_id: asked.id,
        };
        let stations = self.runtime.stations_for(caller, false);
        text(stations.call(tool.to_string(), args).await)
    }

    async fn plans(&self) -> Vec<Plan> {
        self.platform.plans(PlanFilter::default()).await.unwrap()
    }

    async fn only_plan(&self) -> Plan {
        let mut plans = self.plans().await;
        assert_eq!(plans.len(), 1);
        plans.pop().unwrap()
    }

    /// План «Оплата» с пунктами «форма» и «чек» по просьбе bob; его просьба.
    async fn payment_plan(&self) -> (Plan, Message) {
        let asked = self.say(self.bob, "@alice составь план оплаты").await;
        let args = json!({"title": "Оплата", "items": ["форма", "чек"]});
        let created = self.plan_tool(&asked, "create_plan", args).await;
        assert!(created.contains("«Оплата» — открыт"), "{created}");
        (self.only_plan().await, asked)
    }

    /// Последняя правка плана.
    async fn last_edit(&self, plan: &Plan) -> PlanEntry {
        let history = self.platform.plan_history(plan.row.id).await.unwrap();
        history.into_iter().next().unwrap()
    }

    /// Сессия того же проекта.
    async fn another_chat(&self) -> i64 {
        let chat = self
            .chat
            .open_session(self.project, Some("другой"), self.bob);
        chat.await.unwrap().id
    }

    async fn cancel_by_button(&self, plan: &Plan) {
        let bob = Actor {
            id: self.bob,
            name: "bob",
        };
        let cancelled = self.platform.close_plan(plan.row.id, false, bob, None);
        cancelled.await.unwrap();
    }
}

fn texts(plan: &Plan) -> Vec<&str> {
    plan.items.iter().map(|i| i.text.as_str()).collect()
}

pub(super) fn system_prompt(bodies: &Bodies) -> String {
    let bodies = bodies.lock().unwrap();
    let messages = bodies.last().unwrap()["messages"].clone();
    messages[0]["content"].as_str().unwrap().to_string()
}

/// LLM стенда, чьи запросы видны тесту.
pub(super) async fn watched_llm(s: &Stand) -> Bodies {
    let (url, bodies) = mock_llm(vec!["Готово"]).await;
    use_llm(&s.platform, "watched", url).await;
    bodies
}

#[tokio::test]
async fn on_request_agent_creates_plan_with_title_and_items() {
    let args = json!({"title": "Оплата картой", "items": ["форма", "чек на почту"]});
    let s = fixture_seq(vec![calls("create_plan", args), "Составил"]).await;
    let asked = s.say(s.bob, "@alice составь план").await;
    assert!(s.handle(asked.id).await);
    let plan = s.only_plan().await;
    assert_eq!(plan.row.title, "Оплата картой");
    assert_eq!(plan.row.state, PlanState::Open);
    assert_eq!(plan.row.project_id, s.project);
    assert_eq!(texts(&plan), ["форма", "чек на почту"]);
    assert_eq!(s.last().await.body, "Составил");
}

#[tokio::test]
async fn plan_without_title_or_items_is_not_created() {
    let s = fixture("Готово").await;
    let asked = s.say(s.bob, "@alice составь план").await;
    for args in [
        json!({"items": ["форма"]}),
        json!({"title": "Оплата", "items": []}),
        json!({"title": "Оплата", "items": "форма"}),
        json!({"title": "Оплата", "items": [" "]}),
    ] {
        let refused = s.plan_tool(&asked, "create_plan", args).await;
        assert!(refused.starts_with("Отказ:"), "{refused}");
    }
    assert!(s.plans().await.is_empty());
}

#[tokio::test]
async fn agent_adds_edits_and_removes_items_of_open_plan() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let (form, receipt) = (plan.items[0].id, plan.items[1].id);
    let args = json!({
        "plan": plan.row.id,
        "add": ["возврат денег"],
        // Номер модель пишет и строкой.
        "change": [{"item": form.to_string(), "text": "форма с картой"}],
        "remove": [receipt]
    });
    let changed = s.plan_tool(&asked, "update_plan", args).await;
    assert!(
        changed.contains(&format!("[ ] {form}. форма с картой")),
        "{changed}"
    );
    assert_eq!(
        texts(&s.only_plan().await),
        ["форма с картой", "возврат денег"]
    );
}

#[tokio::test]
async fn wrong_item_number_changes_nothing() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let args = json!({"title": "Второй", "items": ["чужой пункт"]});
    s.plan_tool(&asked, "create_plan", args).await;
    let other = s.plans().await.remove(0);
    let args = json!({"plan": plan.row.id, "add": ["ещё"], "done": [other.items[0].id]});
    let refused = s.plan_tool(&asked, "update_plan", args).await;
    assert!(refused.contains("в этом плане нет"), "{refused}");
    let plan = s.platform.plan(plan.row.id).await.unwrap().unwrap();
    assert_eq!(texts(&plan), ["форма", "чек"]);
}

#[tokio::test]
async fn agent_extends_plan_from_another_chat_of_same_project() {
    let s = fixture("Готово").await;
    let (plan, _) = s.payment_plan().await;
    let chat = s.another_chat().await;
    let asked = say(&s.chat, chat, s.bob, "@alice добавь возврат").await;
    let args = json!({"plan": plan.row.id, "add": ["возврат"]});
    s.plan_tool(&asked, "update_plan", args).await;
    let plan = s.only_plan().await;
    assert_eq!(texts(&plan), ["форма", "чек", "возврат"]);
    let chats: Vec<_> = plan.items.iter().map(|i| i.chat_id).collect();
    assert_eq!(chats, [Some(s.chat_id), Some(s.chat_id), Some(chat)]);
}

#[tokio::test]
async fn agent_does_not_see_or_change_plan_of_another_project() {
    let s = fixture("Готово").await;
    let (plan, _) = s.payment_plan().await;
    let project = s.platform.create_project("чужой", s.team().await).await;
    let chat = s.chat.open_session(project.unwrap(), None, s.bob).await;
    let asked = say(&s.chat, chat.unwrap().id, s.bob, "@alice планы?").await;
    let list = s.plan_tool(&asked, "plans", json!({})).await;
    assert_eq!(list, "Открытых планов у проекта нет.");
    let args = json!({"plan": plan.row.id, "result": "done"});
    let refused = s.plan_tool(&asked, "close_plan", args).await;
    assert!(refused.contains("в этом проекте нет"), "{refused}");
    assert_eq!(s.only_plan().await.row.state, PlanState::Open);
}

#[tokio::test]
async fn agent_marks_item_done() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let form = plan.items[0].id;
    let done = json!({"plan": plan.row.id, "done": [form]});
    let changed = s.plan_tool(&asked, "update_plan", done.clone()).await;
    assert!(changed.contains("сделано 1 из 2"), "{changed}");
    let marks: Vec<bool> = s.only_plan().await.items.iter().map(|i| i.done).collect();
    assert_eq!(marks, [true, false]);
    // Повторная отметка — не правка.
    s.plan_tool(&asked, "update_plan", done).await;
    let history = s.platform.plan_history(plan.row.id).await.unwrap();
    let marked = history.iter().filter(|e| e.action == PlanAction::ItemDone);
    assert_eq!(marked.count(), 1);
}

#[tokio::test]
async fn agent_removes_mark_from_item_that_turned_out_not_done() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let form = plan.items[0].id;
    for field in ["done", "undone"] {
        let args = json!({"plan": plan.row.id, field: [form]});
        s.plan_tool(&asked, "update_plan", args).await;
    }
    assert!(s.only_plan().await.items.iter().all(|i| !i.done));
    assert_eq!(s.last_edit(&plan).await.action, PlanAction::ItemUndone);
}

#[tokio::test]
async fn agent_closes_plan_as_done() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let done: Vec<i64> = plan.items.iter().map(|i| i.id).collect();
    let args = json!({"plan": plan.row.id, "done": done});
    s.plan_tool(&asked, "update_plan", args).await;
    let args = json!({"plan": plan.row.id, "result": "done"});
    let closed = s.plan_tool(&asked, "close_plan", args).await;
    assert!(closed.contains("— сделан, сделано 2 из 2"), "{closed}");
    let plan = s.only_plan().await;
    assert_eq!(plan.row.state, PlanState::Done);
    assert!(plan.row.closed_at.is_some());
}

#[tokio::test]
async fn agent_closes_plan_as_cancelled() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let args = json!({"plan": plan.row.id, "result": "cancelled"});
    s.plan_tool(&asked, "close_plan", args).await;
    let plan = s.only_plan().await;
    assert_eq!(plan.row.state, PlanState::Cancelled);
    // Это не отмена кнопкой: человека, который её нажал, нет.
    assert_eq!(plan.row.cancelled_by, None);
}

#[tokio::test]
async fn plan_with_unmarked_items_may_be_closed_as_done() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let args = json!({"plan": plan.row.id, "result": "done"});
    s.plan_tool(&asked, "close_plan", args).await;
    let plan = s.only_plan().await;
    assert_eq!(plan.row.state, PlanState::Done);
    assert!(plan.items.iter().all(|i| !i.done));
}

#[tokio::test]
async fn items_of_closed_plan_do_not_change() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let id = plan.row.id;
    let close = json!({"plan": id, "result": "done"});
    s.plan_tool(&asked, "close_plan", close.clone()).await;
    let item = plan.items[0].id;
    for args in [
        json!({"plan": id, "add": ["ещё"]}),
        json!({"plan": id, "change": [{"item": item, "text": "другое"}]}),
        json!({"plan": id, "remove": [item]}),
        json!({"plan": id, "done": [item]}),
    ] {
        let refused = s.plan_tool(&asked, "update_plan", args).await;
        assert!(refused.contains("закрытый план не меняется"), "{refused}");
    }
    // И второй раз его не закрыть.
    let refused = s.plan_tool(&asked, "close_plan", close).await;
    assert!(refused.starts_with("Отказ:"), "{refused}");
    let plan = s.only_plan().await;
    assert_eq!(texts(&plan), ["форма", "чек"]);
    assert!(plan.items.iter().all(|i| !i.done));
}

#[tokio::test]
async fn agent_opens_closed_plan_again() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let id = plan.row.id;
    let args = json!({"plan": id, "done": [plan.items[0].id]});
    s.plan_tool(&asked, "update_plan", args).await;
    for result in ["done", "cancelled"] {
        let close = json!({"plan": id, "result": result});
        s.plan_tool(&asked, "close_plan", close).await;
        s.plan_tool(&asked, "reopen_plan", json!({"plan": id}))
            .await;
        let plan = s.only_plan().await;
        assert_eq!(plan.row.state, PlanState::Open);
        assert_eq!(plan.row.closed_at, None);
        assert!(plan.items[0].done);
    }
    let changed = json!({"plan": id, "add": ["возврат"]});
    s.plan_tool(&asked, "update_plan", changed).await;
    assert_eq!(s.only_plan().await.items.len(), 3);
}

#[tokio::test]
async fn cancelling_plan_by_button_does_not_stop_work_agent_has_started() {
    let s = fixture("Готово").await;
    let (plan, _) = s.payment_plan().await;
    // Модель отвечает вызовом, а план к этому времени уже отменили.
    let (platform, id, bob) = (s.platform.clone(), plan.row.id, s.bob);
    let (url, _) = mock_llm_with(move |body| {
        let platform = platform.clone();
        async move {
            let answered = body["messages"].as_array().unwrap().last().unwrap().clone();
            if answered["role"] == "tool" {
                let text = answered["content"].as_str().unwrap();
                return json!({"role": "assistant", "content": format!("Доделал. {text}")});
            }
            let actor = Actor {
                id: bob,
                name: "bob",
            };
            let cancelled = platform.close_plan(id, false, actor, None);
            cancelled.await.unwrap();
            let args = json!({"plan": id, "add": ["возврат"]});
            serde_json::from_str(calls("update_plan", args)).unwrap()
        }
    })
    .await;
    use_llm(&s.platform, "slow", url).await;
    let asked = s.say(s.bob, "@alice делай").await;
    assert!(s.handle(asked.id).await);
    let reply = s.last().await.body;
    assert!(reply.starts_with("Доделал."), "{reply}");
    // Агент узнаёт, что план отменил человек и сам его открывать не нужно.
    assert!(reply.contains("отменил человек (bob)"), "{reply}");
    assert!(
        reply.contains("Без просьбы человека его не открывай"),
        "{reply}"
    );
}

#[tokio::test]
async fn item_tells_who_asked_for_it_and_when() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    for item in &plan.items {
        assert_eq!(item.asked_by_name, "bob");
        assert_eq!(item.asked_at, asked.created_at);
    }
}

/// bob просит бота, тот передаёт работу агенту alice, а между ними пишет carol:
/// ближайший человек — не тот, кто просил.
#[tokio::test]
async fn item_of_request_passed_by_another_bot_names_person_who_wrote_it() {
    let args = json!({"title": "Оплата", "items": ["форма"]});
    let answers = vec![
        "@alice составь план оплаты",
        calls("create_plan", args),
        "Составил",
    ];
    let s = fixture_seq(answers).await;
    let bot = s.chat.create_bot("duty").await.unwrap();
    s.platform.create_agent(&agent_spec(bot)).await.unwrap();
    let carol = human(&s.chat, "carol").await;
    let team = s.team().await;
    for (user, name) in [(bot, "duty"), (carol, "carol")] {
        let added = s.platform.add_team_member(team, user, name, by(1)).await;
        added.unwrap();
    }
    let asked = s.say(s.bob, "@duty нужна оплата картой").await;
    s.say(carol, "а я пока про цвета").await;
    assert!(s.handle(asked.id).await);
    let passed = s.last().await;
    assert_eq!((passed.author_id, passed.origin.as_str()), (bot, "agent"));
    assert!(s.handle(passed.id).await);
    let plan = s.only_plan().await;
    let item = &plan.items[0];
    assert_eq!(item.asked_by_name, "bob");
    assert_eq!(item.asked_at, asked.created_at);
    // А открывается сообщение, по которому план и составили.
    assert_eq!(item.message_id, passed.id);
}

/// Записи о том, на что отвечал агент, нет — человека ищут по чату выше.
#[tokio::test]
async fn person_is_found_above_when_message_of_agent_has_no_trigger() {
    let s = fixture("Готово").await;
    let bot = s.chat.create_bot("duty").await.unwrap();
    let asked = s.say(s.bob, "нужна оплата").await;
    let passed = agent_says(&s.chat, s.chat_id, bot, "@alice составь план").await;
    // Нить начал бот: его первое сообщение помечено как набранное.
    let (_, first) = start_thread(&s.chat, passed.id, bot, "Оплата", "@alice, план").await;
    for message in [&passed, &first] {
        let request = s.chat.request_of(message.id).await.unwrap().unwrap();
        assert_eq!(request.id, asked.id);
    }
}

#[tokio::test]
async fn item_from_thread_leads_to_message_of_that_thread() {
    let args = json!({"title": "Оплата", "items": ["форма"]});
    let s = fixture_seq(vec![calls("create_plan", args), "Составил"]).await;
    let message = s.say(s.bob, "оплата").await;
    let (_, first) = start_thread(&s.chat, message.id, s.bob, "План", "@alice план").await;
    assert!(s.handle(first.id).await);
    let item = &s.only_plan().await.items[0];
    // Чат — корневой, а сообщение — из нити: по нему страница её и откроет.
    assert_eq!(item.chat_id, Some(s.chat_id));
    assert_eq!(item.message_id, first.id);
}

#[tokio::test]
async fn plan_history_shows_every_edit_who_asked_which_agent_did_it_and_in_which_chat() {
    let s = fixture("Готово").await;
    let (plan, first) = s.payment_plan().await;
    let id = plan.row.id;
    let chat = s.another_chat().await;
    let asked = say(&s.chat, chat, s.bob, "@alice поправь план").await;
    let (form, receipt) = (plan.items[0].id, plan.items[1].id);
    for (tool, args) in [
        ("update_plan", json!({"plan": id, "add": ["возврат"]})),
        (
            "update_plan",
            json!({"plan": id, "change": [{"item": form, "text": "форма карты"}]}),
        ),
        ("update_plan", json!({"plan": id, "done": [form]})),
        ("update_plan", json!({"plan": id, "undone": [form]})),
        ("update_plan", json!({"plan": id, "remove": [receipt]})),
        ("close_plan", json!({"plan": id, "result": "done"})),
        ("reopen_plan", json!({"plan": id})),
        ("close_plan", json!({"plan": id, "result": "cancelled"})),
    ] {
        s.plan_tool(&asked, tool, args).await;
    }
    let mut history = s.platform.plan_history(id).await.unwrap();
    history.reverse();
    let edits: Vec<_> = history
        .iter()
        .map(|e| (e.action, e.detail.as_str()))
        .collect();
    assert_eq!(
        edits,
        [
            (PlanAction::Created, "Оплата"),
            (PlanAction::ItemAdded, "форма"),
            (PlanAction::ItemAdded, "чек"),
            (PlanAction::ItemAdded, "возврат"),
            (PlanAction::ItemChanged, "форма → форма карты"),
            (PlanAction::ItemDone, "форма карты"),
            (PlanAction::ItemUndone, "форма карты"),
            (PlanAction::ItemRemoved, "чек"),
            (PlanAction::Done, ""),
            (PlanAction::Reopened, ""),
            (PlanAction::Cancelled, ""),
        ]
    );
    for (i, entry) in history.iter().enumerate() {
        let from = if i < 3 { &first } else { &asked };
        assert_eq!(entry.asked_by_name.as_deref(), Some("bob"));
        assert_eq!(entry.actor_name, "alice");
        assert_eq!(entry.chat_id, Some(from.chat_id));
        assert_eq!(entry.message_id, Some(from.id));
        let title = if i < 3 {
            "сессия"
        } else {
            "другой"
        };
        assert_eq!(entry.chat_title.as_deref(), Some(title));
    }
}

#[tokio::test]
async fn removed_item_stays_in_plan_history() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let args = json!({"plan": plan.row.id, "remove": [plan.items[1].id]});
    s.plan_tool(&asked, "update_plan", args).await;
    assert_eq!(texts(&s.only_plan().await), ["форма"]);
    let removed = s.last_edit(&plan).await;
    assert_eq!(
        (removed.action, removed.detail.as_str()),
        (PlanAction::ItemRemoved, "чек")
    );
}

#[tokio::test]
async fn agent_sees_open_plans_of_chat_even_when_start_of_discussion_is_out_of_its_sight() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let args = json!({"plan": plan.row.id, "done": [plan.items[0].id]});
    s.plan_tool(&asked, "update_plan", args).await;
    for _ in 0..30 {
        s.say(s.bob, &"обсуждаем дальше ".repeat(60)).await;
    }
    let bodies = watched_llm(&s).await;
    let question = s.say(s.bob, "@alice что осталось?").await;
    assert!(s.handle(question.id).await);
    let request = bodies.lock().unwrap().last().unwrap().to_string();
    assert!(!request.contains("составь план оплаты"));
    let prompt = system_prompt(&bodies);
    let (form, receipt) = (plan.items[0].id, plan.items[1].id);
    let shown = format!(
        "Открытые планы этого чата:\nПлан #{} «Оплата» — открыт, сделано 1 из 2\n  \
         [x] {form}. форма\n  [ ] {receipt}. чек",
        plan.row.id
    );
    assert!(prompt.contains(&shown), "{prompt}");
}

#[tokio::test]
async fn agent_sees_only_titles_of_open_plans_from_other_chats_and_no_closed_ones() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    let args = json!({"title": "Старый", "items": ["давно"]});
    s.plan_tool(&asked, "create_plan", args).await;
    let old = s.plans().await.remove(0);
    s.cancel_by_button(&old).await;
    let bodies = watched_llm(&s).await;
    let chat = s.another_chat().await;
    let question = say(&s.chat, chat, s.bob, "@alice что в работе?").await;
    assert!(s.handle(question.id).await);
    let prompt = system_prompt(&bodies);
    let title = format!(
        "Другие открытые планы проекта:\nПлан #{} «Оплата»",
        plan.row.id
    );
    assert!(prompt.contains(&title), "{prompt}");
    assert!(!prompt.contains("[ ]"), "{prompt}");
    assert!(!prompt.contains("Старый"), "{prompt}");
    // Закрытый агент находит инструментом — чтобы открыть, если попросят.
    let list = s.plan_tool(&question, "plans", json!({})).await;
    assert!(list.contains("«Старый» — отменил человек (bob)"), "{list}");
}

#[tokio::test]
async fn archiving_chat_does_not_close_its_plans() {
    let s = fixture("Готово").await;
    s.payment_plan().await;
    s.chat.archive_chat(s.chat_id, s.alice).await.unwrap();
    let plan = s.only_plan().await;
    assert_eq!(plan.row.state, PlanState::Open);
    assert_eq!(plan.items[0].chat_id, Some(s.chat_id));
}

#[tokio::test]
async fn agent_does_not_change_plans_of_frozen_project() {
    let s = fixture("Готово").await;
    let (plan, asked) = s.payment_plan().await;
    // Заморозили, пока агент работал: новых прогонов в таком проекте нет.
    s.platform
        .set_project_frozen(s.project, true)
        .await
        .unwrap();
    let id = plan.row.id;
    for (tool, args) in [
        ("create_plan", json!({"title": "Ещё", "items": ["а"]})),
        ("update_plan", json!({"plan": id, "add": ["ещё"]})),
        ("close_plan", json!({"plan": id, "result": "done"})),
        ("reopen_plan", json!({"plan": id})),
    ] {
        let refused = s.plan_tool(&asked, tool, args).await;
        assert!(refused.contains("заморожен"), "{tool}: {refused}");
    }
    let plan = s.only_plan().await;
    assert_eq!((plan.row.state, plan.items.len()), (PlanState::Open, 2));
}

#[tokio::test]
async fn admin_bot_keeps_plans_of_settings_project() {
    let args = json!({"title": "Копии", "items": ["расписание"]});
    let p = private(vec![calls("create_plan", args), "Составил"]).await;
    let bodies = {
        assert!(p.ask("составь план копий").await);
        watched_llm(&p.stand).await
    };
    let plan = p.stand.only_plan().await;
    assert_eq!(plan.row.project_id, p.project);
    assert_eq!(plan.items[0].asked_by_name, "boss");
    assert!(p.ask("что дальше?").await);
    let prompt = system_prompt(&bodies);
    assert!(prompt.contains("«Копии» — открыт"), "{prompt}");
}
