# Infra

Образы ядра и фронта, dev-стенд (docker compose) и k8s-стенд (minikube): ядро,
веб-клиент и воркстейшны в одном кластере; Keycloak (SSO) опционален.
Docker Compose в проекте
есть только для локальной разработки (`dev-compose.yml`), стенд — в k8s.

## Boundaries
- **Делает:** docker-образ ядра (`main/Dockerfile`, включая kubectl и docker CLI),
  docker-образ веб-клиента (`front/Dockerfile`, nginx), параметризация через `.env`,
  dev-стенд без кластера (`dev-compose.yml`: ядро + агент-рантайм (`aga agent`) +
  веб-клиент + ws-1/ws-2; Keycloak — профиль `sso`, `make dev-up SSO=1`),
  манифесты стенда
  (`k8s/core/`, `k8s/front/`), воркстейшны как поды Kubernetes (`k8s/`).
- **Не делает:** не содержит логики приложения (это `main/src/` и `front/`),
  не управляет командами и агентами (это `main/src/` и API).

## Architecture
- `main/Dockerfile` — мультистейдж-сборка бинарника ядра; в финальном образе
  `kubectl` (стенд — кластер), docker CLI (dev — контейнеры воркстейшнов) и бинарь.
  Статику ядро не раздаёт.
- `front/Dockerfile` — nginx, раздаёт `front/dist` (отдельный сервис).
- `.env.example` — шаблон, копируется в корневой `.env` через `make init`.
- `env-secrets.sh` — секреты стенда в `.env` (`make init`): недостающие
  `AGA_CENTRIFUGO_API_KEY`, `AGA_CENTRIFUGO_SECRET`, `AGA_KC_CLIENT_SECRET`,
  `AGA_KC_ADMIN_PASSWORD`, `AGA_S3_ACCESS_KEY`, `AGA_S3_SECRET_KEY` дописывает случайными (`openssl rand -hex 32`),
  заданные не трогает. В репо секретов нет.
- `stand-roles.sh` — roles.yaml ядра для стенда (dev и k8s): блоки из
  `main/config/roles.yaml` до `sso:` без centrifuge, плюс стендовые centrifuge
  и sso с секретами из env.
- `image-tag.sh` — тег образов k8s-стенда: `<git sha>` или
  `<sha>-dirty-<хеш правок>`.
