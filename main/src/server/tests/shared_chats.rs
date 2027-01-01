//! Мои и общие чаты: кому чат виден в списке, кто в нём пишет, кого и как в него
//! зовут, когда он замораживается.

use super::private_chat::{admin_bot, private_chat};
use super::*;

/// Чат alice в проекте, где в одной команде с ней bob; carol — вне проекта.
pub(super) struct Shared {
    pub state: AppState,
    pub alice: Client,
    pub bob: Client,
    pub carol: Client,
    pub team: i64,
    pub project: i64,
    pub chat: i64,
}

pub(super) async fn shared() -> Shared {
    let state = test_state(true).await;
    let (alice, bob) = (alice(&state), participant(&state, "bob"));
    let team = alice.team().await;
    join_team(&state, team, bob.id().await).await;
    let project = alice.project("app", team).await;
    let chat = alice.session(project).await;
    Shared {
        alice,
        bob,
        carol: participant(&state, "carol"),
        team,
        project,
        chat,
        state,
    }
}

impl Shared {
    /// Убрать пользователя из команды проекта.
    pub async fn leave_team(&self, who: &Client) {
        let uri = format!("/teams/{}/members/{}", self.team, who.id().await);
        let (status, body) = admin(&self.state).delete(uri).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    pub async fn join_team(&self, who: &Client) {
        join_team(&self.state, self.team, who.id().await).await;
    }

    /// `who` зовёт в чат `whom`.
    pub async fn invite(&self, who: &Client, whom: &Client) -> StatusCode {
        invite(who, self.chat, whom.id().await).await
    }

    /// Код ответа на сообщение в чат.
    pub async fn say(&self, who: &Client, body: &str) -> StatusCode {
        who.say(self.chat, body).await.0
    }

    async fn detail(&self, who: &Client) -> Value {
        detail(who, self.chat).await
    }
}

async fn invite(who: &Client, chat: i64, user: i64) -> StatusCode {
    let body = json!({ "user_id": user });
    who.post(format!("/chats/{chat}/members"), body).await.0
}

pub(super) async fn detail(who: &Client, chat: i64) -> Value {
    let (status, body) = who.get(format!("/chats/{chat}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body)
}

/// Строки списка чатов пользователя.
async fn list(who: &Client) -> Vec<Value> {
    let (status, body) = who.get("/chats").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse(&body).as_array().unwrap().clone()
}

/// id чатов в списке пользователя.
pub(super) async fn listed(who: &Client) -> Vec<i64> {
    let rows = list(who).await;
    rows.iter().map(|c| c["id"].as_i64().unwrap()).collect()
}

/// Имена пользователей из ответа.
fn names(users: &Value) -> Vec<&str> {
    let users = users.as_array().map_or(&[][..], |u| u);
    users.iter().map(|u| u["name"].as_str().unwrap()).collect()
}

// === Кому виден чат ===

#[tokio::test]
async fn chat_created_by_person_is_in_their_list() {
    let s = shared().await;
    let rows = list(&s.alice).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], s.chat);
    assert_eq!(rows[0]["created_by_id"], s.alice.id().await);
}

#[tokio::test]
async fn chat_person_was_invited_to_is_in_their_list() {
    let s = shared().await;
    assert_eq!(s.invite(&s.alice, &s.bob).await, StatusCode::OK);
    assert_eq!(listed(&s.bob).await, [s.chat]);
}

#[tokio::test]
async fn chat_person_was_not_invited_to_is_not_in_their_list_even_for_admin() {
    let s = shared().await;
    for who in [&s.bob, &s.carol, &admin(&s.state)] {
        assert!(listed(who).await.is_empty());
    }
}

#[tokio::test]
async fn foreign_chat_opens_for_reading_by_direct_link() {
    let s = shared().await;
    s.say(&s.alice, "план такой").await;
    for who in [&s.bob, &s.carol] {
        let detail = s.detail(who).await;
        assert_eq!(detail["messages"][0]["body"], "план такой");
        assert!(detail["read_only"].is_string(), "{detail}");
        // Прочитал — в списке чат от этого не появился.
        let read = json!({ "message_id": detail["messages"][0]["id"] });
        who.post(format!("/chats/{}/read", s.chat), read).await;
        assert!(listed(who).await.is_empty());
    }
}

#[tokio::test]
async fn uninvited_project_team_member_does_not_write_in_foreign_chat() {
    let s = shared().await;
    s.say(&s.alice, "начало").await;
    let detail = s.detail(&s.bob).await;
    assert_eq!(detail["read_only"], "not_invited");
    assert_eq!(s.say(&s.bob, "и я").await, StatusCode::FORBIDDEN);
    let message = &detail["messages"][0]["id"];
    let thread = json!({ "title": "нить", "body": "текст" });
    let started = s.bob.post(format!("/messages/{message}/thread"), thread);
    assert_eq!(started.await.0, StatusCode::FORBIDDEN);
    // Кого нет и в команде, тому приглашение ещё не поможет.
    assert_eq!(s.detail(&s.carol).await["read_only"], "not_in_team");
}

#[tokio::test]
async fn admin_writes_in_foreign_chat_without_invitation() {
    let s = shared().await;
    let boss = signed_in(&s.state, "boss", &["admin"]);
    assert_eq!(s.detail(&boss).await["read_only"], Value::Null);
    assert_eq!(s.say(&boss, "помогу").await, StatusCode::OK);
}

#[tokio::test]
async fn foreign_chat_where_admin_wrote_is_in_their_list() {
    let s = shared().await;
    let boss = signed_in(&s.state, "boss", &["admin"]);
    s.say(&boss, "помогу").await;
    assert_eq!(listed(&boss).await, [s.chat]);
}

// === Кого и как зовут ===

#[tokio::test]
async fn anyone_who_writes_in_chat_invites_to_it() {
    let s = shared().await;
    let dave = participant(&s.state, "dave");
    s.join_team(&dave).await;
    assert_eq!(s.invite(&s.alice, &s.bob).await, StatusCode::OK);
    // Позванный зовёт дальше, сторонний — нет.
    assert_eq!(s.invite(&s.carol, &dave).await, StatusCode::FORBIDDEN);
    assert_eq!(s.invite(&s.bob, &dave).await, StatusCode::OK);
    assert_eq!(listed(&dave).await, [s.chat]);
    assert_eq!(s.say(&dave, "я здесь").await, StatusCode::OK);
}

#[tokio::test]
async fn mention_in_message_invites_person_to_chat() {
    let s = shared().await;
    s.say(&s.alice, "@Bob, глянь").await;
    assert_eq!(listed(&s.bob).await, [s.chat]);
    assert_eq!(s.say(&s.bob, "гляжу").await, StatusCode::OK);
}

#[tokio::test]
async fn mention_in_thread_invites_person_to_whole_chat() {
    let s = shared().await;
    let dave = participant(&s.state, "dave");
    s.join_team(&dave).await;
    let (_, body) = s.alice.say(s.chat, "задача").await;
    let message = &parse(&body)["message"]["id"];
    // И в первом сообщении нити, и в следующих.
    let thread = json!({ "title": "нить", "body": "@bob, обсудим" });
    let uri = format!("/messages/{message}/thread");
    let (status, body) = s.alice.post(uri, thread).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let thread = parse(&body)["chat"]["id"].as_i64().unwrap();
    assert_eq!(s.bob.say(thread, "@dave тоже").await.0, StatusCode::OK);
    for who in [&s.bob, &dave] {
        assert_eq!(listed(who).await, [s.chat]);
        assert_eq!(s.say(who, "пишу в чат").await, StatusCode::OK);
    }
}

#[tokio::test]
async fn person_outside_project_teams_cannot_be_invited() {
    let s = shared().await;
    let uri = format!("/chats/{}/members", s.chat);
    let body = json!({ "user_id": s.carol.id().await });
    // Даже админом.
    for who in [&s.alice, &admin(&s.state)] {
        let (status, reason) = who.post(&uri, body.clone()).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(reason.contains("команды проекта"), "{reason}");
    }
    assert!(listed(&s.carol).await.is_empty());
    // Добавили в команду — зовите.
    s.join_team(&s.carol).await;
    assert_eq!(s.invite(&s.alice, &s.carol).await, StatusCode::OK);
}

#[tokio::test]
async fn mention_of_person_outside_project_teams_stays_plain_text() {
    let s = shared().await;
    let (status, body) = s.alice.say(s.chat, "@carol, глянь").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse(&body)["message"]["body"], "@carol, глянь");
    assert!(listed(&s.carol).await.is_empty());
    assert_eq!(names(&s.detail(&s.alice).await["participants"]), ["alice"]);
}

