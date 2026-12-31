//! Озвучка ответов в режиме «Общение»: сервис с OpenAI-совместимым
//! `/audio/speech` читает вслух текст, из которого убрано то, что на слух не
//! разобрать.
//!
//! Сервисов два, как у распознавания (`speech.rs`): подключение и голос, которые
//! админ выбрал на странице «LLM» (`platform/llm.rs`, `narrator_llm`), и локальный —
//! голоса `make speech-up` (`infra/k8s/llm/voices`): env `AGA_NARRATOR_URL`,
//! `AGA_NARRATOR_MODEL` и `AGA_NARRATOR_VOICE`, пока админ не выбрал другой из них.
//! Отказ выбранного на локальный не переключает.
//!
//! Какие у сервиса голоса, он говорит на `GET /audio/voices`. В API OpenAI такого
//! нет: кто не ответил, у того предлагаем голоса самого OpenAI.

use std::sync::LazyLock;
use std::time::Duration;

use bytes::Bytes;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::platform::NarratorLlm;
use crate::speech::{env, SpeechError, SpeechService};

/// Сколько букв читаем одним запросом: у OpenAI предел — 4096.
const PART_CHARS: usize = 4000;

/// Сколько ждать список голосов: его показывают сразу, как открыли настройки.
const VOICES_TIMEOUT: Duration = Duration::from_secs(10);

/// Голоса OpenAI: их же именами называют свои многие совместимые сервисы.
const OPENAI_VOICES: [&str; 13] = [
    "alloy", "ash", "ballad", "cedar", "coral", "echo", "fable", "marin", "nova", "onyx", "sage",
    "shimmer", "verse",
];

/// Голос, который можно послушать и выбрать.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Voice {
    pub id: String,
    /// Как его назвать человеку.
    pub name: String,
    /// Чей он: голоса одного движка звучат похоже.
    pub group: Option<String>,
    /// Лицензия разрешает только некоммерческое использование.
    pub noncommercial: bool,
}

impl From<&str> for Voice {
    fn from(id: &str) -> Self {
        Self {
            id: id.into(),
            name: id.into(),
            group: None,
            noncommercial: false,
        }
    }
}

#[derive(Deserialize)]
struct ServiceVoices {
    voices: Vec<ServiceVoice>,
}

/// Одни сервисы называют голос строкой, другие — с описанием.
#[derive(Deserialize)]
#[serde(untagged)]
enum ServiceVoice {
    Id(String),
    Described {
        id: String,
        name: Option<String>,
        group: Option<String>,
        #[serde(default)]
        noncommercial: bool,
    },
}

impl From<ServiceVoice> for Voice {
    fn from(voice: ServiceVoice) -> Self {
        match voice {
            ServiceVoice::Id(id) => id.as_str().into(),
            ServiceVoice::Described {
                id,
                name,
                group,
                noncommercial,
            } => Self {
                name: name.unwrap_or_else(|| id.clone()),
                id,
                group,
                noncommercial,
            },
        }
    }
}

/// Голоса, которые назвал сервис.
pub async fn voices(service: &SpeechService) -> Result<Vec<Voice>, SpeechError> {
    let answer = service.call(Method::GET, "audio/voices", |req| {
        req.timeout(VOICES_TIMEOUT)
    });
    let named: ServiceVoices = answer.await?.json().await?;
    Ok(named.voices.into_iter().map(Voice::from).collect())
}

pub fn openai_voices() -> Vec<Voice> {
    OPENAI_VOICES.map(Voice::from).into()
}

/// Кто читает вслух: сервис и его голос.
#[derive(Debug, Clone, PartialEq)]
pub struct Narrator {
    pub service: SpeechService,
    pub voice: String,
}

impl From<NarratorLlm> for Narrator {
    fn from(chosen: NarratorLlm) -> Self {
        Self {
            service: chosen.llm.into(),
            voice: chosen.voice,
        }
    }
}

impl Narrator {
    /// Локальный голос. Не заданы адрес, модель или голос — его нет (`make run`).
    pub fn local_from_env() -> Option<Self> {
        Some(Self {
            service: SpeechService::from_env("AGA_NARRATOR_URL", "AGA_NARRATOR_MODEL")?,
            voice: env("AGA_NARRATOR_VOICE")?,
        })
    }

    /// Прочитать `text` (после `readable`) вслух: MP3. Длинный читается частями —
    /// записи MP3 складываются встык.
    pub async fn narrate(&self, text: &str) -> Result<Bytes, SpeechError> {
        let mut sound = Vec::new();
        for part in parts(text, PART_CHARS) {
            let ask = json!({
                "model": self.service.model,
                "voice": self.voice,
                "input": part,
                "response_format": "mp3",
            });
            let answer = self
                .service
                .call(Method::POST, "audio/speech", |req| req.json(&ask));
            sound.extend_from_slice(&answer.await?.bytes().await?);
        }
        if sound.is_empty() {
            return Err(SpeechError::Silent);
        }
        Ok(sound.into())
    }
}

/// Что из текста ответа читать вслух: слова без разметки, ссылок и кода. Пусто —
/// читать нечего.
pub fn readable(markdown: &str) -> String {
    static URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:https?://|www\.)[^\s<>]*[^\s<>.,;:!?»)]").unwrap());
    static MENTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|[^\w@])@(\w)").unwrap());
    static EMPTY_PAIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\s*\)|«\s*»").unwrap());
    // Знак, оставшийся без слова перед ним: «исходник — <ссылка>.».
    static LATE_MARK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:\s+[—–-]+)*\s*([.,;:!?]|$)").unwrap());

    let spoken = spoken_lines(markdown);
    let spoken = URL.replace_all(&spoken, "");
    let spoken = MENTION.replace_all(&spoken, "$1$2");
    let spoken: String = spoken.chars().map(voiced).collect();
    let spoken = EMPTY_PAIR.replace_all(&spoken, "");
    let lines = spoken.lines().map(|line| {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        LATE_MARK.replace_all(&line, "$1").into_owned()
    });
    let lines = lines.filter(|line| line.chars().any(char::is_alphanumeric));
    lines.map(finished).collect::<Vec<_>>().join("\n")
}

