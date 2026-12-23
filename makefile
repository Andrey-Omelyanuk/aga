PROJECT_NAME=aga

# Load environment from .env (created by `make init`)
ifneq (,$(wildcard .env))
	include .env
	export
endif

# Dev-инстанс = Linux-пользователь: несколько инстансов на одной машине делят
# loopback (порты) и Docker-демон (имена контейнеров и named volume), поэтому
# имена и порты выводим из $USER и не пересекаемся между пользователями.
# Переопределяется в .env (INSTANCE / PORT_BASE / NAME_PREFIX / WS_PREFIX).
INSTANCE ?= $(USER)
# Блок из 4 портов на пользователя: proxy, core, front, keycloak (контейнеры
# слушают 80/8080 внутри, наружу публикуется порт инстанса).
PORT_BASE ?= $(shell echo $$(( 20000 + (($$(id -u)) % 1000) * 10 )))
# Прокси и домен можно задать в .env: AGA_PROXY_PORT=80 и AGA_DEV_DOMAIN=localhost
# открывают стенд по http://dev.localhost (один такой стенд на машину).
AGA_PROXY_PORT ?= $(shell expr $(PORT_BASE) + 0)
AGA_DEV_DOMAIN ?= $(INSTANCE).localhost
AGA_CORE_PORT  := $(shell expr $(PORT_BASE) + 1)
AGA_FRONT_PORT := $(shell expr $(PORT_BASE) + 2)
KEYCLOAK_PORT  := $(shell expr $(PORT_BASE) + 3)
# Префикс имён контейнеров инстанса (и ws-контейнеров, которые ищет ядро).
NAME_PREFIX ?= aga-$(INSTANCE)
WS_PREFIX   ?= $(NAME_PREFIX)-
# PORT намеренно не переопределяем: его читают k8s deploy.sh и локальный 'make run'.
export INSTANCE PORT_BASE AGA_PROXY_PORT AGA_DEV_DOMAIN AGA_CORE_PORT AGA_FRONT_PORT KEYCLOAK_PORT NAME_PREFIX WS_PREFIX

CARGO ?= cargo
KUBECTL ?= kubectl

# Стенд живёт в namespace aga. Образы k8s-стенда — с тегом по git sha
# (infra/image-tag.sh: `<sha>` или `<sha>-dirty-<хеш правок>`); deploy.sh
# подставляет его в манифесты (AGA_IMAGE_TAG), поды обновляются при смене тега.
NS ?= aga
ifeq ($(origin IMAGE_TAG),undefined)
IMAGE_TAG := $(shell bash infra/image-tag.sh)
endif
export AGA_IMAGE_TAG := $(IMAGE_TAG)
CORE_IMAGE ?= aga-core:$(IMAGE_TAG)
FRONT_IMAGE ?= aga-front:$(IMAGE_TAG)
WS_IMAGE ?= aga-workstation:$(IMAGE_TAG)
WAIT_TIMEOUT ?= 300
# Доп. аргументы minikube start, например --cni=calico (NetworkPolicy).
MINIKUBE_START_ARGS ?=

# Порт в публичных адресах *.localhost инстанса: пусто при AGA_PROXY_PORT=80
# (браузер пишет адрес без «:80»), иначе `:<порт>`. Keycloak сравнивает
# redirect_uri строкой и `:80` не нормализует.
export AGA_DEV_URL_PORT := $(if $(filter 80,$(AGA_PROXY_PORT)),,:$(AGA_PROXY_PORT))

K8S_CORE = infra/k8s/core
K8S_FRONT = infra/k8s/front

# Cargo-команды выполняются в main/ (CWD ядра): пути конфига (.env) относительно него.
CARGO_IN_MAIN = cd main && $(CARGO)

.PHONY: help init build release test lint fmt fmt-fix run run-agent run-front \
        front-test front-lint front-typecheck storybook storybook-build \
        k8s-up k8s-down k8s-build k8s-load k8s-deploy k8s-wait \
        k8s-logs k8s-web k8s-dev k8s-dev-stop k8s-reset k8s-verify \
 dev-up dev-down dev-logs dev-ps dev-reset dev-verify dev-e2e \
        dev-roles dev-proxy dev-seed k8s-seed

