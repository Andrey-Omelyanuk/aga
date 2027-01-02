# infra/k8s — Стенд и образ станции

## Overview
Стенд целиком: ядро, агент-рантайм (`aga agent`), веб-клиент, Centrifugo, S3,
станции и опционально Keycloak — в одном namespace `aga-<STAND>`. Как поднимать
кластер и стенды — уровнем выше (`infra/AGENTS.md`).

## Boundaries
- **Делает:** развёртывание стенда (`deploy.sh`) из чарта `infra/chart` и стендовых
  добавок (`stand/`), образ
  станции (`workstation-image/`), модели кластера (`llm/`).
- **Не делает:** не собирает образы (`infra/build.sh`), не содержит логики ядра
  (`main/src/`).

## Architecture
```
infra/k8s/
├── deploy.sh                 # values и секреты стенда, чарт и добавки → kubectl apply
├── workstation-image/        # станция: DinD, git, CLI `aga`, `aga-restart`
├── llm/ollama.yaml           # маленькая LLM: одна на кластер, namespace ollama
├── llm/whisper.yaml          # распознавание речи: одно на кластер, namespace whisper
├── llm/voices.yaml, voices/  # голоса для озвучки: под рядом с whisper, служба и её образ
└── stand/                    # только у стенда
    ├── 50-, 60-, 70- keycloak    # при SSO=1; realm — keycloak-realm.json
    ├── 58-service-ollama.yaml    # имя `ollama` стенда → модель кластера
    └── 59-service-whisper.yaml   # имена `whisper` и `voices` стенда → речь кластера

infra/chart/templates/
├── _helpers.tpl          # адреса, образы, конфиг ядра, env ядра и рантайма
├── 10-rbac.yaml          # SA aga-core и aga-agent: найти под и exec в него
├── 15-kubeconfig.yaml    # kubeconfig подов: tokenFile своего SA
├── 17-config.yaml, 18-secrets.yaml   # конфиг без секретов; случайные секреты установки
├── 20-pvc.yaml           # БД ядра и git проектов (общий том с рантаймом)
├── 30-deployment-core.yaml, 35-deployment-agent.yaml, 36-deployment-front.yaml
├── 45-stations.yaml      # станции: StatefulSet ws → поды ws-1, ws-2…
├── 46-service-stations.yaml  # сетевые имена станций для ядра (headless)
├── 52-, 54- centrifugo
├── 56-s3.yaml            # S3 файлов ядра (RustFS) — только для ядра
├── 70-ingress.yaml       # адреса aga
├── 72-ingress-apps.yaml  # зона публикаций → ядро
├── 80-networkpolicy-workstation.yaml
└── 90-test.yaml          # `helm test`: станции изолированы
```

## Patterns
- **Адреса собирает чарт** (`_helpers.tpl`) из `domain`, `hosts`, `scheme` и `port`; стенд
  лишь задаёт их. Namespace в манифестах не пишем: его задаёт `-n`.
- **Ничего общего на весь кластер стенд не занимает:** ни NodePort, ни
  ClusterRole — иначе второй стенд не поднимется.
- **Секреты — отдельно от конфига:** roles.yaml чарт кладёт в ConfigMap без них, а ядро и
  рантайм берут их из env (`AGA_CENTRIFUGO_*`, `AGA_SSO_CLIENT_SECRET`). У стенда они из
  `.env` — Secret `aga-stand`, у установки — случайные, Secret `aga-secrets`.
- **Аннотация `aga/config-hash`** — хеш конфига: сменился — под пересоздаётся (читается он
  при старте). Своего Secret чарт не видит, его хеш стенд передаёт `secrets.checksum`.

## Non-Obvious Rules
- **Станции** — StatefulSet `ws` с нумерацией с 1: имя пода совпадает с id станции
  в БД (`ws-<id>`). Станцию сверх них поднимает `make station-add`: свой StatefulSet
  `ws-<id>` с меткой `aga/station`, копия `ws`, под — `ws-<id>-0` (имя пода — в БД,
  `station_pods`). Записи о станциях заводит ядро, когда под готов
  (`main/src/station_list.rs`). На томе станции — `/work`, `/etc/aga` (окружение проекта) и
  `/var/lib/docker`: они переживают пересоздание пода. Пакеты, поставленные
  ботом-админом, живут, пока не сменился образ станции. Каталоги нового тома
  открыты всем — права на `/etc/aga` и `/work` ставит entrypoint: окружение
  станции исполняется и от root, обычный агент менять его не должен.
- **Готовность станции** — файл `/run/aga-restart.done`: его создаёт entrypoint,
  когда поднялся Docker станции, и убирает на время перезапуска `aga-restart`.
- **MTU Docker станции** — как у сети пода (Calico уменьшает её): с 1500 по
  умолчанию большие пакеты из контейнеров станции терялись бы.
- **RBAC:** у `aga-core` и `aga-agent` — `pods` get/list и `pods/exec` create в
  своём namespace. Подов и секретов они не создают, соседних стендов не видят. Других
  прав у подов стенда нет, и это держат тесты (`main/src/cluster/stand_tests.rs`).
- **kubectl в подах** берёт kubeconfig из ConfigMap `aga-kubeconfig`: CA и
  `tokenFile` своего SA (kubectl перечитывает токен — ротация работает). Токен
  читает uid 1000: у всех контейнеров пода один `runAsUser`.
- **SQLite на RWO-томе общая у ядра и рантайма:** оба Deployment — `Recreate`,
  рантайм привязан к узлу ядра (`podAffinity`).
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
- **Centrifugo:** каналы `common`, `common-private` (чаты проекта настроек), `chat:<id>`,
  `user:<id>`; `CENTRIFUGO_UNI_SSE_*` —
  транспорт рантайма. Ключи — те же, что у ядра.

## Verification
- `make verify` — адреса, изоляция станций, права в кластере.
- `make test-station` — живые проверки ядра на поде станции.

## Dependencies
- `infra/lib.sh` — параметры стенда; `main/src/cluster.rs` — имена подов.
