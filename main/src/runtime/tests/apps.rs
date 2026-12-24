//! Публикация приложений: инструменты агента-админа и его ответ в чат.

use super::stations::{project_of, ready_station, st, station_log, tool};
use super::*;
use crate::platform::Publication;

/// Порт на станции отвечает кодом `code` (`scope::port_check_command`);
/// остальные команды — как обычно.
fn port_check_answers(runtime: &AgentRuntime, code: i32) {
    std::fs::write(
        &runtime.cluster.kubectl,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$(dirname \"$0\")/kubectl.log\"\n\
             case \"$*\" in *'nc -z'*) exit {code};; esac\nexit 0\n"
        ),
    )
    .unwrap();
}

fn publish_args(ws: i64, port: u16, name: &str) -> Value {
    serde_json::json!({"station": st(ws), "port": port, "name": name})
}

/// История проекта: (кто, действие, что).
async fn history(platform: &PlatformStore, project: i64) -> Vec<(String, String, String)> {
    let entries = platform.project_history(project).await.unwrap();
    entries
        .into_iter()
        .map(|e| (e.actor_name, e.action, e.detail))
        .collect()
}

#[tokio::test]
async fn on_request_admin_agent_publishes_app_on_subdomain() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let args = publish_args(ws, 3001, "shop-new-cart");
    let answer = tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    assert!(
        answer.starts_with("Опубликовано: http://shop-new-cart.app.localhost"),
        "{answer}"
    );
    let app = Publication {
        name: "shop-new-cart".into(),
        project_id: project_of(&chat, chat_id).await,
        workstation_id: ws,
        port: 3001,
    };
    assert_eq!(platform.publications().await.unwrap(), [app]);
    let none = serde_json::json!({});
    let list = tool(&runtime, alice, chat_id, true, "published_apps", none).await;
    assert_eq!(
        list,
        format!("http://shop-new-cart.app.localhost — ws-{ws}:3001 проекта «rt»")
    );
    llm.abort();
    cleanup(&file).await;
}

/// LLM, которая один раз вызывает `call`, а получив результат, пересказывает
/// его в ответе — так видно, что дошло до модели и попало в чат.
async fn retelling_llm(call: Value) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let answer = move |axum::Json(body): axum::Json<Value>| {
        let last = body["messages"].as_array().unwrap().last().unwrap().clone();
        let message = if last["role"] == "tool" {
            serde_json::json!({"role": "assistant", "content": last["content"]})
        } else {
            serde_json::json!({"role": "assistant", "content": null, "tool_calls": [{
                "id": "c1", "type": "function", "function": {
                    "name": call["name"],
                    "arguments": call["arguments"].to_string()
                }
            }]})
        };
        async move { axum::Json(serde_json::json!({"choices": [{"message": message}]})) }
    };
    let app =
        axum::Router::new().route("/v1/chat/completions", axum::routing::post(answer.clone()));
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, handle)
}

/// Просьба `body` агенту-админу alice; модель отвечает вызовом `call`.
/// Возвращает сообщения чата после ответа.
async fn ask_admin_agent(
    runtime: &AgentRuntime,
    platform: &PlatformStore,
    chat: &ChatStore,
    chat_id: i64,
    body: &str,
    call: Value,
) -> Vec<crate::chat::Message> {
    let (api_url, llm) = retelling_llm(call).await;
    let conn = platform
        .create_llm_connection(&crate::platform::LlmConnectionSpec {
            name: "retelling".into(),
            api_url,
            api_key: None,
            model_name: "m".into(),
            native_tools: true,
            max_tokens: None,
            temperature: None,
        })
        .await
        .unwrap();
    platform.set_default_llm(conn).await.unwrap();
    let alice = user_id(chat, "alice").await;
    let agent = platform.agent_for_user(alice).await.unwrap().unwrap();
    platform.set_agent_admin(agent.id, true).await.unwrap();
    let msg = say(chat, chat_id, user_id(chat, "bob").await, body).await;
    assert!(runtime.handle_message(msg.id).await);
    llm.abort();
    chat.list_messages(chat_id).await.unwrap()
}

#[tokio::test]
async fn after_publishing_admin_agent_sends_link_to_the_same_chat() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let messages = ask_admin_agent(
        &runtime,
        &platform,
        &chat,
        chat_id,
        "@alice опубликуй магазин",
        serde_json::json!({
            "name": "publish_app",
            "arguments": publish_args(ws, 3001, "shop")
        }),
    )
    .await;
    let reply = messages.last().unwrap();
    assert_eq!((reply.author_id, reply.chat_id), (alice, chat_id));
    assert!(
        reply.body.contains("http://shop.app.localhost"),
        "{}",
        reply.body
    );
    // Прислать ссылку модель просят и результат инструмента, и инструкция.
    assert!(
        reply.body.contains("Пришли эту ссылку в чат"),
        "{}",
        reply.body
    );
    llm.abort();
    cleanup(&file).await;
}