help:
	@echo "init        - Copy example files to working config (.env, roles.yaml), add missing stand secrets to .env"
	@echo "build       - Build debug binary (cargo build)"
	@echo "release     - Build release binary (cargo build --release)"
	@echo "test        - Run unit tests (cargo test)"
	@echo "lint        - Run clippy (cargo clippy --all-targets)"
	@echo "fmt         - Check formatting (cargo fmt --check)"
	@echo "fmt-fix     - Apply formatting"
	@echo "run         - Run core locally (cargo run in main/)"
	@echo "run-agent   - Run the agent runtime locally (aga agent, needs Centrifugo)"
	@echo "run-front   - Serve front locally (vite dev, port 8081)"
	@echo "front-test  - Run frontend unit tests (vitest)"
	@echo "front-lint  - Lint frontend (ESLint)"
	@echo "front-typecheck - Typecheck frontend (tsc --noEmit)"
	@echo "storybook   - Run Storybook dev server"
	@echo "dev-roles   - Generate infra/dev-roles.yaml (local auth; SSO=1 enables dev Keycloak)"
	@echo "dev-proxy   - Generate infra/dev-proxy/nginx.conf for the instance"
	@echo "dev-up      - Start dev stand (docker compose: core + Keycloak + ws-1 + ws-2)"
	@echo "dev-down    - Stop dev stand (docker compose down)"
	@echo "dev-logs    - Follow dev stand logs"
	@echo "dev-ps      - Show dev stand containers"
	@echo "dev-reset   - Recreate dev stand from scratch (fresh DB)"
	@echo "dev-verify  - Check dev stand is up (e2e/dev-verify.sh)"
	@echo "dev-e2e     - E2E via web client (Playwright) on dev stand (e2e/run.sh)"
	@echo "dev-seed    - Restore test dataset into dev stand DB (aga seed in core)"
	@echo "k8s-seed    - Restore test dataset into cluster DB (aga seed via kubectl exec)"
	@echo "k8s-up      - Start local cluster (minikube; MINIKUBE_START_ARGS=--cni=calico for NetworkPolicy)"
	@echo "k8s-down    - Delete local cluster (minikube delete)"
	@echo "k8s-build   - Build core, front and workstation images (tag: git sha)"
	@echo "k8s-load    - Load images into minikube"
	@echo "k8s-deploy  - Bring up the stand in the cluster (core + agent + front + Keycloak) and wait for rollout"
	@echo "k8s-wait    - Wait until core, agent and front rollouts are done"
	@echo "k8s-logs    - Follow core logs"
	@echo "k8s-web     - Open the web client in the browser"
	@echo "k8s-dev     - Access the stand via dev.localhost/api.localhost/auth.localhost (nginx proxy)"
	@echo "k8s-dev-stop - Stop the local nginx proxy (*.localhost access)"
	@echo "k8s-reset   - Recreate the stand from scratch"
	@echo "k8s-verify  - E2E checks in the cluster (e2e/k8s.sh)"

# .env и roles.yaml создаются из примеров один раз; секреты стенда (Centrifugo,
# клиент и админ Keycloak) дописываются в .env случайными, если их нет —
# существующие строки не трогаются (infra/env-secrets.sh).
init:
	@if [ ! -f "./.env"                  ]; then cp ./infra/.env.example ./.env && chmod 600 ./.env; fi
	@if [ ! -f "./main/config/roles.yaml" ]; then mkdir -p ./main/config && cp ./main/config.example.yml ./main/config/roles.yaml; fi
	@bash infra/env-secrets.sh .env
	@echo "Env ready. Check .env and main/config/roles.yaml."

build:
	$(CARGO_IN_MAIN) build

release:
	$(CARGO_IN_MAIN) build --release

test:
	$(CARGO_IN_MAIN) test

front-test:
	cd front && npm test

front-lint:
	cd front && npm run lint

front-typecheck:
	cd front && npm run typecheck

storybook:
	cd front && npm run storybook

storybook-build:
	cd front && npm run build-storybook

lint:
	$(CARGO_IN_MAIN) clippy --all-targets -- -D warnings

fmt:
	$(CARGO_IN_MAIN) fmt --all -- --check

fmt-fix:
	$(CARGO_IN_MAIN) fmt --all

run: init
	$(CARGO_IN_MAIN) run

