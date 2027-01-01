//! Станции: агент-админ, папки, окружение.

use super::*;
use crate::workstation::{Reply, Stations};

pub(super) fn st(id: i64) -> String {
    format!("ws-{id}")
}

pub(super) async fn ready_station(chat: &ChatStore, name: &str) -> i64 {
    let ws = chat.create_workstation(name).await.unwrap();
    chat.set_workstation_state(ws.id, "ready").await.unwrap();
    ws.id
}

/// Ответ инструмента, который согласия не ждёт.
pub(super) fn text(reply: Reply) -> String {
    match reply {
        Reply::Text(text) => text,
        Reply::Confirm(question) => panic!("ждёт согласия: {question}"),
        Reply::Secret(question) => panic!("ждёт ключа: {question}"),
    }
}

const RESTART: &str = "/usr/local/bin/aga-restart";

impl Stand {
    /// Готовая станция `name` команды проекта.
    pub(super) async fn station(&self, name: &str) -> i64 {
        let ws = ready_station(&self.chat, name).await;
        self.give(ws, self.team().await).await;
        ws
    }

    /// Команда проекта: alice и bob.
    pub(super) async fn team(&self) -> i64 {
        let project = self.platform.get_project(self.project).await.unwrap();
        project.unwrap().team_ids[0]
    }

    /// Станция `ws` выделена команде `team`.
    pub(super) async fn give(&self, ws: i64, team: i64) {
        self.chat.set_station_team(ws, team).await.unwrap();
    }

    /// Готовая станция другой команды: ни alice, ни bob в ней не состоят.
    pub(super) async fn foreign_station(&self, name: &str) -> i64 {
        let owner = human(&self.chat, &format!("{name}-owner")).await;
        let team = format!("{name}-team");
        let team = self.platform.create_team(&team, by(owner)).await;
        let ws = ready_station(&self.chat, name).await;
        self.give(ws, team.unwrap()).await;
        ws
    }

    /// Инструмент станций, который вызвал агент-админ alice в чате сессии.
    pub(super) async fn admin(&self, tool: &str, args: Value) -> String {
        let stations = self
            .runtime
            .stations_for(caller(self.alice, self.chat_id), true);
        text(stations.call(tool.to_string(), args).await)
    }

    /// То же от обычного агента пользователя `user`.
    pub(super) async fn ordinary(&self, user: i64, tool: &str, args: Value) -> String {
        let stations = self.runtime.stations_for(caller(user, self.chat_id), false);
        text(stations.call(tool.to_string(), args).await)
    }

    /// Место команды обычного агента пользователя `user` на станции.
    async fn place(&self, user: i64, ws: i64) -> Result<crate::workstation::Placement, String> {
        let stations = self.runtime.stations_for(caller(user, self.chat_id), false);
        stations.place(st(ws)).await
    }

    /// Бот с агентом-админом в команде проекта: он ответит в этом чате.
    pub(super) async fn admin_agent(&self, name: &str) -> i64 {
        let platform = &self.platform;
        let user = self.chat.create_bot(name).await.unwrap();
        let agent = platform.create_agent(&agent_spec(user)).await.unwrap();
        platform.set_agent_admin(agent, true).await.unwrap();
        let team = self.team().await;
        let added = platform.add_team_member(team, user, name, by(1)).await;
        added.unwrap();
        user
    }

    /// Команды, которые рантайм выполнил на станциях.
    pub(super) fn station_log(&self) -> String {
        let kubectl = std::path::Path::new(&self.runtime.cluster.kubectl);
        std::fs::read_to_string(kubectl.with_file_name("kubectl.log")).unwrap_or_default()
    }

    /// Команда последнего перезапуска станции.
    fn last_restart(&self) -> String {
        let log = self.station_log();
        let Some(start) = log.rfind("mkdir -p /etc/aga") else {
            return String::new();
        };
        let line = log[..start].rfind('\n').map_or(0, |i| i + 1);
        let end = log[start..]
            .find(RESTART)
            .map(|i| start + i + RESTART.len());
        log[line..end.unwrap_or(log.len())].to_string()
    }
}

