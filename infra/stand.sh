#!/usr/bin/env bash
# Стенд aga в локальном кластере (make up, make down, …). Стендов может быть
# сколько угодно: STAND=<имя>, по умолчанию — из .env или имя пользователя.
#
#   up          собрать изменившиеся образы, поднять или обновить стенд, дождаться
#   down        остановить (поды — в ноль), данные остаются; снова — up
#   delete      удалить стенд с БД, файлами и станциями (нужен YES=1)
#   reset       delete + up: чистый стенд (нужен YES=1)
#   seed        сбросить БД стенда и залить тестовый набор
#   list        стенды кластера
#   ps          поды стенда
#   logs        логи ядра и агент-рантайма
#   station-add     поднять ещё одну станцию (MEMORY=4Gi — предел памяти)
#   station-delete  удалить её со всеми файлами: WS=ws-<номер> (нужен YES=1)
#   front-dev   vite с хоста вместо собранного фронта на адресе стенда (Ctrl+C —
#               вернуть обратно)
#   llm-up      маленькая LLM (ollama), одна на все стенды; llm-down — остановить
#   speech-up   речь: распознавание (Whisper) и голоса для озвучки, одна на все
#               стенды; speech-down — остановить
#   prune       удалить из узла образы aga, которыми не пользуется ни один под
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

confirm() { [ "${YES:-}" = 1 ] || die "$1 Подтвердите: YES=1"; }

wait_ready() {
  local r pids=() rc=0
  for r in $(k get deploy,statefulset -o name); do
    k rollout status "$r" --timeout="${WAIT_TIMEOUT:-300}s" >/dev/null & pids+=($!)
  done
  for r in "${pids[@]}"; do wait "$r" || rc=1; done
  [ "$rc" = 0 ] || { k get pods; die "стенд '$STAND' не поднялся"; }
}

# Поместится ли ещё один стенд в лимит inotify (см. lib.sh): 18 контейнеров
# стенда поверх уже запущенных и около 48 у Kubernetes и системы.
check_inotify() {
  [ -z "$(k get pods -o name 2>/dev/null)" ] || return 0
  local running
  running="$(docker exec "$CLUSTER" docker ps -q | wc -l)"
  [ $((running + 18 + 48)) -le "$(inotify_limit)" ] \
    || die "ещё один стенд не поместится в лимит inotify ($(inotify_limit)): остановите лишний (make stands, make down STAND=…) или $(inotify_help)"
}

up() {
  need_cluster
  check_inotify
  bash "$ROOT/infra/build.sh"
  bash "$ROOT/infra/k8s/deploy.sh"
  wait_ready
  echo "==> стенд '$STAND' готов: $DEV_URL"
}

down() {
  need_stand
  k scale --replicas=0 deploy,statefulset --all
}

delete() {
  need_stand
  confirm "Удалит стенд '$STAND' ($NS) с БД, файлами, git проектов и станциями."
  drop_superadmin
  kubectl delete namespace "$NS"
}

reset() {
  need_cluster
  confirm "Пересоздаст стенд '$STAND' ($NS): БД, файлы, git проектов и станции сотрутся."
  kubectl delete namespace "$NS" --ignore-not-found
  up
}

# Сид стирает всю БД стенда, --yes — подтверждение для ядра. Рантайм отвечает на
# сообщения новее своей отметки старта — без перезапуска принял бы за них переписку
# сида. Станции, поднятые отдельно, вернутся в список aga сами, ничьими.
seed() {
  need_stand
  k exec deploy/aga-core -c aga -- /app/aga seed --yes
  k rollout restart deploy/aga-agent >/dev/null
  k rollout status deploy/aga-agent --timeout=300s >/dev/null
}

# Сама aga станций не создаёт и не удаляет — прав на это у её подов нет: она находит
# готовые поды и заводит для них записи (main/src/station_list.rs).
aga_forgets() { k exec deploy/aga-core -c aga -- /app/aga forget-station "$1"; }

# Номер новой станции — следующий за всеми, что есть и что оставили после себя том:
# под старым номером она получила бы чужие файлы.
next_station() {
  k get statefulset,pvc -o json | jq -r '
    [.items[].metadata.name | capture("^(data-)?ws-(?<n>[0-9]+)(-0)?$").n | tonumber] | max + 1'
}

# Набор новой станции — по образцу набора стенда: тот же образ, том и сеть, один под
# `<станция>-0`. Своя метка в селекторе — иначе наборы считали бы поды друг друга своими.
station_add() {
  need_stand
  local memory="${MEMORY:-}" ws
  [[ "$memory" =~ ^([1-9][0-9]*(Mi|Gi))?$ ]] || die "MEMORY='$memory': нужен предел памяти вроде 512Mi или 4Gi"
  ws="ws-$(next_station)"
  # Запись о станции с этим номером могла остаться, если ту удалили мимо
  # station-delete: новой достались бы её команда и папки.
  aga_forgets "$ws" >/dev/null || die "ядро стенда '$STAND' не отвечает — make up"
  k get statefulset ws -o json | jq --arg ws "$ws" --arg memory "$memory" '
    {"aga/station": $ws} as $label
    | {apiVersion, kind, metadata: {name: $ws, labels: $label}, spec}
    | del(.spec.ordinals)
    | .spec.replicas = 1
    | .spec.selector.matchLabels += $label
    | .spec.template.metadata.labels += $label
    | if $memory == "" then . else .spec.template.spec.containers[0].resources.limits.memory = $memory end' \
    | k apply -f - >/dev/null
  k rollout status "statefulset/$ws" --timeout="${WAIT_TIMEOUT:-300}s" >/dev/null \
    || die "станция $ws не поднялась: make ps; удалить — make station-delete WS=$ws YES=1"
  echo "==> станция $ws готова. В aga она появится сама через несколько секунд, ничьей: команде её выделит бот-админ в чате настроек"
}

