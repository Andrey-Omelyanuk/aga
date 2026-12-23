#!/usr/bin/env bash
# Локальный кластер minikube для стендов (make cluster-*). Один на машину;
# стенды в нём — namespace'ы (infra/stand.sh).
#
#   up      создать или запустить; повтор безопасен
#   stop    остановить узел, данные стендов остаются
#   delete  удалить кластер ВМЕСТЕ с данными всех стендов (нужен YES=1)
#
# Память узла ограничена (AGA_CLUSTER_MEMORY): всё, что запускают стенды,
# станции и модель, не займёт больше — машина не уйдёт в своп.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

PORT="${AGA_CLUSTER_PORT:-80}"
MEMORY="${AGA_CLUSTER_MEMORY:-10g}"
CPUS="${AGA_CLUSTER_CPUS:-$(( $(nproc) > 4 ? $(nproc) / 2 : 2 ))}"

owned() { [ -d "${MINIKUBE_HOME:-$HOME/.minikube}/profiles/$CLUSTER" ]; }

# Узел запущен и установлен до конца: прерванный или упавший `minikube start`
# оставляет работающий контейнер без кластера, его доделывает повторный start.
healthy() {
  cluster_running && write_kubeconfig 2>/dev/null \
    && kubectl --request-timeout=5s -n ingress-nginx get deploy ingress-nginx-controller >/dev/null 2>&1
}

up() {
  if ! healthy; then
    if docker inspect "$CLUSTER" >/dev/null 2>&1 && ! owned; then
      die "кластер '$CLUSTER' создал другой пользователь машины и он не работает — запустить его должен он"
    fi
    if ! docker inspect "$CLUSTER" >/dev/null 2>&1 \
        && ss -Hltn "sport = :$PORT" | grep -q .; then
      die "порт $PORT занят. Освободите его или задайте другой: AGA_CLUSTER_PORT в .env"
    fi
    # --keep-context: текущий контекст в ~/.kube/config не меняем.
    # calico: CNI по умолчанию не применяет NetworkPolicy станций.
    # --ports: ingress кластера слушает 80 на узле, наружу — только loopback.
    minikube start -p "$CLUSTER" --driver=docker --container-runtime=docker \
      --memory="$MEMORY" --cpus="$CPUS" --cni=calico --addons=ingress \
      --ports="127.0.0.1:$PORT:80" --keep-context
    # minikube не всегда передаёт предел CPU контейнеру узла.
    docker update --cpus "$CPUS" "$CLUSTER" >/dev/null
  fi
  need_cluster
  kubectl -n ingress-nginx rollout status deploy/ingress-nginx-controller --timeout=300s
  echo "==> кластер '$CLUSTER' готов: порт $PORT_ON_HOST, память $(docker inspect -f '{{.HostConfig.Memory}}' "$CLUSTER" | awk '{printf "%.0f ГБ", $1/2^30}')"
  if [ "$(inotify_limit)" -lt "$INOTIFY_ENOUGH" ]; then
    echo "ВНИМАНИЕ: лимит inotify $(inotify_limit) — хватит примерно на 4 стенда; $(inotify_help)"
  fi
}

stop() { minikube stop -p "$CLUSTER"; }

delete() {
  if healthy; then
    echo "Стенды кластера:"
    kubectl get namespace -l aga/stand -L aga/stand
  fi
  [ "${YES:-}" = 1 ] || die "удалит все стенды с их БД и файлами. Подтвердите: make cluster-delete YES=1"
  minikube delete -p "$CLUSTER"
}

case "${1:-}" in
  up | stop | delete) "$1" ;;
  *) die "usage: $0 up|stop|delete" ;;
esac
