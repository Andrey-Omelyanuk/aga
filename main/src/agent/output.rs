//! Вывод команд: сборка stdout/stderr, обрезка для модели, закрытие секретов.

/// Сколько символов вывода команды/инструмента уходит модели: начало и конец,
/// середина опускается (полный вывод — в трассе). Без предела один `cat`
/// большого файла переполнял бы контекст и счёт за LLM.
pub(super) const MODEL_OUTPUT_MAX_CHARS: usize = 16_000;
const MODEL_OUTPUT_HEAD: usize = 10_000;
const MODEL_OUTPUT_TAIL: usize = 6_000;

/// Закрыть значения секретов в тексте `***`. Слишком короткие (меньше 4
/// символов) не закрываются — иначе пропадали бы обычные слова и числа.
pub fn mask_secrets(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    let mut sorted: Vec<&String> = secrets.iter().filter(|s| s.chars().count() >= 4).collect();
    // Длинные — раньше: секрет внутри другого секрета не оставит хвост.
    sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for secret in sorted {
        out = out.replace(secret.as_str(), "***");
    }
    out
}

/// Длинный текст: первые `head` и последние `tail` символов с пометкой `note`
/// между ними; короче `max` — как есть.
pub fn truncate_middle(text: &str, max: usize, head: usize, tail: usize, note: &str) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let first: String = text.chars().take(head).collect();
    let last: String = text.chars().skip(count - tail).collect();
    format!("{first}\n{note}\n{last}")
}

/// Вывод для модели: длинный обрезается посередине.
pub(super) fn for_model(output: &str) -> String {
    truncate_middle(
        output,
        MODEL_OUTPUT_MAX_CHARS,
        MODEL_OUTPUT_HEAD,
        MODEL_OUTPUT_TAIL,
        "…(середина вывода опущена; полный вывод — в трассе задачи; сужай вывод: head/tail/grep)…",
    )
}

/// Вывод команды агента для модели: stdout, затем stderr; ненулевой код выхода
/// дописывается строкой — модель видит провал и может исправиться.
pub(super) fn format_output(output: &std::process::Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&stderr);
    }
    if !output.status.success() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let code = output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string());
        text.push_str(&format!("[exit code {code}]"));
    }
    text
}