- `dev-compose.yml` — dev-стенд: проект compose `aga-<user>` (инстанс =
  Linux-пользователь: свои порты из `PORT_BASE`, префикс контейнеров
  `${NAME_PREFIX}` и ws-контейнеров `${WS_PREFIX}` — env `AGA_WS_PREFIX`),
  ядро (docker.sock, `AGA_WS_BACKEND=docker`),
  агент-рантайм (`agent`: тот же образ `aga-core:dev`, команда `aga agent`,
  общий с ядром том БД `aga-data` и docker.sock — подписан на Centrifugo,
  агентов ядро не запускает),
  веб-клиент (`front`, vite dev-server с HMR, образ `node:22`, bind-mount
  `../front`, host-порт `${AGA_FRONT_PORT:-8081}:80`; прод-сборка nginx из
  `dist/` — отдельно, `make build` + k8s/front),
  Keycloak (опциональный SSO dev-стенда — профиль `sso`, тот же realm `aga`,
  host-порт `${KEYCLOAK_PORT:-8082}:8080`, админ `admin` / `AGA_KC_ADMIN_PASSWORD`),
  nginx-прокси `*.localhost` (`proxy`, `dev-proxy/nginx.conf`, host-порт
  `${AGA_PROXY_PORT:-80}`) + 2 воркстейшна (`ws-1`, `ws-2`, privileged, пустые
  git-репо в отдельных named volumes `ws-1-data`/`ws-2-data` — на хосте файлов
  воркстейшнов нет) + маленькая LLM (`ollama`, модель `granite4:tiny-h` — MoE
  7B, ~1B активных; считает на встроенной видеокарте через Vulkan
  (`/dev/dri` пробрасывается, `OLLAMA_VULKAN=1`, `OLLAMA_IGPU_ENABLE=1`),
  CPU разгружен; без `/dev/dri` на хосте контейнер не стартует; тянется при
  старте (~4,2 ГБ); контекст `OLLAMA_CONTEXT_LENGTH=16384`, одна модель и
  один запрос за раз, лимиты контейнера 8 ГБ памяти без свопа (память iGPU
  — общая RAM, тоже в лимите) и 2 CPU — чтобы не вешать хост; подключение к ней в БД создаёт сид (`make dev-seed`,
  адрес `ollama:11434/v1`) или админ вручную на странице «LLM») + Centrifugo (события чата: общий канал
  `common` для аутентифицированных (на него же подписан агент-рантайм) +
  каналы `chat:<id>`/`user:<id>`; включён
  unidirectional-SSE (`CENTRIFUGO_UNI_SSE=true`) — транспорт подписки
  агент-рантайма; ключи — `AGA_CENTRIFUGO_*` из `.env`, те же попадают в
  центрифуго-блок dev-roles.yaml). Прокси маршрутизирует как ingress
  `dev.<user>.localhost` → front, `api.<user>.localhost` → core,
  `auth.<user>.localhost` → Keycloak (при `SSO=1`),
  `pub-sub.<user>.localhost` → centrifugo (порт инстанса `AGA_PROXY_PORT`).
  Все host-порты опубликованы только на `127.0.0.1` — стенд не виден из LAN.
  Конфиг ядра — `infra/dev-roles.yaml` (0600, генерируется `make dev-roles`
  через `stand-roles.sh` из `main/config/roles.yaml`: centrifuge-блок —
  стендовый, локальный вход включён; sso-блок — только при `SSO=1`, секреты
  из `.env`, Keycloak этого compose).
  SSH-ключа aga нет: git проектов хранит ядро (`/var/lib/aga/git` на томе
  `aga-data`), станции ходят туда по HTTP — рантайм знает адрес ядра для
  станций (`AGA_STATION_CORE_URL=http://core:8080`, общая сеть compose).
  Файлы ядра — сервис `s3` (S3-совместимый RustFS: образы MinIO больше не
  раздаются; порт наружу не публикуется, лимит 512 МБ, том `s3-data`):
  ключи `AGA_S3_ACCESS_KEY`/`AGA_S3_SECRET_KEY` генерирует `make init`, они
  есть только у ядра. В образе станции — curl, CLI `aga` (файлы и
  переменные проекта через ядро) и `aga-restart` (перезапуск станции с
  окружением проекта: всё, кроме PID 1, останавливается, Docker станции
  поднимается заново, файлы остаются; entrypoint держит PID 1 `exec sleep
  infinity`).
  Управление — `make dev-*`.
- `k8s/core/` — стенд ядра: манифесты ядра, агент-рантайма, Keycloak,
  Centrifugo, RBAC, PVC, сервисы, ingress, NetworkPolicy воркстейшнов;
  `deploy.sh` собирает конфиги из `.env` и `main/config/roles.yaml`, секреты
  кладёт в k8s Secret'ы (см. `k8s/AGENTS.md`).
- `k8s/front/` — стенд веб-клиента: Deployment + Service nginx; `deploy.sh`.
- `k8s/` — воркстейшны как поды и интеграционная проверка (см. `k8s/AGENTS.md`).

## Non-Obvious Rules
- Рутовый `makefile` — единственный интерфейс: `make run` (локальный dev,
  cargo run в `main/`), `make run-front` (vite dev, `front/`), `make dev-*`
  (dev-стенд в compose), `make k8s-*` (стенд в кластере).
- Dev-стенд — опциональный, только для разработки; стенд поднимается в k8s.
  Compose-команды идут с `--env-file .env` (порты, секреты стенда);
  без секретов (`${VAR:?}`) compose падает с подсказкой `run make init`.
- Секреты стенда живут только в `.env` (генерирует `make init`) и в
  производных: `infra/dev-roles.yaml` (0600, в .gitignore), env контейнеров
  compose, k8s Secret'ы `aga-stand` / `aga-roles`. Литералов в
  репо нет; тестовые учётки realm (`alice`/`bob`) — фикстура e2e, не секрет.
- Realm aga (`k8s/core/keycloak-realm.json`): у клиента `aga` включена
  сервисная учётка с ролью `realm-management/view-users` — ядро по
  `sso.users_url` (`stand-roles.sh`: `/admin/realms/aga/users`) подтягивает
  пользователей realm в aga без их входа (админ добавляет их в команды, а
  имя бота не может совпасть с логином realm). Ботов (`coder`, `reviewer`)
  в realm нет — их заводит админ в самой aga.
