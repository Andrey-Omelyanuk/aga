//! Общие помощники тестов.

use std::path::PathBuf;

thread_local! {
    static DIR: tempfile::TempDir = tempfile::Builder::new()
        .prefix("aga-test-")
        .tempdir()
        .unwrap();
}

/// Временный каталог текущего теста — вместо `std::env::temp_dir()`. Тест
/// выполняется в своём потоке, и каталог удаляется вместе с ним, даже если
/// тест упал: убирать за собой файлы не нужно.
pub fn temp_dir() -> PathBuf {
    DIR.with(|dir| dir.path().to_path_buf())
}

#[test]
fn temp_dir_is_removed_with_its_thread_even_after_panic() {
    let (tx, rx) = std::sync::mpsc::channel();
    let test = std::thread::spawn(move || {
        let dir = temp_dir();
        std::fs::write(dir.join("file"), "x").unwrap();
        tx.send(dir).unwrap();
        // Без вывода паники в лог тестов.
        std::panic::resume_unwind(Box::new("тест упал"));
    });
    assert!(test.join().is_err());
    assert!(!rx.recv().unwrap().exists());
}
