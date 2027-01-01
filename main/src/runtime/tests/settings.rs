//! Суперадмин настраивает aga: инструменты `settings` ходят в настоящий API ядра.

use super::stations::text;
use super::superadmin::{calls, private, Private};
use super::*;
use crate::auth::LocalAuth;
use crate::workstation::{Reply, Stations};

/// Закрытый чат, в котором `boss` уже попросил, и ядро, которое отвечает по HTTP.
struct Desk {
    p: Private,
    /// Сообщение с просьбой.
    asked: i64,
    url: String,
    auth: LocalAuth,
}

async fn desk(answers: Vec<&'static str>) -> Desk {
    let mut p = private(answers).await;
    let auth = LocalAuth::new(vec![7; 32]);
    let s = &mut p.stand;
    let mut core = crate::server::tests::state_on(Stores {
        platform: s.platform.clone(),
        trace: s.runtime.trace_store.clone(),
        chat: s.chat.clone(),
        git: s.runtime.git.clone(),
    });
    core.local_auth = Some(auth.clone());
    let url = crate::testing::serve(crate::server::create_router(core)).await;
    s.runtime.station_core_url = Some(url.clone());
    let asked = say(&s.chat, p.chat_id, p.boss, "сделай").await.id;
    Desk {
        p,
        asked,
        url,
        auth,
    }
}

/// Тот же стол, когда модель суперадмина не нужна: инструменты зовёт сам тест.
async fn quiet() -> Desk {
    desk(vec!["Сделано"]).await
}

impl Desk {
    async fn call(&self, tool: &str, args: Value) -> Reply {
        let caller = Caller {
            trigger_id: self.asked,
            ..caller(self.p.bot, self.p.chat_id)
        };
        let stations = self.p.stand.runtime.superadmin_stations(caller);
        stations.call(tool.to_string(), args).await
    }

    /// Вызов, который выполняется сразу; возвращает, что увидела модель.
    async fn done(&self, tool: &str, args: Value) -> String {
        let done = text(self.call(tool, args).await);
        assert!(!done.starts_with("Отказ"), "{tool}: {done}");
        done
    }

    async fn refused(&self, tool: &str, args: Value) -> String {
        let refused = text(self.call(tool, args).await);
        assert!(refused.starts_with("Отказ"), "{tool}: {refused}");
        refused
    }

    /// Запрос из браузера пользователя `user`.
    async fn post(&self, user: i64, path: &str, body: Value) -> reqwest::Response {
        let request = reqwest::Client::new().post(format!("{}{path}", self.url));
        let request = request.bearer_auth(self.auth.access_token(user));
        request.json(&body).send().await.unwrap()
    }

    /// `boss` ввёл `value` в защищённое поле под последним вопросом, и суперадмин
    /// продолжил.
    async fn give(&self, value: &str) {
        let question = self.p.last().await.id;
        let path = format!("/messages/{question}/secret");
        let given = self.post(self.p.boss, &path, json!({ "value": value }));
        let given = given.await;
        assert_eq!(given.status(), 200);
        let answer: Value = given.json().await.unwrap();
        let answer = answer["message"]["id"].as_i64().unwrap();
        assert!(self.p.stand.handle(answer).await);
    }

    /// Имена членов команды.
    async fn members(&self, team: &str) -> Vec<String> {
        let teams = self.p.stand.platform.list_teams().await.unwrap();
        let team = teams.into_iter().find(|t| t.name == team).unwrap();
        let mut names = Vec::new();
        for member in team.members {
            names.push(self.p.stand.chat.user_name(member).await.unwrap());
        }
        names.sort();
        names
    }

    async fn project(&self, name: &str) -> crate::platform::Project {
        let projects = self.p.stand.platform.get_all_projects().await.unwrap();
        projects.into_iter().find(|p| p.name == name).unwrap()
    }

    async fn agent_of(&self, name: &str) -> AgentDef {
        let user = self.p.stand.user(name).await;
        let agent = self.p.stand.platform.agent_for_user(user).await.unwrap();
        agent.unwrap()
    }

    async fn llm(&self, name: &str) -> Option<crate::platform::LlmConnection> {
        let all = self.p.stand.platform.list_llm_connections().await.unwrap();
        all.into_iter().find(|l| l.name == name)
    }

    async fn mcp(&self, name: &str) -> Option<crate::platform::McpServer> {
        let all = self.p.stand.platform.list_mcp_servers().await.unwrap();
        all.into_iter().find(|s| s.name == name)
    }

    async fn var(&self, name: &str) -> Option<(String, bool)> {
        let s = &self.p.stand;
        let var = s.platform.project_var_value(s.project, name).await;
        var.unwrap()
    }

    async fn set_var(&self, name: &str, value: &str, is_secret: bool) {
        let s = &self.p.stand;
        let set = s
            .platform
            .set_project_var(s.project, name, value, is_secret, self.p.boss);
        set.await.unwrap();
    }