// === Станция принадлежит команде ===

#[tokio::test]
async fn station_is_given_to_at_most_one_team() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let other = s.platform.create_team("other", by(s.bob)).await.unwrap();
    s.give(ws, other).await;
    let station = s.chat.get_workstation(ws).await.unwrap().unwrap();
    assert_eq!(station.team_id, Some(other));
    // Прежняя команда станцию потеряла: alice — только в ней.
    let list = s.admin("stations", Value::Null).await;
    assert!(!list.contains(&st(ws)), "{list}");
}

#[tokio::test]
async fn team_admin_works_as_root_on_station_of_its_team() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let admin = s.runtime.stations_for(caller(s.alice, s.chat_id), true);
    let place = admin.place(st(ws)).await.unwrap();
    assert_eq!(place.access, crate::chat::StationAccess::Admin);
}

#[tokio::test]
async fn team_admin_does_not_enter_station_of_another_team() {
    let s = fixture("Готово").await;
    let ws = s.foreign_station("docs").await;
    let admin = s.runtime.stations_for(caller(s.alice, s.chat_id), true);
    let refused = admin.place(st(ws)).await.unwrap_err();
    assert!(refused.contains("не выделена твоей команде"), "{refused}");
    // И ни один инструмент станции её не открывает — даже с верными аргументами.
    s.platform
        .set_project_var(s.project, "MODE", "x", false, s.alice)
        .await
        .unwrap();
    for (tool, args) in [
        (
            "grant_station_folder",
            json!({"agent": "bob", "folder": "/work"}),
        ),
        (
            "revoke_station_folder",
            json!({"agent": "bob", "folder": "/work"}),
        ),
        ("describe_station", json!({"description": "моя"})),
        ("apply_station_variable", json!({"name": "MODE"})),
        ("apply_station_secret", json!({"secret": "MODE"})),
        ("restart_station", json!({})),
        ("publish_app", json!({"port": 80, "name": "shop"})),
    ] {
        let mut args = args;
        args["station"] = json!(st(ws));
        let answer = s.admin(tool, args).await;
        assert!(
            answer.contains("не выделена твоей команде"),
            "{tool}: {answer}"
        );
    }
    // MCP-серверу чужая станция тоже не достанется.
    assert!(admin.mcp_place().await.is_err());
    assert_eq!(s.station_log(), "");
}

#[tokio::test]
async fn team_admin_grants_folders_only_to_members_of_its_team() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let stranger = human(&s.chat, "stranger").await;
    let grant = |agent: &str| {
        let args = json!({"station": st(ws), "agent": agent, "folder": "/work/project"});
        s.admin("grant_station_folder", args)
    };
    let refused = grant("@stranger").await;
    assert!(refused.starts_with("Отказ"), "{refused}");
    assert!(refused.contains("не в команде «rt»"), "{refused}");
    assert_eq!(s.station_log(), "");
    let folders = s.chat.station_folders(ws, stranger).await.unwrap();
    assert!(folders.is_empty(), "{folders:?}");
    let granted = grant("@bob").await;
    assert!(granted.contains("выдан доступ"), "{granted}");
}

