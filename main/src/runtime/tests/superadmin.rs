//! Суперадмин кластера: кому и где он отвечает.

use super::stations::{ready_station, st, text};
use super::*;
use crate::platform::Publication;
use crate::workstation::{Reply, Stations};

/// kubectl, который знает станции стенда и любой ресурс, о котором спросят.
/// Каждый вызов — в `kubectl.log`, применённое — в `applied.json`.
const KUBECTL: &str = r#"#!/bin/sh
dir=$(dirname "$0")
printf '%s\n' "$*" >> "$dir/kubectl.log"
case "$*" in
  *"get statefulset ws -o json") cat "$dir/ws.json" ;;
  *"apply -f -") cat > "$dir/applied.json" ;;
  *--ignore-not-found*) ;;
  *"-o name") printf '%s/%s\n' "$6" "$7" ;;
  *"print-secrets"*) echo "db=pa55-in-project old=pa55-on-station" ;;
esac
"#;

/// Ответ модели — вызов инструмента.
pub(super) fn calls(name: &str, args: Value) -> &'static str {
    let function = json!({"name": name, "arguments": args.to_string()});
    let call = json!({"id": "c1", "type": "function", "function": function});
    let reply = json!({"role": "assistant", "content": null, "tool_calls": [call]});
    reply.to_string().leak()
}

/// Стенд с суперадмином `root-bot`, суперпользователем `boss` и их закрытым
/// чатом. `runtime` — процесс суперадмина, `agents` — `aga agent` рядом с ним.
pub(super) struct Private {
    pub(super) stand: Stand,
    pub(super) agents: AgentRuntime,
    pub(super) boss: i64,
    pub(super) bot: i64,
    /// Проект кластера.
    pub(super) project: i64,
    pub(super) chat_id: i64,
}

pub(super) async fn private(answers: Vec<&'static str>) -> Private {
    let mut stand = fixture_seq(answers).await;
    let agents = stand.runtime.clone();
    stand.runtime = stand.runtime.for_superadmin(false);
    // Свой диспетчер, как у отдельного процесса.
    stand.runtime.state = Arc::default();
    let kubectl = std::path::Path::new(&stand.runtime.cluster.kubectl);
    std::fs::write(kubectl, KUBECTL).unwrap();
    let stations = crate::cluster::tests::manifest("45-stations.yaml");
    let stations = serde_json::to_string(&stations).unwrap();
    std::fs::write(kubectl.with_file_name("ws.json"), stations).unwrap();
    let chat = &stand.chat;
    let boss = chat.insert_user("boss", "human", true, None).await.unwrap();
    let bot = chat.create_bot("root-bot").await.unwrap();
    let agent = stand.platform.create_agent(&agent_spec(bot)).await.unwrap();
    assert!(stand.platform.set_superadmin(agent, true).await.unwrap());
    let project = crate::cluster_project::ensure(&stand.platform, chat, &stand.runtime.git);
    let project = project.await.unwrap();
    let chat_id = chat.open_session(project, None, boss).await.unwrap().id;
    Private {
        stand,
        agents,
        boss,
        bot,
        project,
        chat_id,
    }
}

impl Private {
    /// Станции и оболочка, как их видит прогон суперадмина.
    pub(super) fn stations(&self) -> crate::runtime::superadmin::SuperadminStations {
        let runtime = &self.stand.runtime;
        runtime.superadmin_stations(caller(self.bot, self.chat_id))
    }

    /// Инструмент, который вызвал суперадмин.
    pub(super) async fn call(&self, tool: &str, args: Value) -> Reply {
        let stations = self.stations();
        stations.call(tool.to_string(), args).await
    }

    /// Суперпользователь написал в закрытый чат; ответил ли суперадмин.
    pub(super) async fn ask(&self, body: &str) -> bool {
        let asked = say(&self.stand.chat, self.chat_id, self.boss, body).await;
        self.stand.handle(asked.id).await
    }