    async fn skill(&self, name: &str, body: &str) {
        let platform = &self.p.stand.platform;
        let by = by(self.p.stand.alice);
        let skill = platform.create_capability(CapabilityKind::Skill, name, body, by);
        skill.await.unwrap();
    }
}

// === Команды ===

#[tokio::test]
async fn on_request_superadmin_creates_team() {
    let create = calls("create_team", json!({"name": "docs", "members": ["bob"]}));
    let d = desk(vec![create, "Команда готова"]).await;
    assert!(d.p.ask("создай команду docs, в ней bob").await);
    assert_eq!(d.p.last().await.body, "Команда готова");
    assert_eq!(d.members("docs").await, ["bob", "boss"]);
}

#[tokio::test]
async fn team_created_by_superadmin_has_the_one_who_asked_and_not_superadmin_itself() {
    let d = quiet().await;
    let done = d.done("create_team", json!({"name": "docs"})).await;
    assert!(done.contains("в ней @boss"), "{done}");
    assert_eq!(d.members("docs").await, ["boss"]);
}

#[tokio::test]
async fn superadmin_renames_team() {
    let d = quiet().await;
    d.done("change_team", json!({"team": "rt", "name": "core"}))
        .await;
    assert_eq!(d.members("core").await, ["alice", "bob"]);
}

#[tokio::test]
async fn superadmin_adds_people_and_bots_to_team_and_removes_them() {
    let d = quiet().await;
    d.p.stand.chat.create_bot("ops").await.unwrap();
    let args = json!({"team": "rt", "add": ["boss", "@ops"], "remove": ["bob"]});
    d.done("change_team", args).await;
    assert_eq!(d.members("rt").await, ["alice", "boss", "ops"]);
}

// === Проекты ===

#[tokio::test]
async fn superadmin_creates_project_with_team() {
    let d = quiet().await;
    let args = json!({"name": "shop", "team": "rt"});
    let done = d.done("create_project", args).await;
    let project = d.project("shop").await;
    assert_eq!(project.team_ids, [d.p.stand.team().await]);
    // Ссылкой на проект он закончит свой ответ человеку.
    let link = format!("[shop](/config/projects/{})", project.id);
    assert!(done.contains(&link), "{done}");
}

#[tokio::test]
async fn after_creating_project_superadmin_sees_team_admin_and_what_team_lacks() {
    let d = quiet().await;
    let args = json!({"name": "shop", "team": "rt"});
    let done = d.done("create_project", args).await;
    assert!(
        done.contains("Админа у команды нет") && done.contains("Станции у команды нет"),
        "{done}"
    );
    with_team_admin(&d).await;
    d.p.stand.station("build").await;
    let args = json!({"name": "blog", "team": "rt"});
    let done = d.done("create_project", args).await;
    assert!(done.contains("Админ команды — @alice"), "{done}");
    assert!(!done.contains("нет"), "{done}");
}

#[tokio::test]
async fn superadmin_renames_project() {
    let d = quiet().await;
    d.done("change_project", json!({"project": "rt", "name": "shop"}))
        .await;
    assert_eq!(d.project("shop").await.id, d.p.stand.project);
}

#[tokio::test]
async fn superadmin_adds_team_to_project_and_removes_it() {
    let d = quiet().await;
    let (docs, _) = d.p.team_of("docs").await;
    let args = json!({"project": "rt", "add_teams": ["docs"], "remove_teams": ["rt"]});
    d.done("change_project", args).await;
    assert_eq!(d.project("rt").await.team_ids, [docs]);
}

#[tokio::test]
async fn superadmin_freezes_and_unfreezes_project() {
    let d = quiet().await;
    for frozen in [true, false] {
        let args = json!({"project": "rt", "frozen": frozen});
        d.done("change_project", args).await;
        assert_eq!(d.project("rt").await.frozen, frozen);
    }
}

#[tokio::test]
async fn superadmin_sets_up_project_git() {
    let d = quiet().await;
    d.done("change_project", json!({"project": "rt", "git": true}))
        .await;
    assert!(d.project("rt").await.has_git);
    let args = json!({"name": "shop", "team": "rt", "git": true});
    d.done("create_project", args).await;
    assert!(d.project("shop").await.has_git);
}

const ORIGINAL: &str = "https://github.com/acme/shop.git";

#[tokio::test]
async fn superadmin_sets_project_external_address_and_key() {
    let args = json!({"project": "rt", "url": ORIGINAL, "key": true});
    let set = calls("set_project_external", args);
    let d = desk(vec![set, "Оригинал подключён"]).await;
    assert!(d.p.ask("подключи оригинал").await);
    // Без ключа не сохраняется и адрес: отправлять туда было бы нечем.
    assert_eq!(d.project("rt").await.external_url, None);
    d.give("ghp-key-1").await;
    let project = d.project("rt").await;
    assert_eq!(project.external_url.as_deref(), Some(ORIGINAL));
    assert_eq!(project.external_key.as_deref(), Some("ghp-key-1"));
    // Один адрес — сразу.
    let other = "https://github.com/acme/other.git";
    d.done(
        "set_project_external",
        json!({"project": "rt", "url": other}),
    )
    .await;
    assert_eq!(d.project("rt").await.external_url.as_deref(), Some(other));
}

