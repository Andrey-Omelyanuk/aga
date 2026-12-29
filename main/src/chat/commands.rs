//! # Команды чата
//!
//! Команда — обычное сообщение с дополнительной реакцией. Она одна: `#end`
//! (по-русски `#конец`, регистр не важен) убирает чат в архив. Разбирается в
//! `chat::parse_command`, исполняется в `server/chat.rs`. `#start`
//! командой не является: нити начинаются только действием у сообщения (`POST
//! /messages/:id/thread`). `#invite`/`#kick` — тоже обычный текст: в чат зовёт
//! само `@имя` (`members.rs`).
//!
//! # Общие обращения
//!
//! `@team` — ко всем людям команд проекта (зовёт их в чат), `@here` — к тем, кто
//! уже в чате (никого не зовёт). Это разговор людей: пишет их только человек, а
//! агенты на такое сообщение не отвечают (`Message::is_to_people`, `runtime`). У
//! агента и в тексте задачи по расписанию это обычные слова. Кто сейчас в сети,
//! aga не знает, и `@here` на это не смотрит.

use super::*;

/// Распознать команду по первой строке сообщения. Не команда → None.
/// `#start` командой больше не является: нити начинаются только действием
/// у сообщения (см. историю message-threads).
pub fn parse_command(body: &str) -> Option<ChatCommand> {
    let first = body.lines().next()?.trim();
    match first.split_whitespace().next()?.to_lowercase().as_str() {
        "#end" | "#конец" => Some(ChatCommand::End),
        _ => None,
    }
}

/// Упомянутые в тексте участники: слова вида `@имя` (открывающие скобки и
/// кавычки перед `@` и знаки препинания в конце слова не входят в имя). Каждое имя — один раз, в порядке появления.
pub fn mentioned_names(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let word = word.trim_start_matches(|c: char| "(«\"'".contains(c));
        let Some(name) = word.strip_prefix('@') else {
            continue;
        };
        let name = name.trim_end_matches(|c: char| ".,:;!?)»\"'".contains(c));
        if !name.is_empty() && !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// Обращение ко всем людям команд проекта.
const TEAM: &str = "team";
/// Обращение ко всем людям, которые уже в чате.
const HERE: &str = "here";

/// Зовёт ли `@имя` людей команд проекта.
pub(super) fn is_team(name: &str) -> bool {
    crate::names::same(name, TEAM)
}

/// Общее ли это обращение, а не имя пользователя: завести такого нельзя, а
/// заведённого раньше по `@имени` не позвать — только кнопкой «Поделиться».
pub fn is_common_address(name: &str) -> bool {
    is_team(name) || crate::names::same(name, HERE)
}

impl Message {
    /// Текст, в котором ищут обращения: у первого сообщения нити — и заголовок.
    pub fn addressed_text(&self) -> String {
        addressed_text(self.title.as_deref(), &self.body)
    }

    /// Человек обращается ко всем людям сразу, и агентам отвечать незачем.
    /// Сообщение по расписанию хоть и от имени человека, но написал его бот.
    pub fn is_to_people(&self) -> bool {
        let names = mentioned_names(&self.addressed_text());
        self.origin == "user" && !self.scheduled && names.iter().any(|n| is_common_address(n))
    }
}

pub(super) fn addressed_text(title: Option<&str>, body: &str) -> String {
    format!("{} {body}", title.unwrap_or_default())
}

/// Найти сокращения, вызванные в тексте: слова вида `/имя`. Возвращает имена
/// без слэша, каждое один раз, в порядке первого появления. Имя не может быть
/// пустым и не содержит `/` (по слэшу в слове видно путь, а не сокращение).
pub fn shortcut_names(body: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for token in body.split_whitespace() {
        let Some(rest) = token.strip_prefix('/') else {
            continue;
        };
        let name = rest
            .trim_end_matches([',', '.', '!', '?', ':', ';'])
            .to_string();
        if name.is_empty() || name.contains('/') {
            continue;
        }
        if !names.iter().any(|n| crate::names::same(n, &name)) {
            names.push(name);
        }
    }
    names
}
