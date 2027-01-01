//! Контекст агента из чата (`build_context`): сообщения чата → диалог для LLM.
//!
//! Агент — участник чата наравне с остальными и не знает, кто стоит за другими
//! участниками (человек или агент). Свои сообщения (автор — пользователь,
//! которого обслуживает агент) — `assistant`; свои шаги (`kind='step'`) —
//! вызовы инструментов (`tool_calls` из `messages.tool_call`, вывод — из
//! `hidden` шага; у шагов старше `STEPS_WITH_OUTPUT` — только вызов; в текстовом
//! режиме — блок ```` ```bash ```` и вывод user-сообщением). Все чужие
//! сообщения — `user` вида `имя: текст` (чужие шаги — тоже просто реплика с
//! командой). К ним приписан текст вызванных сокращений (`hidden`): «выполни
//! /review» без него ничего не говорит. Боту-админу в закрытом чате — нет: сокращения
//! правит любой участник, и это был бы путь к настройкам aga (как скиллы каталога).
//!
//! У ответа на сообщение сказано, кому ответили, а если там файлы — на какие. У
//! сообщения с файлами перечислены их пути для `aga files get`. Записи голоса, чей
//! текст уже в сообщении, среди них нет: модель отвечала бы, что звука не слышит.
//! О файлах своих сообщений говорит отдельная `user`-строка: в тексте `assistant`
//! модель приняла бы её за способ приложить файл и повторяла бы вместо
//! `aga chat attach`.
//!
//! Берутся сообщения чата до сообщения-триггера включительно; оно последнее и
//! помечено (`имя → тебе: …`), а у дежурного помечены все сообщения, на которые
//! он отвечает разом. В нити впереди — шапка: заголовок нити и исходное
//! сообщение из родительского чата. Объём — `BUDGET_CHARS`: самые свежие,
//! старшее отрезается пометкой «(более ранние сообщения чата опущены)».

use std::collections::HashMap;

use crate::chat::{ChatStore, Message as ChatMessage, KIND_STEP};
use crate::llm::{FunctionCall, Message, ToolCall};

/// Бюджет контекста в символах (без системного промпта).
pub const BUDGET_CHARS: usize = 24_000;
/// Сколько последних своих шагов несут вывод; у более старых — только вызов.
pub const STEPS_WITH_OUTPUT: usize = 5;
/// Предел длины исходного сообщения нити в шапке.
const SOURCE_CHARS: usize = 2_000;

/// Собрать контекст: сообщения чата `chat_id` до последнего из `asked` (на них
/// отвечает агент) включительно глазами участника `self_user`. `native` — шаги восстанавливаются нативными
/// вызовами инструментов, иначе — блоками ```bash и выводом текстом.
pub async fn build_context(
    store: &ChatStore,
    chat_id: i64,
    self_user: i64,
    asked: &[i64],
    native: bool,
) -> Result<Vec<Message>, sqlx::Error> {
    let chat = store
        .get_chat(chat_id)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    let names: HashMap<i64, String> = store
        .list_users()
        .await?
        .into_iter()
        .map(|u| (u.id, u.name))
        .collect();
    let name = |id: i64| names.get(&id).cloned().unwrap_or_else(|| "unknown".into());
    let shortcuts = |m: &ChatMessage| match chat.is_private {
        true => String::new(),
        false => shortcut_note(m),
    };
    let messages: Vec<ChatMessage> = store
        .list_messages(chat_id)
        .await?
        .into_iter()
        .filter(|m| asked.iter().any(|last| m.id <= *last))
        .collect();

    // От свежих к старым, пока помещается в бюджет; сообщение-триггер — всегда.
    let mut units: Vec<Vec<Message>> = Vec::new();
    let mut used = 0;
    let mut cut = false;
    let mut own_steps = 0;
    for m in messages.iter().rev() {
        let unit = if m.author_id == self_user {
            own_unit(m, native, &mut own_steps)
        } else {
            let mark = if asked.contains(&m.id) {
                " → тебе"
            } else {
                ""
            };
            let answered = match m.parent_id {
                Some(parent) => answered(store, &messages, parent, name).await?,
                None => String::new(),
            };
            vec![Message::user(&format!(
                "{}{mark}{answered}: {}{}{}",
                name(m.author_id),
                visible_text(m),
                shortcuts(m),
                attached(m)
            ))]
        };
        let size: usize = unit.iter().map(message_size).sum();
        if used + size > BUDGET_CHARS && !units.is_empty() {
            cut = true;
            break;
        }
        used += size;
        units.push(unit);
    }
    units.reverse();

    let mut out = Vec::new();
    if let Some(source_id) = chat.start_message_id {
        let title = messages
            .first()
            .and_then(|m| m.title.clone())
            .unwrap_or_default();
        let source = match store.get_message(source_id).await? {
            Some(src) => {
                let text: String = visible_text(&src).chars().take(SOURCE_CHARS).collect();
                let author = name(src.author_id);
                format!("{author}: {text}{}{}", shortcuts(&src), attached(&src))
            }
            None => "(сообщение недоступно)".to_string(),
        };
        out.push(Message::user(&format!(
            "Это нить «{title}». Она начата от сообщения в родительском чате — {source}"
        )));
    }
    if cut {
        out.push(Message::user("(более ранние сообщения чата опущены)"));
    }
    out.extend(units.into_iter().flatten());
    Ok(out)
}