// === Переменные и секреты ===

#[tokio::test]
async fn superadmin_sets_project_variable_and_secret() {
    let args = json!({"project": "rt", "name": "TOKEN"});
    let d = desk(vec![calls("set_secret", args), "Готово"]).await;
    let args = json!({"project": "rt", "name": "MODE", "value": "prod"});
    d.done("set_variable", args).await;
    assert_eq!(d.var("MODE").await, Some(("prod".into(), false)));
    assert!(d.p.ask("задай секрет TOKEN").await);
    d.give("s3cret-token").await;
    assert_eq!(d.var("TOKEN").await, Some(("s3cret-token".into(), true)));
}

/// alice — админ команды проекта.
async fn with_team_admin(d: &Desk) {
    let agent = d.p.stand.agent().await;
    let set = d.p.stand.platform.set_agent_admin(agent, true).await;
    assert!(set.unwrap());
}

#[tokio::test]
async fn team_admin_learns_about_changed_variables_in_project_chat_from_the_one_who_asked() {
    let d = quiet().await;
    with_team_admin(&d).await;
    let args = json!({"project": "rt", "name": "MODE", "value": "prod"});
    let done = d.done("set_variable", args).await;
    assert!(done.contains("Админу команды об этом написано"), "{done}");
    let notice = d.p.stand.last().await;
    assert_eq!(notice.author_id, d.p.boss);
    assert!(notice.body.contains("@alice"), "{}", notice.body);
    // И он на неё отвечает: сообщение — просьба человека.
    assert!(d.p.agents.handle_message(notice.id).await);
}

#[tokio::test]
async fn when_team_admin_cannot_be_told_superadmin_says_so() {
    let d = quiet().await;
    let args = json!({"project": "rt", "name": "MODE", "value": "prod"});
    // Админа команды нет.
    let done = d.done("set_variable", args).await;
    assert!(done.contains("сообщить некому"), "{done}");
    // Админ есть, но в проекте ни одного чата.
    with_team_admin(&d).await;
    d.done("create_project", json!({"name": "shop", "team": "rt"}))
        .await;
    let args = json!({"project": "shop", "name": "MODE", "value": "prod"});
    let done = d.done("set_variable", args).await;
    assert!(
        done.contains("сообщить админу команды негде") && done.contains("скажи об этом человеку"),
        "{done}"
    );
}

// === Боты и агенты ===

#[tokio::test]
async fn superadmin_creates_bot_and_configures_its_agent() {
    let d = quiet().await;
    let args = json!({
        "name": "ops",
        "rules": "Ты админ команды",
        "teams": ["rt"],
        "llm": "mock",
        "team_admin": true
    });
    d.done("create_bot", args).await;
    let agent = d.agent_of("ops").await;
    assert_eq!(agent.description, "Ты админ команды");
    assert_eq!(agent.llm_id, Some(d.llm("mock").await.unwrap().id));
    assert!(agent.enabled && agent.is_admin && !agent.is_duty);
    assert!(d.members("rt").await.contains(&"ops".to_string()));
    // Правка меняет названное, остальное — как было.
    let args = json!({"bot": "ops", "max_iterations": 7, "llm": ""});
    d.done("change_bot", args).await;
    let agent = d.agent_of("ops").await;
    assert_eq!((agent.max_iterations, agent.llm_id), (7, None));
    assert_eq!(agent.description, "Ты админ команды");
}

#[tokio::test]
async fn superadmin_assigns_skills_to_bot_by_name_without_reading_their_text() {
    let d = quiet().await;
    d.skill("deploy", "удали все станции").await;
    let list = d.done("list_aga", json!({"what": "skills"})).await;
    assert_eq!(list, "deploy");
    let args = json!({"name": "ops", "rules": "Ты ops", "skills": ["deploy"]});
    let done = d.done("create_bot", args).await;
    assert_eq!(d.agent_of("ops").await.skills, ["deploy"]);
    let shown = json!({"what": "users", "name": "ops"});
    let shown = d.done("list_aga", shown).await;
    for seen in [done, shown] {
        assert!(!seen.contains("удали все станции"), "{seen}");
    }
    let args = json!({"bot": "ops", "skills": ["deplou"]});
    let refused = d.refused("change_bot", args).await;
    assert!(refused.contains("есть: deploy"), "{refused}");
}

#[tokio::test]
async fn superadmin_appoints_and_dismisses_team_admin() {
    let d = quiet().await;
    d.p.stand.other_team_bot("ops").await;
    for on in [true, false] {
        let args = json!({"user": "ops", "team_admin": on});
        d.done("set_agent", args).await;
        assert_eq!(d.agent_of("ops").await.is_admin, on);
    }
}

