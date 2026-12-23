//! Список инструментов агента: разбор скрипта sh на команды и их проверка.
//!
//! # Команды агента — `sh -c` как есть, без запрета спецсимволов
//!
//! Пайпы, перенаправления, цепочки и heredoc разрешены (образ воркстейшна —
//! alpine, bash нет, поэтому POSIX sh). Список инструментов агента
//! (`agents.tools`) проверяется по первому слову каждой простой команды скрипта
//! (`command_allowed`: разбор кавычек, `|`/`&&`/`;`/`(`, подстановок `$(` и
//! обратных кавычек — и внутри двойных кавычек, пропуск
//! присваиваний, целей перенаправлений, тел heredoc и комментариев); встроенные
//! команды sh (`cd`, `echo`, `test`...) разрешены всегда. Это защита от ошибок
//! модели, а не граница безопасности: аргументы (`find -exec`, `xargs`, `sh
//! -c`) не разбираются, граница — изолированная станция (см. «Станции»).

/// Слова оболочки, которым не нужен список инструментов агента: встроенные
/// команды и ключевые слова sh.
const SHELL_BUILTINS: &[&str] = &[
    "cd", "pwd", "echo", "printf", "true", "false", "test", "[", "exit", "export", "read",
];
/// Ключевые слова, после которых снова идёт команда (`if make; then ...`).
const SHELL_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "while", "until", "do", "done", "{", "}", "!",
];

/// Предел вложенности подоболочек и подстановок: глубже — отказ, а не
/// переполнение стека процесса.
const MAX_DEPTH: usize = 50;

/// Первое слово каждой простой команды скрипта sh: пайпы, `&&`/`||`/`;`/`&`,
/// подоболочки и подстановки `$(...)`/обратные кавычки, в том числе внутри
/// двойных кавычек. Пропускаются присваивания `X=y`, цели перенаправлений,
/// тела heredoc и комментарии. Это защита от ошибок модели, а не граница
/// безопасности: граница — изолированный воркстейшн и проверка территории по
/// факту.
fn command_words(script: &str) -> Vec<String> {
    let chars: Vec<char> = script.chars().collect();
    let mut scan = Scan {
        chars: &chars,
        i: 0,
        depth: 0,
        heredocs: Vec::new(),
        words: Vec::new(),
    };
    scan.commands(None);
    scan.words
}

/// Проход по скрипту: позиция, ждущие тела heredoc и найденные команды.
struct Scan<'a> {
    chars: &'a [char],
    i: usize,
    depth: usize,
    heredocs: Vec<String>,
    words: Vec<String>,
}

/// Текущая простая команда: недочитанное слово и чем станет следующее.
struct Command {
    word: Option<String>,
    /// Следующее слово — команда (а не аргумент).
    at_start: bool,
    /// Следующее слово — цель перенаправления.
    redirect: bool,
}

impl Command {
    fn new() -> Self {
        Self {
            word: None,
            at_start: true,
            redirect: false,
        }
    }

    fn push(&mut self, c: char) {
        self.word.get_or_insert_with(String::new).push(c);
    }

    /// Номер дескриптора перед перенаправлением (`2>`) — не слово.
    fn drop_descriptor(&mut self) {
        if let Some(word) = &self.word {
            if word.chars().all(|c| c.is_ascii_digit()) {
                self.word = None;
            }
        }
    }
}

