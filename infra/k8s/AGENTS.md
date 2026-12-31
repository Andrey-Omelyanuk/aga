# infra/k8s — Манифесты стенда и станции

## Overview
Стенд целиком: ядро, агент-рантайм (`aga agent`), суперадмин кластера, веб-клиент, Centrifugo, S3,
станции и опционально Keycloak — в одном namespace `aga-<STAND>`. Как поднимать
кластер и стенды — уровнем выше (`infra/AGENTS.md`).

## Boundaries
- **Делает:** манифесты стенда (`core/`) и развёртывание (`deploy.sh`), образ
  станции (`workstation-image/`), модели кластера (`llm/`).
- **Не делает:** не собирает образы (`infra/build.sh`), не содержит логики ядра
  (`main/src/`; как выглядит новая станция — `cluster.rs`).

## Architecture
```
infra/k8s/
├── deploy.sh                 # конфиги, секреты и манифесты стенда → kubectl apply
├── workstation-image/        # станция: DinD, git, CLI `aga`, `aga-restart`
├── llm/ollama.yaml           # маленькая LLM: одна на кластер, namespace ollama
├── llm/whisper.yaml          # распознавание речи: одно на кластер, namespace whisper
├── llm/voices.yaml, voices/  # голоса для озвучки: под рядом с whisper, служба и её образ
└── core/
    ├── 10-rbac.yaml          # SA aga-core и aga-agent: только exec в поды стенда
    ├── 12-rbac-superadmin.yaml   # SA суперадмина: aga-superadmin и aga-cluster
    ├── 13-rbac-superadmin-cluster.yaml  # то же на весь кластер, по AGA_SUPERADMIN_CLUSTER=1
    ├── 15-kubeconfig.yaml    # kubeconfig подов: tokenFile своего SA
    ├── 20-pvc.yaml           # БД ядра и git проектов (общий том с рантаймом)
    ├── 30-deployment-core.yaml, 35-deployment-agent.yaml, 36-deployment-front.yaml
    ├── 37-deployment-superadmin.yaml    # рантайм суперадмина и его оболочка
    ├── 45-stations.yaml      # станции: StatefulSet ws → поды ws-1…ws-3
    ├── 46-service-stations.yaml  # сетевые имена станций для ядра (headless)
    ├── 50-, 60- keycloak     # только при SSO=1; realm — keycloak-realm.json
    ├── 52-, 54- centrifugo
    ├── 56-s3.yaml            # S3 файлов ядра (RustFS) — только для ядра
    ├── 58-service-ollama.yaml    # имя `ollama` стенда → модель кластера
    ├── 59-service-whisper.yaml   # имена `whisper` и `voices` стенда → речь кластера
    ├── 70-ingress.yaml       # адреса стенда
    ├── 72-ingress-apps.yaml  # зона публикаций *.app.<домен> → ядро
    └── 80-networkpolicy-workstation.yaml
```

## Patterns
- **Манифесты — шаблоны.** Namespace в них не пишем: его задаёт `kubectl -n`. Где
  имя, адрес или образ нужны в тексте — плейсхолдеры `__NS__`, `__DOMAIN__`,
  `__APPS_HOST__`, `__DEV_URL__`, `__IMAGE_*__` и т.д., их подставляет
  `deploy.sh`.
- **Ничего общего на весь кластер стенд не занимает:** ни NodePort, ни
  ClusterRole — иначе второй стенд не поднимется. Исключение — доступ суперадмина
  ко всему кластеру, по явной настройке и с именем стенда в имени роли.
- **Конфиги не лежат в git:** roles.yaml собирает `infra/stand-roles.sh`, секреты —
  из `.env`. Они попадают в Secret'ы `aga-stand` и `aga-roles`; значения kubectl
  получает файлами, не аргументами.
- **Аннотация `aga/config-hash`** — хеш конфигов: сменились — под пересоздаётся
  (конфиги читаются при старте).

