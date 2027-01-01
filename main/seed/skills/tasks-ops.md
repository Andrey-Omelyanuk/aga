Проект `tasks` — приложение в `/work/project`: бэкенд на Rust, фронтенд на React, запуск — `docker compose`.
- Поставить проект: клонировать git проекта в `/work/project`; если там уже есть работа — сначала спроси.
- Инструменты для агентов: `apk add --no-cache cargo rust-clippy rustfmt gcc musl-dev nodejs npm`. Docker обычным агентам недоступен, тесты они гоняют этими программами.
- Запустить: `docker compose up -d --build`; проверить: `curl -f localhost:8080/health` и `curl -f localhost:8080/`. Не отвечает — смотри `docker compose logs`.
- Публикуй только по просьбе: порт 8080, у второй версии — свой (`PORT=8081`).
- Доступ выдавай к той папке, которую просят, не шире. `docker compose down -v` стирает данные приложения — только по прямой просьбе.
