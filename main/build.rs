//! Новый файл миграции пересобирает ядро: сами файлы встраивает `sqlx::migrate!`
//! (`src/db.rs`), а за появлением новых cargo без этого не следит.

fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
