#!/usr/bin/env bash
# Установка aga в кластер Kubernetes из рабочей копии: собрать образы на этой машине,
# отдать их кластеру и поставить чарт (infra/chart). Повторный запуск обновляет.
# Подробно — infra/INSTALL.md.
#
# Usage: CONTEXT=<контекст kubectl> VALUES=<файл настроек> NODES=… bash infra/install.sh
#   NODES="root@10.0.0.5 root@10.0.0.6" — загрузить образы на узлы по SSH, без реестра;
#   NODES=local — узел — эта машина;
#   REGISTRY=registry.example.com/aga — вместо этого отправить в реестр (вход в него —
#     docker login — заранее);
#   NAMESPACE — по умолчанию aga.
# bash infra/install.sh images — только собрать и отдать: чарт ставит кто-то другой.
set -euo pipefail
OWN_KUBECONFIG="${KUBECONFIG:-}"
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
# lib.sh настраивает kubectl на кластер стендов, а здесь нужен кластер пользователя.
if [ -n "$OWN_KUBECONFIG" ]; then export KUBECONFIG="$OWN_KUBECONFIG"; else unset KUBECONFIG; fi

CONTEXT="${CONTEXT:-}" VALUES="${VALUES:-}" REGISTRY="${REGISTRY:-}" NAMESPACE="${NAMESPACE:-aga}"
REGISTRY="${REGISTRY%/}"
read -ra NODES <<< "${NODES:-}"
CHART="$ROOT/infra/chart"

[ -n "$REGISTRY" ] || [ "${#NODES[@]}" -gt 0 ] \
  || die "куда отдать образы: NODES=\"root@<узел> …\", NODES=local или REGISTRY=<реестр>/aga"
[ -z "$REGISTRY" ] || [ "${#NODES[@]}" = 0 ] || die "NODES и REGISTRY — что-то одно"

# Тег — хеш содержимого, как у стенда: собранное и загруженное раньше пропускается.
declare -A REF
for name in "${IMAGES[@]}"; do REF[$name]="${REGISTRY:+$REGISTRY/}$(image_ref "$name")"; done

# Ядро — с полной оптимизацией (у стенда её нет): первая сборка — минуты.
build() {
  local name dir ref
  for name in "${IMAGES[@]}"; do
    ref="${REF[$name]}" dir="$(image_dir "$name")"
    if docker image inspect "$ref" >/dev/null 2>&1; then
      echo "==> $ref — уже собран"
      continue
    fi
    echo "==> $ref — сборка"
    context_files "$dir" | tar -C "$ROOT/$dir" --null -T - -c \
      | docker buildx build --load --provenance=false -t "$ref" -
  done
}

# Команда на узле; её stdin — наш.
on_node() { if [ "$1" = local ]; then bash -c "$2"; else ssh -C "$1" "$2"; fi; }

# containerd узла: у k3s он свой.
CTR='as_root() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }
ctr_images() {
  if command -v k3s >/dev/null; then as_root "$(command -v k3s)" ctr images "$@"
  else as_root "$(command -v ctr || echo ctr)" -n k8s.io images "$@"; fi
}'

load_on_node() {
  local node="$1" name ref present
  present="$(on_node "$node" "$CTR; ctr_images ls -q" </dev/null)" \
    || die "узел $node: нет доступа или это не k3s и не containerd. Нужен root или sudo без пароля; иначе — REGISTRY"
  for name in "${IMAGES[@]}"; do
    ref="${REF[$name]}"
    if grep -qxF "docker.io/library/$ref" <<< "$present"; then
      echo "==> $node: $ref — уже там"
      continue
    fi
    echo "==> $node: $ref — загрузка"
    docker save "$ref" | on_node "$node" "$CTR; ctr_images import -" >/dev/null
  done
}

deliver() {
  local name node
  if [ -n "$REGISTRY" ]; then
    for name in "${IMAGES[@]}"; do docker push "${REF[$name]}"; done
  else
    for node in "${NODES[@]}"; do load_on_node "$node"; done
  fi
}

if [ "${1:-}" = images ]; then
  build
  deliver
  echo "==> готово. В values установки:"
  echo "images:"
  for name in "${IMAGES[@]}"; do echo "  $name: ${REF[$name]}"; done
  exit 0
fi

# Контекст — только явно: текущим может оказаться чужой кластер.
[ -n "$CONTEXT" ] || die "в какой кластер: CONTEXT=<контекст> (список: kubectl config get-contexts)"
[ -n "$VALUES" ] && [ -f "$VALUES" ] || die "VALUES='$VALUES': нужен файл настроек, пример — в infra/INSTALL.md"

in_cluster() { kubectl --context "$CONTEXT" "$@"; }
with_helm() { helm --kube-context "$CONTEXT" -n "$NAMESPACE" "$@"; }

# Всё, на чём установка споткнётся, проверяем до сборки: она долгая.
SETTINGS=(-f "$VALUES")
for name in "${IMAGES[@]}"; do SETTINGS+=(--set-string "images.$name=${REF[$name]}"); done
helm template aga "$CHART" -n "$NAMESPACE" "${SETTINGS[@]}" >/dev/null
arch="$(docker version --format '{{.Server.Arch}}')"
nodes="$(in_cluster --request-timeout=15s get nodes \
  -o jsonpath='{range .items[*]}{.status.nodeInfo.architecture}{"\n"}{end}')" \
  || die "кластер '$CONTEXT' не отвечает"
grep -qx "$arch" <<< "$nodes" \
  || die "узлы кластера — $(sort -u <<< "$nodes" | xargs), а эта машина соберёт образы для $arch: запустите установку на машине с архитектурой узлов"
if [ "$(sort -u <<< "$nodes" | wc -l)" -gt 1 ]; then
  echo "ВНИМАНИЕ: узлы разной архитектуры, образы — для $arch. В values: nodeSelector и stations.nodeSelector {kubernetes.io/arch: $arch}"
fi
if [ -z "$REGISTRY" ] && [ "$(wc -l <<< "$nodes")" -gt "${#NODES[@]}" ]; then
  echo "ВНИМАНИЕ: узлов в кластере $(wc -l <<< "$nodes"), а образы получат ${#NODES[@]}. На остальных aga не запустится: nodeSelector и stations.nodeSelector в values"
fi

build
deliver

in_cluster get namespace "$NAMESPACE" >/dev/null 2>&1 || in_cluster create namespace "$NAMESPACE"
# Станции привилегированные; там, где Pod Security не включён, метка не мешает.
in_cluster label namespace "$NAMESPACE" pod-security.kubernetes.io/enforce=privileged --overwrite >/dev/null

echo "==> установка в '$CONTEXT', namespace $NAMESPACE"
with_helm upgrade --install aga "$CHART" "${SETTINGS[@]}" --wait --timeout 10m || {
  in_cluster -n "$NAMESPACE" get pods >&2
  die "aga не поднялась за 10 минут. Почему — kubectl --context $CONTEXT -n $NAMESPACE describe pod <под>"
}
echo "==> проверка: станции работают и изолированы от кластера"
with_helm test aga --logs || die "проверка не прошла — пускать в эту aga людей нельзя, см. «Проверка» в infra/INSTALL.md"
echo "==> aga установлена"