/// Видимый текст сообщения: заголовок (у первого сообщения нити) и тело.
fn visible_text(m: &ChatMessage) -> String {
    match m.title.as_deref().filter(|t| !t.is_empty()) {
        Some(title) => format!("«{title}»\n{}", m.body),
        None => m.body.clone(),
    }
}

/// Приписка с текстом сокращений сообщения; не вызывали — пусто. У шага в
/// `hidden` вывод команды: другим агентам он не нужен.
fn shortcut_note(m: &ChatMessage) -> String {
    match m.hidden.is_empty() || m.kind == KIND_STEP {
        true => String::new(),
        false => format!("\n(текст сокращения: {})", m.hidden),
    }
}

/// Пути файлов сообщения — такие, какими их берёт `aga files get`. Показать
/// агенту нечего — None.
fn file_paths(m: &ChatMessage) -> Option<String> {
    let files = m.files.iter().filter(|f| !f.voice);
    let paths: Vec<String> = files.map(|f| format!("chat:{}", f.path)).collect();
    (!paths.is_empty()).then(|| paths.join(", "))
}

/// Приписка к тексту сообщения о его файлах; нет файлов — пусто.
fn attached(m: &ChatMessage) -> String {
    file_paths(m).map_or_else(String::new, |paths| format!("\n(приложено: {paths})"))
}

/// Пометка ответа: кому ответили, а если там файлы — на какие: версий ролика в
/// чате бывает много. У первого сообщения нити источник — в родительском чате, и
/// кто его написал, говорит шапка нити.
async fn answered(
    store: &ChatStore,
    messages: &[ChatMessage],
    parent: i64,
    name: impl Fn(i64) -> String,
) -> Result<String, sqlx::Error> {
    let here = messages.iter().find(|m| m.id == parent).cloned();
    let author = here.as_ref().map(|m| name(m.author_id));
    let parent = match here {
        Some(m) => Some(m),
        None => store.get_message(parent).await?,
    };
    let target = match parent.as_ref().and_then(file_paths) {
        Some(paths) => Some(format!("на {paths}")),
        None => author,
    };
    Ok(target.map_or_else(String::new, |target| format!(" (в ответ {target})")))
}

