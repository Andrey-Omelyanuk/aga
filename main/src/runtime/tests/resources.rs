//! Ресурсы, которые бот-админ даёт в чате проекта: проект на станции, свободная
//! станция — и чего у него там нет: MCP-серверов, планов, расписания.

use super::stations::{ready_station, st, text};
use super::*;
use crate::workstation::{Reply, Stations};

/// Станция, у которой на вопрос о папке проекта один ответ — `origin`.
fn station_answers(runtime: &AgentRuntime, origin: &str) {
    std::fs::write(
        &runtime.cluster.kubectl,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$(dirname \"$0\")/kubectl.log\"\n\
             case \"$*\" in *remote.origin.url*) echo '{origin}';; esac\nexit 0\n"
        ),
    )
    .unwrap();
}

const CLONE: &str = "git clone -q \"$AGA_URL/git/";

impl Stand {
    /// Стенд, где у проекта есть git, а станции знают адрес ядра.
    async fn with_git() -> Self {
        let mut s = fixture("Готово").await;
        let core = Some("http://core:8080".to_string());
        s.runtime = s.runtime.clone().with_station_core_url(core);
        s.platform.set_project_git(s.project).await.unwrap();
        s
    }

    async fn super_user(&self) -> i64 {
        let root = self.chat.insert_user("root", "human", true, None).await;
        root.unwrap()
    }

    async fn team_of(&self, ws: i64) -> Option<i64> {
        let ws = self.chat.get_workstation(ws).await.unwrap();
        ws.unwrap().team_id
    }

    /// Инструмент, который бот-админ вызвал по просьбе `asker` в чате сессии.
    async fn asked_by(&self, asker: i64, tool: &str, args: Value) -> String {
        let bot = match self.platform.admin_bot().await.unwrap() {
            Some(agent) => agent.user_id,
            None => self.admin_bot("ops").await,
        };
        let asked = self.say(asker, "@ops дай станцию").await;
        let caller = Caller {
            trigger_id: asked.id,
            ..caller(bot, self.chat_id)
        };
        let stations = self.runtime.stations_for(caller, true);
        text(stations.call(tool.into(), args).await)
    }

    /// Запрос, с которым бот-админ пришёл к модели на просьбу bob.
    async fn admin_request(&self, body: &str) -> Value {
        let (api_url, bodies) = mock_llm(vec!["Готово"]).await;
        use_llm(&self.platform, "seen", api_url).await;
        let asked = self.say(self.bob, body).await;
        assert!(self.handle(asked.id).await);
        let first = bodies.lock().unwrap()[0].clone();
        first
    }
}

fn tool_names(request: &Value) -> Vec<String> {
    let tools = request["tools"].as_array().unwrap().iter();
    tools
        .map(|t| t["function"]["name"].as_str().unwrap().to_string())
        .collect()
}

// === Проект на станции ===

#[tokio::test]
async fn on_request_admin_bot_installs_project_of_this_chat_on_station_from_its_git() {
    let s = Stand::with_git().await;
    let ws = s.station("build").await;
    let answer = s.admin("install_project", json!({"station": st(ws)})).await;
    assert!(
        answer.starts_with(&format!(
            "Проект «rt» поставлен на {} в /work/project",
            st(ws)
        )),
        "{answer}"
    );
    let log = s.station_log();
    let clone = format!("{CLONE}{}.git\"", s.project);
    assert_eq!(log.matches(&clone).count(), 1, "{log}");
    assert!(log.contains("AGA_URL='http://core:8080'"), "{log}");
}

#[tokio::test]
async fn installed_project_is_not_cloned_again_only_access_is_granted() {
    let s = Stand::with_git().await;
    let ws = s.station("build").await;
    let bot = s.team_bot("coder", "Пишет код").await;
    let origin = format!("http://old-core/git/{}.git", s.project);
    station_answers(&s.runtime, &origin);
    let answer = s.admin("install_project", json!({"station": st(ws)})).await;
    assert!(answer.contains("уже стоит"), "{answer}");
    assert!(!s.station_log().contains(CLONE), "{}", s.station_log());
    let folders = s.chat.station_folders(ws, bot).await.unwrap();
    assert_eq!(folders, ["/work/project"]);
}

#[tokio::test]
async fn project_without_git_is_not_installed_and_admin_bot_sees_why() {
    let s = fixture("Готово").await;
    let ws = s.station("build").await;
    let answer = s.admin("install_project", json!({"station": st(ws)})).await;
    assert!(answer.starts_with("Отказ: у проекта «rt»"), "{answer}");
    assert!(answer.contains("git в ядре нет"), "{answer}");
    assert_eq!(s.station_log(), "");
}