// === `@team` и `@here` ===

#[tokio::test]
async fn team_in_message_of_person_invites_all_people_of_project_teams() {
    let s = shared().await;
    // dave — из второй команды проекта, carol — ни из какой.
    let (dave, root) = (participant(&s.state, "dave"), admin(&s.state));
    let second = root.team().await;
    join_team(&s.state, second, dave.id().await).await;
    let uri = format!("/projects/{}/teams", s.project);
    let (status, body) = root.post(uri, json!({ "team_id": second })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    s.say(&s.alice, "@team, релиз сегодня").await;
    for who in [&s.bob, &dave] {
        assert_eq!(listed(who).await, [s.chat]);
        assert_eq!(s.say(who, "вижу").await, StatusCode::OK);
    }
    assert!(listed(&s.carol).await.is_empty());
}

#[tokio::test]
async fn team_in_thread_invites_people_to_whole_chat() {
    let s = shared().await;
    let (_, body) = s.alice.say(s.chat, "задача").await;
    let uri = format!("/messages/{}/thread", parse(&body)["message"]["id"]);
    let thread = json!({ "title": "нить", "body": "@team, обсудим" });
    let (status, body) = s.alice.post(uri, thread).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(listed(&s.bob).await, [s.chat]);
    // И в следующих сообщениях нити.
    let thread = parse(&body)["chat"]["id"].as_i64().unwrap();
    let dave = participant(&s.state, "dave");
    s.join_team(&dave).await;
    s.bob.say(thread, "@team, и ты").await;
    assert_eq!(s.say(&dave, "пишу в чат").await, StatusCode::OK);
}

#[tokio::test]
async fn team_calls_back_person_who_left_chat() {
    let s = shared().await;
    s.invite(&s.alice, &s.bob).await;
    let bob = s.bob.id().await;
    let left = format!("/chats/{}/members/{bob}", s.chat);
    assert_eq!(s.bob.delete(left).await.0, StatusCode::OK);
    s.say(&s.alice, "@here без bob").await;
    assert!(listed(&s.bob).await.is_empty());
    s.say(&s.alice, "@team, все сюда").await;
    assert_eq!(listed(&s.bob).await, [s.chat]);
}

#[tokio::test]
async fn team_does_not_invite_bots() {
    let s = shared().await;
    let bot = create_bot(&s.state, "helper").await;
    join_team(&s.state, s.team, bot).await;
    s.say(&s.alice, "@team, релиз сегодня").await;
    let people = s.detail(&s.alice).await["participants"].clone();
    assert_eq!(names(&people), ["root", "alice", "bob"]);
}

#[tokio::test]
async fn here_invites_nobody_new() {
    let s = shared().await;
    s.say(&s.alice, "@here, релиз сегодня").await;
    assert_eq!(names(&s.detail(&s.alice).await["participants"]), ["alice"]);
}

#[tokio::test]
async fn team_and_here_work_in_any_case() {
    let s = shared().await;
    s.say(&s.alice, "@HERE, релиз сегодня").await;
    assert!(listed(&s.bob).await.is_empty());
    s.say(&s.alice, "(@Team!) релиз сегодня").await;
    assert_eq!(listed(&s.bob).await, [s.chat]);
}

#[tokio::test]
async fn team_in_settings_project_chat_invites_admins() {
    let state = test_state(true).await;
    let (chat, _) = private_chat(&state).await;
    let (admin, boss) = (admin(&state), signed_in(&state, "boss", &["admin"]));
    let alice = alice(&state);
    // До первого входа пользователя в aga нет.
    for who in [&boss, &alice] {
        who.id().await;
    }
    admin.say(chat, "@team, кластер обновляем в пять").await;
    assert_eq!(listed(&boss).await, [chat]);
    assert!(listed(&alice).await.is_empty());
}

#[tokio::test]
async fn chat_tells_whom_can_be_invited() {
    let s = shared().await;
    // `root` в команде: её завёл он. Ни carol вне проекта, ни самой alice.
    assert_eq!(
        names(&s.detail(&s.alice).await["invitable"]),
        ["root", "bob"]
    );
    s.invite(&s.alice, &s.bob).await;
    assert_eq!(names(&s.detail(&s.alice).await["invitable"]), ["root"]);
    // Кто сам не пишет, тот и не зовёт.
    assert!(names(&s.detail(&s.carol).await["invitable"]).is_empty());
}

#[tokio::test]
async fn deactivated_person_cannot_be_invited() {
    let s = shared().await;
    let bob = s.bob.id().await;
    s.state
        .chat_store
        .set_user_active(bob, false)
        .await
        .unwrap();
    assert_eq!(names(&s.detail(&s.alice).await["invitable"]), ["root"]);
    assert_eq!(s.invite(&s.alice, &s.bob).await, StatusCode::CONFLICT);
    s.say(&s.alice, "@bob, глянь").await;
    assert_eq!(names(&s.detail(&s.alice).await["participants"]), ["alice"]);
}

#[tokio::test]
async fn only_admins_are_invited_to_settings_project_chat() {
    let state = test_state(true).await;
    let (chat, _) = private_chat(&state).await;
    let (admin, boss) = (admin(&state), signed_in(&state, "boss", &["admin"]));
    let (alice, boss_id) = (alice(&state), boss.id().await);
    let bot = create_bot(&state, "helper").await;
    assert!(listed(&boss).await.is_empty(), "не звали — в списке нет");
    assert_eq!(names(&detail(&admin, chat).await["invitable"]), ["boss"]);
    for outsider in [alice.id().await, bot] {
        assert_eq!(invite(&admin, chat, outsider).await, StatusCode::CONFLICT);
    }
    admin.say(chat, "@alice @helper глянь").await;
    assert!(listed(&alice).await.is_empty());
    assert_eq!(invite(&admin, chat, boss_id).await, StatusCode::OK);
    assert_eq!(listed(&boss).await, [chat]);
}

#[tokio::test]
async fn chat_person_was_invited_to_is_unread_until_opened() {
    let s = shared().await;
    let (_, body) = s.alice.say(s.chat, "начало").await;
    let read = json!({ "message_id": parse(&body)["message"]["id"] });
    let uri = format!("/chats/{}/read", s.chat);
    let unread = || async { list(&s.bob).await[0]["unread"].clone() };
    // bob уже открывал чат по ссылке — приглашение он всё равно заметит.
    s.bob.post(&uri, read.clone()).await;
    s.invite(&s.alice, &s.bob).await;
    assert_eq!(unread().await, 1);
    s.bob.post(&uri, read).await;
    assert_eq!(unread().await, 0);
    // Позвали того, кто уже в чате, — ничего не изменилось.
    s.invite(&s.alice, &s.bob).await;
    assert_eq!(unread().await, 0);
}

#[tokio::test]
async fn invited_person_leaves_chat() {
    let s = shared().await;
    s.invite(&s.alice, &s.bob).await;
    let uri = format!("/chats/{}/members/{}", s.chat, s.bob.id().await);
    let (status, body) = s.bob.delete(uri).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(listed(&s.bob).await.is_empty());
    assert_eq!(s.say(&s.bob, "ещё тут?").await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn owner_removes_invited_person_from_chat() {
    let s = shared().await;
    let dave = participant(&s.state, "dave");
    s.join_team(&dave).await;
    s.invite(&s.alice, &s.bob).await;
    s.invite(&s.alice, &dave).await;
    let uri = format!("/chats/{}/members/{}", s.chat, s.bob.id().await);
    // Позванный другого позванного не убирает.
    assert_eq!(dave.delete(&uri).await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.alice.delete(&uri).await.0, StatusCode::OK);
    assert!(listed(&s.bob).await.is_empty());
    assert_eq!(listed(&dave).await, [s.chat]);
}

#[tokio::test]
async fn author_neither_leaves_own_chat_nor_is_removed_from_it() {
    let s = shared().await;
    s.invite(&s.alice, &s.bob).await;
    let uri = format!("/chats/{}/members/{}", s.chat, s.alice.id().await);
    let (status, reason) = s.alice.delete(&uri).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(reason.contains("автор"), "{reason}");
    assert_eq!(s.bob.delete(&uri).await.0, StatusCode::FORBIDDEN);
    assert_eq!(listed(&s.alice).await, [s.chat]);
}

// === Закрепление ===

async fn pin(who: &Client, chat: i64, pinned: bool) -> StatusCode {
    let body = json!({ "pinned": pinned });
    who.post(format!("/chats/{chat}/pin"), body).await.0
}

#[tokio::test]
async fn pin_is_seen_only_by_the_one_who_pinned() {
    let s = shared().await;
    s.invite(&s.alice, &s.bob).await;
    assert_eq!(pin(&s.bob, s.chat, true).await, StatusCode::OK);
    assert_eq!(list(&s.bob).await[0]["pinned"], true);
    assert_eq!(list(&s.alice).await[0]["pinned"], false);
    assert_eq!(pin(&s.bob, s.chat, false).await, StatusCode::OK);
    assert_eq!(list(&s.bob).await[0]["pinned"], false);
    // Чата нет в списке — закреплять нечего.
    assert_eq!(pin(&s.carol, s.chat, true).await, StatusCode::NOT_FOUND);
}

// === Заморозка чата ===

#[tokio::test]
async fn chats_of_author_removed_from_all_project_teams_freeze() {
    let s = shared().await;
    let second = s.alice.team().await;
    let platform = &s.state.platform;
    platform.add_project_team(s.project, second).await.unwrap();
    s.leave_team(&s.alice).await;
    // Осталась ещё одна команда проекта.
    assert_eq!(s.detail(&s.alice).await["chat"]["frozen"], false);
    assert_eq!(s.say(&s.alice, "пишу").await, StatusCode::OK);
    let removed = platform.remove_project_team(s.project, second).await;
    assert!(removed.unwrap());
    let detail = s.detail(&s.alice).await;
    assert_eq!(detail["chat"]["frozen"], true);
    assert_eq!(detail["read_only"], "chat_frozen");
    assert_eq!(list(&s.alice).await[0]["frozen"], true);
}

#[tokio::test]
async fn nobody_writes_in_frozen_chat_even_admin() {
    let s = shared().await;
    let (_, body) = s.alice.say(s.chat, "@bob, глянь").await;
    let message = &parse(&body)["message"]["id"];
    s.leave_team(&s.alice).await;
    for who in [&s.alice, &s.bob, &admin(&s.state)] {
        assert_eq!(s.say(who, "пишу").await, StatusCode::FORBIDDEN);
        let thread = json!({ "title": "нить", "body": "текст" });
        let started = who.post(format!("/messages/{message}/thread"), thread);
        assert_eq!(started.await.0, StatusCode::FORBIDDEN);
        assert_eq!(s.detail(who).await["read_only"], "chat_frozen");
    }
    // Чат другого автора в том же проекте живёт.
    let other = s.bob.session(s.project).await;
    assert_eq!(s.bob.say(other, "пишу").await.0, StatusCode::OK);
}

#[tokio::test]
async fn chats_unfreeze_when_author_is_back_in_project_team() {
    let s = shared().await;
    s.invite(&s.alice, &s.bob).await;
    s.leave_team(&s.alice).await;
    assert_eq!(s.say(&s.bob, "пишу").await, StatusCode::FORBIDDEN);
    s.join_team(&s.alice).await;
    for who in [&s.alice, &s.bob] {
        assert_eq!(s.say(who, "пишу").await, StatusCode::OK);
    }
}

#[tokio::test]
async fn chats_of_admin_do_not_freeze_even_outside_project_teams() {
    let s = shared().await;
    let boss = signed_in(&s.state, "boss", &["admin"]);
    let chat = boss.session(s.project).await;
    assert_eq!(boss.say(chat, "@alice, глянь").await.0, StatusCode::OK);
    assert_eq!(detail(&boss, chat).await["chat"]["frozen"], false);
    assert_eq!(s.alice.say(chat, "гляжу").await.0, StatusCode::OK);
}

#[tokio::test]
async fn invited_person_removed_from_all_project_teams_no_longer_writes_in_chat() {
    let s = shared().await;
    s.invite(&s.alice, &s.bob).await;
    s.leave_team(&s.bob).await;
    assert_eq!(s.detail(&s.bob).await["read_only"], "not_in_team");
    assert_eq!(s.say(&s.bob, "пишу").await, StatusCode::FORBIDDEN);
    // Остальным это не мешает.
    assert_eq!(s.say(&s.alice, "пишу").await, StatusCode::OK);
}

// === События ===

#[tokio::test]
async fn invitation_reaches_open_pages() {
    let mut s = shared().await;
    let (api_url, events) = super::chat::mock_centrifugo().await;
    s.state.centrifuge = super::chat::centrifuge_at(api_url);
    let alice = alice(&s.state);
    assert_eq!(
        invite(&alice, s.chat, s.bob.id().await).await,
        StatusCode::OK
    );
    let expected = json!({ "type": "chat", "action": "members_changed", "chat_id": s.chat });
    assert_eq!(*events.lock().await, [("common".to_string(), expected)]);
}

#[tokio::test]
async fn admin_bot_is_in_chat_of_settings_project_from_the_start() {
    let state = test_state(true).await;
    admin_bot(&state, "root-bot").await;
    let chat = admin(&state).session(settings_project(&state).await).await;
    let people = detail(&admin(&state), chat).await["participants"].clone();
    assert_eq!(names(&people), ["root", "root-bot"]);
}