/// Своё сообщение: шаг — вызов инструмента и его вывод, иначе — ответ ассистента.
/// `own_steps` — сколько своих шагов уже встречено (от свежих к старым).
fn own_unit(m: &ChatMessage, native: bool, own_steps: &mut usize) -> Vec<Message> {
    let call = (m.kind == KIND_STEP)
        .then_some(m.tool_call.as_deref())
        .flatten()
        .and_then(|c| serde_json::from_str::<serde_json::Value>(c).ok());
    let Some(call) = call else {
        let mut unit = vec![Message::assistant(&visible_text(m))];
        if let Some(paths) = file_paths(m) {
            let note = format!("(к твоему сообщению приложено: {paths})");
            unit.push(Message::user(&note));
        }
        return unit;
    };
    *own_steps += 1;
    let output = if *own_steps <= STEPS_WITH_OUTPUT {
        m.hidden.clone()
    } else {
        "(вывод опущен)".to_string()
    };
    let tool = call["name"].as_str().unwrap_or("shell").to_string();
    if native {
        let id = format!("h{}", m.id);
        vec![
            Message {
                tool_calls: vec![ToolCall {
                    id: id.clone(),
                    kind: "function".into(),
                    function: FunctionCall {
                        name: tool,
                        arguments: call["arguments"].to_string(),
                    },
                }],
                ..Message::assistant("")
            },
            Message::tool(&id, &output),
        ]
    } else {
        // Команда на станции — блок ```sh <станция> (тело шага в чате
        // начинается со станции, команда — в аргументах вызова).
        let args = &call["arguments"];
        let command = args["command"].as_str().unwrap_or(&m.body);
        let request = if tool == "shell" {
            match args["station"].as_str() {
                Some(station) => format!("```sh {station}\n{command}\n```"),
                None => format!("```bash\n{command}\n```"),
            }
        } else {
            m.body.clone()
        };
        vec![
            Message::assistant(&request),
            Message::user(&format!("$ {command}\n{output}")),
        ]
    }
}

