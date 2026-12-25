Бэкенд — `backend/`: Rust, Axum, SQLite. Ручки и ошибки описаны в README проекта.
- Ошибки — через `Result` и `ApiError`; `unwrap` и `expect` — только в тестах.
- Входные данные проверяй в ручке: неверные — 400 с понятным текстом.
- Схему БД меняет только новая миграция; применённые не правь.
- На каждую ручку и каждое исправление — тест, который без правки падает.
- Поменялся API — обнови таблицу в README.
До пуша: `export CARGO_HOME=/work/project/.cache/cargo; cd /work/project/backend && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`. Нет `cargo` на станции — попроси агента-админа поставить Rust.
