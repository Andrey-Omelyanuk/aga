//! Стенд, который работал с суперадмином кластера и админами команд, после
//! обновления: данные те же, роли новые.

use super::stations::{ready_station, st};
use super::*;
use crate::chat::StationAccess;
use crate::platform::PlanFilter;
use crate::testing::former_aga;
use crate::workstation::Stations;

/// Прежняя aga, открытая новым ядром.
async fn updated() -> Stand {
    let db = former_aga().await;
    let (runtime, platform, chat) = runtime_on(&db).await;
    crate::settings_project::ensure(&platform, &chat)
        .await
        .unwrap();
    let (api_url, _) = mock_llm(vec!["Готово"]).await;
    use_llm(&platform, "mock", api_url).await;
    let user = |name: &'static str| {
        let chat = chat.clone();
        async move { chat.find_user_by_name(name).await.unwrap().unwrap().id }
    };
    let (alice, bob) = (user("alice").await, user("bob").await);
    let projects = platform.get_all_projects().await.unwrap();
    let project = projects.iter().find(|p| p.name == "app").unwrap().id;
    let chat_id = chat.open_session(project, None, alice).await.unwrap().id;
    Stand {
        runtime,
        platform,
        chat,
        alice,
        bob,
        project,
        chat_id,
    }
}

#[tokio::test]
async fn former_superadmin_becomes_admin_bot_after_update() {
    let s = updated().await;
    let agent = s.platform.admin_bot().await.unwrap().unwrap();
    let bot = s.user("root-bot").await;
    assert_eq!(agent.user_id, bot);
    // Раньше в чатах проектов он молчал.
    let asked = s.say(s.alice, "@root-bot поставь node").await;
    assert!(s.handle(asked.id).await);
    assert_eq!(s.last().await.author_id, bot);
}

#[tokio::test]
async fn former_team_admin_is_ordinary_bot_of_its_teams_after_update() {
    let s = updated().await;
    let ops = s.user("ops").await;
    let agent = s.platform.agent_for_user(ops).await.unwrap().unwrap();
    assert!(!agent.is_admin);
    // Отвечает, как любой бот, своей команде — и только ей.
    let asked = s.say(s.alice, "@ops глянь").await;
    assert!(s.handle(asked.id).await);
    assert_eq!(s.last().await.author_id, ops);
    let stranger = s.chat.insert_user("stranger", "human", true, None).await;
    let asked = s.say(stranger.unwrap(), "@ops глянь").await;
    assert!(!s.handle(asked.id).await);
    // Root на станции своей команды он потерял: папок ему не выдавали.
    let ws = s.station("build").await;
    let stations = s.runtime.stations_for(caller(ops, s.chat_id), false);
    let refused = stations.place(st(ws)).await.err().unwrap();
    assert!(refused.contains("нет выданного доступа"), "{refused}");
    let args = json!({"station": st(ws), "agent": "bob", "folder": "/work"});
    let refused = s.ordinary(ops, "grant_station_folder", args).await;
    assert!(refused.contains("только бот-админ"), "{refused}");
}

#[tokio::test]
async fn cluster_project_becomes_settings_project_with_previous_chats_and_plans_after_update() {
    let s = updated().await;
    let settings = s.platform.settings_project().await.unwrap().unwrap();
    let project = s.platform.get_project(settings).await.unwrap().unwrap();
    assert!(project.is_settings);
    assert_eq!(project.name, "settings");
    assert!(project.has_git);
    let boss = s.user("boss").await;
    let chats = s.chat.open_project_chats(settings, boss).await.unwrap();
    assert_eq!(chats.len(), 1);
    let chat = s.chat.get_chat(chats[0]).await.unwrap().unwrap();
    assert!(chat.is_private);
    let messages = s.chat.list_messages(chat.id).await.unwrap();
    assert_eq!(messages[0].body, "что с подами?");
    let here = PlanFilter {
        project: Some(settings),
        ..Default::default()
    };
    let plans = s.platform.plans(here).await.unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].row.title, "Копии");
    // И разговор в нём продолжается.
    let asked = say(&s.chat, chat.id, boss, "какие есть команды?").await;
    assert!(s.handle(asked.id).await);
    // Второй старт ничего не меняет.
    let again = crate::settings_project::ensure(&s.platform, &s.chat).await;
    assert_eq!(again.unwrap(), settings);
}

#[tokio::test]
async fn station_created_by_superadmin_stays_with_its_team_after_update() {
    let s = updated().await;
    let team = s.team().await;
    // Кластер по-прежнему видит её под.
    let kubectl = std::path::Path::new(&s.runtime.cluster.kubectl);
    let pods = crate::station_list::tests::pods(&[("ws-4-0", true)]);
    std::fs::write(kubectl, format!("#!/bin/sh\ncat <<'PODS'\n{pods}\nPODS\n")).unwrap();
    let listed = crate::station_list::refresh(&s.runtime.cluster, &s.chat).await;
    listed.unwrap();
    let ws = s.chat.get_workstation(4).await.unwrap().unwrap();
    assert_eq!((ws.team_id, ws.pod.as_str()), (Some(team), "ws-4-0"));
    assert_eq!(
        (ws.name.as_str(), ws.description.as_str()),
        ("video", "ffmpeg")
    );
    let folders = s.chat.station_folders(4, s.bob).await.unwrap();
    assert_eq!(folders, ["/work/video"]);
    let bot = s.user("root-bot").await;
    let stations = s.runtime.stations_for(caller(bot, s.chat_id), true);
    let place = stations.place(st(4)).await.unwrap();
    assert_eq!(place.access, StationAccess::Admin);
    // Новая встаёт рядом, её номера не занимая.
    assert_eq!(ready_station(&s.chat, "next").await, 5);
}
