# Единственный интерфейс команд. Стенд — namespace в локальном кластере
# minikube; стендов может быть сколько угодно: STAND=<имя> у любой команды
# стенда (`make up STAND=login-fix`). Без него — STAND из .env или имя
# пользователя. Параметры и .env читает infra/lib.sh.

CARGO ?= cargo
# Cargo-команды выполняются в main/ (CWD ядра): пути конфига (.env) относительно него.
CARGO_IN_MAIN = cd main && $(CARGO)
STAND_SH = bash infra/stand.sh
WITH_LIB = set -e; source infra/lib.sh

SHELL := /bin/bash

.DEFAULT_GOAL := help
.PHONY: help init build release test test-station test-montage test-voices lint fmt fmt-fix run run-agent run-front \
        front-test front-lint front-typecheck storybook storybook-build \
        cluster-up cluster-stop cluster-delete \
        up down delete reset seed stands ps logs station-add station-delete \
        front-dev llm-up llm-down \
        speech-up speech-down prune \
        install images chart \
        verify e2e

help: ## Список команд
	@awk -F':.*## ' '/^## /{print "\n" substr($$0, 4)} /^[a-z0-9-]+:.*## /{printf "  %-16s %s\n", $$1, $$2}' makefile

## Кластер (один на машину)
cluster-up: ## Создать или запустить minikube (память — AGA_CLUSTER_MEMORY, порт — AGA_CLUSTER_PORT)
	bash infra/cluster.sh up
cluster-stop: ## Остановить; данные стендов остаются
	bash infra/cluster.sh stop
cluster-delete: ## Удалить кластер со всеми стендами (YES=1)
	bash infra/cluster.sh delete

## Стенд (STAND=<имя>; SSO=1 — с Keycloak)
up: ## Собрать изменившееся, поднять или обновить стенд
	$(STAND_SH) up
down: ## Остановить стенд; данные остаются
	$(STAND_SH) down
delete: ## Удалить стенд с данными (YES=1)
	$(STAND_SH) delete
reset: ## Пересоздать стенд с чистыми данными (YES=1)
	$(STAND_SH) reset
seed: ## Сбросить БД стенда и залить тестовый набор
	$(STAND_SH) seed
stands: ## Стенды кластера и их адреса
	$(STAND_SH) list
ps: ## Поды стенда
	$(STAND_SH) ps
logs: ## Логи ядра и агент-рантайма
	$(STAND_SH) logs
station-add: ## Поднять ещё одну станцию (MEMORY=4Gi — предел памяти)
	$(STAND_SH) station-add
station-delete: ## Удалить её со всеми файлами (WS=ws-4 YES=1)
	$(STAND_SH) station-delete
front-dev: ## vite с горячей перезагрузкой на адресе стенда (Ctrl+C — вернуть)
	$(STAND_SH) front-dev
llm-up: ## Маленькая LLM (ollama), одна на все стенды
	$(STAND_SH) llm-up
llm-down: ## Остановить её; модель остаётся на томе
	$(STAND_SH) llm-down
speech-up: ## Локальная речь (распознавание и озвучка), одна на все стенды
	$(STAND_SH) speech-up
speech-down: ## Остановить её; модели остаются на томе
	$(STAND_SH) speech-down
prune: ## Удалить из кластера образы, которыми никто не пользуется
	$(STAND_SH) prune

## Установка в свой кластер (infra/INSTALL.md)
install: ## Собрать образы здесь и поставить или обновить aga (CONTEXT=… VALUES=… NODES=…|REGISTRY=…)
	bash infra/install.sh
images: ## Только собрать образы и отдать кластеру (NODES=…|REGISTRY=…)
	bash infra/install.sh images
chart: ## Проверить Helm-чарт
	helm lint infra/chart --strict \
	  --set domain=aga.example.com,images.core=core,images.front=front,images.workstation=workstation