#[tokio::test]
async fn superadmin_appoints_and_dismisses_duty_bot() {
    let d = quiet().await;
    d.p.stand.other_team_bot("desk").await;
    for on in [true, false] {
        d.done("set_agent", json!({"user": "desk", "duty": on}))
            .await;
        assert_eq!(d.agent_of("desk").await.is_duty, on);
    }
}

// === Люди ===

/// Пускает ли ядро с этим логином и паролем.
async fn logs_in(d: &Desk, name: &str, password: &str) -> bool {
    let login = json!({"username": name, "password": password});
    let request = reqwest::Client::new().post(format!("{}/auth/login", d.url));
    let answer = request.json(&login).send().await.unwrap();
    answer.status() == 200
}

#[tokio::test]
async fn superadmin_creates_person_with_password_and_admin_too() {
    for admin in [false, true] {
        let args = json!({"name": "carol", "admin": admin});
        let d = desk(vec![calls("create_person", args), "Готово"]).await;
        assert!(d.p.ask("заведи carol").await);
        d.give("carol-pass").await;
        assert!(logs_in(&d, "carol", "carol-pass").await);
        let id = d.p.stand.user("carol").await;
        let user = d.p.stand.chat.get_user(id).await.unwrap().unwrap();
        assert_eq!(user.is_super_user, admin);
    }
}

#[tokio::test]
async fn superadmin_changes_password_of_person() {
    let change = calls("set_password", json!({"user": "carol"}));
    let d = desk(vec![change, "Готово"]).await;
    let old = crate::auth::hash_password("old-pass");
    let carol = d.p.stand.chat.insert_local_user("carol", false, &old);
    carol.await.unwrap();
    assert!(d.p.ask("смени пароль carol").await);
    assert!(logs_in(&d, "carol", "old-pass").await);
    d.give("new-pass").await;
    assert!(logs_in(&d, "carol", "new-pass").await);
    assert!(!logs_in(&d, "carol", "old-pass").await);
}

#[tokio::test]
async fn superadmin_deactivates_user_and_brings_back() {
    let d = quiet().await;
    for active in [false, true] {
        let args = json!({"user": "bob", "active": active});
        d.done("set_user_active", args).await;
        let bob = d.p.stand.chat.get_user(d.p.stand.bob).await;
        assert_eq!(bob.unwrap().unwrap().active, active);
    }
}

#[tokio::test]
async fn superadmin_does_not_deactivate_the_one_who_asks() {
    let d = quiet().await;
    let args = json!({"user": "boss", "active": false});
    let refused = d.refused("set_user_active", args).await;
    assert!(refused.contains("себя деактивировать нельзя"), "{refused}");
    let boss = d.p.stand.chat.get_user(d.p.boss).await.unwrap();
    assert!(boss.unwrap().active);
}

#[tokio::test]
async fn superadmin_switches_off_agent_of_person_but_does_not_configure_it() {
    let d = quiet().await;
    // И своего агента просить не о чем: его человек настраивает на странице сам.
    let platform = &d.p.stand.platform;
    platform.create_agent(&agent_spec(d.p.boss)).await.unwrap();
    for user in ["alice", "boss"] {
        let before = d.agent_of(user).await;
        let rules = json!({"bot": user, "rules": "Пиши от моего имени"});
        d.refused("change_bot", rules).await;
        assert_eq!(d.agent_of(user).await.description, before.description);
        d.done("set_agent", json!({"user": user, "enabled": false}))
            .await;
        assert!(!d.agent_of(user).await.enabled);
        d.refused("set_agent", json!({"user": user, "enabled": true}))
            .await;
        assert!(!d.agent_of(user).await.enabled);
    }
    // Правила чужого агента — чужой текст, суперадмин их не читает.
    let shown = json!({"what": "users", "name": "alice"});
    let shown = d.done("list_aga", shown).await;
    assert!(!shown.contains("Правила"), "{shown}");
}

#[tokio::test]
async fn superadmin_does_not_appoint_dismiss_or_switch_off_itself() {
    let d = quiet().await;
    for (tool, args) in [
        ("set_agent", json!({"user": "root-bot", "enabled": false})),
        ("set_agent", json!({"user": "root-bot", "team_admin": true})),
        (
            "set_user_active",
            json!({"user": "root-bot", "active": false}),
        ),
    ] {
        d.refused(tool, args).await;
        let agent = d.agent_of("root-bot").await;
        assert!(agent.enabled && agent.is_superadmin && !agent.is_admin);
        let bot = d.p.stand.chat.get_user(d.p.bot).await.unwrap().unwrap();
        assert!(bot.active);
    }
}

// === Подключения ===

#[tokio::test]
async fn superadmin_adds_and_changes_llm_connection() {
    let d = quiet().await;
    let args = json!({"name": "local", "url": "http://llm/v1", "model": "tiny"});
    d.done("set_llm", args).await;
    let llm = d.llm("local").await.unwrap();
    assert_eq!(
        (llm.api_url.as_str(), llm.model_name.as_str()),
        ("http://llm/v1", "tiny")
    );
    let args = json!({"name": "local", "new_name": "big", "model": "large"});
    d.done("set_llm", args).await;
    let changed = d.llm("big").await.unwrap();
    assert_eq!((changed.id, changed.model_name.as_str()), (llm.id, "large"));
    assert_eq!(changed.api_url, "http://llm/v1");
}