#[tokio::test]
async fn bots_of_team_get_access_to_folder_of_installed_project_at_once() {
    let s = Stand::with_git().await;
    let ws = s.station("build").await;
    let coder = s.team_bot("coder", "Пишет код").await;
    let tester = s.team_bot("tester", "Проверяет").await;
    let helper = s.other_team_bot("helper").await;
    let answer = s.admin("install_project", json!({"station": st(ws)})).await;
    assert!(
        answer.contains("открыта ботам её команды: @coder, @tester."),
        "{answer}"
    );
    for bot in [coder, tester] {
        let folders = s.chat.station_folders(ws, bot).await.unwrap();
        assert_eq!(folders, ["/work/project"]);
        // Права и на самой станции, а не только в списке.
        let user = format!("uid={}", 100_000 + bot);
        assert!(s.station_log().contains(&user), "{}", s.station_log());
    }
    // Людям и ботам другой команды проекта папку выдают отдельной просьбой.
    for other in [s.alice, s.bob, helper] {
        let folders = s.chat.station_folders(ws, other).await.unwrap();
        assert!(folders.is_empty(), "{folders:?}");
    }
}

#[tokio::test]
async fn project_is_not_installed_on_station_with_another_project_and_admin_bot_sees_why() {
    let s = Stand::with_git().await;
    let ws = s.station("build").await;
    let bot = s.team_bot("coder", "Пишет код").await;
    let other = s.other_project("shop").await;
    for (origin, reason) in [
        (
            format!("http://core:8080/git/{}.git", other.project),
            "стоит другой проект — «shop»",
        ),
        ("-".to_string(), "лежит код не из git этого проекта"),
    ] {
        station_answers(&s.runtime, &origin);
        let answer = s.admin("install_project", json!({"station": st(ws)})).await;
        assert!(answer.starts_with("Отказ"), "{answer}");
        assert!(answer.contains(reason), "{answer}");
    }
    assert!(!s.station_log().contains(CLONE), "{}", s.station_log());
    let folders = s.chat.station_folders(ws, bot).await.unwrap();
    assert!(folders.is_empty(), "{folders:?}");
}

#[tokio::test]
async fn ordinary_agent_installs_no_projects_and_gives_no_stations() {
    let s = Stand::with_git().await;
    let ws = s.station("build").await;
    for tool in ["install_project", "add_station"] {
        let answer = s.ordinary(s.bob, tool, json!({"station": st(ws)})).await;
        assert_eq!(answer, "Отказ: это может делать только бот-админ");
    }
    let stations = s.runtime.stations_for(caller(s.bob, s.chat_id), false);
    let offered = Value::from(stations.tools()).to_string();
    assert!(!offered.contains("install_project"), "{offered}");
    assert!(!offered.contains("add_station"), "{offered}");
}

// === Свободная станция ===

#[tokio::test]
async fn on_request_of_admin_admin_bot_gives_free_station_to_team_in_project_chat() {
    let s = fixture("Готово").await;
    let root = s.super_user().await;
    let team = s.team().await;
    let (first, named) = (
        ready_station(&s.chat, "a").await,
        ready_station(&s.chat, "b").await,
    );
    let args = json!({"station": st(named)});
    let answer = s.asked_by(root, "add_station", args).await;
    let given = format!("{} выделена команде «rt»", st(named));
    assert!(answer.starts_with(&given), "{answer}");
    assert_eq!(s.team_of(named).await, Some(team));
    // Станцию не назвали — берётся любая свободная; больше нет — сказано, у кого просить.
    let answer = s.asked_by(root, "add_station", json!({})).await;
    assert!(answer.starts_with(&st(first)), "{answer}");
    assert_eq!(s.team_of(first).await, Some(team));
    let answer = s.asked_by(root, "add_station", json!({})).await;
    assert!(answer.contains("свободных станций нет"), "{answer}");
}

#[tokio::test]
async fn free_station_is_given_to_named_team_when_project_has_several() {
    let s = fixture("Готово").await;
    let root = s.super_user().await;
    s.other_team_bot("helper").await;
    let ws = ready_station(&s.chat, "spare").await;
    let answer = s.asked_by(root, "add_station", json!({})).await;
    assert!(
        answer.contains("несколько команд") && answer.contains("helper-team"),
        "{answer}"
    );
    assert_eq!(s.team_of(ws).await, None);
    let args = json!({"team": "helper-team"});
    let answer = s.asked_by(root, "add_station", args).await;
    assert!(
        answer.contains("выделена команде «helper-team»"),
        "{answer}"
    );
    // Команде чужого проекта отсюда станцию не выделить.
    ready_station(&s.chat, "one-more").await;
    s.other_project("shop").await;
    let args = json!({"team": "shop-team"});
    let answer = s.asked_by(root, "add_station", args).await;
    assert!(
        answer.contains("у проекта нет команды «shop-team»"),
        "{answer}"
    );
}