# Агент-рантайм отдельным процессом (`aga agent`): локально, рядом с `make run`.
# Тот же бинарь и та же БД; требует поднятого Centrifugo (dev-стенд) — без него
# рантайм не стартует (единственный источник событий агентов).
run-agent: init
	$(CARGO_IN_MAIN) run -- agent

# Локальный дев-сервер фронта без стенда (API_BASE — адрес ядра).
run-front:
	cd front && npm run dev

# Dev-стенд (docker compose): ядро + маленькая LLM (ollama) + Keycloak + фронт +
# 2 воркстейшна, без кластера. Поднимает весь стенд; подключение к ollama в БД
# создаёт сид (make dev-seed) или админ вручную на странице «LLM» — LLM из env
# не читается. --build
# пересоздаёт контейнеры при смене образов (в т.ч. ws-1/ws-2). Проекты — пустые
# репо в named volumes (entrypoint инициализирует их сам).
# Стенд — по-прежнему k8s (make k8s-*); compose только для разработки.
DEV_COMPOSE = infra/dev-compose.yml
# SSO (Keycloak) в dev-стенде опционален: `make dev-up SSO=1` поднимает Keycloak
# (профиль compose `sso`) и включает sso в конфиге ядра. По умолчанию — локальный
# вход по логину/паролю (своя страница входа).
SSO ?= 0
DEV_COMPOSE_PROFILES = $(if $(filter 1,$(SSO)),--profile sso,)
# Проект compose привязан к инстансу (-p aga-<user>): у каждого пользователя
# свои контейнеры, сеть и named volume (в т.ч. отдельная БД).
DEV_COMPOSE_CMD = docker compose --env-file .env $(DEV_COMPOSE_PROFILES) -p aga-$(INSTANCE) -f $(DEV_COMPOSE)

# Конфиг dev-стенда: из main/config/roles.yaml (локальный вход) генерируется
# infra/dev-roles.yaml (infra/stand-roles.sh, как в k8s core/deploy.sh):
# centrifuge-блок — стендовый, секреты — из .env (make init), authorize — через
# auth.<домен>:<порт> при SSO=1. Файл с секретами — 0600.
dev-roles:
	@umask 077 && AGA_STAND_SSO=$(SSO) bash infra/stand-roles.sh main/config/roles.yaml http://auth.$(AGA_DEV_DOMAIN)$(AGA_DEV_URL_PORT) > infra/dev-roles.yaml.tmp \
		&& cat infra/dev-roles.yaml.tmp > infra/dev-roles.yaml && chmod 600 infra/dev-roles.yaml; \
		rc=$$?; rm -f infra/dev-roles.yaml.tmp; exit $$rc
	@echo "dev-roles.yaml written ($(if $(filter 1,$(SSO)),SSO enabled -> dev Keycloak,local auth enabled), instance $(INSTANCE))"

# nginx-прокси инстанса: server_name из шаблона (dev.<AGA_DEV_DOMAIN> и т.д.).
# Генерируется из шаблона, т.к. зависит от инстанса; монтируется в сервис proxy.
dev-proxy:
	@sed "s/__DOMAIN__/$(AGA_DEV_DOMAIN)/g" infra/dev-proxy/nginx.conf.template > infra/dev-proxy/nginx.conf
	@echo "dev-proxy nginx.conf written (http://dev.$(AGA_DEV_DOMAIN)$(AGA_DEV_URL_PORT))"

dev-up: dev-roles dev-proxy
	$(DEV_COMPOSE_CMD) up -d --build
	# Прокси монтирует nginx.conf bind'ом — compose не пересоздаёт его при смене
	# файла; reload подхватывает новую конфигурацию (в т.ч. auth.<instance>).
	@$(DEV_COMPOSE_CMD) exec -T proxy nginx -s reload >/dev/null 2>&1 || true

dev-down:
	$(DEV_COMPOSE_CMD) down

dev-logs:
	$(DEV_COMPOSE_CMD) logs -f

dev-ps:
	$(DEV_COMPOSE_CMD) ps

dev-reset:
	$(DEV_COMPOSE_CMD) down -v
	rm -f main/data/trace.db main/data/trace.db-wal main/data/trace.db-shm
	$(MAKE) dev-up SSO=$(SSO)