#[tokio::test]
async fn agent_sees_only_stations_of_its_teams() {
    let s = fixture("Готово").await;
    let ours = s.station("build").await;
    let foreign = s.foreign_station("docs").await;
    let nobodys = ready_station(&s.chat, "spare").await;
    for list in [
        s.ordinary(s.bob, "stations", Value::Null).await,
        s.admin("stations", Value::Null).await,
        first_system_prompt(&s, "@alice что где стоит?").await,
    ] {
        assert!(list.contains(&st(ours)), "{list}");
        for hidden in [foreign, nobodys] {
            assert!(!list.contains(&st(hidden)), "{list}");
        }
    }
    // Вышел из команды — её станций больше не видит и на них не работает, даже
    // если папку ему выдавали.
    let granted = s.chat.grant_folder(ours, s.bob, "/work/project").await;
    granted.unwrap();
    assert!(s.place(s.bob, ours).await.is_ok());
    let team = s.team().await;
    let left = s.platform.remove_team_member(team, s.bob, "bob", by(1));
    left.await.unwrap();
    let list = s.ordinary(s.bob, "stations", Value::Null).await;
    assert!(list.starts_with("Станций у твоих команд нет"), "{list}");
    assert!(s.place(s.bob, ours).await.is_err());
}

/// Имя станции из списка принимают остальные инструменты.
#[tokio::test]
async fn station_name_from_list_is_accepted_by_other_tools() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let none = json!({});
    let list = s.admin("stations", none).await;
    let name = list.split_whitespace().next().unwrap().to_string();
    assert_eq!(name, st(ws), "{list}");
    let args = json!({"station": name, "description": "сборка"});
    let answer = s.admin("describe_station", args).await;
    assert_eq!(answer, format!("Описание станции {} записано.", st(ws)));
}

#[tokio::test]
async fn admin_agent_grants_ordinary_agent_folder_access() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let answer = s
        .admin(
            "grant_station_folder",
            json!({"station": st(ws), "agent": "@bob", "folder": "/work/project"}),
        )
        .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert_eq!(
        s.chat.station_folders(ws, s.bob).await.unwrap(),
        vec!["/work/project".to_string()]
    );
    let place = s.place(s.bob, ws).await.unwrap();
    assert_eq!(
        place.access,
        crate::chat::StationAccess::Folders {
            user_id: s.bob,
            folders: vec!["/work/project".into()]
        }
    );
}

#[tokio::test]
async fn ordinary_agent_can_receive_several_folders_on_station() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    for folder in ["/work/project", "/var/log/app"] {
        let answer = s
            .admin(
                "grant_station_folder",
                json!({"station": st(ws), "agent": "bob", "folder": folder}),
            )
            .await;
        assert!(!answer.starts_with("Отказ"), "{answer}");
    }
    let place = s.place(s.bob, ws).await.unwrap();
    assert_eq!(
        place.access,
        crate::chat::StationAccess::Folders {
            user_id: s.bob,
            folders: vec!["/var/log/app".into(), "/work/project".into()]
        }
    );
}

#[tokio::test]
async fn admin_agent_revokes_granted_folder_access() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    s.admin(
        "grant_station_folder",
        json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
    )
    .await;
    let answer = s
        .admin(
            "revoke_station_folder",
            json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
        )
        .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert!(s.place(s.bob, ws).await.is_err());
}

#[tokio::test]
async fn ordinary_agent_without_grant_does_not_work_on_station() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let err = s.place(s.bob, ws).await.unwrap_err();
    assert!(err.contains("нет выданного доступа"), "{err}");
}

#[tokio::test]
async fn ordinary_agent_runs_mcp() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    // Без доступа MCP не запускается.
    assert!(s
        .runtime
        .stations_for(caller(s.bob, s.chat_id), false)
        .mcp_place()
        .await
        .is_err());
    s.admin(
        "grant_station_folder",
        json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
    )
    .await;
    let place = s
        .runtime
        .stations_for(caller(s.bob, s.chat_id), false)
        .mcp_place()
        .await
        .unwrap();
    assert_eq!(
        place.access,
        crate::chat::StationAccess::Folders {
            user_id: s.bob,
            folders: vec!["/work/project".into()]
        }
    );
}