## Non-Obvious Rules
- **Станции** — StatefulSet `ws` с нумерацией с 1: имя пода совпадает с id станции
  в БД (`ws-<id>`), это проверяет тест в `cluster.rs`. Станцию сверх них создаёт
  суперадмин: свой StatefulSet `ws-<id>` с меткой `aga/station`, копия `ws`, под —
  `ws-<id>-0` (имя пода — в БД, `station_pods`). На томе станции — `/work`, `/etc/aga` (окружение проекта) и
  `/var/lib/docker`: они переживают пересоздание пода. Пакеты, поставленные
  агентом-админом, живут, пока не сменился образ станции. Каталоги нового тома
  открыты всем — права на `/etc/aga` и `/work` ставит entrypoint: окружение
  станции исполняется и от root, обычный агент менять его не должен.
- **Готовность станции** — файл `/run/aga-restart.done`: его создаёт entrypoint,
  когда поднялся Docker станции, и убирает на время перезапуска `aga-restart`.
- **MTU Docker станции** — как у сети пода (Calico уменьшает её): с 1500 по
  умолчанию большие пакеты из контейнеров станции терялись бы.
- **RBAC:** у `aga-core` и `aga-agent` — `pods` get/list и `pods/exec` create в
  своём namespace. Подов и секретов они не создают, соседних стендов не видят.
- **У суперадмина две учётки.** `aga-cluster` — оболочка, где идут команды модели:
  всё, кроме удаления томов, StatefulSet, секретов и namespace. `aga-superadmin` —
  его рантайм: создаёт станции и удаляет то, на что согласился человек. Команды
  модели под ней не идут, а в поде оболочки нет ни БД, ни конфигов ядра. В git ядра
  она ходит с доступом, который рантайм даёт команде на её время. Новый вид
  ресурса, где лежат данные, в список `delete` оболочки не добавляй.
- **`exec` в под оболочки открыт и `aga-agent`:** RBAC не различает поды по имени
  заранее. Обычных агентов до неё не пускает рантайм — их команды идут только в
  поды станций их команд.
- **kubectl в подах** берёт kubeconfig из ConfigMap `aga-kubeconfig`: CA и
  `tokenFile` своего SA (kubectl перечитывает токен — ротация работает). Токен
  читает uid 1000: у всех контейнеров пода один `runAsUser`.
- **SQLite на RWO-томе общая у ядра и рантайма:** оба Deployment — `Recreate`,
  рантайм привязан к узлу ядра (`podAffinity`). То же у рантайма суперадмина.
- **Пробы:** ядро — `GET /healthz`; рантайм HTTP не раздаёт — liveness по mtime
  `AGA_HEARTBEAT_FILE` (не старше 60 с).
- **S3 может подняться позже ядра:** ядро пробует создать бакет, пока не выйдет;
  до этого файлы отвечают ошибкой, остальное работает.
- **NetworkPolicy `aga-workstation`:** вход — только от ядра, на любой порт (им
  открываются опубликованные приложения); выход — DNS, ядро своего
  стенда (8080: git и файлы проектов, `AGA_STATION_CORE_URL`) и интернет без
  приватных сетей. Keycloak, Centrifugo, S3, API кластера, соседние стенды и LAN
  станции недоступны. `kubectl exec` идёт через kubelet, политика его не режет.
- **Ingress:** тело запроса — до 200 МБ, как предел файла в ядре (у nginx по
  умолчанию 1 МБ).
- **Keycloak:** `KC_HOSTNAME` — публичный адрес стенда, иначе он отклоняет refresh
  из ядра («Invalid token issuer»). Realm импортируется при старте,
  плейсхолдеры `${AGA_KC_*}` берутся из env: незаданный остался бы строкой.
  `redirectUris` — только `<api>/auth/callback`.
- **Centrifugo:** каналы `common`, `common-private` (чаты проекта кластера), `chat:<id>`,
  `user:<id>`; `CENTRIFUGO_UNI_SSE_*` —
  транспорт рантайма. Ключи — из `aga-stand`, те же значения в roles.yaml.

## Verification
- `make verify` — адреса, изоляция станций, права в кластере.
- `make test-station` — живые проверки ядра на поде станции.

## Dependencies
- `infra/lib.sh` — параметры стенда; `main/src/cluster.rs` — имена подов.