station_delete() {
  need_stand
  local ws="${WS:-}" own
  [[ "$ws" =~ ^ws-[0-9]+$ ]] || die "какую станцию удалить: WS=ws-<номер>"
  own="$(k get pvc "data-$ws" --ignore-not-found -o name)"
  [ -z "$own" ] \
    || die "$ws — станция самого стенда (infra/k8s/core/45-stations.yaml): по одной они не удаляются"
  confirm "Удалит станцию $ws стенда '$STAND' со всеми файлами на ней."
  k delete statefulset "$ws" --ignore-not-found
  k wait --for=delete "pod/$ws-0" --timeout=120s >/dev/null
  k delete pvc "data-$ws-0" --ignore-not-found
  aga_forgets "$ws" || die "станции $ws в кластере больше нет, но aga о ней помнит: повторите, когда стенд работает (make up)"
}

list() {
  need_cluster
  kubectl get namespace -l aga/stand -o json | jq -r '
    ["СТЕНД", "АДРЕС"], (.items[] | [.metadata.labels["aga/stand"], .metadata.annotations["aga/url"]]) | @tsv' \
    | while IFS=$'\t' read -r name url; do
        if [ "$name" = "СТЕНД" ]; then pods="ПОДЫ (готовы/всего)"; else
          pods="$(kubectl -n "aga-$name" get pods -o json | jq -r '
            "\([.items[] | select(any(.status.conditions[]?; .type == "Ready" and .status == "True"))] | length)/\(.items | length)"')"
        fi
        printf '%s\t%s\t%s\n' "$name" "$pods" "$url"
      done | column -t -s $'\t'
}

ps() { need_stand; k get pods -o wide; }
logs() { need_stand; k logs -f --prefix --tail=100 -l 'app in (aga-core, aga-agent)' --all-containers; }

front_backend() {
  k patch ingress aga --type=json \
    -p "[{\"op\":\"replace\",\"path\":\"/spec/rules/0/http/paths/0/backend/service/name\",\"value\":\"$1\"}]" >/dev/null
}

# vite слушает адрес шлюза сети кластера: оттуда он виден узлу, но не LAN.
front_dev() {
  need_stand
  local host port=8081
  host="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.Gateway}}{{end}}' "$CLUSTER")"
  while ss -Hltn "sport = :$port" | grep -q .; do port=$((port + 1)); done
  [ -d "$ROOT/front/node_modules" ] || (cd "$ROOT/front" && npm ci)
  k apply -f - >/dev/null <<YAML
apiVersion: v1
kind: Service
metadata:
  name: aga-front-dev
  annotations:
    aga/vite: http://$host:$port/
spec:
  ports:
    - port: 80
      targetPort: $port
---
apiVersion: discovery.k8s.io/v1
kind: EndpointSlice
metadata:
  name: aga-front-dev
  labels:
    kubernetes.io/service-name: aga-front-dev
addressType: IPv4
ports:
  - port: $port
endpoints:
  - addresses: ["$host"]
YAML
  trap 'front_backend aga-front; k delete service/aga-front-dev endpointslice/aga-front-dev --ignore-not-found >/dev/null; echo "==> $DEV_URL снова отдаёт собранный фронт"' EXIT
  front_backend aga-front-dev
  echo "==> $DEV_URL — vite из $ROOT/front (Ctrl+C — вернуть собранный фронт)"
  (cd "$ROOT/front" && AGA_VITE_CACHE="node_modules/.vite-$STAND" npx vite --host "$host" --port "$port" --strictPort) || true
}

llm_up() {
  need_cluster
  kubectl apply -f "$ROOT/infra/k8s/llm/ollama.yaml"
  echo "==> модель скачивается при первом старте (~4,2 ГБ)"
  kubectl -n ollama rollout status deploy/ollama --timeout=1800s
}
llm_down() { need_cluster; kubectl -n ollama scale --replicas=0 deploy/ollama; }

speech_up() {
  need_cluster
  bash "$ROOT/infra/build.sh" voices
  kubectl apply -f "$ROOT/infra/k8s/llm/whisper.yaml"
  sed "s|__IMAGE_VOICES__|$(image_ref voices)|" "$ROOT/infra/k8s/llm/voices.yaml" | kubectl apply -f -
  echo "==> образ и модель распознавания скачиваются при первом старте (~2,3 ГБ)"
  kubectl -n whisper rollout status deploy/whisper --timeout=1800s
  kubectl -n whisper rollout status deploy/voices --timeout=300s
}
speech_down() { need_cluster; kubectl -n whisper scale --replicas=0 deploy/whisper deploy/voices; }

prune() {
  need_cluster
  local used image
  used="$(kubectl get pods -A -o jsonpath='{range .items[*]}{range .spec.containers[*]}{.image}{"\n"}{end}{end}' | sort -u
    kubectl get deploy,statefulset -A -o jsonpath='{range .items[*]}{range .spec.template.spec.containers[*]}{.image}{"\n"}{end}{end}')"
  docker exec "$CLUSTER" docker images --format '{{.Repository}}:{{.Tag}}' | grep '^aga-' \
    | while read -r image; do
        grep -qxF "$image" <<< "$used" || docker exec "$CLUSTER" docker rmi "$image"
      done
}

cmd="${1:-}"
case "$cmd" in
  up | down | delete | reset | seed | list | ps | logs | prune) "$cmd" ;;
  front-dev | station-add | station-delete | llm-up | llm-down | speech-up | speech-down) "${cmd//-/_}" ;;
  *) sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 2 ;;
esac