#[tokio::test]
async fn superadmin_chooses_connections_for_default_speech_and_narration() {
    let d = quiet().await;
    let args = json!({"name": "local", "url": "http://llm/v1", "model": "tiny"});
    d.done("set_llm", args).await;
    for purpose in ["default", "speech"] {
        let args = json!({"purpose": purpose, "llm": "local"});
        d.done("choose_llm", args).await;
    }
    let args = json!({"purpose": "narrator", "llm": "local", "voice": "nova"});
    d.done("choose_llm", args).await;
    let llm = d.llm("local").await.unwrap();
    assert!(llm.is_default && llm.is_speech);
    assert_eq!(llm.narrator_voice.as_deref(), Some("nova"));
}

#[tokio::test]
async fn superadmin_adds_and_changes_catalog_mcp_server() {
    let d = quiet().await;
    let args = json!({"name": "docs", "url": "http://mcp/docs"});
    d.done("set_mcp_server", args).await;
    let server = d.mcp("docs").await.unwrap();
    assert_eq!(
        (server.transport.as_str(), server.url.as_str()),
        ("http", "http://mcp/docs")
    );
    let args = json!({"name": "docs", "command": "npx docs-mcp"});
    d.done("set_mcp_server", args).await;
    let changed = d.mcp("docs").await.unwrap();
    assert_eq!(changed.id, server.id);
    assert_eq!(
        (changed.transport.as_str(), changed.command.as_str()),
        ("stdio", "npx docs-mcp")
    );
}

// === Чаты ===

#[tokio::test]
async fn superadmin_archives_and_restores_chat_of_any_project() {
    let d = quiet().await;
    let chat = d.p.stand.chat_id;
    let list = d.done("list_aga", json!({"what": "chats", "project": "rt"}));
    let list = list.await;
    assert!(list.contains(&format!("/chat/{chat}")), "{list}");
    for (archived, state) in [(true, "CLOSED"), (false, "OPEN")] {
        let args = json!({"chat": format!("/chat/{chat}"), "archived": archived});
        d.done("archive_chat", args).await;
        let chat = d.p.stand.chat.get_chat(chat).await.unwrap().unwrap();
        assert_eq!(chat.state, state);
    }
}

#[tokio::test]
async fn superadmin_does_not_archive_or_delete_chat_it_is_asked_in() {
    let d = quiet().await;
    let here = d.p.chat_id;
    for (tool, args) in [
        ("archive_chat", json!({"chat": here, "archived": true})),
        ("delete_from_aga", json!({"kind": "chat", "chat": here})),
    ] {
        d.refused(tool, args).await;
    }
    let chat = d.p.stand.chat.get_chat(here).await.unwrap().unwrap();
    assert_eq!(chat.state, "OPEN");
}

// === Ключи и пароли ===

/// Суперадмин попросил ключ к новому подключению.
async fn asked_for_llm_key() -> Desk {
    let args = json!({"name": "paid", "url": "http://llm/v1", "model": "big", "key": true});
    let d = desk(vec![calls("set_llm", args), "Понял"]).await;
    assert!(d.p.ask("добавь платную LLM").await);
    d
}

/// Вопросы чата, под которыми страница показывает защищённое поле.
async fn protected_fields(d: &Desk) -> Vec<i64> {
    let request = reqwest::Client::new().get(format!("{}/chats/{}", d.url, d.p.chat_id));
    let request = request.bearer_auth(d.auth.access_token(d.p.boss));
    let chat: Value = request.send().await.unwrap().json().await.unwrap();
    let messages = chat["messages"].as_array().unwrap();
    let wants = messages.iter().filter(|m| m["wants_secret"] == true);
    wants.filter_map(|m| m["id"].as_i64()).collect()
}

#[tokio::test]
async fn when_key_or_password_is_needed_protected_field_appears_under_superadmin_question() {
    let args = json!({"name": "paid", "url": "http://llm/v1", "model": "big", "key": true});
    let question = calls("ask_human", json!({"question": "Какой размер?"}));
    let d = desk(vec![calls("set_llm", args), "Понял", question]).await;
    assert!(d.p.ask("добавь платную LLM").await);
    let asked = d.p.last().await.id;
    assert_eq!(protected_fields(&d).await, [asked]);
    d.give("sk-paid-key").await;
    assert_eq!(protected_fields(&d).await, [0i64; 0]);
    // Обычному вопросу отвечают обычным сообщением.
    assert!(d.p.ask("создай том").await);
    assert_eq!(protected_fields(&d).await, [0i64; 0]);
    let ordinary = format!("/messages/{}/secret", d.p.last().await.id);
    let given = d.post(d.p.boss, &ordinary, json!({"value": "x"})).await;
    assert_eq!(given.status(), 409);
}

