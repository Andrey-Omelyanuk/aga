//! Список инструментов агента: разбор скрипта sh на команды и их проверка.

/// Слова оболочки, которым не нужен список инструментов агента: встроенные
/// команды и ключевые слова sh.
const SHELL_BUILTINS: &[&str] = &[
    "cd", "pwd", "echo", "printf", "true", "false", "test", "[", "exit", "export", "read",
];
/// Ключевые слова, после которых снова идёт команда (`if make; then ...`).
const SHELL_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "while", "until", "do", "done", "{", "}", "!",
];

/// Первое слово каждой простой команды скрипта sh на верхнем уровне:
/// пайпы, `&&`/`||`/`;`/`&`, подоболочки и `$(...)`/обратные кавычки
/// вне двойных кавычек. Пропускаются присваивания `X=y`, цели
/// перенаправлений, тела heredoc и комментарии. Это защита от ошибок модели,
/// а не граница безопасности: граница — изолированный воркстейшн и проверка
/// территории по факту.
fn command_words(script: &str) -> Vec<String> {
    #[derive(Debug)]
    enum Tok {
        Word(String),
        /// Разделитель команд (`|`, `&&`, `;`, перевод строки, `(`...).
        Sep,
        /// Перенаправление: следующее слово — цель, не команда.
        Redir,
        /// Начало подстановки `$(` / обратной кавычки и её конец.
        Open,
        Close,
    }
    let chars: Vec<char> = script.chars().collect();
    let n = chars.len();
    let mut toks: Vec<Tok> = Vec::new();
    let mut cur = String::new();
    let mut has_word = false;
    let mut heredocs: Vec<String> = Vec::new();
    let mut in_backtick = false;
    let mut subst_depth: Vec<bool> = Vec::new(); // true — `$(`, false — `(`
    let flush = |toks: &mut Vec<Tok>, cur: &mut String, has_word: &mut bool| {
        if *has_word {
            toks.push(Tok::Word(std::mem::take(cur)));
            *has_word = false;
        }
    };
    let mut i = 0;
    while i < n {
        let c = chars[i];
        match c {
            '\'' => {
                has_word = true;
                i += 1;
                while i < n && chars[i] != '\'' {
                    cur.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                has_word = true;
                i += 1;
                while i < n && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < n {
                        i += 1;
                    }
                    cur.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            '\\' => {
                // `\<перевод строки>` — продолжение строки.
                if i + 1 < n && chars[i + 1] != '\n' {
                    cur.push(chars[i + 1]);
                    has_word = true;
                }
                i += 2;
            }
            '#' if !has_word => {
                while i < n && chars[i] != '\n' {
                    i += 1;
                }
            }
            ' ' | '\t' => {
                flush(&mut toks, &mut cur, &mut has_word);
                i += 1;
            }
            '\n' => {
                flush(&mut toks, &mut cur, &mut has_word);
                toks.push(Tok::Sep);
                i += 1;
                // Тела heredoc — данные, не команды: пропускаем до разделителя.
                for delim in std::mem::take(&mut heredocs) {
                    while i < n {
                        let end = (i..n).find(|&j| chars[j] == '\n').unwrap_or(n);
                        let line: String = chars[i..end].iter().collect();
                        i = (end + 1).min(n);
                        if line.trim_start_matches('\t') == delim {
                            break;
                        }
                    }
                }
            }
            '`' => {
                flush(&mut toks, &mut cur, &mut has_word);
                toks.push(if in_backtick { Tok::Close } else { Tok::Open });
                in_backtick = !in_backtick;
                i += 1;
            }
            '(' => {
                let subst = cur.ends_with('$');
                if subst {
                    cur.pop();
                }
                flush(&mut toks, &mut cur, &mut has_word);
                subst_depth.push(subst);
                toks.push(if subst { Tok::Open } else { Tok::Sep });
                i += 1;
            }
            ')' => {
                flush(&mut toks, &mut cur, &mut has_word);
                toks.push(if subst_depth.pop().unwrap_or(false) {
                    Tok::Close
                } else {
                    Tok::Sep
                });
                i += 1;
            }
            '|' | '&' | ';' => {
                flush(&mut toks, &mut cur, &mut has_word);
                toks.push(Tok::Sep);
                i += 1;
                while i < n && matches!(chars[i], '|' | '&' | ';') {
                    i += 1;
                }
            }
            '<' if i + 1 < n && chars[i + 1] == '<' => {
                // heredoc: `<<EOF`, `<<-EOF`, `<< 'EOF'`.
                if !cur.is_empty() && cur.chars().all(|d| d.is_ascii_digit()) {
                    cur.clear();
                    has_word = false;
                }
                flush(&mut toks, &mut cur, &mut has_word);
                i += 2;
                if i < n && chars[i] == '-' {
                    i += 1;
                }
                while i < n && matches!(chars[i], ' ' | '\t') {
                    i += 1;
                }
                let mut delim = String::new();
                while i < n && !matches!(chars[i], ' ' | '\t' | '\n' | ';' | '|' | '&' | ')') {
                    if !matches!(chars[i], '\'' | '"' | '\\') {
                        delim.push(chars[i]);
                    }
                    i += 1;
                }
                toks.push(Tok::Redir);
                toks.push(Tok::Word(delim.clone()));
                heredocs.push(delim);
            }
            '>' | '<' => {
                // Номер дескриптора (`2>`) — часть перенаправления.
                if !cur.is_empty() && cur.chars().all(|d| d.is_ascii_digit()) {
                    cur.clear();
                    has_word = false;
                }
                flush(&mut toks, &mut cur, &mut has_word);
                i += 1;
                while i < n && matches!(chars[i], '>' | '&' | '|') {
                    i += 1;
                }
                // `2>&1`, `>&2`: цель — номер дескриптора сразу за `&`.
                toks.push(Tok::Redir);
            }
            _ => {
                cur.push(c);
                has_word = true;
                i += 1;
            }
        }
    }
    flush(&mut toks, &mut cur, &mut has_word);

    let mut words = Vec::new();
    let mut at_start = true;
    let mut skip_next = false;
    let mut saved: Vec<bool> = Vec::new();
    for tok in toks {
        match tok {
            Tok::Sep => at_start = true,
            Tok::Redir => skip_next = true,
            Tok::Open => {
                saved.push(at_start);
                at_start = true;
            }
            Tok::Close => at_start = saved.pop().unwrap_or(false),
            Tok::Word(w) => {
                if skip_next {
                    skip_next = false;
                    continue;
                }
                if !at_start {
                    continue;
                }
                let is_assignment = w.split_once('=').is_some_and(|(name, _)| {
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                });
                if is_assignment {
                    continue;
                }
                if SHELL_KEYWORDS.contains(&w.as_str()) {
                    continue;
                }
                at_start = false;
                words.push(w);
            }
        }
    }
    words
}

/// Разрешена ли команда списком инструментов агента: каждая простая команда
/// скрипта — встроенная команда sh или инструмент из списка (с подкомандами
/// вида `docker-compose` для `docker`). Err — первое неразрешённое слово.
pub(super) fn command_allowed(tools: &[String], script: &str) -> Result<(), String> {
    for word in command_words(script) {
        let ok = SHELL_BUILTINS.contains(&word.as_str())
            || tools
                .iter()
                .any(|t| word == *t || word.starts_with(&format!("{t}-")));
        if !ok {
            return Err(word);
        }
    }
    Ok(())
}
