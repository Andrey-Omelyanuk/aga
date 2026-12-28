//! Планы в API: кто их видит, кто отменяет и что остаётся без чата.

use super::chat::{centrifuge_at, mock_centrifugo};
use super::private_chat::private_chat;
use super::*;
use crate::platform::{Actor, Request as Asked};

/// Агент backend по просьбе bob составил в чате план «Оплата» с пунктом «форма».
async fn planned(state: &AppState, project: i64, chat: i64) -> i64 {
    let bob = crate::testing::human(&state.chat_store, &uuid::Uuid::new_v4().to_string()).await;
    let message = crate::testing::say(&state.chat_store, chat, bob, "составь план").await;
    let request = Asked {
        asked_by_name: "bob".into(),
        asked_at: message.created_at,
        chat_id: chat,
        message_id: message.id,
    };
    let agent = Actor {
        id: 900,
        name: "backend",
    };
    let items = ["форма".to_string()];
    let store = &state.platform;
    let plan = store.create_plan(project, "Оплата", &items, agent, &request);
    plan.await.unwrap()
}

/// Проект alice, чат по нему и план в этом чате.
async fn project_with_plan(state: &AppState) -> (i64, i64, i64) {
    let (project, chat) = project_with_session(state).await;
    let plan = planned(state, project, chat).await;
    (project, chat, plan)
}

