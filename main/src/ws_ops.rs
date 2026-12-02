//! Проекты: проверка git-URL при регистрации.

/// Проверка git-URL проекта при регистрации: `https://`, `http://`,
/// `ssh://`, `git://`, `file://`, scp-форма `user@host:path` или абсолютный
/// путь (локальный репозиторий в dev). Без пробелов и управляющих символов и не
/// с `-` (иначе git прочтёт значение как опцию). Проект на станцию ставит
/// агент сам; проверка отсекает мусор на входе.
pub fn validate_git_url(url: &str) -> Result<(), String> {
    if url.is_empty() || url.len() > 2048 {
        return Err("git_url пустой или длиннее 2048 символов".into());
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("git_url содержит пробелы или управляющие символы".into());
    }
    if url.starts_with('-') {
        return Err("git_url не может начинаться с `-`".into());
    }
    const SCHEMES: &[&str] = &["https://", "http://", "ssh://", "git://", "file://"];
    let scheme_ok = SCHEMES
        .iter()
        .any(|s| url.len() > s.len() && url[..s.len()].eq_ignore_ascii_case(s));
    let scp_ok = regex::Regex::new(r"^[A-Za-z0-9._-]+@[A-Za-z0-9.-]+:[^/\\].*$")
        .map(|re| re.is_match(url))
        .unwrap_or(false);
    if scheme_ok || scp_ok || url.starts_with('/') {
        Ok(())
    } else {
        Err("git_url: ожидается https://, ssh://, git://, file://, user@host:path или абсолютный путь".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_url_validation_accepts_repos_and_rejects_garbage() {
        for ok in [
            "https://github.com/a/b.git",
            "git@github.com:Andrey-Omelyanuk/mobx-model-ui.git",
            "ssh://git@host:22/a/b.git",
            "file:///srv/repo",
            "/srv/repo",
        ] {
            assert!(validate_git_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "--upload-pack=touch /tmp/x",
            "https://x/a b",
            "x'; touch /tmp/pwned; echo '",
            "relative/path",
            "https://",
            "https://x/\nid",
        ] {
            assert!(validate_git_url(bad).is_err(), "{bad}");
        }
    }
}