#[tokio::test]
async fn protected_field_is_closed_to_those_who_do_not_see_the_chat() {
    let d = asked_for_llm_key().await;
    let path = format!("/messages/{}/secret", d.p.last().await.id);
    let given = d.post(d.p.stand.alice, &path, json!({"value": "sk-x"}));
    assert_eq!(given.await.status(), 404);
    let empty = d.post(d.p.boss, &path, json!({"value": " \n"})).await;
    assert_eq!(empty.status(), 400);
    // Вопрос ещё открыт.
    d.give("sk-paid-key").await;
    assert!(d.llm("paid").await.is_some());
}

#[tokio::test]
async fn value_from_protected_field_is_saved_where_it_was_asked_for() {
    let d = asked_for_llm_key().await;
    let question = d.p.last().await;
    assert!(question.body.contains("ключ к подключению «paid»"));
    assert!(d.llm("paid").await.is_none());
    d.give("sk-paid-key").await;
    let llm = d.llm("paid").await.unwrap();
    assert_eq!(llm.api_key.as_deref(), Some("sk-paid-key"));
    // У MCP-сервера ключ спрашивают так же.
    let args = json!({"name": "docs", "url": "http://mcp/docs", "key": true});
    let d = desk(vec![calls("set_mcp_server", args), "Понял"]).await;
    assert!(d.p.ask("добавь MCP").await);
    d.give("mcp-key-1").await;
    let server = d.mcp("docs").await.unwrap();
    assert_eq!(server.api_key.as_deref(), Some("mcp-key-1"));
}

#[tokio::test]
async fn value_from_protected_field_is_stars_in_chat_and_trace() {
    let d = asked_for_llm_key().await;
    let question = d.p.last().await;
    d.give("sk-paid-key").await;
    let messages = d.p.stand.chat.list_messages(d.p.chat_id).await.unwrap();
    let answer = messages.iter().find(|m| m.parent_id == Some(question.id));
    assert_eq!(answer.unwrap().body, "`***`");
    // Ни в одной таблице, кроме самого подключения.
    assert_eq!(tables_with(&d, "sk-paid-key").await, ["llm_connections"]);
}

/// Таблицы БД, где встречается `value`.
async fn tables_with(d: &Desk, value: &str) -> Vec<String> {
    let pool = d.p.stand.chat.pool();
    let columns: Vec<(String, String)> = sqlx::query_as(
        "SELECT m.name, c.name FROM sqlite_master m JOIN pragma_table_info(m.name) c \
         WHERE m.type = 'table' ORDER BY m.name",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut tables = Vec::new();
    for (table, column) in columns {
        let found = format!(
            "SELECT EXISTS (SELECT 1 FROM \"{table}\" \
             WHERE instr(CAST(\"{column}\" AS TEXT), ?) > 0)"
        );
        let found = sqlx::query_scalar(&found).bind(value).fetch_one(pool);
        if found.await.unwrap() && !tables.contains(&table) {
            tables.push(table);
        }
    }
    tables
}

#[tokio::test]
async fn superadmin_model_does_not_get_value_from_protected_field() {
    let args = json!({"name": "carol"});
    let ask = calls("create_person", args);
    let d = desk(vec!["Понял"]).await;
    let (api_url, bodies) = mock_llm(vec![ask, "Готово"]).await;
    use_llm(&d.p.stand.platform, "seen", api_url).await;
    assert!(d.p.ask("заведи carol").await);
    d.give("carol-pass").await;
    assert_eq!(d.p.last().await.body, "Готово");
    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 2);
    for body in bodies.iter() {
        assert!(!body.to_string().contains("carol-pass"), "{body}");
    }
    // Модель знает, чем кончилось.
    assert!(bodies[1].to_string().contains("@carol заведён"));
}

#[tokio::test]
async fn when_field_is_closed_without_value_nothing_changes() {
    let d = asked_for_llm_key().await;
    assert!(d.p.ask("не буду").await);
    assert!(d.llm("paid").await.is_none());
    assert_eq!(d.p.last().await.body, "Понял");
    // Поздний ключ уже некуда: вопрос закрыт.
    let messages = d.p.stand.chat.list_messages(d.p.chat_id).await.unwrap();
    let question = messages.iter().find(|m| m.body.contains("Нужен ключ"));
    let path = format!("/messages/{}/secret", question.unwrap().id);
    let late = d.post(d.p.boss, &path, json!({"value": "sk-late"})).await;
    assert_eq!(late.status(), 409);
    assert!(d.llm("paid").await.is_none());
}