/// Запуск — обычная команда на станции: публикации она не создаёт. Не
/// публиковать без просьбы велит инструкция
/// (`common_prompt_tells_not_to_publish_what_was_asked_to_run`).
#[tokio::test]
async fn on_request_to_run_app_admin_agent_does_not_publish_it() {
    let (runtime, _alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    ask_admin_agent(
        &runtime,
        &platform,
        &chat,
        chat_id,
        "@alice запусти магазин",
        serde_json::json!({
            "name": "shell",
            "arguments": {"station": st(ws), "command": "git status"}
        }),
    )
    .await;
    assert!(station_log(&runtime).contains("git status"));
    assert_eq!(platform.publications().await.unwrap(), []);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn subdomain_name_from_request_is_used_as_is() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    for name in ["shop-demo", "x", "2026-12-24"] {
        let args = publish_args(ws, 3001, name);
        let answer = tool(&runtime, alice, chat_id, true, "publish_app", args).await;
        assert!(
            answer.contains(&format!("http://{name}.app.localhost ")),
            "{answer}"
        );
        assert!(platform.publication(name).await.unwrap().is_some());
    }
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn name_unfit_for_subdomain_is_refused_with_reason() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    for name in ["Магазин", "Shop", "shop.demo", "-shop"] {
        let args = publish_args(ws, 3001, name);
        let answer = tool(&runtime, alice, chat_id, true, "publish_app", args).await;
        assert!(answer.starts_with("Отказ"), "{answer}");
        assert!(answer.contains("не годится для субдомена"), "{answer}");
    }
    assert_eq!(platform.publications().await.unwrap(), []);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn taken_name_is_refused_and_admin_agent_sees_what_takes_it() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let first = publish_args(ws, 3001, "shop");
    tool(&runtime, alice, chat_id, true, "publish_app", first.clone()).await;
    let args = publish_args(ws, 3002, "shop");
    let answer = tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    assert!(
        answer.contains(&format!("имя `shop` занято: ws-{ws}:3001 проекта «rt»")),
        "{answer}"
    );
    let kept = platform.publication("shop").await.unwrap().unwrap();
    assert_eq!(kept.port, 3001);
    // Повтор той же публикации — не конфликт: ссылка та же.
    let answer = tool(&runtime, alice, chat_id, true, "publish_app", first).await;
    assert!(
        answer.starts_with("Уже опубликовано: http://shop.app"),
        "{answer}"
    );
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn on_request_name_moves_to_another_version_and_link_stays() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let args = publish_args(ws, 3001, "shop");
    tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    let mut args = publish_args(ws, 3002, "shop");
    args["replace"] = serde_json::json!(true);
    let answer = tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    assert!(
        answer.starts_with("Имя переведено, ссылка прежняя: http://shop.app.localhost"),
        "{answer}"
    );
    let apps = platform.publications().await.unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].port, 3002);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn app_silent_on_its_port_is_not_published_and_admin_agent_sees_why() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    port_check_answers(&runtime, crate::scope::PORT_SILENT);
    let args = publish_args(ws, 3001, "shop");
    let answer = tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    assert!(
        answer.contains(&format!("ws-{ws}:3001 не отвечает")),
        "{answer}"
    );
    // Проверяли именно этот порт этой станции.
    let log = station_log(&runtime);
    assert!(
        log.contains(&format!("ws-{ws}")) && log.contains(" 3001 "),
        "{log}"
    );
    assert_eq!(platform.publications().await.unwrap(), []);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn app_listening_only_on_loopback_is_not_published_and_admin_agent_sees_why() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    port_check_answers(&runtime, crate::scope::PORT_LOOPBACK_ONLY);
    let args = publish_args(ws, 3001, "shop");
    let answer = tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    assert!(answer.contains("0.0.0.0"), "{answer}");
    assert_eq!(platform.publications().await.unwrap(), []);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_does_not_publish_app() {
    let (runtime, _alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    let args = publish_args(ws, 3001, "shop");
    let answer = tool(&runtime, bob, chat_id, false, "publish_app", args).await;
    assert!(answer.contains("только агент-админ"), "{answer}");
    assert_eq!(platform.publications().await.unwrap(), []);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn ordinary_agent_does_not_unpublish_app() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let bob = user_id(&chat, "bob").await;
    let ws = ready_station(&chat, "build").await;
    let args = publish_args(ws, 3001, "shop");
    tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    let args = serde_json::json!({"name": "shop"});
    let answer = tool(&runtime, bob, chat_id, false, "unpublish_app", args).await;
    assert!(answer.contains("только агент-админ"), "{answer}");
    assert!(platform.publication("shop").await.unwrap().is_some());
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn unpublished_app_keeps_running_on_station() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let args = publish_args(ws, 3001, "shop");
    tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    let before = station_log(&runtime);
    let args = serde_json::json!({"name": "shop"});
    let answer = tool(
        &runtime,
        alice,
        chat_id,
        true,
        "unpublish_app",
        args.clone(),
    )
    .await;
    assert!(answer.contains("продолжает работать"), "{answer}");
    assert_eq!(platform.publications().await.unwrap(), []);
    // На станции снятие ничего не делает.
    assert_eq!(station_log(&runtime), before);
    let answer = tool(&runtime, alice, chat_id, true, "unpublish_app", args).await;
    assert!(answer.contains("публикации `shop` нет"), "{answer}");
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn after_station_restart_publication_keeps_its_address() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let args = publish_args(ws, 3001, "shop");
    tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    let before = platform.publications().await.unwrap();
    let args = serde_json::json!({"station": st(ws)});
    let answer = tool(&runtime, alice, chat_id, true, "restart_station", args).await;
    assert!(answer.contains("перезапущена"), "{answer}");
    assert_eq!(platform.publications().await.unwrap(), before);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn in_frozen_project_app_is_not_published() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    let ws = ready_station(&chat, "build").await;
    platform.set_project_frozen(project, true).await.unwrap();
    let args = publish_args(ws, 3001, "shop");
    let answer = tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    assert!(answer.contains("проект заморожен"), "{answer}");
    assert_eq!(platform.publications().await.unwrap(), []);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn publication_of_frozen_project_is_not_removed() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    let ws = ready_station(&chat, "build").await;
    let args = publish_args(ws, 3001, "shop");
    tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    platform.set_project_frozen(project, true).await.unwrap();
    let args = serde_json::json!({"name": "shop"});
    let answer = tool(&runtime, alice, chat_id, true, "unpublish_app", args).await;
    assert!(answer.contains("проект заморожен"), "{answer}");
    assert!(platform.publication("shop").await.unwrap().is_some());
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn in_chat_without_project_app_is_not_published_and_admin_agent_sees_why() {
    let (runtime, alice, _chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let common = chat.create_chat(None, Some("общий"), alice).await.unwrap();
    let args = publish_args(ws, 3001, "shop");
    let answer = tool(&runtime, alice, common.id, true, "publish_app", args).await;
    assert!(answer.contains("у чата нет проекта"), "{answer}");
    assert_eq!(platform.publications().await.unwrap(), []);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn publication_of_another_project_is_neither_moved_nor_removed() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let team = platform.create_team("other", by(alice)).await.unwrap();
    let project_id = platform.create_project("other", team).await.unwrap();
    let theirs = Publication {
        name: "shop".into(),
        project_id,
        workstation_id: ws,
        port: 4000,
    };
    platform.publish(&theirs, false).await.unwrap();
    let mut args = publish_args(ws, 3001, "shop");
    args["replace"] = serde_json::json!(true);
    for name in ["publish_app", "unpublish_app"] {
        let answer = tool(&runtime, alice, chat_id, true, name, args.clone()).await;
        assert!(answer.contains("проекта «other»"), "{name}: {answer}");
    }
    assert_eq!(platform.publications().await.unwrap(), [theirs]);
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn project_history_shows_who_and_when_published_app() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    let ws = ready_station(&chat, "build").await;
    let mut args = publish_args(ws, 3001, "shop");
    tool(&runtime, alice, chat_id, true, "publish_app", args.clone()).await;
    // Повтор ничего не меняет — и в истории его нет; перевод имени — есть.
    tool(&runtime, alice, chat_id, true, "publish_app", args.clone()).await;
    args["port"] = serde_json::json!("3002");
    args["replace"] = serde_json::json!(true);
    tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    let published = |port: u16| {
        let detail = format!("shop (ws-{ws}:{port})");
        ("alice".to_string(), "app_published".to_string(), detail)
    };
    assert_eq!(
        history(&platform, project).await,
        [published(3002), published(3001)]
    );
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn project_history_shows_who_and_when_removed_publication() {
    let (runtime, alice, chat_id, platform, chat, file, llm) = fixture("Готово").await;
    let project = project_of(&chat, chat_id).await;
    let ws = ready_station(&chat, "build").await;
    let args = publish_args(ws, 3001, "shop");
    tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    let args = serde_json::json!({"name": "shop"});
    tool(&runtime, alice, chat_id, true, "unpublish_app", args).await;
    let last = history(&platform, project).await.remove(0);
    assert_eq!(last.0, "alice");
    assert_eq!(last.1, "app_unpublished");
    assert_eq!(last.2, format!("shop (ws-{ws}:3001)"));
    llm.abort();
    cleanup(&file).await;
}

#[tokio::test]
async fn without_external_domain_admin_agent_warns_link_works_only_on_stand_machine() {
    let (mut runtime, alice, chat_id, _platform, chat, file, llm) = fixture("Готово").await;
    let ws = ready_station(&chat, "build").await;
    let args = publish_args(ws, 3001, "shop");
    let answer = tool(&runtime, alice, chat_id, true, "publish_app", args.clone()).await;
    assert!(
        answer.contains("Предупреди: ссылка открывается только на машине, где стоит стенд"),
        "{answer}"
    );
    // Внешний домен задан — предупреждать не о чем.
    runtime.apps_zone = crate::apps::Zone::parse("https://apps.example.com").unwrap();
    let answer = tool(&runtime, alice, chat_id, true, "publish_app", args).await;
    assert!(answer.contains("https://shop.apps.example.com"), "{answer}");
    assert!(!answer.contains("Предупреди"), "{answer}");
    llm.abort();
    cleanup(&file).await;
}
