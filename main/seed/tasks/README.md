# Список задач

Небольшое веб-приложение: бэкенд на Rust (Axum, SQLite), фронтенд на React
(Vite, TypeScript).

```text
backend/    API и данные: src/lib.rs — ручки, migrations/ — схема БД
frontend/   страница: src/App.tsx, запросы к API — src/api.ts
```

## Запуск

```bash
docker compose up -d --build     # http://localhost:8080
curl localhost:8080/health       # ok
docker compose down              # остановить; -v — вместе с данными
```

Порт меняет переменная `PORT`.

## Проверка

Нужны Rust 1.83+ (с clippy и rustfmt), компилятор C и Node 22+.

```bash
cd backend && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd frontend && npm ci && npm run typecheck && npm test && npm run build
```

## API

| Метод | Адрес | Что делает |
|---|---|---|
| GET | `/health` | `ok`, если сервер и БД отвечают |
| GET | `/api/tasks` | все задачи, старые первыми |
| POST | `/api/tasks` | `{"title"}` → 201 и задача; пустое название — 400 |
| PATCH | `/api/tasks/:id` | `{"title"?, "done"?}` → задача; нет такой — 404 |
| DELETE | `/api/tasks/:id` | 204; нет такой — 404 |

Задача: `{"id": 1, "title": "Купить молоко", "done": false}`. Ошибка:
`{"error": "текст"}`.

Новая миграция — файл `backend/migrations/NNN_имя.sql` и строка в списке
`MIGRATIONS` (`backend/src/lib.rs`). Применённые миграции не меняем.