#[tokio::test]
async fn admin_bot_refuses_participant_a_station_and_says_why() {
    let s = fixture("Готово").await;
    let ws = ready_station(&s.chat, "spare").await;
    let answer = s.asked_by(s.bob, "add_station", json!({})).await;
    assert!(answer.starts_with("Отказ"), "{answer}");
    assert!(
        answer.contains("только по просьбе администратора aga, а попросил @bob"),
        "{answer}"
    );
    assert_eq!(s.team_of(ws).await, None);
}

#[tokio::test]
async fn admin_bot_does_not_give_away_station_of_another_team_from_project_chat() {
    let s = fixture("Готово").await;
    let root = s.super_user().await;
    let other = s.other_project("shop").await;
    let owner = s.team_of(other.ws).await;
    let args = json!({"station": st(other.ws)});
    let answer = s.asked_by(root, "add_station", args).await;
    assert!(answer.starts_with("Отказ"), "{answer}");
    assert!(answer.contains("занята другой командой"), "{answer}");
    assert!(answer.contains("в чате настроек"), "{answer}");
    assert_eq!(s.team_of(other.ws).await, owner);
    assert_eq!(s.station_log(), "");
    // И если её выделили другой команде уже после того, как мы её нашли.
    let free = ready_station(&s.chat, "spare").await;
    assert!(s
        .chat
        .take_free_station(free, owner.unwrap())
        .await
        .unwrap());
    let team = s.team().await;
    assert!(!s.chat.take_free_station(free, team).await.unwrap());
    assert_eq!(s.team_of(free).await, owner);
}

// === Чего у бота-админа в чате проекта нет ===

#[tokio::test]
async fn in_project_chat_admin_bot_has_no_mcp_server_tools() {
    let s = fixture("Готово").await;
    let bot = s.admin_bot("ops").await;
    s.station("build").await;
    let (url, _) = crate::mcp::tests::http_server().await;
    let server = |name: &str, transport: &str| crate::platform::McpServerSpec {
        name: name.into(),
        transport: transport.into(),
        url: url.clone(),
        command: "mcp".into(),
        api_key: None,
    };
    for spec in [server("gh", "http"), server("local", "stdio")] {
        s.platform.create_mcp_server(&spec).await.unwrap();
    }
    let agent = s.platform.admin_bot().await.unwrap().unwrap();
    let spec = AgentSpec {
        mcp: vec!["gh".into(), "local".into()],
        ..agent_spec(bot)
    };
    s.platform.update_agent(agent.id, &spec).await.unwrap();
    let request = s.admin_request("@ops поставь node").await;
    let names = tool_names(&request);
    assert!(names.iter().all(|n| !n.contains("__")), "{names:?}");
    assert!(names.contains(&"shell".into()), "{names:?}");
    let stations = s.runtime.stations_for(caller(bot, s.chat_id), true);
    assert!(stations.mcp_place().await.is_err());
}

/// Инструментов `tools` у бота-админа в чате проекта нет, и вызов вслепую отклонён.
async fn has_none_of(tools: &[&str]) {
    let s = fixture("Готово").await;
    let bot = s.admin_bot("ops").await;
    let names = tool_names(&s.admin_request("@ops помоги").await);
    let stations = s.runtime.stations_for(caller(bot, s.chat_id), true);
    for tool in tools {
        assert!(!names.contains(&tool.to_string()), "{names:?}");
        let args = json!({"title": "План", "items": ["Раз"], "text": "проверь", "plan": 1});
        let Reply::Text(answer) = stations.call(tool.to_string(), args).await else {
            panic!("{tool} ждёт человека");
        };
        assert!(answer.contains("ведут боты команды"), "{tool}: {answer}");
    }
}

#[tokio::test]
async fn in_project_chat_admin_bot_keeps_no_plans() {
    has_none_of(crate::runtime::plans::PLAN_TOOLS).await;
}

#[tokio::test]
async fn in_project_chat_admin_bot_schedules_no_tasks() {
    has_none_of(crate::runtime::schedule::SCHEDULE_TOOLS).await;
}

// === Кому поручить разработку ===

#[tokio::test]
async fn admin_bot_knows_bots_of_project_to_name_them_when_asked_for_development() {
    let s = fixture("Готово").await;
    s.admin_bot("ops").await;
    s.team_bot("coder", "Пишешь бэкенд").await;
    s.other_project("shop").await;
    let stranger = s.chat.create_bot("stranger").await.unwrap();
    s.platform
        .create_agent(&agent_spec(stranger))
        .await
        .unwrap();
    let request = s.admin_request("@ops напиши игру").await;
    let prompt = request["messages"][0]["content"].as_str().unwrap();
    assert!(prompt.contains("- @coder — Пишешь бэкенд"), "{prompt}");
    assert!(!prompt.contains("@stranger"), "{prompt}");
    assert!(!prompt.contains("- @ops"), "{prompt}");
    assert!(!prompt.contains("задача тебе"), "{prompt}");
}