#[tokio::test]
async fn ordinary_agent_asks_admin_agent_for_more_access() {
    let s = fixture("Готово").await;
    s.admin_agent("ops").await;
    let ws = s.station("build").await;
    let refused = s.place(s.bob, ws).await.unwrap_err();
    assert!(refused.contains("попроси агента-админа"), "{refused}");
    // Попросил — админ выдал, доступ появился.
    s.admin(
        "grant_station_folder",
        json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
    )
    .await;
    assert!(s.place(s.bob, ws).await.is_ok());
}

#[tokio::test]
async fn work_request_reaches_admin_agent_as_chat_message_from_non_admin() {
    let s = fixture("Готово").await;
    let ops = s.admin_agent("ops").await;
    let msg = s.say(s.bob, "@ops поставь пакет на станции").await;
    assert!(s.handle(msg.id).await);
    let reply = s.last().await;
    assert_eq!(reply.author_id, ops);
    assert_eq!(reply.origin, "agent");
}

#[tokio::test]
async fn admin_agent_applies_project_variable_to_station_on_request() {
    let s = fixture("Готово").await;
    s.platform
        .set_project_var(s.project, "MODE", "dev-mode", false, s.alice)
        .await
        .unwrap();
    let ws = s.station("build").await;
    let answer = s
        .admin(
            "apply_station_variable",
            json!({"station": st(ws), "name": "MODE"}),
        )
        .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert_eq!(
        s.chat.station_env(ws).await.unwrap(),
        vec![("MODE".to_string(), "dev-mode".to_string())]
    );
    assert!(s.station_log().contains("MODE=") && s.station_log().contains("dev-mode"));
}

#[tokio::test]
async fn admin_agent_applies_project_secret_to_station_by_name_without_seeing_its_value() {
    let s = fixture("Готово").await;
    s.platform
        .set_project_var(s.project, "TOKEN", "s3cr3t-value-99", true, 1)
        .await
        .unwrap();
    let ws = s.station("build").await;
    let answer = s
        .admin(
            "apply_station_secret",
            json!({"station": st(ws), "secret": "TOKEN"}),
        )
        .await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert!(!answer.contains("s3cr3t-value-99"), "{answer}");
    assert_eq!(
        s.chat.station_env(ws).await.unwrap(),
        vec![("TOKEN".to_string(), "s3cr3t-value-99".to_string())]
    );
    assert!(s.station_log().contains("TOKEN=") && s.station_log().contains("s3cr3t-value-99"));
}

#[tokio::test]
async fn admin_agent_restarts_station_on_request() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let before = s.station_log().matches(RESTART).count();
    let answer = s.admin("restart_station", json!({"station": st(ws)})).await;
    assert!(
        answer.starts_with(&format!("Станция {} перезапущена", st(ws))),
        "{answer}"
    );
    assert_eq!(s.station_log().matches(RESTART).count(), before + 1);
}

#[tokio::test]
async fn restart_with_new_project_variables_and_secrets_shows_new_values() {
    let s = fixture("Готово").await;
    s.platform
        .set_project_var(s.project, "MODE", "old-mode", false, s.alice)
        .await
        .unwrap();
    s.platform
        .set_project_var(s.project, "TOKEN", "old-token", true, 1)
        .await
        .unwrap();
    let ws = s.station("build").await;
    s.platform
        .set_project_var(s.project, "MODE", "new-mode", false, s.alice)
        .await
        .unwrap();
    s.platform
        .set_project_var(s.project, "TOKEN", "new-token", true, 1)
        .await
        .unwrap();
    let answer = s.admin("restart_station", json!({"station": st(ws)})).await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    let restart = s.last_restart();
    assert!(
        restart.contains("new-mode") && restart.contains("new-token"),
        "{restart}"
    );
    assert!(!restart.contains("old-mode"), "{restart}");
}