dev-verify: dev-roles dev-proxy
	AGA_STAND_SSO=$(SSO) bash e2e/dev-verify.sh

# Восстановить тестовый набор в БД dev-стенда (контейнер aga-core).
# Пересобирает образ ядра — seed-подкоманда живёт в бинаре /app/aga.
dev-seed: dev-roles dev-proxy
	$(DEV_COMPOSE_CMD) up -d --build
	$(DEV_COMPOSE_CMD) exec -T core /app/aga seed --yes

# E2E через веб-клиент (Playwright) на dev-стенде: e2e/run.sh, описание —
# e2e/README.md. Ядро и агент-рантайм — один образ: пересоздаём оба, иначе
# рантайм останется на старом бинаре. Фронт — vite с HMR, пересборка не нужна.
dev-e2e: dev-roles dev-proxy
	$(DEV_COMPOSE_CMD) up -d --build --force-recreate core agent ws-1 ws-2
	AGA_STAND_SSO=$(SSO) bash e2e/run.sh

# Восстановить тестовый набор в БД кластера (PVC). Образ ядра должен быть
# передеплоен с поддержкой seed (make k8s-build && make k8s-load && make k8s-deploy).
# `--yes` — сид стирает всю БД, без флага ядро отказывается.
k8s-seed:
	$(KUBECTL) exec deploy/aga-core -n $(NS) -- /app/aga seed --yes

# CNI по умолчанию (minikube start без --cni) NetworkPolicy не применяет —
# изоляция сети воркстейшнов работает с --cni=calico (MINIKUBE_START_ARGS).
k8s-up:
	minikube start $(MINIKUBE_START_ARGS)

k8s-down:
	minikube delete

k8s-build:
	docker build -t $(CORE_IMAGE) -f main/Dockerfile main
	docker build -t $(FRONT_IMAGE) -f front/Dockerfile front
	docker build -t $(WS_IMAGE) -f infra/k8s/workstation-image/Dockerfile infra/k8s/workstation-image

k8s-load:
	minikube image load $(CORE_IMAGE) $(FRONT_IMAGE) $(WS_IMAGE)

k8s-deploy:
	bash $(K8S_CORE)/deploy.sh
	bash $(K8S_FRONT)/deploy.sh
	$(MAKE) k8s-wait

# Тег образа сменился (новый git sha) — поды пересоздаются сами; ждём rollout.
k8s-wait:
	$(KUBECTL) rollout status deploy/aga-core -n $(NS) --timeout=$(WAIT_TIMEOUT)s
	$(KUBECTL) rollout status deploy/aga-agent -n $(NS) --timeout=$(WAIT_TIMEOUT)s
	$(KUBECTL) rollout status deploy/aga-front -n $(NS) --timeout=$(WAIT_TIMEOUT)s

k8s-logs:
	$(KUBECTL) logs deploy/aga-core -n $(NS) -f

k8s-web:
	minikube service aga-front -n $(NS)

# Доступ по хостам *.localhost (браузер резолвит их в 127.0.0.1/::1 без
# /etc/hosts): dev.localhost — SPA (front), api.localhost — API (core),
# auth.localhost — Keycloak. minikube tunnel не слушает loopback:80, поэтому стенд
# выставляется локальным nginx-прокси (Docker, --network host): 80 ->
# ingress-nginx nodePort, Host сохраняется, маршрутизацию делает ingress.
# Остановка — k8s-dev-stop.
k8s-dev:
	minikube addons enable ingress
	@kubectl get svc -n ingress-nginx ingress-nginx-controller -o jsonpath='{.spec.type}' 2>/dev/null | grep -q LoadBalancer \
		|| kubectl patch svc ingress-nginx-controller -n ingress-nginx -p '{"spec":{"type":"LoadBalancer"}}'
	bash $(K8S_CORE)/deploy.sh
	bash $(K8S_FRONT)/deploy.sh
	bash infra/k8s/local-proxy.sh start

k8s-dev-stop:
	bash infra/k8s/local-proxy.sh stop

k8s-reset:
	$(KUBECTL) delete ns $(NS) --ignore-not-found
	bash $(K8S_CORE)/deploy.sh
	bash $(K8S_FRONT)/deploy.sh

k8s-verify:
	bash e2e/k8s.sh