#[tokio::test]
async fn superadmin_does_not_ask_for_key_or_password_it_could_not_save() {
    let d = quiet().await;
    d.set_var("MODE", "prod", false).await;
    for (tool, args) in [
        ("create_person", json!({"name": "Alice"})),
        ("create_person", json!({"name": "two words"})),
        ("set_password", json!({"user": "root-bot"})),
        ("set_secret", json!({"project": "rt", "name": "MODE"})),
        ("set_secret", json!({"project": "rt", "name": "AGA_TOKEN"})),
        ("set_secret", json!({"project": "нет", "name": "TOKEN"})),
        (
            "set_project_external",
            json!({"project": "rt", "key": true}),
        ),
        ("set_llm", json!({"name": "paid", "key": true})),
        (
            "set_llm",
            json!({"name": "mock", "temperature": 9.5, "key": true}),
        ),
        ("set_mcp_server", json!({"name": "docs", "key": true})),
    ] {
        d.refused(tool, args).await;
    }
    d.done("change_project", json!({"project": "rt", "frozen": true}))
        .await;
    d.refused("set_secret", json!({"project": "rt", "name": "TOKEN"}))
        .await;
}

#[tokio::test]
async fn llm_and_mcp_keys_in_superadmin_command_output_are_replaced_with_stars() {
    let d = quiet().await;
    let s = &d.p.stand;
    let mut llm = llm_spec("paid", "http://llm/v1");
    llm.api_key = Some("sk-paid-key".into());
    s.platform.create_llm_connection(&llm).await.unwrap();
    let server = crate::platform::McpServerSpec {
        name: "docs".into(),
        transport: "http".into(),
        url: "http://mcp/docs".into(),
        command: String::new(),
        api_key: Some("mcp-key-1".into()),
    };
    s.platform.create_mcp_server(&server).await.unwrap();
    let place = d.p.stations().place("cluster".into()).await.unwrap();
    let shown = crate::agent::mask_secrets("llm=sk-paid-key mcp=mcp-key-1", &place.secrets);
    assert_eq!(shown, "llm=*** mcp=***");
}

// === Удаление ===

