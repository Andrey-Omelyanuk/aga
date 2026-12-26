//! Имена пользователей и сокращений: регистр в них не важен.
//!
//! Сравнивает Rust, а не SQL: `NOCASE` и `lower()` в SQLite знают только
//! латиницу, и «Маша» с «маша» остались бы разными. Одинаковых имён с разным
//! регистром больше не завести, но в старой БД они бывают — тогда годится только
//! написанное точно.

/// Одно ли это имя.
pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Кого из `items` зовут `wanted`: написанного точно, а нет его — единственного,
/// чьё имя отличается регистром.
pub fn pick<T>(items: Vec<T>, wanted: &str, name: impl Fn(&T) -> &str) -> Option<T> {
    let mut alike: Vec<T> = items
        .into_iter()
        .filter(|item| same(name(item), wanted))
        .collect();
    match alike.iter().position(|item| name(item) == wanted) {
        Some(exact) => Some(alike.swap_remove(exact)),
        None if alike.len() == 1 => alike.pop(),
        None => None,
    }
}
