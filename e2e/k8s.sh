#!/usr/bin/env bash
# Интеграционная проверка стенда в Kubernetes: ядро и воркстейшны
# поднимаются в кластере (minikube), ядро на хосте не запускается вовсе.
# SSO (Keycloak) опционален; по умолчанию — локальный вход (учётки в БД).
#
# Требует:
#   - kubectl на кластер (minikube и подобные);
#   - docker на хосте для сборки образов;
#   - jq для разбора ответов API.
# LLM не нужен — проект/воркстейшн его не трогают.
#
# Проверяемые пункты (подробно — e2e/README.md):
#   1. k8s-deploy: под ядра Ready, API отвечает на HTTP
#   2. проект с git в ядре; станции сида в списке API, управления станциями через API нет; поды ws-<id> готовы
#   3. команды агента воркстейшна выполняются внутри его пода (из пода ядра)
#   4. данные ядра переживают перезапуск пода (PVC)
#   5. у воркстейшна нет доступа к кластеру; агент-рантайм может только exec
#      (свой SA); сеть станции — NetworkPolicy: ядро (git проектов) доступно
#   6. недействительный токен отклоняется, локальный вход работает под участником
#   7. веб-клиент (front) и API отвечают извне
#   8. ядро работает в кластере, а не на хосте
set -euo pipefail
cd "$(dirname "$0")/.."

NS="${AGA_K8S_NAMESPACE:-aga}"
KUBECTL="${AGA_K8S_KUBECTL:-kubectl}"
CORE_PORT="${CORE_PORT:-18080}"
FRONT_PORT="${FRONT_PORT:-18082}"
SERVER="http://localhost:${CORE_PORT}"
FRONT_SERVER="http://localhost:${FRONT_PORT}"
EXT_IP="localhost"
# Тег образов — git sha (infra/image-tag.sh), deploy.sh подставляет его в манифесты.
TAG="${AGA_IMAGE_TAG:-$(bash infra/image-tag.sh)}"
export AGA_IMAGE_TAG="$TAG"
PF_PIDS=""

cleanup() {
  if [ -n "$PF_PIDS" ]; then
    # shellcheck disable=SC2086
    kill $PF_PIDS 2>/dev/null || true
  fi
}
trap cleanup EXIT

echo "==> kubectl: cluster check"
$KUBECTL cluster-info >/dev/null

echo "==> build & load core + front + workstation images (tag $TAG)"
docker build -q -t "aga-core:$TAG" -f main/Dockerfile main >/dev/null
docker build -q -t "aga-front:$TAG" -f front/Dockerfile front >/dev/null
docker build -q -t "aga-workstation:$TAG" \
  -f infra/k8s/workstation-image/Dockerfile infra/k8s/workstation-image >/dev/null
if command -v minikube >/dev/null 2>&1; then
  minikube image load "aga-core:$TAG" "aga-front:$TAG" "aga-workstation:$TAG"
  EXT_IP=$(minikube ip)
fi

echo "==> bring up the stand (core + front in cluster)"
bash infra/k8s/core/deploy.sh
bash infra/k8s/front/deploy.sh

echo "==> core runs in cluster, not on host (8)"
$KUBECTL rollout status deploy/aga-core -n "$NS" --timeout=300s
$KUBECTL get pod -n "$NS" -l app=aga-core -o jsonpath='{.items[0].metadata.name}' >/dev/null

# Front (nginx) раздаёт SPA отдельно от ядра.
$KUBECTL rollout status deploy/aga-front -n "$NS" --timeout=300s
$KUBECTL get pod -n "$NS" -l app=aga-front -o jsonpath='{.items[0].metadata.name}' >/dev/null

# Повторный прогон: рестарт гарантирует последний загруженный образ.
$KUBECTL rollout restart deploy/aga-core -n "$NS" >/dev/null
$KUBECTL rollout status deploy/aga-core -n "$NS" --timeout=300s

# Локальные учётки alice/bob — сид (как на dev-стенде).
$KUBECTL exec -n "$NS" deploy/aga-core -- /app/aga seed --yes >/dev/null
$KUBECTL rollout restart deploy/aga-core -n "$NS" >/dev/null
$KUBECTL rollout status deploy/aga-core -n "$NS" --timeout=300s