/// Слова markdown-текста: абзац, пункт списка, строка таблицы — строкой.
fn spoken_lines(markdown: &str) -> String {
    let mut text = String::new();
    // Внутри чего мы сейчас молчим: блок кода, картинка.
    let mut silent = 0;
    for event in Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    ) {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Image { .. }) => silent += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::Image) => silent -= 1,
            _ if silent > 0 => {}
            Event::Text(words) => text.push_str(&words),
            // Имя в кавычках кода — слово фразы: «влил в `main`» без него с дырой.
            Event::Code(code) if is_words(&code) => text.push_str(&code),
            Event::End(TagEnd::TableCell) => text.push_str(", "),
            // Одиночный перевод строки в чате — тоже перенос.
            Event::SoftBreak
            | Event::HardBreak
            | Event::Start(Tag::Item)
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
                | TagEnd::TableHead
                | TagEnd::TableRow,
            ) => text.push('\n'),
            _ => {}
        }
    }
    text
}

/// Обычные слова, а не код: буквы, цифры, пробелы и дефис внутри.
fn is_words(code: &str) -> bool {
    code.split(' ').all(|word| {
        word.split('-')
            .all(|part| !part.is_empty() && part.chars().all(char::is_alphanumeric))
    })
}

/// Знак, который голос произнесёт или на котором сделает паузу; эмодзи, стрелки и
/// рамки он назвал бы по имени.
fn voiced(c: char) -> char {
    let spoken = c.is_alphanumeric()
        || c.is_whitespace()
        // Ударение и другие знаки над буквой.
        || ('\u{300}'..='\u{36f}').contains(&c)
        || ".,;:!?…()«»„“”\"'’%+=/&№$€₽£°-–—".contains(c);
    if spoken {
        c
    } else {
        ' '
    }
}

/// Строка с точкой в конце: пункты списка без неё голос читает одной фразой.
fn finished(line: String) -> String {
    let line = line.trim_end_matches([',', ' ']);
    match line.ends_with(['.', '!', '?', '…', ':', ';']) {
        true => line.to_string(),
        false => format!("{line}."),
    }
}

/// Текст частями не длиннее `max` букв — по предложениям, а если предложение
/// длиннее, по словам.
fn parts(text: &str, max: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text.trim();
    while let Some((limit, _)) = rest.char_indices().nth(max) {
        let head = &rest[..limit];
        let sentence = head
            .match_indices(['.', '!', '?', '…', '\n'])
            .map(|(at, mark)| at + mark.len())
            .rfind(|end| rest[*end..].starts_with(char::is_whitespace));
        let cut = sentence
            .or_else(|| head.rfind(char::is_whitespace).filter(|at| *at > 0))
            .unwrap_or(limit);
        parts.push(rest[..cut].trim().to_string());
        rest = rest[cut..].trim_start();
    }
    if !rest.is_empty() {
        parts.push(rest.to_string());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_code_and_markup_are_not_read_aloud() {
        let answer =
            "## Готово 🎉\n\n**Вход** починен: [страница входа](https://dev.localhost/login), \
                      исходник — https://example.com/a_b?x=1.\n\n\
                      ```rust\nfn main() {}\n```\n\n\
                      1. кнопка _синяя_\n2. `cargo test --all` прошёл → всё\n\n\
                      | Экран | Готов |\n|---|---|\n| Вход | да |\n\n![схема](a.png)";
        assert_eq!(
            readable(answer),
            "Готово.\n\
             Вход починен: страница входа, исходник.\n\
             кнопка синяя.\n\
             прошёл всё.\n\
             Экран, Готов.\n\
             Вход, да."
        );
    }

    #[test]
    fn single_word_in_code_quotes_is_read_as_word() {
        assert_eq!(
            readable("Влил в `main`, станция `ws-2`."),
            "Влил в main, станция ws-2."
        );
        assert_eq!(readable("Команда `rm -rf /` лишняя"), "Команда лишняя.");
        assert_eq!(readable("Файл `src/main.rs` тоже"), "Файл тоже.");
    }

    #[test]
    fn line_break_is_a_pause() {
        assert_eq!(readable("Готово\nВход починен"), "Готово.\nВход починен.");
    }

    #[test]
    fn mention_is_read_as_name() {
        assert_eq!(
            readable("@backend почини, а почта a@b.ru — нет"),
            "backend почини, а почта a b.ru — нет."
        );
    }

    #[test]
    fn answer_of_only_code_or_link_has_nothing_to_read() {
        for answer in [
            "```\nls\n```",
            "https://dev.localhost/f/c1~x/a.png",
            "✅",
            "",
        ] {
            assert_eq!(readable(answer), "", "{answer}");
        }
    }

    #[test]
    fn long_text_is_read_in_parts_cut_between_sentences() {
        let text = "Раз. Два три. Четыре";
        assert_eq!(parts(text, 100), [text]);
        assert_eq!(parts(text, 15), ["Раз. Два три.", "Четыре"]);
        // Предложение длиннее части — по словам, слово длиннее — как есть.
        assert_eq!(parts("раз два три", 8), ["раз два", "три"]);
        assert_eq!(parts("абвгд", 2), ["аб", "вг", "д"]);
    }
}