- Адреса стенда сравниваются строкой: Keycloak пускает только redirect_uri
  `<api>/auth/callback` и post-logout `<front>`; при порте 80
  браузер пишет адрес без `:80`, поэтому makefile считает
  `AGA_DEV_URL_PORT` (пусто при 80, иначе `:<порт>`) и compose собирает из
  него origin фронта, redirect_uri, KC_HOSTNAME и allowed origins Centrifugo.
- LLM из env не читается вовсе (LLM_API_URL/LLM_API_KEY/LLM_MODEL и
  AGA_K8S_LLM_API_URL не используются): подключения к LLM живут в БД и
  выбираются на странице «LLM». Dev-стенд поднимает свою маленькую LLM
  (`ollama`); подключение к ней создаёт в БД сид (`make dev-seed`) или
  вручную. Дефолтным сид делает `opencode-go` — ключ вводит админ на странице
  «LLM», повторный сид его сохраняет (`make dev-reset` стирает том с БД, а с
  ним и ключ). В k8s-стенде подключение к внешней LLM создаётся в БД вручную
  или сидом.
- По умолчанию стенд использует локальный вход (своя страница входа, учётки в
  БД aga; `stand-roles.sh` пишет `auth.local: true`). SSO/Keycloak опционален:
  в dev — `make dev-up SSO=1` (профиль compose `sso`), в k8s — `AGA_K8S_SSO=1`
  у `deploy.sh` (тогда применяется Deployment Keycloak и sso-блок
  стендовый). Ядро при включённом SSO ждёт JWKS с ретраями и не стартует без
  него (fail-closed).
- Изоляция воркстейшна — см. раздел ниже; не считать станцию песочницей
  уровня ВМ.
- Веб-клиент разнесён с API по сервисам: `dev.localhost` → фронт,
  `api.localhost` → ядро, `pub-sub.localhost` → Centrifugo, `auth.localhost` →
  Keycloak (при включённом SSO) (см. `k8s/core/70-ingress.yaml`). В
  dev-compose те же маршруты с хостом инстанса (`dev.<user>.localhost` и т.д.) —
  `dev-proxy/nginx.conf`, генерируется из `nginx.conf.template` (`make dev-proxy`).

## Изоляция воркстейшна (как есть)
- Под/контейнер станции — `privileged` (ради DinD). Privileged-контейнер —
  не граница безопасности: из него достижимы устройства и ядро узла.
- `kubectl exec` идёт от root пода (в dev — `docker exec -u 0`) только для
  агента-админа; его команды идут от root без песочницы. Обычный агент
  работает от пользователя `aga` в песочнице chroot (`unshare` + bind
  выданных папок) — без root/sudo. Служебные команды ядра (просмотр файлов
  и изменений) в k8s — от root пода (в dev — от uid 1000).
- Docker-демон станции (DinD) общий; доступ к нему равносилен root в
  станции — он есть только у агента-админа.
- Граница станция ↔ кластер: у пода нет токена SA
  (`automountServiceAccountToken: false`) и есть NetworkPolicy
  `aga-workstation` (вход запрещён, выход — DNS и интернет без приватных
  сетей) — только если CNI её применяет (minikube по умолчанию — нет, см.
  `k8s/AGENTS.md`). В dev-compose станции в общей сети compose: сетевой
  границы с ядром, Keycloak и Centrifugo нет.
- Открытый вопрос: замена privileged DinD на rootless Docker или sysbox.

## Verification
- `make init` — создаёт `.env` и `main/config/roles.yaml` из примеров и
  дописывает недостающие секреты стенда (повторный запуск ничего не меняет).
- Проверка стенда и e2e — `make dev-verify`, `make dev-e2e`, `make k8s-verify`;
  скрипты и описание — `e2e/` (`e2e/README.md`).
- `make dev-verify` проверяет и границы: порты только на loopback, Keycloak
  принимает redirect_uri ядра и отвергает чужой.
- Вход в Keycloak — тестовые учётки `alice`/`alice-pass` (participant) и
  `bob`/`bob-pass` (admin); боты сида `coder`/`reviewer` в realm не заведены;
  фиксированные `sso_subject` заданы в `k8s/core/keycloak-realm.json` и
  совпадают с пользователями сида (`aga seed`).
- `make k8s-deploy` (сам ждёт rollout core/agent/front) — стенд поднят, API
  отвечает.
- Критерий: ядро отвечает на HTTP, фронт раздаёт SPA, воркстейшн поднимается
  подом в том же кластере (`make`-targets).