//! Сказанное вслух — так, как это набрали бы руками: «Бэкенд, почини вход» →
//! `@backend, почини вход`, «выполни команду ревью» → `выполни /review`, «выполни
//! команду конец» → `#конец`. Вызывает расшифровка голоса (`server/files.rs`).
//!
//! Работают правила, а не модель: слова человека не переписываются, и ошибку он
//! видит в поле ввода до отправки. Обращение — имя с запятой в начале предложения;
//! имя без запятой остаётся словом, иначе «backend опять упал» будило бы агента.
//!
//! Имена большей частью латинские, а говорят по-русски. Сервису распознавания их
//! называет подсказка (`hint`), и обычно он сразу пишет `Backend`. На остальное —
//! сравнение по звучанию (`Sound`), только с латинскими именами: русские он и так
//! пишет верно, а «Саша» и «Маша» на слух почти одно и то же.

use regex::{Captures, Regex};
use std::sync::OnceLock;

/// Кого и что можно назвать в чате.
#[derive(Debug, Default)]
pub struct Known {
    /// Кого можно позвать; в закрытом чате — никого.
    pub people: Vec<String>,
    pub shortcuts: Vec<String>,
}

/// Подсказка сервису распознавания: как пишутся имена `team` и сокращения.
///
/// Whisper перенимает и пунктуацию подсказки, а на запятой держится обращение:
/// после голого списка он ставит запятые всюду («backend, опять упал»), после
/// списка через точку — нигде. Поэтому в конце — образцы: имя с запятой и без.
/// Помнит он только конец подсказки (224 токена): имена нужнее сокращений.
pub fn hint(team: &[String], shortcuts: &[String]) -> String {
    let mut hint = String::new();
    if let Some(shortcut) = shortcuts.last() {
        hint += &format!("Команды: {}. ", shortcuts.join(", "));
        hint += &format!("Выполни команду {shortcut}. ");
    }
    hint += "Выполни команду конец.";
    if let Some(name) = team.last() {
        hint += &format!(" Имена: {}.", team.join(", "));
        hint += &format!(" {name}, посмотри логи. Кажется, {name} опять не отвечает.");
    }
    hint
}

/// Расшифровка с упоминаниями и сокращениями. `into_empty` — поле ввода пустое:
/// команду, которая убирает чат в архив, ядро понимает только в начале сообщения.
pub fn as_typed(text: &str, known: &Known, into_empty: bool) -> String {
    if into_empty && plain(text) == "выполникомандуконец" {
        return "#конец".into();
    }
    with_shortcuts(&with_mentions(text, &known.people), &known.shortcuts)
}

/// Имя с запятой в начале предложения — упоминание.
fn with_mentions(text: &str, people: &[String]) -> String {
    static ADDRESS: OnceLock<Regex> = OnceLock::new();
    // Точка внутри слова предложения не кончает: бывает имя `Иван.Петров`.
    let address = ADDRESS.get_or_init(|| {
        Regex::new(r"(^\s*|[.!?…]\s+|\n\s*)((?:[^,.!?…\n]|\.\S)+),").expect("обращение")
    });
    let mention = |found: &Captures| match find(people, &found[2], Sound::is_same_name) {
        Some(name) => format!("{}@{name},", &found[1]),
        None => found[0].to_string(),
    };
    address.replace_all(text, mention).into_owned()
}

/// «Выполни команду X» с известным X — `выполни /X`.
fn with_shortcuts(text: &str, shortcuts: &[String]) -> String {
    static ORDER: OnceLock<Regex> = OnceLock::new();
    // Название — до четырёх слов подряд; запятую перед ним ставит распознавание.
    let order = ORDER.get_or_init(|| {
        let word = r"[^\s,.!?…:;]+";
        let order = format!(r"(?i)\b(выполни)\s+команду[\s,:]+({word}(?:\s+{word}){{0,3}})");
        Regex::new(&order).expect("команда")
    });
    let shortcut = |found: &Captures| {
        let words: Vec<&str> = found[2].split_whitespace().collect();
        // Сначала самое длинное: «деплой чек», а не «деплой».
        let called = (1..=words.len()).rev().find_map(|n| {
            find(shortcuts, &words[..n].join(" "), Sound::is_alike).map(|name| (n, name))
        });
        match called {
            Some((n, name)) => {
                let mut typed = vec![found[1].to_string(), format!("/{name}")];
                typed.extend(words[n..].iter().map(|w| w.to_string()));
                typed.join(" ")
            }
            None => found[0].to_string(),
        }
    };
    order.replace_all(text, shortcut).into_owned()
}

/// Единственное имя, которым может быть сказанное: написанное так же, а нет
/// такого — латинское, похожее на слух. Подходят двое — никакое: звать наугад
/// хуже, чем оставить текст.
fn find<'a>(
    names: &'a [String],
    said: &str,
    by_ear: fn(&Sound, &Sound) -> bool,
) -> Option<&'a str> {
    let letters = plain(said);
    if letters.is_empty() {
        return None;
    }
    let written: Vec<&String> = names.iter().filter(|n| plain(n) == letters).collect();
    let found = match written.is_empty() {
        false => written,
        true => {
            let said = Sound::of(said);
            let latin = names.iter().filter(|n| n.is_ascii());
            latin.filter(|n| by_ear(&Sound::of(n), &said)).collect()
        }
    };
    match found[..] {
        [name] => Some(name),
        _ => None,
    }
}