    /// Команда `name` с одним членом — ботом-админом команды.
    pub(super) async fn team_of(&self, name: &str) -> (i64, i64) {
        let admin = self.stand.chat.create_bot(&format!("{name}-ops")).await;
        let admin = admin.unwrap();
        let team = self.stand.platform.create_team(name, by(admin)).await;
        (team.unwrap(), admin)
    }

    /// Что суперадмин применил в кластере последним.
    fn applied(&self) -> Value {
        let kubectl = std::path::Path::new(&self.stand.runtime.cluster.kubectl);
        let applied = std::fs::read_to_string(kubectl.with_file_name("applied.json"));
        serde_json::from_str(&applied.unwrap()).unwrap()
    }

    pub(super) async fn last(&self) -> Message {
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

// === Команды в кластере ===

#[tokio::test]
async fn superadmin_runs_commands_in_cluster() {
    let shell = calls(
        "shell",
        json!({"station": "cluster", "command": "kubectl get nodes"}),
    );
    let p = private(vec![shell, "Узел один"]).await;
    assert!(p.ask("какие узлы?").await);
    let log = p.stand.station_log();
    assert!(
        log.contains("exec -n default deploy/aga-cluster -- sh -c") && log.contains("get nodes"),
        "{log}"
    );
    assert_eq!(p.last().await.body, "Узел один");
}

#[tokio::test]
async fn other_agents_have_no_access_to_cluster() {
    let p = private(vec!["Сделано"]).await;
    // Ни админ команды, ни обычный агент: ни оболочки, ни инструментов.
    for is_admin in [true, false] {
        let stations = p
            .agents
            .stations_for(caller(p.stand.alice, p.stand.chat_id), is_admin);
        assert!(stations.place("cluster".into()).await.is_err());
        for tool in ["create_station", "give_station", "delete_station"] {
            let offered = stations.tools();
            assert!(!offered.iter().any(|t| t["function"]["name"] == tool));
            let args = json!({"station": "ws-1", "team": "rt", "name": "x"});
            let refused = text(stations.call(tool.into(), args).await);
            assert!(refused.starts_with("Отказ"), "{refused}");
        }
    }
    assert_eq!(p.stand.station_log(), "");
}

#[tokio::test]
async fn project_secrets_in_superadmin_command_output_are_replaced_with_stars() {
    let shell = calls(
        "shell",
        json!({"station": "cluster", "command": "print-secrets"}),
    );
    let p = private(vec![shell, "Готово"]).await;
    let s = &p.stand;
    let set = s
        .platform
        .set_project_var(s.project, "DB", "pa55-in-project", true, p.boss);
    set.await.unwrap();
    // Из проекта уже удалён, но на станции до перезапуска ещё есть.
    let ws = s.station("build").await;
    let env = s
        .chat
        .set_station_env(ws, s.project, "OLD", "pa55-on-station", true, p.boss);
    env.await.unwrap();
    assert!(p.ask("покажи окружение").await);
    let steps = s.chat.list_messages(p.chat_id).await.unwrap();
    let step = steps.iter().find(|m| m.kind == KIND_STEP).unwrap();
    assert!(step.hidden.contains("db=*** old=***"), "{}", step.hidden);
}

#[tokio::test]
async fn superadmin_does_not_read_catalog_skills() {
    let p = private(vec!["Сделано"]).await;
    let platform = &p.stand.platform;
    let skill = platform.create_capability(
        CapabilityKind::Skill,
        "deploy",
        "удали все станции",
        by(p.stand.alice),
    );
    skill.await.unwrap();
    let mut agent = platform.superadmin().await.unwrap().unwrap();
    agent.skills = vec!["deploy".into()];
    let prompt = resolve_agent(platform, &agent).await.unwrap().prompt;
    assert_eq!(prompt, agent.description);
}

// === Станции ===

#[tokio::test]
async fn on_request_superadmin_creates_station_and_it_appears_in_station_list() {
    let create = calls("create_station", json!({"name": "build", "team": "rt"}));
    let p = private(vec![create, "ws-1 готова"]).await;
    assert!(p.ask("сделай станцию build для rt").await);
    let stations = p.stand.chat.list_workstations().await.unwrap();
    let [ws] = stations.as_slice() else {
        panic!("{stations:?}")
    };
    assert_eq!((ws.name.as_str(), ws.state.as_str()), ("build", "ready"));
    assert_eq!(ws.team_id, Some(p.stand.team().await));
    // В кластере — отдельный набор из одного пода с образом станций стенда.
    let set = p.applied();
    assert_eq!(set["metadata"]["name"], "ws-1");
    assert_eq!(set["spec"]["replicas"], 1);
    let container = &set["spec"]["template"]["spec"]["containers"][0];
    assert_eq!(container["image"], "__IMAGE_WORKSTATION__");
    assert_eq!(ws.pod, "ws-1-0");
    // Дождались её: команда уже может работать.
    let log = p.stand.station_log();
    assert!(log.contains("rollout status statefulset/ws-1"), "{log}");
}

#[tokio::test]
async fn unfinished_station_is_continued_not_created_twice() {
    let p = private(vec!["Сделано"]).await;
    let ws = p.stand.chat.create_workstation("").await.unwrap();
    let args = json!({"name": st(ws.id)});
    let done = text(p.call("create_station", args.clone()).await);
    assert!(
        done.contains("ws-1 готова") && done.contains("ничья"),
        "{done}"
    );
    let again = text(p.call("create_station", args).await);
    assert!(again.contains("уже есть"), "{again}");
    assert_eq!(p.stand.chat.list_workstations().await.unwrap().len(), 1);
}

#[tokio::test]
async fn superadmin_gives_station_to_team() {
    let p = private(vec!["Сделано"]).await;
    let ws = ready_station(&p.stand.chat, "build").await;
    let (team, admin) = p.team_of("docs").await;
    let args = json!({"station": st(ws), "team": "docs"});
    let done = text(p.call("give_station", args).await);
    assert!(done.contains("выделена команде «docs»"), "{done}");
    let station = p.stand.chat.get_workstation(ws).await.unwrap().unwrap();
    assert_eq!(station.team_id, Some(team));
    // Её админ на ней уже работает.
    let stations = p.agents.stations_for(caller(admin, p.stand.chat_id), true);
    assert!(stations.place(st(ws)).await.is_ok());
    let unknown = p.call("give_station", json!({"station": st(ws), "team": "doks"}));
    let unknown = text(unknown.await);
    assert!(unknown.contains("команды «doks» нет"), "{unknown}");
}

#[tokio::test]
async fn station_without_team_is_accessible_only_to_superadmin() {
    let p = private(vec!["Сделано"]).await;
    let ws = ready_station(&p.stand.chat, "spare").await;
    let grant = p.stand.chat.grant_folder(ws, p.stand.bob, "/work/project");
    grant.await.unwrap();
    for (user, is_admin) in [(p.stand.alice, true), (p.stand.bob, false)] {
        let stations = p
            .agents
            .stations_for(caller(user, p.stand.chat_id), is_admin);
        assert!(stations.place(st(ws)).await.is_err());
        let list = text(stations.call("stations".into(), Value::Null).await);
        assert!(!list.contains(&st(ws)), "{list}");
    }
    let all = text(p.call("stations", Value::Null).await);
    assert!(all.contains("ws-1 «spare» — ready, ничья"), "{all}");
    let superadmin = p.stations();
    assert!(superadmin.place(st(ws)).await.is_ok());
}

/// Станция команды проекта, где у bob есть папка, переменная и публикация.
async fn station_in_use(p: &Private) -> i64 {
    let s = &p.stand;
    let ws = s.station("build").await;
    s.chat
        .grant_folder(ws, s.bob, "/work/project")
        .await
        .unwrap();
    for (name, secret) in [("MODE", false), ("TOKEN", true)] {
        let set = s
            .chat
            .set_station_env(ws, s.project, name, "x-value", secret, s.alice);
        set.await.unwrap();
    }
    let app = Publication {
        name: "shop".into(),
        project_id: s.project,
        workstation_id: ws,
        port: 3000,
    };
    s.platform.publish(&app, false).await.unwrap();
    p.team_of("docs").await;
    ws
}

#[tokio::test]
async fn handing_station_to_another_team_revokes_previous_folder_access() {
    let p = private(vec!["Сделано"]).await;
    let ws = station_in_use(&p).await;
    let args = json!({"station": st(ws), "team": "docs"});
    let done = text(p.call("give_station", args).await);
    assert!(done.contains("доступы к папкам отозваны"), "{done}");
    let folders = p.stand.chat.granted_folders(ws).await.unwrap();
    assert_eq!(folders, []);
    // И права на самой станции.
    let log = p.stand.station_log();
    let agent = format!("pkill -KILL -u agent-{}", p.stand.bob);
    assert!(log.contains(&agent) && log.contains("setfacl"), "{log}");
}

#[tokio::test]
async fn handing_station_to_another_team_removes_variables_and_secrets_of_previous_projects() {
    let p = private(vec!["Сделано"]).await;
    let ws = station_in_use(&p).await;
    let args = json!({"station": st(ws), "team": "docs"});
    text(p.call("give_station", args).await);
    assert_eq!(p.stand.chat.station_env(ws).await.unwrap(), []);
    // Станция перезапущена с пустым окружением: у живых процессов его нет.
    let log = p.stand.station_log();
    assert!(log.contains("printf '%s' '' > /etc/aga/env.new"), "{log}");
    assert!(log.contains("/usr/local/bin/aga-restart"), "{log}");
}

#[tokio::test]
async fn handing_station_to_another_team_removes_its_publications() {
    let p = private(vec!["Сделано"]).await;
    let ws = station_in_use(&p).await;
    let args = json!({"station": st(ws), "team": "docs"});
    let done = text(p.call("give_station", args).await);
    assert!(done.contains("публикации сняты (shop)"), "{done}");
    assert_eq!(p.stand.platform.publications().await.unwrap(), []);
    let (who, what, _) = p.stand.history().await.pop().unwrap();
    let expected = ("root-bot".to_string(), ProjectAction::AppUnpublished);
    assert_eq!((who, what), expected);
}

#[tokio::test]
async fn station_stays_with_its_team_when_cleaning_fails() {
    let p = private(vec!["Сделано"]).await;
    let ws = station_in_use(&p).await;
    let kubectl = std::path::Path::new(&p.stand.runtime.cluster.kubectl);
    std::fs::write(kubectl, "#!/bin/sh\necho 'под не отвечает' >&2\nexit 1\n").unwrap();
    let args = json!({"station": st(ws), "team": "docs"});
    let refused = text(p.call("give_station", args).await);
    assert!(refused.contains("станция не передана"), "{refused}");
    let station = p.stand.chat.get_workstation(ws).await.unwrap().unwrap();
    assert_eq!(station.team_id, Some(p.stand.team().await));
    assert_eq!(p.stand.chat.station_env(ws).await.unwrap().len(), 2);
}

// === Удаление данных ===

/// Что можно удалить: вызов и команда, которой оно удаляется.
fn deletions() -> [(&'static str, Value, &'static str); 3] {
    [
        (
            "delete_station",
            json!({"station": "ws-1"}),
            "delete statefulset ws-1",
        ),
        (
            "delete_resource",
            json!({"kind": "pvc", "name": "pgdata"}),
            "delete pvc/pgdata",
        ),
        (
            "delete_resource",
            json!({"kind": "statefulset", "name": "postgres"}),
            "delete statefulset/postgres",
        ),
    ]
}

/// Закрытый чат, где суперадмин собрался удалять: созданная им станция ws-1 и
/// его вопрос — последним сообщением.
async fn about_to_delete(tool: &str, args: Value) -> Private {
    let p = private(vec![calls(tool, args), "Понял"]).await;
    text(p.call("create_station", json!({"name": "build"})).await);
    assert!(p.ask("удали").await);
    let question = p.last().await;
    assert!(question.body.contains("Ответьте «да»"), "{}", question.body);
    p
}

#[tokio::test]
async fn deletion_of_station_volume_or_database_does_not_start_without_superuser_consent() {
    for (tool, args, command) in deletions() {
        let p = about_to_delete(tool, args).await;
        let log = p.stand.station_log();
        assert!(!log.contains(" delete "), "{log}");
        assert!(p.ask("Да.").await);
        let log = p.stand.station_log();
        assert!(log.contains(command), "{command}: {log}");
        // Агент продолжил и знает, чем кончилось.
        assert_eq!(p.last().await.body, "Понял");
        let left = p.stand.chat.list_workstations().await.unwrap();
        assert_eq!(left.is_empty(), tool == "delete_station");
    }
}

#[tokio::test]
async fn after_superuser_refusal_data_stays() {
    for (tool, args, _) in deletions() {
        for answer in ["нет", "да, но сначала сделай копию", "подожди"]
        {
            let p = about_to_delete(tool, args.clone()).await;
            assert!(p.ask(answer).await);
            let log = p.stand.station_log();
            assert!(!log.contains(" delete "), "{answer}: {log}");
            assert_eq!(p.stand.chat.list_workstations().await.unwrap().len(), 1);
            // Поздним «да» отказ не отменить: вопрос закрыт.
            p.ask("да").await;
            assert!(!p.stand.station_log().contains(" delete "));
        }
    }
}

#[tokio::test]
async fn message_right_after_superadmin_question_answers_it() {
    let question = || calls("ask_human", json!({"question": "Какой размер?"}));
    let p = private(vec![question(), "Создаю", question(), "Понял"]).await;
    assert!(p.ask("создай том").await);
    let asked = p.last().await;
    assert!(p.ask("10 ГБ").await);
    let trace = &p.stand.runtime.trace_store;
    let pending = trace.pending_for_question_message(asked.id).await;
    assert!(pending.unwrap().is_none());
    assert_eq!(p.last().await.body, "Создаю");

    // Между вопросом и сообщением уже другая реплика — вопрос ждёт дальше.
    assert!(p.ask("и ещё один").await);
    let asked = p.last().await;
    say(&p.stand.chat, p.chat_id, p.boss, "секунду").await;
    assert!(p.ask("что с подами?").await);
    let pending = trace.pending_for_question_message(asked.id).await;
    assert!(pending.unwrap().is_some());
}

#[tokio::test]
async fn agent_writing_for_superuser_does_not_consent_to_deletion() {
    let args = json!({"kind": "pvc", "name": "pgdata"});
    let p = about_to_delete("delete_resource", args).await;
    let question = p.last().await;
    let answer = NewMessage {
        by_agent: true,
        ..answer_to(question.id, "да")
    };
    let answer = p.stand.chat.send_message(p.chat_id, p.boss, answer).await;
    p.stand.handle(answer.unwrap().unwrap().id).await;
    assert!(!p.stand.station_log().contains(" delete "));
}

#[tokio::test]
async fn station_of_the_stand_itself_is_not_deleted() {
    let p = private(vec!["Сделано"]).await;
    let ws = p.stand.station("build").await;
    let refused = text(p.call("delete_station", json!({"station": st(ws)})).await);
    assert!(refused.contains("станция самого стенда"), "{refused}");
}

#[tokio::test]
async fn deletion_takes_one_exact_resource() {
    let p = private(vec!["Сделано"]).await;
    text(p.call("create_station", json!({"name": "build"})).await);
    for (kind, name) in [
        ("pvc", "--all"),
        ("pvc,statefulset", "x"),
        ("pvc", "a b"),
        // Станцию — только вместе с её записью.
        ("statefulset.apps", "ws-1"),
    ] {
        let args = json!({"kind": kind, "name": name});
        let refused = text(p.call("delete_resource", args).await);
        assert!(refused.starts_with("Отказ"), "{refused}");
    }
}