impl Scan<'_> {
    fn peek(&self, offset: usize) -> Option<char> {
        self.chars.get(self.i + offset).copied()
    }

    /// Команды до закрывающего символа `end` (`)` или обратная кавычка; он
    /// пропускается) либо до конца скрипта.
    fn commands(&mut self, end: Option<char>) {
        if self.depth == MAX_DEPTH {
            self.words.push("(...)".to_string());
            self.i = self.chars.len();
            return;
        }
        self.depth += 1;
        let mut cmd = Command::new();
        while let Some(c) = self.peek(0) {
            if Some(c) == end {
                self.i += 1;
                break;
            }
            match c {
                '\'' => {
                    cmd.word.get_or_insert_with(String::new);
                    self.i += 1;
                    while let Some(c) = self.peek(0).filter(|c| *c != '\'') {
                        cmd.push(c);
                        self.i += 1;
                    }
                    self.i += 1;
                }
                '"' => self.double_quoted(&mut cmd),
                '\\' => {
                    // `\<перевод строки>` — продолжение строки.
                    if let Some(next) = self.peek(1).filter(|c| *c != '\n') {
                        cmd.push(next);
                    }
                    self.i += 2;
                }
                '#' if cmd.word.is_none() => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                ' ' | '\t' => {
                    self.end_word(&mut cmd);
                    self.i += 1;
                }
                '\n' => {
                    self.end_command(&mut cmd);
                    self.i += 1;
                    self.skip_heredocs();
                }
                '`' => {
                    self.end_word(&mut cmd);
                    self.i += 1;
                    self.commands(Some('`'));
                }
                '$' if self.peek(1) == Some('(') => {
                    // Имя команды из подстановки не проверить — отказ: такого
                    // слова нет ни в одном списке.
                    cmd.word.get_or_insert_with(|| "$(...)".to_string());
                    self.end_word(&mut cmd);
                    self.i += 2;
                    self.commands(Some(')'));
                }
                '(' => {
                    self.end_command(&mut cmd);
                    self.i += 1;
                    self.commands(Some(')'));
                }
                '|' | '&' | ';' | ')' => {
                    self.end_command(&mut cmd);
                    self.i += 1;
                }
                '<' if self.peek(1) == Some('<') => self.heredoc(&mut cmd),
                '>' | '<' => {
                    cmd.drop_descriptor();
                    self.end_word(&mut cmd);
                    self.i += 1;
                    // `2>&1`, `>&2`: цель — номер дескриптора сразу за `&`.
                    while matches!(self.peek(0), Some('>' | '&' | '|')) {
                        self.i += 1;
                    }
                    cmd.redirect = true;
                }
                _ => {
                    cmd.push(c);
                    self.i += 1;
                }
            }
        }
        self.end_word(&mut cmd);
        self.depth -= 1;
    }

    /// Строка в двойных кавычках — часть слова; команды подстановок в ней
    /// проверяются, а `$((...))` — арифметика, не команда.
    fn double_quoted(&mut self, cmd: &mut Command) {
        cmd.word.get_or_insert_with(String::new);
        self.i += 1;
        while let Some(c) = self.peek(0) {
            let start = self.i;
            match c {
                '"' => {
                    self.i += 1;
                    return;
                }
                '\\' if self.peek(1).is_some() => {
                    self.i += 1;
                    cmd.push(self.chars[self.i]);
                    self.i += 1;
                    continue;
                }
                '$' if self.peek(1) == Some('(') && self.peek(2) == Some('(') => self.i += 3,
                '$' if self.peek(1) == Some('(') => {
                    self.i += 2;
                    self.commands(Some(')'));
                }
                '`' => {
                    self.i += 1;
                    self.commands(Some('`'));
                }
                _ => self.i += 1,
            }
            // Подстановка остаётся в слове текстом: `"$(x)/bin"` — одно слово.
            let end = self.i.min(self.chars.len());
            self.chars[start..end].iter().for_each(|c| cmd.push(*c));
        }
    }

    /// `<<EOF`, `<<-EOF`, `<< 'EOF'`: запомнить разделитель, тело — со
    /// следующей строки.
    fn heredoc(&mut self, cmd: &mut Command) {
        cmd.drop_descriptor();
        self.end_word(cmd);
        self.i += 2;
        if self.peek(0) == Some('-') {
            self.i += 1;
        }
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.i += 1;
        }
        let mut delim = String::new();
        while let Some(c) = self
            .peek(0)
            .filter(|c| !matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&' | ')'))
        {
            if !matches!(c, '\'' | '"' | '\\') {
                delim.push(c);
            }
            self.i += 1;
        }
        self.heredocs.push(delim);
    }

    /// Тела heredoc — данные, не команды: пропускаем до разделителя.
    fn skip_heredocs(&mut self) {
        for delim in std::mem::take(&mut self.heredocs) {
            while self.i < self.chars.len() {
                let rest = &self.chars[self.i..];
                let len = rest.iter().position(|c| *c == '\n').unwrap_or(rest.len());
                let line: String = rest[..len].iter().collect();
                self.i = (self.i + len + 1).min(self.chars.len());
                if line.trim_start_matches('\t') == delim {
                    break;
                }
            }
        }
    }

    fn end_word(&mut self, cmd: &mut Command) {
        let Some(word) = cmd.word.take() else {
            return;
        };
        if std::mem::take(&mut cmd.redirect) || !cmd.at_start {
            return;
        }
        let is_assignment = word.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
        if !is_assignment && !SHELL_KEYWORDS.contains(&word.as_str()) {
            cmd.at_start = false;
            self.words.push(word);
        }
    }

    fn end_command(&mut self, cmd: &mut Command) {
        self.end_word(cmd);
        *cmd = Command::new();
    }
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
