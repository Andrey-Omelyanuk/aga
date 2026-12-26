//! # Команды чата
//!
//! Команда — обычное сообщение с дополнительной реакцией. Она одна: `#end`
//! (по-русски `#конец`, регистр не важен) закрывает чат. Разбирается в
//! `chat::parse_command`, исполняется в `server/chat.rs`. `#start`
//! командой не является: нити начинаются только действием у сообщения (`POST
//! /messages/:id/thread`). `#invite`/`#kick` — тоже обычный текст: чат всегда в
//! проекте, а кто в нём пишет, решает команда проекта.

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