#[tokio::test]
async fn restart_removes_variables_deleted_from_project_and_warns_about_foreign() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    for (from, name, value) in [
        (s.project, "TYPO", "typo-value"),
        (s.project + 100, "THEIRS", "theirs-value"),
        (s.project + 100, "SHARED", "their-shared"),
    ] {
        s.chat
            .set_station_env(ws, from, name, value, false, s.alice)
            .await
            .unwrap();
    }
    s.platform
        .set_project_var(s.project, "SHARED", "our-shared", false, s.alice)
        .await
        .unwrap();
    let answer = s.admin("restart_station", json!({"station": st(ws)})).await;
    assert!(!answer.starts_with("Отказ"), "{answer}");
    assert!(
        answer.contains("SHARED на станции была от проекта"),
        "{answer}"
    );
    assert!(!s.last_restart().contains("typo-value"));
    // Переменные другого проекта, которых у этого нет, остаются.
    assert_eq!(
        s.chat.station_env(ws).await.unwrap(),
        vec![
            ("SHARED".to_string(), "our-shared".to_string()),
            ("THEIRS".to_string(), "theirs-value".to_string()),
        ]
    );
}

#[tokio::test]
async fn station_cannot_be_taken_released_or_handed_over() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    for tool_name in [
        "take_station",
        "release_station",
        "hand_over_station",
        "invite_to_station",
    ] {
        let answer = s
            .admin(
                tool_name,
                json!({"station": st(ws), "to": "bob", "message": "x"}),
            )
            .await;
        assert!(answer.starts_with("Отказ"), "{tool_name}: {answer}");
    }
    for user in [s.alice, s.bob] {
        assert!(s.chat.station_folders(ws, user).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn model_of_admin_agent_does_not_see_project_secret_values() {
    let s = fixture("Готово").await;
    let (api_url, bodies) = mock_llm(vec![
        r#"{"role":"assistant","content":null,"tool_calls":[{"id":"s1","type":"function","function":{"name":"apply_station_secret","arguments":"{\"station\":\"ws-1\",\"secret\":\"TOKEN\"}"}}]}"#,
        "Готово",
    ])
    .await;
    use_llm(&s.platform, "recording", api_url).await;
    let set = s.platform.set_agent_admin(s.agent().await, true).await;
    set.unwrap();
    let secret = "s3cr3t-value-99";
    let stored = s
        .platform
        .set_project_var(s.project, "TOKEN", secret, true, 1);
    stored.await.unwrap();
    assert_eq!(s.station("build").await, 1);
    let msg = s.say(s.bob, "@alice передай секрет TOKEN на станцию").await;
    assert!(s.handle(msg.id).await);
    assert!(s.station_log().contains(secret));
    let requests = bodies.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    for body in &requests {
        assert!(!body.to_string().contains(secret), "{body}");
    }
    for m in s.messages().await {
        assert!(!format!("{m:?}").contains(secret), "{m:?}");
    }
}

// === Станции своих команд видны, описания, у кого просить доступ ===

/// Системный промпт первого запроса прогона по сообщению `body` от bob.
async fn first_system_prompt(s: &Stand, body: &str) -> String {
    let (api_url, bodies) = mock_llm(vec!["Готово"]).await;
    use_llm(&s.platform, "recording", api_url).await;
    let msg = s.say(s.bob, body).await;
    assert!(s.handle(msg.id).await);
    let bodies = bodies.lock().unwrap();
    let prompt = &bodies[0]["messages"][0]["content"];
    prompt.as_str().unwrap().to_string()
}

#[tokio::test]
async fn agent_sees_stations_of_its_teams_with_descriptions_from_first_step() {
    let s = fixture("Готово").await;
    let build = s.station("build").await;
    let docs = s.station("docs").await;
    s.chat
        .describe_workstation(build, "Установлено: node 22. shop — в /work/project")
        .await
        .unwrap();
    s.chat
        .describe_workstation(docs, "Установлено: hugo")
        .await
        .unwrap();
    // Папка выдана только на одной станции, видны обе.
    s.chat
        .grant_folder(build, s.alice, "/work/project")
        .await
        .unwrap();
    let prompt = first_system_prompt(&s, "@alice что где стоит?").await;
    assert!(
        prompt.contains("node 22. shop — в /work/project"),
        "{prompt}"
    );
    assert!(prompt.contains(&st(docs)), "{prompt}");
    assert!(prompt.contains("Установлено: hugo"), "{prompt}");
}

#[tokio::test]
async fn ordinary_agent_sees_its_folders_or_no_access_at_every_station_of_its_teams() {
    let s = fixture("Готово").await;
    let build = s.station("build").await;
    let docs = s.station("docs").await;
    for folder in ["/work/project", "/srv/data"] {
        s.chat.grant_folder(build, s.bob, folder).await.unwrap();
    }
    let list = s.ordinary(s.bob, "stations", Value::Null).await;
    let (first, second) = list.split_once(&st(docs)).unwrap();
    assert!(first.contains(&st(build)), "{list}");
    assert!(first.contains("папки: /srv/data, /work/project"), "{list}");
    assert!(!first.contains("доступа нет"), "{list}");
    assert!(second.contains("доступа нет"), "{list}");
}

#[tokio::test]
async fn ordinary_agent_sees_names_of_admin_agents_who_will_answer_in_this_chat() {
    let s = fixture("Готово").await;
    s.station("build").await;
    s.admin_agent("ops").await;
    // Не ответят: выключенный и тот, кто не в команде проекта.
    let off = s.admin_agent("sleeper").await;
    let off = s.platform.agent_for_user(off).await.unwrap().unwrap();
    s.platform.set_agent_enabled(off.id, false).await.unwrap();
    let stranger = s
        .chat
        .insert_user("stranger", "bot", false, None)
        .await
        .unwrap();
    let agent = s
        .platform
        .create_agent(&agent_spec(stranger))
        .await
        .unwrap();
    s.platform.set_agent_admin(agent, true).await.unwrap();
    // Ответит, но со станциями команды rt не поможет: он в другой команде bob.
    let helper = s.other_team_bot("helper").await;
    let agent = s.platform.agent_for_user(helper).await.unwrap().unwrap();
    s.platform.set_agent_admin(agent.id, true).await.unwrap();
    let teams = s.platform.list_teams().await.unwrap();
    let team = teams.iter().find(|t| t.name == "helper-team").unwrap().id;
    let joined = s.platform.add_team_member(team, s.bob, "bob", by(1));
    joined.await.unwrap();
    // И бот другой команды того же проекта: bob в ней не состоит.
    let other = s.other_team_bot("foreign").await;
    let other = s.platform.agent_for_user(other).await.unwrap().unwrap();
    s.platform.set_agent_admin(other.id, true).await.unwrap();

    let list = s.ordinary(s.bob, "stations", Value::Null).await;
    assert!(list.contains("@ops"), "{list}");
    assert!(!list.contains("foreign"), "{list}");
    assert!(!list.contains("helper"), "{list}");
    assert!(!list.contains("sleeper"), "{list}");
    assert!(!list.contains("stranger"), "{list}");
}

#[tokio::test]
async fn refusal_on_station_without_access_names_whom_to_ask() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    s.admin_agent("ops").await;
    let stations = s.runtime.stations_for(caller(s.bob, s.chat_id), false);
    let refused = stations.place(st(ws)).await.unwrap_err();
    assert!(refused.contains("попроси агента-админа"), "{refused}");
    assert!(refused.contains("@ops"), "{refused}");
    // И там, где станция нужна MCP-серверу агента.
    let refused = stations.mcp_place().await.unwrap_err();
    assert!(refused.contains("@ops"), "{refused}");
}

#[tokio::test]
async fn ordinary_agent_sees_there_is_nobody_to_ask_when_no_admin_agent_will_answer() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let ops = s.admin_agent("ops").await;
    let ops = s.platform.agent_for_user(ops).await.unwrap().unwrap();
    s.platform.set_agent_enabled(ops.id, false).await.unwrap();
    let refused = s.place(s.bob, ws).await.unwrap_err();
    let list = s.ordinary(s.bob, "stations", Value::Null).await;
    for text in [refused, list] {
        assert!(text.contains("попросить доступ некого"), "{text}");
        assert!(text.contains("скажи об этом людям"), "{text}");
        assert!(!text.contains("@ops"), "{text}");
    }
}