echo "==> port-forward core + front"
$KUBECTL port-forward -n "$NS" svc/aga "$CORE_PORT":8080 >/dev/null 2>&1 &
PF_PIDS="$PF_PIDS $!"
$KUBECTL port-forward -n "$NS" svc/aga-front "$FRONT_PORT":80 >/dev/null 2>&1 &
PF_PIDS="$PF_PIDS $!"

# Core больше не раздаёт статику: готовность — ответ API (401 без токена).
echo "==> core api answers"
for _ in $(seq 1 90); do
  code=$(curl -s -o /dev/null -w '%{http_code}' "$SERVER/users" 2>/dev/null || true)
  if [ "$code" = "401" ] || [ "$code" = "200" ]; then break; fi
  sleep 1
done
code=$(curl -s -o /dev/null -w '%{http_code}' "$SERVER/users")
[ "$code" = "401" ] || [ "$code" = "200" ]

echo "==> web client (front) answers, login page reachable from outside (7)"
for _ in $(seq 1 60); do
  if curl -sf "$FRONT_SERVER/" 2>/dev/null | grep -q '<main'; then break; fi
  sleep 2
done
curl -sf "$FRONT_SERVER/" | grep -q '<main'
# Режим входа: локальный по умолчанию, SSO выключен (если не AGA_K8S_SSO=1).
curl -sf "$SERVER/auth/config" | jq -e '.local_enabled == true' >/dev/null
if [ "${AGA_K8S_SSO:-0}" != "1" ]; then
  curl -sf "$SERVER/auth/config" | jq -e '.sso_enabled == false' >/dev/null
  [ "$(curl -s -o /dev/null -w '%{http_code}' "$SERVER/auth/login")" = "404" ]
fi

echo "==> api without token is rejected (6)"
[ "$(curl -s -o /dev/null -w '%{http_code}' "$SERVER/users")" = "401" ]
[ "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer invalid.token.x" "$SERVER/users")" = "401" ]

echo "==> CORS allows the front origin"
curl -s -D- -o /dev/null -H "Origin: http://dev.localhost" "$SERVER/users" \
  | grep -qi '^access-control-allow-origin: http://dev.localhost'

get_token() {
  local user="$1" pass="$2"
  curl -sf -X POST "$SERVER/auth/login" -H 'content-type: application/json' \
    -d "{\"username\":\"$user\",\"password\":\"$pass\"}" | jq -r '.access_token'
}

echo "==> participant token works (6)"
ALICE=$(get_token alice alice-pass)
[ -n "$ALICE" ]
curl -sf -H "Authorization: Bearer $ALICE" "$SERVER/users" >/dev/null
BOB=$(get_token bob bob-pass)
[ -n "$BOB" ]

echo "==> project with its team and git in core (2)"
# Команды и git проекта заводит админ (bob); проект — по имени.
TEAM_ID=$(curl -sf -H "Authorization: Bearer $BOB" -X POST "$SERVER/teams" \
  -H 'content-type: application/json' \
  -d "{\"name\": \"k8s-verify-$(date +%s)\"}" | jq -r '.id')
PROJECT_ID=$(curl -sf -H "Authorization: Bearer $BOB" -X POST "$SERVER/projects" \
  -H 'content-type: application/json' \
  -d "{\"name\": \"k8s-verify-$(date +%s)\", \"team_id\": $TEAM_ID}" | jq -r '.id')
curl -sf -H "Authorization: Bearer $BOB" -X POST "$SERVER/projects/$PROJECT_ID/git" \
  | jq -e '.has_git' >/dev/null
echo "project id=$PROJECT_ID"

echo "==> seeded stations are listed; station management API is gone (2)"
curl -sf -H "Authorization: Bearer $BOB" "$SERVER/workstations" | jq -e \
  'map(.name) | (index("ws-1") != null) and (index("ws-2") != null)' >/dev/null
for spec in "POST /workstations" "DELETE /workstations/1" "POST /workstations/1/down" "POST /workstations/1/release"; do
  method=${spec%% *}
  path=${spec#* }
  code=$(curl -s -o /dev/null -w '%{http_code}' -X "$method" \
    -H "Authorization: Bearer $BOB" "$SERVER$path")
  case "$code" in
    2*) echo "FAIL: $method $path answered $code" >&2; exit 1 ;;
  esac
done