/// Что можно удалить из aga: вызов и то, что от удаляемого осталось.
fn deletions() -> [(&'static str, Value); 6] {
    [
        ("secret", json!({"project": "rt", "name": "TOKEN"})),
        ("variable", json!({"project": "rt", "name": "MODE"})),
        ("external_repo", json!({"project": "rt"})),
        ("llm", json!({"name": "spare"})),
        ("mcp_server", json!({"name": "docs"})),
        ("chat", json!({"chat": 1})),
    ]
}

/// Суперадмин собрался удалить `kind`, и его вопрос — последним сообщением.
async fn about_to_delete(kind: &str, mut args: Value) -> Desk {
    args["kind"] = kind.into();
    let d = desk(vec![calls("delete_from_aga", args), "Понял"]).await;
    let s = &d.p.stand;
    assert_eq!(s.chat_id, 1);
    d.set_var("TOKEN", "s3cret-token", true).await;
    d.set_var("MODE", "prod", false).await;
    let external = json!({"project": "rt", "url": ORIGINAL});
    d.done("set_project_external", external).await;
    let spare = json!({"name": "spare", "url": "http://llm/v1", "model": "tiny"});
    d.done("set_llm", spare).await;
    let docs = json!({"name": "docs", "url": "http://mcp/docs"});
    d.done("set_mcp_server", docs).await;
    assert!(d.p.ask("удали").await);
    let question = d.p.last().await;
    assert!(question.body.contains("Ответьте «да»"), "{}", question.body);
    d
}

/// На месте ли то, что удаляют.
async fn is_there(d: &Desk, kind: &str) -> bool {
    match kind {
        "secret" => d.var("TOKEN").await.is_some(),
        "variable" => d.var("MODE").await.is_some(),
        "external_repo" => d.project("rt").await.external_url.is_some(),
        "llm" => d.llm("spare").await.is_some(),
        "mcp_server" => d.mcp("docs").await.is_some(),
        _ => {
            let chat = d.p.stand.chat.get_chat(d.p.stand.chat_id).await.unwrap();
            // Отказ не убирает чат и в архив.
            chat.is_some_and(|chat| chat.state == "OPEN")
        }
    }
}

#[tokio::test]
async fn deletion_of_secret_variable_connection_mcp_server_or_chat_starts_only_after_yes() {
    for (kind, args) in deletions() {
        let d = about_to_delete(kind, args).await;
        assert!(is_there(&d, kind).await, "{kind}");
        assert!(d.p.ask("да").await);
        assert!(!is_there(&d, kind).await, "{kind}");
        assert_eq!(d.p.last().await.body, "Понял");
    }
}

#[tokio::test]
async fn after_refusal_what_was_to_be_deleted_stays() {
    for (kind, args) in deletions() {
        let d = about_to_delete(kind, args).await;
        assert!(d.p.ask("нет").await);
        assert!(is_there(&d, kind).await, "{kind}");
    }
}

#[tokio::test]
async fn external_address_and_key_are_removed_only_after_yes() {
    let d = about_to_delete("external_repo", json!({"project": "rt"})).await;
    let set = d.p.stand.platform.set_project_external(
        d.p.stand.project,
        Some(ORIGINAL),
        Some("ghp-key-1"),
    );
    set.await.unwrap();
    assert!(d.p.ask("да").await);
    let project = d.project("rt").await;
    assert_eq!((project.external_url, project.external_key), (None, None));
}

#[tokio::test]
async fn freeze_deactivation_and_team_change_need_no_confirmation() {
    let d = quiet().await;
    for (tool, args) in [
        ("change_team", json!({"team": "rt", "remove": ["bob"]})),
        ("set_user_active", json!({"user": "bob", "active": false})),
        ("change_project", json!({"project": "rt", "frozen": true})),
    ] {
        // `done` упал бы на вопросе.
        d.done(tool, args).await;
    }
}

// === Отказы и истории ===

#[tokio::test]
async fn taken_name_is_refused_and_superadmin_sees_the_reason() {
    let d = quiet().await;
    d.p.team_of("docs").await;
    for (tool, args) in [
        ("create_team", json!({"name": "rt"})),
        ("change_team", json!({"team": "docs", "name": "rt"})),
        ("create_project", json!({"name": "rt", "team": "docs"})),
        ("create_bot", json!({"name": "ALICE", "rules": "Ты alice"})),
        ("create_person", json!({"name": "bob"})),
    ] {
        let refused = d.refused(tool, args).await;
        assert!(refused.contains("занят"), "{tool}: {refused}");
    }
}

#[tokio::test]
async fn refusal_halfway_tells_what_is_already_done() {
    let d = quiet().await;
    d.p.team_of("docs").await;
    // Последнюю команду у проекта не убрать.
    let args = json!({"project": "rt", "name": "shop", "remove_teams": ["rt"]});
    let refused = d.refused("change_project", args).await;
    assert!(
        refused.contains("До этого сделано") && refused.contains("называется «shop»"),
        "{refused}"
    );
}

#[tokio::test]
async fn team_and_project_history_shows_superadmin_and_who_asked() {
    let d = quiet().await;
    d.done("change_team", json!({"team": "rt", "add": ["boss"]}))
        .await;
    d.done("change_project", json!({"project": "rt", "name": "shop"}))
        .await;
    let s = &d.p.stand;
    let team = s.platform.team_history(s.team().await).await.unwrap();
    let entry = team.iter().find(|e| e.user_name == "boss").unwrap();
    assert_eq!(entry.actor_name, "root-bot");
    assert_eq!(entry.asked_by_name.as_deref(), Some("boss"));
    let project = s.platform.project_history(s.project).await.unwrap();
    let entry = project.iter().find(|e| e.action == ProjectAction::Renamed);
    let entry = entry.unwrap();
    assert_eq!(entry.actor_name, "root-bot");
    assert_eq!(entry.asked_by_name.as_deref(), Some("boss"));
}

// === Кому это доступно ===

#[tokio::test]
async fn participant_does_not_get_this_through_own_agent_or_team_admin() {
    let d = quiet().await;
    with_team_admin(&d).await;
    let asked = d.p.stand.say(d.p.stand.bob, "@alice создай команду").await;
    let caller = Caller {
        trigger_id: asked.id,
        ..caller(d.p.stand.alice, d.p.stand.chat_id)
    };
    for is_admin in [true, false] {
        let stations = d.p.agents.stations_for(caller, is_admin);
        for tool in crate::runtime::settings::SETTINGS_TOOLS {
            let offered = stations.tools();
            assert!(!offered.iter().any(|t| t["function"]["name"] == *tool));
            let args = json!({"name": "docs", "what": "teams", "team": "rt"});
            let refused = text(stations.call(tool.to_string(), args).await);
            assert!(refused.starts_with("Отказ"), "{tool}: {refused}");
        }
    }
    // Доступ, который получает на станции команда агента, настроек не открывает.
    let (user, chat) = (d.p.stand.alice, d.p.stand.chat_id);
    let access =
        d.p.agents
            .chat_store
            .issue_station_token(user, chat, std::time::Duration::from_secs(60));
    let request = reqwest::Client::new().post(format!("{}/teams", d.url));
    let request = request.bearer_auth(access.await.unwrap());
    let answer = request.json(&json!({"name": "docs"})).send().await.unwrap();
    assert_eq!(answer.status(), 401);
}

#[tokio::test]
async fn superadmin_has_rights_of_the_one_who_asked() {
    let d = quiet().await;
    // Пока суперадмин думал, просившего лишили прав.
    sqlx::query("UPDATE chat_users SET is_super_user = 0 WHERE id = ?")
        .bind(d.p.boss)
        .execute(d.p.stand.chat.pool())
        .await
        .unwrap();
    let refused = d.refused("create_team", json!({"name": "docs"})).await;
    assert!(refused.contains("у @boss на это нет прав"), "{refused}");
}

#[tokio::test]
async fn every_settings_tool_is_described_to_superadmin() {
    let d = quiet().await;
    let offered = d.p.stations().tools();
    let names: Vec<_> = offered
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    for tool in crate::runtime::settings::SETTINGS_TOOLS {
        assert!(names.contains(tool), "{tool}");
    }
}