#[tokio::test]
async fn ordinary_agent_does_not_change_station_description() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    s.chat.describe_workstation(ws, "прежнее").await.unwrap();
    let args = json!({"station": st(ws), "description": "моё"});
    let answer = s.ordinary(s.bob, "describe_station", args).await;
    assert!(answer.starts_with("Отказ"), "{answer}");
    let ws = s.chat.get_workstation(ws).await.unwrap().unwrap();
    assert_eq!(ws.description, "прежнее");
}

#[tokio::test]
async fn description_longer_than_1000_characters_is_refused_and_admin_agent_sees_the_limit() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let describe = |text: String| {
        let args = json!({"station": st(ws), "description": text});
        s.admin("describe_station", args)
    };
    // Считаются символы, а не байты.
    let longest = "ё".repeat(1000);
    let answer = describe(longest.clone()).await;
    assert!(answer.contains("записано"), "{answer}");
    let answer = describe("ё".repeat(1001)).await;
    assert!(answer.starts_with("Отказ"), "{answer}");
    assert!(
        answer.contains("1001") && answer.contains("не больше 1000"),
        "{answer}"
    );
    let ws = s.chat.get_workstation(ws).await.unwrap().unwrap();
    assert_eq!(ws.description, longest);
}

/// Списка разрешённых команд нет: конвейер из любых команд доходит до станции.
#[tokio::test]
async fn agent_runs_any_command_on_station() {
    let s = fixture_seq(vec![
        r#"{"role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{"name":"shell","arguments":"{\"station\":\"ws-1\",\"command\":\"seq 3 | tac\"}"}}]}"#,
        "Готово",
    ])
    .await;
    let ws = s.station("build").await;
    let granted = s.chat.grant_folder(ws, s.alice, "/work/project").await;
    granted.unwrap();
    let msg = s.say(s.bob, "@alice посчитай").await;
    assert!(s.handle(msg.id).await);
    let log = s.station_log();
    assert!(log.contains("seq 3 | tac"), "{log}");
}

