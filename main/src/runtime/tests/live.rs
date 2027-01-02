//! Живые проверки границ агентов на поде станции: их держит ОС, поэтому
//! заглушка kubectl их не проверит. У каждого теста свой под из образа
//! станции; команды идут тем же путём, что в работе: сообщение → прогон агента
//! → `kubectl exec`. Запуск — `make test-station` (нужен поднятый стенд).

use std::process::Command;

use super::stations::st;
use super::*;

/// Под станции: удаляется вместе с тестом, даже если тот упал.
struct Pod {
    namespace: String,
    name: String,
}

impl Pod {
    fn kubectl(&self, args: &[&str]) {
        let out = Command::new("kubectl")
            .args(["-n", &self.namespace])
            .args(args)
            .output()
            .expect("kubectl недоступен");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

impl Drop for Pod {
    fn drop(&mut self) {
        let _ = Command::new("kubectl")
            .args(["-n", &self.namespace, "delete", "pod", &self.name])
            .args(["--wait=false", "--grace-period=1"])
            .output();
    }
}

/// Станция с двумя обычными агентами (alice, bob) и ботом-админом (ops).
struct Live {
    stand: Stand,
    ws: i64,
    asker: i64,
    _pod: Pod,
}

/// LLM, которая выполняет команду из сообщения (`RUN` и JSON `[станция,
/// команда]`), а её вывод отдаёт ответом в чат.
async fn obedient_llm() -> String {
    let (url, _) = mock_llm_with(|body| async move {
        let last = body["messages"].as_array().unwrap().last().unwrap().clone();
        let text = last["content"].as_str().unwrap_or_default();
        let message = if last["role"] == "tool" {
            json!({"role": "assistant", "content": format!("Вывод:\n{text}")})
        } else {
            let task = &text[text.rfind("RUN ").expect("нет команды") + 4..];
            let (station, command): (String, String) = serde_json::Deserializer::from_str(task)
                .into_iter()
                .next()
                .unwrap()
                .unwrap();
            let args = json!({"station": station, "command": command});
            json!({"role": "assistant", "content": null, "tool_calls": [{
                "id": "c1", "type": "function",
                "function": {"name": "shell", "arguments": args.to_string()}
            }]})
        };
        message
    })
    .await;
    url
}

/// Кластер стенда. Без своего kubeconfig поды ушли бы в текущий контекст
/// kubectl — а это может быть любой кластер, в том числе рабочий.
fn stand_cluster() -> Cluster {
    std::env::var("KUBECONFIG").expect("KUBECONFIG стенда: запускай через make test-station");
    Cluster {
        kubectl: "kubectl".into(),
        namespace: std::env::var("AGA_K8S_NAMESPACE").expect("AGA_K8S_NAMESPACE"),
    }
}

/// Номер станции — имя её пода: случайный, чтобы не совпасть со станциями
/// стенда и соседними тестами.
fn random_station() -> i64 {
    1_000_000 + (uuid::Uuid::new_v4().as_u128() % 1_000_000_000) as i64
}

async fn live() -> Live {
    let mut stand = fixture("Готово").await;
    use_llm(&stand.platform, "obedient", obedient_llm().await).await;
    let bob = agent_spec(stand.bob);
    stand.platform.create_agent(&bob).await.unwrap();
    stand.admin_bot("ops").await;
    let asker = human(&stand.chat, "asker").await;
    let team = stand.team().await;
    let joined = stand.platform.add_team_member(team, asker, "asker", by(1));
    joined.await.unwrap();

    let ws = random_station();
    let row = super::stations::ready_station(&stand.chat, "live").await;
    sqlx::query("UPDATE workstations SET id = ? WHERE id = ?")
        .bind(ws)
        .bind(row)
        .execute(stand.chat.pool())
        .await
        .unwrap();
    stand.give(ws, team).await;

    stand.runtime.cluster = stand_cluster();
    // Адрес не открывается: проверяем, кому виден выданный команде доступ.
    stand.runtime.station_core_url = Some("http://core.invalid:8080".into());
    let image = std::env::var("AGA_WS_IMAGE").expect("AGA_WS_IMAGE");
    let pod = Pod {
        namespace: stand.runtime.cluster.namespace.clone(),
        name: format!("ws-{ws}"),
    };
    // Рабочая папка — как после entrypoint; Docker станции здесь не нужен.
    let start = "mkdir -p /work && chown 1000:1000 /work && exec sleep 300";
    pod.kubectl(&[
        "run",
        &pod.name,
        &format!("--image={image}"),
        "--restart=Never",
        "--privileged",
        "--command",
        "--",
        "sh",
        "-c",
        start,
    ]);
    pod.kubectl(&[
        "wait",
        "--for=condition=Ready",
        &format!("pod/{}", pod.name),
        "--timeout=90s",
    ]);
    Live {
        stand,
        ws,
        asker,
        _pod: pod,
    }
}

impl Live {
    /// Попросить агента выполнить команду на станции; ответ — то, что увидела
    /// модель: вывод команды или отказ.
    async fn run(&self, agent: &str, command: &str) -> String {
        let task = json!([st(self.ws), command]);
        let body = format!("@{agent} RUN {task}");
        let msg = self.stand.say(self.asker, &body).await;
        assert!(self.stand.handle(msg.id).await, "{agent} молчит");
        let author = self.stand.user(agent).await;
        let messages = self.stand.messages().await;
        let answer = messages
            .iter()
            .rev()
            .find(|m| m.author_id == author && m.body.starts_with("Вывод:"))
            .unwrap_or_else(|| panic!("{agent} не ответил: {:?}", messages.last()));
        answer.body["Вывод:".len()..].trim().to_string()
    }

    async fn admin_tool(&self, name: &str, agent: &str, folder: &str) -> String {
        let args = json!({"station": st(self.ws), "agent": agent, "folder": folder});
        self.stand.admin(name, args).await
    }

    async fn grant(&self, agent: &str, folder: &str) {
        let answer = self.admin_tool("grant_station_folder", agent, folder).await;
        assert!(answer.contains("выдан доступ"), "{answer}");
    }

    async fn revoke(&self, agent: &str, folder: &str) {
        let answer = self
            .admin_tool("revoke_station_folder", agent, folder)
            .await;
        assert!(answer.contains("отозван"), "{answer}");
    }

    /// Пользователь станции, под которым работает агент.
    async fn station_user(&self, agent: &str) -> String {
        format!("agent-{}", self.stand.user(agent).await)
    }

    /// Команда от пользователя станции агента мимо песочницы ядра: видно, что
    /// решает сама ОС.
    async fn as_station_user(&self, agent: &str, command: &str) -> String {
        let user = self.station_user(agent).await;
        let command = crate::shell::quote(command);
        self.run("ops", &format!("su -s /bin/bash {user} -c {command} 2>&1"))
            .await
    }
}

/// Фоновый процесс агента, который переживёт его команду.
const BACKGROUND: &str = "setsid sleep 271 >/dev/null 2>&1 </dev/null & echo запущен";

#[tokio::test]
#[ignore]
async fn new_bot_runs_commands_in_granted_folder_without_tool_setup() {
    let live = live().await;
    let mut bot = agent_spec(
        live.stand
            .chat
            .insert_user("novice", "bot", false, None)
            .await
            .unwrap(),
    );
    bot.description = String::new();
    live.stand.platform.create_agent(&bot).await.unwrap();
    let project = live.stand.project;
    let project = live.stand.platform.get_project(project).await.unwrap();
    live.stand
        .runtime
        .platform
        .add_team_member(project.unwrap().team_ids[0], bot.user_id, "novice", by(1))
        .await
        .unwrap();
    live.run("ops", "mkdir -p /work/shop").await;
    live.grant("novice", "/work/shop").await;
    let out = live
        .run("novice", "echo привет > hello.txt && pwd && cat hello.txt")
        .await;
    assert_eq!(out, "/work/shop\nпривет");
}

#[tokio::test]
#[ignore]
async fn admin_bot_installs_package_and_ordinary_agent_runs_any_installed_program() {
    let live = live().await;
    live.run("ops", "mkdir -p /work/shop").await;
    live.grant("bob", "/work/shop").await;
    let before = live.run("bob", "jq --version || echo нет").await;
    assert!(before.contains("нет"), "{before}");
    let installed = live
        .run("ops", "apk add --no-cache jq >/dev/null && echo готово")
        .await;
    assert_eq!(installed, "готово");
    let out = live
        .run(
            "bob",
            "echo '{\"a\":42}' | jq .a && awk 'BEGIN {print 6*7}'",
        )
        .await;
    assert_eq!(out, "42\n42");
}

/// Папка проекта на станции, как после установки: файлы root и права bob.
const PROJECT: &str = "mkdir -p /work/project && git init -q /work/project \
     && echo base > /work/project/main.rs && echo поставлен";

impl Live {
    /// Проект на станции, а bob в нём работает.
    async fn with_project(&self) {
        assert_eq!(self.run("ops", PROJECT).await, "поставлен");
        let granted = self.admin_tool("grant_station_folder", "bob", "/work/project");
        let granted = granted.await;
        assert!(granted.contains("выдан доступ"), "{granted}");
    }
}

#[tokio::test]
#[ignore]
async fn admin_bot_does_not_change_project_code_on_station_from_command_line() {
    let l = live().await;
    l.with_project().await;
    for change in [
        "echo взлом > /work/project/main.rs",
        "touch /work/project/new.rs",
        "rm -rf /work/project",
        "mv /work/project /work/elsewhere",
        "git -C /work/project -c user.name=o -c user.email=o@x commit -q --allow-empty -m x",
    ] {
        let out = l.run("ops", &format!("{change}; echo код=$?")).await;
        assert!(!out.contains("код=0"), "{change}: {out}");
    }
    // Читает он всё, а пишут код боты команды.
    let code = l.run("ops", "cat /work/project/main.rs; ls /work/project");
    assert_eq!(code.await, "base\nmain.rs");
    let written = l.run("bob", "echo свой > /work/project/main.rs && cat main.rs");
    assert_eq!(written.await, "свой");
}

#[tokio::test]
#[ignore]
async fn admin_bot_installs_program_missing_from_package_catalog_on_station() {
    let l = live().await;
    l.with_project().await;
    // Так ставят скачанное: исполняемый файл — в системный каталог.
    let install = "printf '#!/bin/sh\\necho своя программа\\n' > /usr/local/bin/own-tool \
                   && chmod 755 /usr/local/bin/own-tool && mkdir -p /opt/own && echo готово";
    assert_eq!(l.run("ops", install).await, "готово");
    assert_eq!(l.run("bob", "own-tool").await, "своя программа");
}

#[tokio::test]
#[ignore]
async fn admin_bot_runs_project_app_without_changing_its_code() {
    let l = live().await;
    l.with_project().await;
    let start = "cd /work/project && setsid nc -lk -p 8080 -e cat main.rs \
                 >/dev/null 2>&1 </dev/null & sleep 1; nc -w 2 127.0.0.1 8080 </dev/null";
    assert_eq!(l.run("ops", start).await, "base");
    // Запущенное видит правки бота команды: код у них общий.
    l.run("bob", "echo правка > /work/project/main.rs").await;
    let after = l.run("ops", "nc -w 2 127.0.0.1 8080 </dev/null").await;
    assert_eq!(after, "правка");
}

/// Весь путь установки: пустой репозиторий, с которым станция поднимается, → проект
/// чата → работа в нём бота команды. Git ядра здесь — папка самой станции.
#[tokio::test]
#[ignore]
async fn bot_of_team_works_in_project_as_soon_as_admin_bot_installed_it() {
    let mut l = live().await;
    l.stand.runtime.station_core_url = Some("/srv".into());
    let project = l.stand.project;
    l.stand.platform.set_project_git(project).await.unwrap();
    l.stand.team_bot("coder", "Пишет код").await;
    let prepare = format!(
        "git init -q /work/project && git init -q -b main /tmp/p && cd /tmp/p && echo base > main.rs \
         && ln -s /etc/passwd link && git add . \
         && git -c user.name=o -c user.email=o@x commit -qm base \
         && git clone -q --bare /tmp/p /srv/git/{project}.git && echo готово"
    );
    assert_eq!(l.run("ops", &prepare).await, "готово");
    let station = json!({"station": st(l.ws)});
    let installed = l.stand.admin("install_project", station.clone()).await;
    assert!(installed.contains("поставлен"), "{installed}");
    assert!(installed.contains("@coder"), "{installed}");
    let commit = "echo правка >> main.rs && git -c user.name=c -c user.email=c@x commit -qam new \
                  && git log --format=%s && cat main.rs";
    assert_eq!(l.run("coder", commit).await, "new\nbase\nbase\nправка");
    let leftovers = l.run("ops", "ls -A /work").await;
    assert_eq!(leftovers, "project");

    // Ещё раз — работа бота на месте.
    let again = l.stand.admin("install_project", station.clone()).await;
    assert!(again.contains("уже стоит"), "{again}");
    assert_eq!(l.run("coder", "tail -n1 main.rs").await, "правка");

    let other = "git remote set-url origin http://core/git/777.git && echo чужой";
    assert_eq!(l.run("coder", other).await, "чужой");
    let refused = l.stand.admin("install_project", station).await;
    assert!(refused.contains("стоит другой проект"), "{refused}");
    assert_eq!(l.run("coder", "tail -n1 main.rs").await, "правка");
}

#[tokio::test]
#[ignore]
async fn script_with_bash_syntax_runs_on_station() {
    let live = live().await;
    live.run("ops", "mkdir -p /work/shop").await;
    live.grant("bob", "/work/shop").await;
    let script =
        "x=(one two)\nif [[ ${x[1]} == t* ]]; then echo \"${x[1]^^}\"; fi\ncat <(echo sub)";
    for agent in ["ops", "bob"] {
        assert_eq!(live.run(agent, script).await, "TWO\nsub", "{agent}");
    }
}

#[tokio::test]
#[ignore]
async fn commands_of_every_ordinary_agent_run_as_its_own_station_user() {
    let live = live().await;
    live.run("ops", "mkdir -p /work/shop").await;
    for agent in ["alice", "bob"] {
        live.grant(agent, "/work/shop").await;
        let user = live.station_user(agent).await;
        assert_eq!(live.run(agent, "id -un").await, user);
        assert_ne!(live.run(agent, "id -u").await, "0");
    }
    assert_ne!(
        live.station_user("alice").await,
        live.station_user("bob").await
    );
    assert_eq!(live.run("ops", "id -un").await, "root");
}

#[tokio::test]
#[ignore]
async fn ordinary_agent_writes_to_granted_folder_created_by_admin_bot() {
    let live = live().await;
    live.run(
        "ops",
        "umask 077; mkdir -p /srv/shop/src && echo v1 > /srv/shop/src/a.txt",
    )
    .await;
    live.grant("bob", "/srv/shop").await;
    let out = live
        .run(
            "bob",
            "echo v2 >> src/a.txt && mkdir new && echo n > new/b.txt && cat src/a.txt new/b.txt",
        )
        .await;
    assert_eq!(out, "v1\nv2\nn");
    // За пределами выданной папки писать нельзя.
    let out = live
        .run(
            "bob",
            "touch /etc/x /usr/bin/x /srv/x 2>/dev/null || echo нельзя",
        )
        .await;
    assert_eq!(out, "нельзя");
}

#[tokio::test]
#[ignore]
async fn file_of_one_agent_in_shared_folder_is_changed_by_another_agent_granted_it() {
    let live = live().await;
    live.run("ops", "mkdir -p /work/shop").await;
    live.grant("alice", "/work/shop").await;
    live.grant("bob", "/work/shop").await;
    live.run("alice", "mkdir docs && echo alice > docs/a.txt")
        .await;
    let out = live
        .run("bob", "sed -i s/alice/bob/ docs/a.txt && cat docs/a.txt")
        .await;
    assert_eq!(out, "bob");
    // И обратно: после правки файл не стал чужим для первого.
    let out = live
        .run("alice", "echo again >> docs/a.txt && cat docs/a.txt")
        .await;
    assert_eq!(out, "bob\nagain");
    // То же с git: репозиторий поставил бот-админ, коммитят оба.
    live.run("ops", "git init -q -b main /work/shop").await;
    for agent in ["alice", "bob", "alice"] {
        let commit = format!(
            "echo {agent} >> log.txt && git add . \\
             && git -c user.name={agent} -c user.email={agent}@x commit -qm {agent} && git gc -q \\
             && git log --format=%s | head -1"
        );
        assert_eq!(live.run(agent, &commit).await, agent);
    }
}

#[tokio::test]
#[ignore]
async fn ordinary_agent_does_not_read_folders_of_another_agent_through_its_processes() {
    let live = live().await;
    live.run("ops", "mkdir -p /work/a /work/b").await;
    live.grant("alice", "/work/a").await;
    live.grant("bob", "/work/b").await;
    live.run("alice", &format!("echo тайна > secret; {BACKGROUND}"))
        .await;
    let pid = live.run("ops", "pgrep -xf 'sleep 271'").await;
    let read = format!(
        "cat /proc/{pid}/root/work/a/secret /proc/{pid}/cwd/secret \
         /proc/[0-9]*/root/work/a/secret 2>&1; ls /proc | grep -cx {pid} || true"
    );
    // Путь через процесс рабочий: root им пройдёт.
    let root = live.run("ops", &read).await;
    assert!(root.contains("тайна"), "{root}");
    let out = live.run("bob", &read).await;
    assert!(!out.contains("тайна"), "{out}");
    assert!(out.ends_with('0'), "чужой процесс виден: {out}");
    // И мимо песочницы ядра: в чужой процесс не пускает сама ОС.
    let through = format!("cat /proc/{pid}/root/work/a/secret /proc/{pid}/cwd/secret");
    let out = live.as_station_user("bob", &through).await;
    assert_eq!(out.matches("Permission denied").count(), 2, "{out}");
    assert!(!out.contains("тайна"), "{out}");
}

#[tokio::test]
#[ignore]
async fn ordinary_agent_does_not_see_core_access_given_to_command_of_another_agent() {
    let live = Arc::new(live().await);
    live.run("ops", "mkdir -p /work/a /work/b").await;
    live.grant("alice", "/work/a").await;
    live.grant("bob", "/work/b").await;
    // Команда ещё идёт: доступ есть и у неё, и в командных строках root над ней.
    let running = tokio::spawn({
        let live = live.clone();
        async move {
            live.run("alice", "echo $AGA_TOKEN > token; sleep 271")
                .await
        }
    });
    let mut token = String::new();
    for _ in 0..30 {
        token = live
            .run("ops", "cat /work/a/token 2>/dev/null || true")
            .await;
        if token.len() > 20 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert!(token.len() > 20, "доступ не выдан: {token}");
    let look =
        "{ cat /proc/[0-9]*/environ /proc/[0-9]*/cmdline 2>/dev/null | tr '\\0' '\\n'; ps -ef; } \
                | grep -aoE '(AGA_TOKEN=|Bearer )[^ ]+' | sort -u; echo конец";
    let root = live.run("ops", look).await;
    assert!(root.contains(&token), "проверка не находит {token}: {root}");
    let out = live.run("bob", look).await;
    assert!(out.ends_with("конец"), "{out}");
    assert!(out.contains("AGA_TOKEN="), "своего доступа нет: {out}");
    assert!(!out.contains(&token), "{out}");
    running.abort();
}

#[tokio::test]
#[ignore]
async fn ordinary_agent_does_not_stop_processes_of_another_agent() {
    let live = live().await;
    live.run("ops", "mkdir -p /work/a /work/b").await;
    live.grant("alice", "/work/a").await;
    live.grant("bob", "/work/b").await;
    live.run("alice", BACKGROUND).await;
    let pid = live.run("ops", "pgrep -xf 'sleep 271'").await;
    let kill = format!("kill -9 {pid}; pkill -9 sleep; kill -9 -1; true");
    live.run("bob", &kill).await;
    live.as_station_user("bob", &format!("kill -9 {pid} || true"))
        .await;
    assert_eq!(live.run("ops", "pgrep -xf 'sleep 271'").await, pid);
}

#[tokio::test]
#[ignore]
async fn after_revoke_station_os_does_not_let_agent_into_folder() {
    let live = live().await;
    live.run("ops", "mkdir -p /srv/shop && chmod 700 /srv/shop")
        .await;
    live.grant("bob", "/srv/shop").await;
    live.grant("alice", "/srv/shop").await;
    live.run("bob", "echo мой > mine.txt").await;
    let enter = "cat /srv/shop/mine.txt && echo x > /srv/shop/new.txt && echo вошёл";
    let before = live.as_station_user("bob", enter).await;
    assert_eq!(before, "мой\nвошёл");
    live.revoke("bob", "/srv/shop").await;
    let after = live.as_station_user("bob", enter).await;
    assert!(after.contains("Permission denied"), "{after}");
    assert!(!after.contains("вошёл"), "{after}");
    // Файлы остались, другому агенту папка открыта.
    // Внутри песочницы папки не видно совсем, даже открытой всем на чтение.
    live.run("ops", "mkdir /work/b && chmod 755 /srv/shop")
        .await;
    live.grant("bob", "/work/b").await;
    let inside = live.run("bob", "ls /srv/shop 2>&1 || true").await;
    assert!(inside.contains("No such file"), "{inside}");
    let other = live
        .run("alice", "cat mine.txt && echo y >> mine.txt && echo ок")
        .await;
    assert_eq!(other, "мой\nок");
}

#[tokio::test]
#[ignore]
async fn revoking_folder_stops_processes_agent_left_on_station() {
    let live = live().await;
    live.run("ops", "mkdir -p /work/shop").await;
    live.grant("alice", "/work/shop").await;
    live.grant("bob", "/work/shop").await;
    live.run("alice", BACKGROUND).await;
    live.run("bob", BACKGROUND).await;
    let count = "pgrep -xf 'sleep 271' | wc -l";
    assert_eq!(live.run("ops", count).await, "2");
    live.revoke("bob", "/work/shop").await;
    // Остался только процесс другого агента.
    assert_eq!(live.run("ops", count).await, "1");
    let user = live.station_user("bob").await;
    // Убитые остаются зомби: PID 1 станции (`sleep`) их не собирает.
    let alive = format!(
        "for p in $(pgrep -u {user}); do grep -H '^State:.[^Z]' /proc/$p/status; done; echo конец"
    );
    assert_eq!(live.run("ops", &alive).await, "конец");
}

/// До обновления все обычные агенты работали от общего `aga`, а права на
/// станции выдача не ставила: есть только запись.
#[tokio::test]
#[ignore]
async fn folder_granted_before_update_stays_available_to_agent() {
    let live = live().await;
    live.run(
        "ops",
        "mkdir -p /work/old && echo aga > /work/old/a.txt && chown -R aga:aga /work/old \
         && echo root > /work/old/r.txt",
    )
    .await;
    let bob = live.stand.bob;
    live.stand
        .chat
        .grant_folder(live.ws, bob, "/work/old")
        .await
        .unwrap();
    let out = live
        .run(
            "bob",
            "echo bob >> a.txt && echo bob >> r.txt && echo n > n.txt && cat a.txt r.txt n.txt",
        )
        .await;
    assert_eq!(out, "aga\nbob\nroot\nbob\nn");
}

#[tokio::test]
#[ignore]
async fn people_see_files_created_on_station_by_any_agent() {
    let live = live().await;
    live.run(
        "ops",
        "umask 077; mkdir -p /work/project && echo r > /work/project/root.txt",
    )
    .await;
    live.grant("alice", "/work/project").await;
    live.grant("bob", "/work/project").await;
    for agent in ["alice", "bob"] {
        let script = format!("mkdir -p {agent} && echo '{agent} был' > {agent}/note.txt");
        live.run(agent, &script).await;
    }
    let executor =
        crate::workstation::executor_for_pod(&live._pod.name, &live.stand.runtime.cluster);
    for path in ["alice/note.txt", "bob/note.txt", "root.txt"] {
        let file = crate::project_files::read(&executor, "/work/project", path).await;
        assert!(file.is_ok(), "{path}: {:?}", file.err());
    }
}

#[tokio::test]
#[ignore]
async fn missing_folder_is_not_granted_on_station_and_reason_is_visible() {
    let live = live().await;
    let answer = live
        .admin_tool("grant_station_folder", "bob", "/srv/none")
        .await;
    assert!(
        answer.contains("доступ не выдан: папки /srv/none на станции нет"),
        "{answer}"
    );
    let bob = live.stand.bob;
    let folders = live.stand.chat.station_folders(live.ws, bob).await.unwrap();
    assert!(folders.is_empty(), "{folders:?}");
}

#[tokio::test]
#[ignore]
async fn folder_replaced_by_link_does_not_open_what_link_points_to() {
    let live = live().await;
    live.run(
        "ops",
        "mkdir -p /work/shop /srv/closed && echo тайна > /srv/closed/s && chmod 700 /srv/closed",
    )
    .await;
    live.grant("alice", "/work/shop").await;
    live.run("ops", "mkdir /work/shop/docs").await;
    live.grant("bob", "/work/shop/docs").await;
    // alice распоряжается папкой, внутри которой лежит папка bob.
    live.run(
        "alice",
        "rm -rf docs && ln -s /srv/closed docs && ln -s /srv/closed/s file && ln -s /etc/passwd p",
    )
    .await;
    let out = live.run("bob", "cat s").await;
    assert!(out.contains("ведёт через ссылку"), "{out}");
    assert!(!out.contains("тайна"), "{out}");
    let answer = live
        .admin_tool("grant_station_folder", "bob", "/work/shop/docs")
        .await;
    assert!(answer.contains("доступ не выдан"), "{answer}");
    // Ссылки внутри папки прав на то, куда ведут, при выдаче не дают.
    live.grant("alice", "/work/shop").await;
    let acl = live
        .run("ops", "getfacl -cp /srv/closed /srv/closed/s /etc/passwd")
        .await;
    assert!(acl.contains("user::") && !acl.contains("agent-"), "{acl}");
    let out = live.as_station_user("alice", "cat /work/shop/file").await;
    assert!(!out.contains("тайна"), "{out}");
}

#[tokio::test]
#[ignore]
async fn granting_again_opens_files_moved_into_folder() {
    let live = live().await;
    live.run("ops", "mkdir -p /work/shop").await;
    live.grant("bob", "/work/shop").await;
    live.run(
        "ops",
        "umask 077; echo перенесён > /work/m.txt; mv /work/m.txt /work/shop/m.txt",
    )
    .await;
    let before = live.run("bob", "cat m.txt 2>&1").await;
    assert!(before.contains("Permission denied"), "{before}");
    live.grant("bob", "/work/shop").await;
    assert_eq!(live.run("bob", "cat m.txt").await, "перенесён");
}