async fn plans(client: &Client, query: &str) -> Vec<Value> {
    let (status, body) = client.get(format!("/plans{query}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

fn ids(plans: &[Value]) -> Vec<i64> {
    plans.iter().map(|p| p["id"].as_i64().unwrap()).collect()
}

async fn cancel(client: &Client, plan: i64) -> (StatusCode, String) {
    let uri = format!("/plans/{plan}/cancel");
    client.post(uri, json!({})).await
}

async fn history(client: &Client, plan: i64) -> Vec<Value> {
    let (status, body) = client.get(format!("/plans/{plan}/history")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn member_of_project_team_cancels_open_plan() {
    let state = test_state(true).await;
    let (_, _, plan) = project_with_plan(&state).await;
    let alice = alice(&state);
    assert_eq!(plans(&alice, "").await[0]["can_cancel"], true);
    let (status, body) = cancel(&alice, plan).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed = plans(&alice, "").await.remove(0);
    assert_eq!(listed["state"], "cancelled");
    assert_eq!(listed["can_cancel"], false);
    // Второй раз отменять нечего.
    let (status, reason) = cancel(&alice, plan).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(reason.contains("уже закрыт"), "{reason}");
}

#[tokio::test]
async fn plan_history_shows_who_cancelled_it_by_button() {
    let state = test_state(true).await;
    let (_, _, plan) = project_with_plan(&state).await;
    let alice = alice(&state);
    cancel(&alice, plan).await;
    let edit = history(&alice, plan).await.remove(0);
    assert_eq!(edit["action"], "cancelled");
    assert_eq!(edit["actor_name"], "alice");
    // Просьбы не было: человек сделал это сам.
    assert_eq!(edit["asked_by_name"], Value::Null);
    assert_eq!(plans(&alice, "").await[0]["cancelled_by"], "alice");
}

/// Других правок у человека нет: ни создать, ни изменить пункты, ни закрыть
/// сделанным.
#[tokio::test]
async fn api_only_cancels_plans() {
    let state = test_state(true).await;
    let (project, _, plan) = project_with_plan(&state).await;
    let admin = admin(&state);
    let body = json!({ "project_id": project, "title": "Мой", "state": "done" });
    let created = admin.post("/plans", body.clone()).await.0;
    assert_eq!(created, StatusCode::METHOD_NOT_ALLOWED);
    for method in ["PATCH", "PUT", "POST", "DELETE"] {
        for part in ["", "/items", "/done", "/reopen"] {
            let uri = format!("/plans/{plan}{part}");
            let (status, _) = admin.send_json(method, &uri, body.clone()).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
        }
    }
    assert_eq!(plans(&admin, "").await[0]["state"], "open");
}

#[tokio::test]
async fn plan_is_shown_in_every_chat_where_it_was_created_or_extended() {
    let state = test_state(true).await;
    let (project, chat, plan) = project_with_plan(&state).await;
    let alice = alice(&state);
    let (second, third) = (alice.session(project).await, alice.session(project).await);
    let edits = [(second, true), (third, false)];
    for (chat, adds) in edits {
        // Дополнили из нити: план — у её корневого чата.
        let bob = crate::testing::human(&state.chat_store, &format!("b{chat}")).await;
        let message = crate::testing::say(&state.chat_store, chat, bob, "оплата").await;
        let thread = crate::testing::start_thread(&state.chat_store, message.id, bob, "т", "б");
        let (thread, first) = thread.await;
        let request = Asked {
            asked_by_name: "bob".into(),
            asked_at: first.created_at,
            chat_id: thread.id,
            message_id: first.id,
        };
        let item = plans(&alice, "").await[0]["items"][0]["id"].as_i64();
        let changes = crate::platform::PlanChanges {
            add: if adds { vec!["чек".into()] } else { vec![] },
            done: if adds {
                vec![]
            } else {
                item.into_iter().collect()
            },
            ..Default::default()
        };
        let agent = Actor {
            id: 900,
            name: "backend",
        };
        let changed = state.platform.change_plan(plan, &changes, agent, &request);
        changed.await.unwrap();
    }
    for chat in [chat, second] {
        let shown = plans(&alice, &format!("?chat={chat}")).await;
        assert_eq!(ids(&shown), [plan]);
    }
    // Отметить пункт — не дополнить: здесь о плане только упомянули.
    assert!(plans(&alice, &format!("?chat={third}")).await.is_empty());
}

#[tokio::test]
async fn plan_change_is_announced_to_every_chat_that_shows_it() {
    let mut state = test_state(true).await;
    let (api_url, events) = mock_centrifugo().await;
    state.centrifuge = centrifuge_at(api_url);
    let (_, chat, plan) = project_with_plan(&state).await;
    events.lock().await.clear();
    cancel(&alice(&state), plan).await;
    let expected = json!({ "type": "chat", "action": "plan_changed", "chat_id": chat });
    let events = events.lock().await;
    assert_eq!(*events, [("common".to_string(), expected)]);
}

/// Удалить чат API пока не умеет, но план на него не рассчитывает.
async fn delete_chat(state: &AppState, chat: i64) {
    let pool = state.chat_store.pool();
    for sql in [
        "DELETE FROM chat_participants WHERE chat_id = ?",
        "DELETE FROM messages WHERE chat_id = ?",
        "DELETE FROM sessions WHERE chat_id = ?",
        "DELETE FROM chats WHERE id = ?",
    ] {
        sqlx::query(sql).bind(chat).execute(pool).await.unwrap();
    }
}

#[tokio::test]
async fn plan_stays_when_chat_where_it_was_created_is_deleted() {
    let state = test_state(true).await;
    let (_, chat, plan) = project_with_plan(&state).await;
    delete_chat(&state, chat).await;
    let alice = alice(&state);
    let listed = plans(&alice, "").await.remove(0);
    assert_eq!(listed["id"], plan);
    // Кто попросил, видно и без чата; ссылки на него нет.
    let item = &listed["items"][0];
    assert_eq!(item["asked_by_name"], "bob");
    assert_eq!(item["chat_id"], Value::Null);
    let edit = history(&alice, plan).await.remove(0);
    assert_eq!(edit["asked_by_name"], "bob");
    assert_eq!(edit["chat_id"], Value::Null);
    // И отменить его можно.
    assert_eq!(cancel(&alice, plan).await.0, StatusCode::OK);
}

#[tokio::test]
async fn plans_page_lists_plans_of_all_projects_open_first() {
    let state = test_state(true).await;
    let (_, _, first) = project_with_plan(&state).await;
    let alice = alice(&state);
    let mut created = vec![first];
    for name in ["second", "third"] {
        let project = alice.project(name, alice.team().await).await;
        let chat = alice.session(project).await;
        created.push(planned(&state, project, chat).await);
    }
    cancel(&alice, created[2]).await;
    let listed = plans(&alice, "").await;
    assert_eq!(ids(&listed), [created[1], created[0], created[2]]);
}

#[tokio::test]
async fn plans_are_filtered_by_project_and_state() {
    let state = test_state(true).await;
    let (project, chat, open) = project_with_plan(&state).await;
    let cancelled = planned(&state, project, chat).await;
    let alice = alice(&state);
    cancel(&alice, cancelled).await;
    let other = alice.project("other", alice.team().await).await;
    let foreign = planned(&state, other, alice.session(other).await).await;
    for (query, expected) in [
        (format!("?project={project}"), vec![open, cancelled]),
        (format!("?project={other}"), vec![foreign]),
        ("?state=open".into(), vec![foreign, open]),
        ("?state=cancelled".into(), vec![cancelled]),
        ("?state=done".into(), vec![]),
        (format!("?project={project}&state=open"), vec![open]),
    ] {
        assert_eq!(ids(&plans(&alice, &query).await), expected, "{query}");
    }
}

#[tokio::test]
async fn participant_outside_project_teams_sees_its_plans() {
    let state = test_state(true).await;
    let (_, _, plan) = project_with_plan(&state).await;
    let carol = participant(&state, "carol");
    let listed = plans(&carol, "").await;
    assert_eq!(ids(&listed), [plan]);
    assert_eq!(listed[0]["can_cancel"], false);
    assert_eq!(history(&carol, plan).await.len(), 2);
}

#[tokio::test]
async fn participant_outside_project_teams_does_not_cancel_plan() {
    let state = test_state(true).await;
    let (_, _, plan) = project_with_plan(&state).await;
    let (status, _) = cancel(&participant(&state, "carol"), plan).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(plans(&alice(&state), "").await[0]["state"], "open");
}

#[tokio::test]
async fn plans_of_frozen_project_are_not_cancelled() {
    let state = test_state(true).await;
    let (project, _, plan) = project_with_plan(&state).await;
    let frozen = state.platform.set_project_frozen(project, true).await;
    frozen.unwrap();
    for client in [alice(&state), admin(&state)] {
        assert_eq!(plans(&client, "").await[0]["can_cancel"], false);
        let (status, reason) = cancel(&client, plan).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(reason.contains("заморожен"), "{reason}");
    }
}

#[tokio::test]
async fn only_admins_see_plans_of_cluster_project() {
    let state = test_state(true).await;
    let (chat, _) = private_chat(&state).await;
    let project = cluster_project(&state).await;
    let plan = planned(&state, project, chat).await;
    let (admin, alice) = (admin(&state), alice(&state));
    assert_eq!(ids(&plans(&admin, "").await), [plan]);
    assert_eq!(history(&admin, plan).await.len(), 2);
    for query in [
        "".into(),
        format!("?project={project}"),
        format!("?chat={chat}"),
    ] {
        assert!(plans(&alice, &query).await.is_empty(), "{query}");
    }
    let (status, _) = alice.get(format!("/plans/{plan}/history")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(cancel(&alice, plan).await.0, StatusCode::NOT_FOUND);
    assert_eq!(cancel(&admin, plan).await.0, StatusCode::OK);
}