#[tokio::test]
async fn folder_missing_on_station_is_not_granted_and_admin_agent_sees_why() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    // Так отвечает станция, где папки нет.
    std::fs::write(
        &s.runtime.cluster.kubectl,
        "#!/bin/sh\necho 'папки /srv/shop на станции нет' >&2\n\
         echo 'command terminated with exit code 1' >&2\nexit 1\n",
    )
    .unwrap();
    let args = json!({"station": st(ws), "agent": "@bob", "folder": "/srv/shop"});
    let answer = s.admin("grant_station_folder", args).await;
    assert_eq!(
        answer,
        format!(
            "Отказ: {}: доступ не выдан: папки /srv/shop на станции нет",
            st(ws)
        )
    );
    assert!(s.chat.station_folders(ws, s.bob).await.unwrap().is_empty());
}

#[tokio::test]
async fn revoking_folder_inside_another_granted_one_says_access_remains() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    for folder in ["/work", "/work/project"] {
        s.chat.grant_folder(ws, s.bob, folder).await.unwrap();
    }
    let args = json!({"station": st(ws), "agent": "bob", "folder": "/work/project"});
    let answer = s.admin("revoke_station_folder", args).await;
    assert!(answer.contains("лежит в /work"), "{answer}");
    // Права внешней папки на станции не тронуты.
    assert_eq!(s.station_log(), "");
}