/// Только буквы и цифры: регистр, «ё», пробелы и знаки имени не меняют —
/// `Иван.Петров` произносят как «Иван Петров».
fn plain(text: &str) -> String {
    let letters = text.to_lowercase().replace('ё', "е");
    letters.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Звучание слов, русских и английских, грубо и в одной записи. Гласные
/// английского письма с русскими не сходятся (`writer` — «райтер»), согласные —
/// почти всегда, поэтому главное — они.
#[derive(Debug)]
struct Sound {
    /// Все звуки, без гласных в конце.
    all: String,
    consonants: String,
}

impl Sound {
    fn of(text: &str) -> Self {
        let text = text.to_lowercase();
        let words = text.split(|c: char| !c.is_alphanumeric());
        let mut all: String = words.map(word_sound).collect();
        let consonants = all.chars().filter(|c| !is_vowel(*c)).collect();
        all.truncate(all.trim_end_matches(is_vowel).len());
        Self { all, consonants }
    }

    fn is_alike(&self, said: &Self) -> bool {
        !self.consonants.is_empty() && self.consonants == said.consonants
    }

    /// Имя ищут в любой фразе с запятой, поэтому короткому мало согласных: `nat` —
    /// не «нет».
    fn is_same_name(&self, said: &Self) -> bool {
        self.is_alike(said) && (self.consonants.chars().count() > 2 || self.all == said.all)
    }
}

fn is_vowel(c: char) -> bool {
    "aeiou".contains(c)
}

fn word_sound(word: &str) -> String {
    // Сочетания читаются не по буквам; у слова они заменяются до разбора.
    const PAIRS: &[(&str, &str)] = &[
        ("sh", "ш"),
        ("ch", "ч"),
        ("ph", "f"),
        ("th", "t"),
        ("ck", "k"),
        ("gn", "n"),
        ("дж", "г"),
    ];
    let mut word = match word.strip_prefix("wr") {
        Some(rest) => format!("r{rest}"),
        None => word.to_string(),
    };
    for (letters, sound) in PAIRS {
        word = word.replace(letters, sound);
    }
    let letters: Vec<char> = word.chars().collect();
    let mut out = String::new();
    for (i, &letter) in letters.iter().enumerate() {
        let next = letters.get(i + 1);
        let sound = match letter {
            'c' if next.is_some_and(|n| "eiy".contains(*n)) => "s",
            // `reviewer`, `new`: после гласной `w` не слышно.
            'w' if out.ends_with(is_vowel) => "",
            'а' | 'я' => "a",
            'б' => "b",
            'в' | 'w' => "v",
            'г' | 'ж' | 'j' => "g",
            'д' => "d",
            'е' | 'ё' | 'э' => "e",
            'з' | 'с' | 'z' => "s",
            'и' | 'ы' | 'y' => "i",
            'к' | 'c' | 'q' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'т' => "t",
            'у' | 'ю' => "u",
            'ф' => "f",
            'х' => "h",
            'ц' => "ts",
            'щ' => "ш",
            'x' => "ks",
            'й' | 'ь' | 'ъ' => "",
            _ => {
                if !out.ends_with(letter) {
                    out.push(letter);
                }
                continue;
            }
        };
        if sound.is_empty() || !out.ends_with(sound) {
            out.push_str(sound);
        }
    }
    // На конце слова звонкие оглушаются: «бэкенд» слышно как «бэкент».
    let last = match out.pop() {
        Some('b') => 'p',
        Some('d') => 't',
        Some('g') => 'k',
        Some('v') => 'f',
        Some(other) => other,
        None => return out,
    };
    out.push(last);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(people: &[&str], shortcuts: &[&str]) -> Known {
        let owned = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
        Known {
            people: owned(people),
            shortcuts: owned(shortcuts),
        }
    }

    /// Команды тестового набора и люди с русскими именами.
    fn seeded() -> Known {
        let people = [
            "alice",
            "bob",
            "backend",
            "frontend",
            "reviewer",
            "ops",
            "duty",
            "backend-lite",
            "ops-lite",
            "writer",
            "director",
            "editor",
            "studio-ops",
            "Маша",
            "Алёна",
            "Иван.Петров",
        ];
        known(&people, &["review", "deploy-check", "bug"])
    }

    #[track_caller]
    fn assert_typed(cases: &[(&str, &str)]) {
        for (said, typed) in cases {
            assert_eq!(as_typed(said, &seeded(), true), *typed, "{said}");
        }
    }

    #[track_caller]
    fn assert_stays(said: &[&str]) {
        for said in said {
            assert_eq!(as_typed(said, &seeded(), true), *said);
        }
    }

    #[test]
    fn name_with_comma_at_sentence_start_becomes_mention() {
        assert_typed(&[
            ("Маша, посмотри", "@Маша, посмотри"),
            (
                "Вход сломан. Маша, посмотри!",
                "Вход сломан. @Маша, посмотри!",
            ),
            (
                "Frontend, добавь фильтр. Ops, перезапусти станцию.",
                "@frontend, добавь фильтр. @ops, перезапусти станцию.",
            ),
        ]);
    }

    /// Так Whisper кластера записал синтезированную речь с подсказкой `hint`.
    #[test]
    fn real_transcripts_are_typed() {
        assert_typed(&[
            (
                "Reviewer, выполни команду review. Studioops, поставь программу. backend-lite, добавь кнопку.",
                "@reviewer, выполни /review. @studio-ops, поставь программу. @backend-lite, добавь кнопку.",
            ),
            (
                "Бэкент опять упал, посмотрите логи. Нет, так не надо. Директор, собери новый план.",
                "Бэкент опять упал, посмотрите логи. Нет, так не надо. @director, собери новый план.",
            ),
        ]);
    }

    #[test]
    fn name_without_comma_stays_a_word() {
        assert_stays(&[
            "backend опять упал, посмотрите логи",
            "Кажется, backend не отвечает",
            "Попроси Машу посмотреть, что там",
            "Маша",
        ]);
    }

    #[test]
    fn latin_name_is_found_by_ear() {
        assert_typed(&[
            ("Бэкенд, почини вход", "@backend, почини вход"),
            ("Бэк-энд, почини вход", "@backend, почини вход"),
            ("Фронтэнд, добавь фильтр", "@frontend, добавь фильтр"),
            ("Ревьюер, посмотри", "@reviewer, посмотри"),
            ("Опс, перезапусти", "@ops, перезапусти"),
            ("Дьюти, что нового?", "@duty, что нового?"),
            ("Райтер, напиши сценарий", "@writer, напиши сценарий"),
            ("Директор, собери план", "@director, собери план"),
            ("Эдитор, собери ролик", "@editor, собери ролик"),
            ("Алиса, глянь", "@alice, глянь"),
        ]);
        // Слова, с которых и так начинают фразу, именами не становятся.
        assert_stays(&[
            "Нет, так не надо",
            "Да, давай",
            "Дата, кстати, не та",
            "Смотри, что вышло",
            "Кстати, вход сломан",
            "Короче, не работает",
        ]);
        let short = known(&["nat", "ann"], &[]);
        for said in ["Нет, так не надо", "Она, кажется, ушла"] {
            assert_eq!(as_typed(said, &short, true), said);
        }
    }

    #[test]
    fn name_of_several_parts_is_found_as_a_whole() {
        assert_typed(&[
            ("Бэкенд лайт, добавь кнопку", "@backend-lite, добавь кнопку"),
            ("Студио опс, поставь ffmpeg", "@studio-ops, поставь ffmpeg"),
            ("Иван Петров, посмотри", "@Иван.Петров, посмотри"),
            ("Иван.Петров, посмотри", "@Иван.Петров, посмотри"),
        ]);
    }

    #[test]
    fn e_instead_of_yo_does_not_hide_name() {
        assert_typed(&[("Алена, привет", "@Алёна, привет")]);
    }

    #[test]
    fn similar_russian_name_is_not_substituted() {
        assert_stays(&["Саша, посмотри", "Миша, посмотри", "Даша, посмотри"]);
    }

    #[test]
    fn name_that_fits_two_stays_text() {
        let twins = known(&["Маша", "маша", "back-end", "bekend"], &["bug", "bag"]);
        for said in ["Маша, посмотри", "Бэкенд, посмотри", "Выполни команду баг"]
        {
            assert_eq!(as_typed(said, &twins, true), said);
        }
    }

    #[test]
    fn spoken_command_becomes_shortcut() {
        let known = known(&["backend"], &["ревью", "review"]);
        let typed = as_typed("Бэкенд, выполни команду ревью.", &known, true);
        assert_eq!(typed, "@backend, выполни /ревью.");
    }

    #[test]
    fn without_russian_shortcut_latin_one_is_found_by_ear() {
        assert_typed(&[
            ("Выполни команду ревью", "Выполни /review"),
            ("выполни команду, bug.", "выполни /bug."),
            ("выполни команду баг", "выполни /bug"),
            (
                "выполни команду деплой чек для задач",
                "выполни /deploy-check для задач",
            ),
        ]);
    }

    #[test]
    fn unknown_command_stays_text() {
        assert_stays(&[
            "Выполни команду cargo test",
            "Выполни команду",
            "Команда ревью",
        ]);
    }

    #[test]
    fn spoken_end_becomes_end_command_only_in_empty_field() {
        for said in ["Выполни команду конец", "Выполни команду, «Конец»."]
        {
            assert_eq!(as_typed(said, &seeded(), true), "#конец");
            assert_eq!(as_typed(said, &seeded(), false), said);
        }
        // Не вся запись — не команда: она работает только в начале сообщения.
        assert_stays(&["Спасибо. Выполни команду конец"]);
    }
}