render_ws() {
  sed -e "s|{{POD_NAME}}|$1|g" -e "s|{{IMAGE}}|aga-workstation:$TAG|g" \
    -e "s|{{GIT_URL}}||g" -e "s|{{BRANCH}}||g" infra/k8s/workstation-pod.yaml
}
echo "==> station pods ws-1/ws-2 come up in the cluster (2)"
render_ws ws-1 | $KUBECTL apply -n "$NS" -f - >/dev/null
render_ws ws-2 | $KUBECTL apply -n "$NS" -f - >/dev/null
POD="ws-1"
for pod in ws-1 ws-2; do
  for _ in $(seq 1 60); do
    phase=$($KUBECTL get pod "$pod" -n "$NS" -o jsonpath='{.status.phase}' 2>/dev/null || true)
    [ "$phase" = "Running" ] && break
    sleep 2
  done
  [ "$($KUBECTL get pod "$pod" -n "$NS" -o jsonpath='{.status.phase}')" = "Running" ]
done

echo "==> pod has an empty project repo and its own docker"
for _ in $(seq 1 30); do
  if $KUBECTL exec -n "$NS" "$POD" -- sh -c \
      'test -d /work/project/.git && docker info >/dev/null' 2>/dev/null; then
    break
  fi
  sleep 2
done
$KUBECTL exec -n "$NS" "$POD" -- sh -c 'test -d /work/project/.git && docker info >/dev/null'

echo "==> pod has no k8s API access (5)"
[ "$($KUBECTL get pod "$POD" -n "$NS" -o jsonpath='{.spec.automountServiceAccountToken}')" = "false" ]
if $KUBECTL exec -n "$NS" "$POD" -- sh -c \
    'test -f /var/run/secrets/kubernetes.io/serviceaccount/token'; then
  echo "FAIL: service account token mounted in pod" >&2
  exit 1
fi

echo "==> agent commands run in the workstation pod, from the core pod (3)"
OUT=$($KUBECTL exec -n "$NS" deploy/aga-core -- sh -c \
  "kubectl exec -n $NS $POD -- sh -c 'echo agent-in-pod'" 2>/dev/null)
[ "$OUT" = "agent-in-pod" ]

echo "==> agent runtime: own SA, exec only (5)"
[ "$($KUBECTL get deploy aga-agent -n "$NS" -o jsonpath='{.spec.template.spec.serviceAccountName}')" = "aga-agent" ]
OUT=$($KUBECTL exec -n "$NS" deploy/aga-agent -- sh -c \
  "kubectl exec $POD -- sh -c 'echo agent-sa-exec'" 2>/dev/null)
[ "$OUT" = "agent-sa-exec" ]
for deploy in aga-agent aga-core; do
  for verb in create delete; do
    if $KUBECTL exec -n "$NS" "deploy/$deploy" -- kubectl auth can-i "$verb" pods >/dev/null 2>&1; then
      echo "FAIL: $deploy SA can $verb pods" >&2
      exit 1
    fi
  done
done

echo "==> workstation network: NetworkPolicy (5)"
$KUBECTL get networkpolicy aga-workstation -n "$NS" >/dev/null
# Ядро (git проектов) станции доступно всегда.
$KUBECTL exec -n "$NS" "$POD" -- sh -c 'nc -z -w 3 aga 8080'
echo "workstation -> core git reachable"
# Закрыт ли Keycloak (если SSO поднят) — зависит от CNI (minikube без
# --cni=calico политику не применяет).
if $KUBECTL get deploy keycloak -n "$NS" >/dev/null 2>&1; then
  if $KUBECTL exec -n "$NS" "$POD" -- sh -c 'nc -z -w 3 keycloak 8080' 2>/dev/null; then
    echo "WARN: workstation reaches Keycloak — CNI does not enforce NetworkPolicy (see infra/k8s/AGENTS.md)" >&2
  else
    echo "workstation -> keycloak blocked"
  fi
fi

echo "==> core data survives pod restart (PVC, 4)"
$KUBECTL rollout restart deploy/aga-core -n "$NS"
$KUBECTL rollout status deploy/aga-core -n "$NS" --timeout=300s
for _ in $(seq 1 60); do
  if curl -sf -H "Authorization: Bearer $ALICE" "$SERVER/projects" >/dev/null 2>&1; then break; fi
  sleep 2
done
curl -sf -H "Authorization: Bearer $ALICE" "$SERVER/projects" | jq -e \
  --argjson id "$PROJECT_ID" '[.[].id] | index($id)' >/dev/null

echo "==> cleanup test station pods"
$KUBECTL delete pod ws-1 ws-2 -n "$NS" --ignore-not-found >/dev/null

echo "==> OK"