## Проверки
verify: ## Стенд жив, станции изолированы (e2e/verify.sh)
	bash e2e/verify.sh
e2e: ## Сценарии в браузере на отдельном стенде <STAND>-e2e (e2e/run.sh)
	bash e2e/run.sh
test: ## Тесты ядра
	CARGO="$(CARGO)" bash main/test.sh
test-station: ## Живые проверки ядра на поде станции и S3 (нужен стенд)
	$(WITH_LIB); need_stand; \
	k port-forward service/s3 19000:9000 >/dev/null & pf=$$!; trap "kill $$pf" EXIT; \
	cd main && AGA_K8S_NAMESPACE="$$NS" AGA_WS_IMAGE="$$(image_ref workstation)" $(CARGO) test -- --ignored live
# Станция — Alpine с ffmpeg из apk; тесты идут на её же базовом образе.
test-montage: ## Тесты монтажа роликов из тестового набора (main/seed/blog, нужен Docker)
	docker run --rm -v "$(CURDIR)/main/seed/blog":/work/project:ro -w /work/project \
	  -e PYTHONDONTWRITEBYTECODE=1 "$$(sed -n 's/^FROM //p' infra/k8s/workstation-image/Dockerfile)" \
	  sh -c 'apk add -q --no-cache ffmpeg python3 font-dejavu && python3 -m unittest'
test-voices: ## Тесты локальных голосов (infra/k8s/llm/voices, нужен Docker)
	docker run --rm -v "$(CURDIR)/infra/k8s/llm/voices":/app:ro -w /app -e PYTHONDONTWRITEBYTECODE=1 \
	  "$$(sed -n 's/^FROM //p' infra/k8s/llm/voices/Dockerfile)" \
	  sh -c 'pip install -q --root-user-action=ignore numpy==2.6.0 num2words==0.5.14 soundfile==0.14.0 && python -m unittest'
lint: ## Clippy
	$(CARGO_IN_MAIN) clippy --all-targets -- -D warnings
fmt: ## Проверить форматирование
	$(CARGO_IN_MAIN) fmt --all -- --check
fmt-fix: ## Отформатировать
	$(CARGO_IN_MAIN) fmt --all
front-test: ## Тесты фронта (vitest)
	cd front && npm test
front-lint: ## ESLint
	cd front && npm run lint
front-typecheck: ## tsc --noEmit
	cd front && npm run typecheck

## Локальная разработка без стенда
# .env и roles.yaml создаются из примеров один раз; недостающие секреты стенда
# дописываются в .env случайными, существующие строки не трогаются.
init: ## Создать .env и main/config/roles.yaml, дописать секреты стенда
	@if [ ! -f .env ]; then cp infra/.env.example .env && chmod 600 .env; fi
	@if [ ! -f main/config/roles.yaml ]; then mkdir -p main/config && cp main/config.example.yml main/config/roles.yaml; fi
	@bash infra/env-secrets.sh .env
	@echo "Env ready. Check .env and main/config/roles.yaml."
build: ## Собрать ядро (debug)
	$(CARGO_IN_MAIN) build
release: ## Собрать ядро (release)
	$(CARGO_IN_MAIN) build --release
# Станции локального ядра — поды стенда STAND, если кластер запущен.
run: init ## Ядро на хосте
	$(WITH_LIB); if cluster_running; then write_kubeconfig; fi; cd main && AGA_K8S_NAMESPACE="$$NS" $(CARGO) run
run-agent: init ## Агент-рантайм на хосте (нужен Centrifugo)
	$(WITH_LIB); if cluster_running; then write_kubeconfig; fi; cd main && AGA_K8S_NAMESPACE="$$NS" $(CARGO) run -- agent
run-front: ## Фронт на хосте (vite, :8081) для make run
	cd front && npm run dev
storybook: ## Storybook
	cd front && npm run storybook
storybook-build: ## Собрать Storybook
	cd front && npm run build-storybook