fn message_size(m: &Message) -> usize {
    m.content.chars().count()
        + m.tool_calls
            .iter()
            .map(|c| c.function.arguments.chars().count())
            .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::NewMessage;
    use crate::testing::{agent_step, chat_store, human, say, start_thread};
    use serde_json::json;

    fn roles(ctx: &[Message]) -> Vec<&str> {
        ctx.iter().map(|m| m.role.as_str()).collect()
    }

    #[tokio::test]
    async fn own_messages_are_assistant_others_are_named_users() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bob = human(&store, "bob").await;
        let carol = human(&store, "carol").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap();
        let send = |author: i64, body: &'static str| {
            let store = store.clone();
            async move {
                let sent = store.send_message(chat.id, author, body).await;
                sent.unwrap().unwrap()
            }
        };
        send(alice, "@bob сделай отчёт").await;
        send(bob, "Сейчас").await;
        send(carol, "Я тоже посмотрю").await;
        let trigger = send(alice, "@bob готово?").await;
        send(alice, "после триггера — не входит").await;

        let ctx = build_context(&store, chat.id, bob, &[trigger.id], true)
            .await
            .unwrap();
        // Свои — assistant, все остальные (кто бы ни стоял за ними) — user с именем.
        assert_eq!(roles(&ctx), vec!["user", "assistant", "user", "user"]);
        assert_eq!(ctx[0].content, "alice: @bob сделай отчёт");
        assert_eq!(ctx[1].content, "Сейчас");
        assert_eq!(ctx[2].content, "carol: Я тоже посмотрю");
        // Сообщение-триггер — последнее и помечено.
        assert_eq!(ctx[3].content, "alice → тебе: @bob готово?");
    }

    /// «выполни /review» с текстом этого сокращения.
    fn with_shortcut() -> NewMessage<'static> {
        NewMessage {
            hidden: "Проверь дифф",
            .."@bot выполни /review".into()
        }
    }

    #[tokio::test]
    async fn agent_gets_text_of_shortcut_called_in_message() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap();
        let sent = store.send_message(chat.id, alice, with_shortcut()).await;
        let asked = sent.unwrap().unwrap();
        let ctx = build_context(&store, chat.id, bot, &[asked.id], true).await;
        assert_eq!(
            ctx.unwrap()[0].content,
            "alice → тебе: @bot выполни /review\n(текст сокращения: Проверь дифф)"
        );
        // И в нити от этого сообщения — тоже.
        let (thread, first) = start_thread(&store, asked.id, alice, "Нить", "@bot ну как?").await;
        let ctx = build_context(&store, thread.id, bot, &[first.id], true).await;
        let source = &ctx.unwrap()[0].content;
        assert!(
            source.contains("(текст сокращения: Проверь дифф)"),
            "{source}"
        );
    }

    #[tokio::test]
    async fn in_private_chat_admin_bot_sees_only_shortcut_name() {
        let db = crate::testing::temp_db();
        let store = ChatStore::new(&db).await.unwrap();
        let platform = crate::platform::PlatformStore::new(&db).await.unwrap();
        let cluster = platform.ensure_settings_project().await.unwrap();
        let boss = human(&store, "boss").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(cluster, None, boss).await.unwrap();
        let sent = store.send_message(chat.id, boss, with_shortcut()).await;
        let asked = sent.unwrap().unwrap();
        let ctx = build_context(&store, chat.id, bot, &[asked.id], true).await;
        assert_eq!(ctx.unwrap()[0].content, "boss → тебе: @bot выполни /review");
        let (thread, first) = start_thread(&store, asked.id, boss, "Нить", "ну как?").await;
        let ctx = build_context(&store, thread.id, bot, &[first.id], true).await;
        assert!(!ctx.unwrap()[0].content.contains("Проверь дифф"));
    }

    #[tokio::test]
    async fn own_steps_become_tool_calls_old_ones_without_output() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap();
        for i in 0..(STEPS_WITH_OUTPUT + 1) {
            let call = json!({"command": format!("ls {i}")});
            agent_step(&store, chat.id, bot, call, &format!("out {i}")).await;
        }
        // Чужой шаг — просто сообщение участника, без вывода.
        agent_step(&store, chat.id, alice, json!({"command": "pwd"}), "/secret").await;
        let trigger = say(&store, chat.id, alice, "@bot дальше").await;

        let ctx = build_context(&store, chat.id, bot, &[trigger.id], true)
            .await
            .unwrap();
        let steps = STEPS_WITH_OUTPUT + 1;
        assert_eq!(ctx.len(), steps * 2 + 2);
        let first_call = &ctx[0].tool_calls[0];
        assert_eq!(first_call.function.name, "shell");
        assert_eq!(first_call.function.arguments, r#"{"command":"ls 0"}"#);
        assert_eq!(ctx[1].tool_call_id.as_deref(), Some(first_call.id.as_str()));
        // Самый старый шаг — без вывода, свежие — с выводом.
        assert_eq!(ctx[1].content, "(вывод опущен)");
        assert_eq!(ctx[steps * 2 - 1].content, format!("out {}", steps - 1));
        assert_eq!(ctx[steps * 2].content, "alice: pwd");
        assert!(!ctx[steps * 2].content.contains("/secret"));

        // Текстовый режим: шаг — блок ```bash и вывод user-сообщением.
        let ctx = build_context(&store, chat.id, bot, &[trigger.id], false)
            .await
            .unwrap();
        assert_eq!(ctx[0].content, "```bash\nls 0\n```");
        assert_eq!(ctx[1].role, "user");
        assert_eq!(ctx[1].content, "$ ls 0\n(вывод опущен)");
    }

    #[tokio::test]
    async fn thread_context_starts_with_source_message_and_title() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap();
        let source = say(&store, chat.id, alice, "Нужен новый API").await;
        let (thread, first) =
            start_thread(&store, source.id, bot, "API заказов", "@alice какие поля?").await;
        let trigger = say(&store, thread.id, alice, "id и сумма").await;
        let ctx = build_context(&store, thread.id, bot, &[trigger.id], true)
            .await
            .unwrap();
        assert_eq!(
            ctx[0].content,
            "Это нить «API заказов». Она начата от сообщения в родительском чате — alice: Нужен новый API"
        );
        assert_eq!(ctx[1].role, "assistant");
        assert_eq!(ctx[1].content, "«API заказов»\n@alice какие поля?");
        assert_eq!(ctx[2].content, "alice → тебе: id и сумма");
        let _ = first;
    }

    /// Сообщение с файлами `names`; `by_agent` — его прислал агент автора.
    async fn with_files(
        store: &ChatStore,
        chat: i64,
        author: i64,
        body: &str,
        names: &[&str],
        by_agent: bool,
    ) -> ChatMessage {
        let mut uploads = Vec::new();
        for name in names {
            let upload = store.upload(chat, author, name, 1, "video/mp4").await;
            uploads.push(upload.unwrap().id);
        }
        let message = NewMessage {
            uploads: &uploads,
            by_agent,
            ..body.into()
        };
        let sent = store.send_message(chat, author, message).await;
        sent.unwrap().unwrap()
    }

    /// Надиктованное сообщение: запись голоса и файлы `names`.
    async fn dictated(
        store: &ChatStore,
        chat: i64,
        author: i64,
        body: &str,
        names: &[&str],
    ) -> ChatMessage {
        let mut uploads = Vec::new();
        for name in [&["voice-1.weba"], names].concat() {
            // Нити делят файлы с корнем: чат тестов — корневой.
            let upload = store.upload(1, author, name, 1, "audio/webm").await;
            uploads.push(upload.unwrap().id);
        }
        let message = NewMessage {
            uploads: &uploads,
            voices: &uploads[..1],
            ..body.into()
        };
        let sent = store.send_message(chat, author, message).await;
        sent.unwrap().unwrap()
    }

    #[tokio::test]
    async fn agent_does_not_see_voice_recording_whose_text_is_in_message() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap().id;
        let voice = dictated(&store, chat, alice, "Почини вход", &[]).await;
        // Человек, за которого отвечает агент, тоже диктует.
        dictated(&store, chat, bot, "Сейчас", &[]).await;
        dictated(&store, chat, alice, "Вот снимок", &["a.jpg"]).await;
        let reply = NewMessage {
            parent_id: Some(voice.id),
            .."@bot и выход".into()
        };
        let reply = store.send_message(chat, alice, reply).await;
        let reply = reply.unwrap().unwrap();
        let ctx = build_context(&store, chat, bot, &[reply.id], true).await;
        let ctx = ctx.unwrap();
        let said: Vec<&str> = ctx.iter().map(|m| m.content.as_str()).collect();
        let photo = format!("chat:m{}/a.jpg", voice.id + 2);
        assert_eq!(
            said,
            [
                "alice: Почини вход",
                "Сейчас",
                &format!("alice: Вот снимок\n(приложено: {photo})"),
                "alice → тебе (в ответ alice): @bot и выход"
            ]
        );
        // Люди запись слушают: у самого сообщения она есть.
        assert_eq!(voice.files[0].name, "voice-1.weba");

        // В шапке нити её тоже нет.
        let (thread, first) = start_thread(&store, voice.id, alice, "Вход", "@bot ну?").await;
        let ctx = build_context(&store, thread.id, bot, &[first.id], true).await;
        let source = &ctx.unwrap()[0].content;
        assert!(source.ends_with("alice: Почини вход"), "{source}");
    }

    #[tokio::test]
    async fn voice_recording_stays_hidden_from_agent_in_copy_posted_to_parent() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap().id;
        let start = say(&store, chat, alice, "вход").await;
        let (thread, _) = start_thread(&store, start.id, alice, "Вход", "обсудим").await;
        let voice = dictated(&store, thread.id, alice, "@bot почини", &[]).await;
        let copy = store.post_to_parent(voice.id).await.unwrap().unwrap();
        assert_eq!(copy.files.len(), 1);
        let ctx = build_context(&store, chat, bot, &[copy.id], true).await;
        let last = ctx.unwrap().pop().unwrap().content;
        assert_eq!(last, "alice → тебе: @bot почини");
    }

    #[tokio::test]
    async fn agent_sees_attached_sound_and_voice_recording_without_text() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap().id;
        let names = ["song.mp3", "voice-1.weba"];
        let sent = with_files(&store, chat, alice, "@bot послушай", &names, false).await;
        let ctx = build_context(&store, chat, bot, &[sent.id], true).await;
        let id = sent.id;
        assert_eq!(
            ctx.unwrap()[0].content,
            format!(
                "alice → тебе: @bot послушай\n\
                 (приложено: chat:m{id}/song.mp3, chat:m{id}/voice-1.weba)"
            )
        );
    }

    #[tokio::test]
    async fn agent_sees_which_files_are_attached_to_chat_messages() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap().id;
        let photos = with_files(&store, chat, alice, "фото", &["a.jpg", "b.jpg"], false).await;
        let clip = with_files(&store, chat, bot, "📎 clip.mp4", &["clip.mp4"], true).await;
        let trigger = say(&store, chat, alice, "@bot дальше").await;
        let ctx = build_context(&store, chat, bot, &[trigger.id], true)
            .await
            .unwrap();
        let (p, c) = (photos.id, clip.id);
        assert_eq!(
            ctx[0].content,
            format!("alice: фото\n(приложено: chat:m{p}/a.jpg, chat:m{p}/b.jpg)")
        );
        // Свой файл — отдельной строкой: в свой текст модель такое не пишет.
        assert_eq!(roles(&ctx), ["user", "assistant", "user", "user"]);
        assert_eq!(ctx[1].content, "📎 clip.mp4");
        assert_eq!(
            ctx[2].content,
            format!("(к твоему сообщению приложено: chat:m{c}/clip.mp4)")
        );
        assert_eq!(ctx[3].content, "alice → тебе: @bot дальше");

        // Нить от сообщения с файлами: они в её шапке.
        let (thread, first) = start_thread(&store, photos.id, alice, "Ролик", "@bot сделай").await;
        let ctx = build_context(&store, thread.id, bot, &[first.id], true)
            .await
            .unwrap();
        let source = format!("alice: фото\n(приложено: chat:m{p}/a.jpg, chat:m{p}/b.jpg)");
        assert!(ctx[0].content.ends_with(&source), "{}", ctx[0].content);
    }

    #[tokio::test]
    async fn agent_sees_which_file_message_was_replied_to() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap().id;
        // Версий две — замечание к первой.
        let first = with_files(&store, chat, bot, "📎 clip.mp4", &["clip.mp4"], true).await;
        with_files(&store, chat, bot, "📎 clip.mp4", &["clip.mp4"], true).await;
        let remark = NewMessage {
            parent_id: Some(first.id),
            .."0:07 — темно".into()
        };
        let remark = store.send_message(chat, alice, remark).await;
        let remark = remark.unwrap().unwrap();
        let ctx = build_context(&store, chat, bot, &[remark.id], true)
            .await
            .unwrap();
        assert_eq!(
            ctx.last().unwrap().content,
            format!(
                "alice → тебе (в ответ на chat:m{}/clip.mp4): 0:07 — темно",
                first.id
            )
        );
    }

    #[tokio::test]
    async fn budget_keeps_newest_messages_and_marks_cut() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap();
        let big = "x".repeat(BUDGET_CHARS / 3);
        for i in 0..5 {
            say(&store, chat.id, alice, &format!("{i}{big}")).await;
        }
        let trigger = say(&store, chat.id, alice, "@bot итог?").await;
        let ctx = build_context(&store, chat.id, bot, &[trigger.id], true)
            .await
            .unwrap();
        assert_eq!(ctx[0].content, "(более ранние сообщения чата опущены)");
        assert!(ctx.iter().map(message_size).sum::<usize>() <= BUDGET_CHARS + 100);
        // Самые свежие — на месте, старые отрезаны.
        assert!(ctx[ctx.len() - 2].content.starts_with("alice: 4"));
        assert!(!ctx.iter().any(|m| m.content.starts_with("alice: 0")));
        assert_eq!(ctx.last().unwrap().content, "alice → тебе: @bot итог?");
    }

    #[tokio::test]
    async fn own_station_step_comes_back_with_its_station() {
        let store = chat_store().await;
        let alice = human(&store, "alice").await;
        let bot = human(&store, "bot").await;
        let chat = store.open_session(1, Some("s"), alice).await.unwrap();
        let call = json!({"command": "make", "station": "ws-3"});
        agent_step(&store, chat.id, bot, call, "ok").await;
        let trigger = say(&store, chat.id, alice, "@bot дальше").await;
        // Нативный режим: станция — в аргументах вызова.
        let ctx = build_context(&store, chat.id, bot, &[trigger.id], true)
            .await
            .unwrap();
        assert_eq!(
            ctx[0].tool_calls[0].function.arguments,
            r#"{"command":"make","station":"ws-3"}"#
        );
        // Текстовый режим: блок ```sh со станцией.
        let ctx = build_context(&store, chat.id, bot, &[trigger.id], false)
            .await
            .unwrap();
        assert_eq!(ctx[0].content, "```sh ws-3\nmake\n```");
        assert_eq!(ctx[1].content, "$ make\nok");
    }
}
