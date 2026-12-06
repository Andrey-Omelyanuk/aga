#!/usr/bin/env bash
# Интеграционная проверка стенда в Kubernetes: ядро, Keycloak и воркстейшны
# поднимаются в кластере (minikube), ядро на хосте не запускается вовсе.
#
# Требует:
#   - kubectl на кластер (minikube и подобные);
#   - docker на хосте для сборки образов;
#   - jq для разбора ответов API.
# LLM не нужен — проект/воркстейшн его не трогают.
#
# Проверяемые пункты (подробно — e2e/README.md):
#   1. k8s-deploy: под ядра Ready, API отвечает на HTTP
#   2. проект с git в ядре; ядро в кластере создаёт воркстейшн — под ws-<id> готов
#   3. команды агента воркстейшна выполняются внутри его пода (из пода ядра)
#   4. данные ядра переживают перезапуск пода (PVC)
#   5. на стенде поднят Keycloak; у воркстейшна нет доступа к кластеру;
#      агент-рантайм может только exec (свой SA); сеть станции — NetworkPolicy:
#      ядро (git проектов) доступно, Keycloak — нет
#   6. недействительный токен отклоняется, действительный работает под участником
#   7. веб-клиент (front) и страница входа Keycloak отвечают извне
#   8. ядро работает в кластере, а не на хосте
set -euo pipefail
cd "$(dirname "$0")/.."

NS="${AGA_K8S_NAMESPACE:-aga}"
KUBECTL="${AGA_K8S_KUBECTL:-kubectl}"
CORE_PORT="${CORE_PORT:-18080}"
KC_PORT="${KC_PORT:-18081}"
FRONT_PORT="${FRONT_PORT:-18082}"
SERVER="http://localhost:${CORE_PORT}"
KC_SERVER="http://localhost:${KC_PORT}"
FRONT_SERVER="http://localhost:${FRONT_PORT}"
# Публичный адрес ядра — из него redirect_uri SSO (как в core/deploy.sh).
API_URL="${AGA_K8S_API_URL:-http://api.localhost}"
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

echo "==> bring up the stand (core + front + Keycloak in cluster)"
bash infra/k8s/core/deploy.sh
bash infra/k8s/front/deploy.sh

echo "==> core runs in cluster, not on host (8)"
$KUBECTL rollout status deploy/aga-core -n "$NS" --timeout=300s
$KUBECTL get pod -n "$NS" -l app=aga-core -o jsonpath='{.items[0].metadata.name}' >/dev/null

# Front (nginx) раздаёт SPA отдельно от ядра.
$KUBECTL rollout status deploy/aga-front -n "$NS" --timeout=300s
$KUBECTL get pod -n "$NS" -l app=aga-front -o jsonpath='{.items[0].metadata.name}' >/dev/null

# Повторный прогон: рестарт гарантирует свежий JWKS (ключи Keycloak могли
# смениться) и последний загруженный образ.
$KUBECTL rollout restart deploy/aga-core -n "$NS" >/dev/null
$KUBECTL rollout status deploy/aga-core -n "$NS" --timeout=300s

echo "==> port-forward core + keycloak + front"
$KUBECTL port-forward -n "$NS" svc/aga "$CORE_PORT":8080 >/dev/null 2>&1 &
PF_PIDS="$PF_PIDS $!"
$KUBECTL port-forward -n "$NS" svc/keycloak "$KC_PORT":8080 >/dev/null 2>&1 &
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

echo "==> keycloak realm is up (5)"
for _ in $(seq 1 90); do
  if curl -sf "$KC_SERVER/realms/aga" >/dev/null 2>&1; then break; fi
  sleep 1
done
curl -sf "$KC_SERVER/realms/aga" | jq -e '.realm == "aga"' >/dev/null

echo "==> web client (front) answers, login page reachable from outside (7)"
for _ in $(seq 1 60); do
  if curl -sf "$FRONT_SERVER/" 2>/dev/null | grep -q '<main'; then break; fi
  sleep 2
done
curl -sf "$FRONT_SERVER/" | grep -q '<main'
KC_EXT="$EXT_IP:30081"
# authorize <redirect_uri> — код ответа страницы входа Keycloak.
authorize() {
  curl -s -o /dev/null -w '%{http_code}' -G \
    "http://${KC_EXT}/realms/aga/protocol/openid-connect/auth" \
    -d client_id=aga -d response_type=code -d scope=openid --data-urlencode "redirect_uri=$1"
}
for _ in $(seq 1 60); do
  [ "$(authorize "$API_URL/auth/callback")" = "200" ] && break
  sleep 2
done
[ "$(authorize "$API_URL/auth/callback")" = "200" ]
# redirectUris realm — только callback ядра: чужой адрес Keycloak отвергает.
[ "$(authorize "http://evil.example/auth/callback")" = "400" ]
# /auth/login ядра редиректит в Keycloak (вход через него).
[ "$(curl -s -o /dev/null -w '%{http_code}' -H "Origin: $SERVER" "$SERVER/auth/login")" = "307" ]

echo "==> api without token is rejected, sso enabled (6)"
[ "$(curl -s -o /dev/null -w '%{http_code}' "$SERVER/users")" = "401" ]
[ "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer invalid.token.x" "$SERVER/users")" = "401" ]

echo "==> CORS allows the front origin"
curl -s -D- -o /dev/null -H "Origin: http://dev.localhost" "$SERVER/users" \
  | grep -qi '^access-control-allow-origin: http://dev.localhost'

# Секрет клиента aga — из Secret стенда (deploy.sh кладёт его из .env).
KC_CLIENT_SECRET=$($KUBECTL get secret aga-stand -n "$NS" -o jsonpath='{.data.kc-client-secret}' | base64 -d)
get_token() {
  local user="$1" pass="$2"
  # Секрет — через stdin, не аргументом командной строки.
  printf '%s' "$KC_CLIENT_SECRET" | curl -sf -X POST "$KC_SERVER/realms/aga/protocol/openid-connect/token" \
    -d grant_type=password \
    -d client_id=aga --data-urlencode "client_secret@-" \
    -d "username=$user" -d "password=$pass" | jq -r '.access_token'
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

echo "==> workstation creates its own pod (2)"
WS_ID=$(curl -sf -H "Authorization: Bearer $BOB" -X POST "$SERVER/workstations" \
  -H 'content-type: application/json' \
  -d "{\"project_id\": $PROJECT_ID}" | jq -r '.id')
POD="ws-$WS_ID"
echo "workstation id=$WS_ID pod=$POD"

for _ in $(seq 1 60); do
  phase=$($KUBECTL get pod "$POD" -n "$NS" -o jsonpath='{.status.phase}' 2>/dev/null || true)
  [ "$phase" = "Running" ] && break
  sleep 2
done
[ "$($KUBECTL get pod "$POD" -n "$NS" -o jsonpath='{.status.phase}')" = "Running" ]

echo "==> pod has project copy and its own docker"
for _ in $(seq 1 30); do
  if $KUBECTL exec -n "$NS" "$POD" -- sh -c \
      'ls /work/project >/dev/null && docker info >/dev/null' 2>/dev/null; then
    break
  fi
  sleep 2
done
$KUBECTL exec -n "$NS" "$POD" -- sh -c 'ls /work/project >/dev/null && docker info >/dev/null'

echo "==> workstation works on its own branch"
BRANCH_OK=""
for _ in $(seq 1 30); do
  if BRANCH=$($KUBECTL exec -n "$NS" "$POD" -- sh -c \
      'git -C /work/project branch --show-current' 2>/dev/null) && [ "$BRANCH" = "$POD" ]; then
    BRANCH_OK=1
    break
  fi
  sleep 2
done
[ -n "$BRANCH_OK" ]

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
if $KUBECTL exec -n "$NS" deploy/aga-agent -- kubectl auth can-i create pods >/dev/null 2>&1; then
  echo "FAIL: agent runtime SA can create pods" >&2
  exit 1
fi

echo "==> workstation network: NetworkPolicy (5)"
$KUBECTL get networkpolicy aga-workstation -n "$NS" >/dev/null
# Ядро (git проектов) станции доступно всегда. Закрыт ли Keycloak — зависит
# от CNI (minikube без --cni=calico политику не применяет).
$KUBECTL exec -n "$NS" "$POD" -- sh -c 'nc -z -w 3 aga 8080'
echo "workstation -> core git reachable"
if $KUBECTL exec -n "$NS" "$POD" -- sh -c 'nc -z -w 3 keycloak 8080' 2>/dev/null; then
  echo "WARN: workstation reaches Keycloak — CNI does not enforce NetworkPolicy (see infra/k8s/AGENTS.md)" >&2
else
  echo "workstation -> keycloak blocked"
fi

echo "==> second workstation gets its own pod"
WS2_ID=$(curl -sf -H "Authorization: Bearer $BOB" -X POST "$SERVER/workstations" \
  -H 'content-type: application/json' \
  -d "{\"project_id\": $PROJECT_ID}" | jq -r '.id')
[ "$WS2_ID" != "$WS_ID" ]
$KUBECTL get pod "ws-$WS2_ID" -n "$NS" -o jsonpath='{.metadata.name}' >/dev/null

echo "==> delete workstation -> pod gone, not in list"
curl -sf -H "Authorization: Bearer $BOB" -X DELETE "$SERVER/workstations/$WS_ID" >/dev/null
if $KUBECTL get pod "$POD" -n "$NS" >/dev/null 2>&1; then
  echo "FAIL: pod still exists after delete" >&2
  exit 1
fi
curl -sf -H "Authorization: Bearer $BOB" "$SERVER/workstations" | jq -e \
  --argjson id "$WS_ID" '[.[].id] | index($id) | not' >/dev/null

echo "==> core data survives pod restart (PVC, 4)"
$KUBECTL rollout restart deploy/aga-core -n "$NS"
$KUBECTL rollout status deploy/aga-core -n "$NS" --timeout=300s
for _ in $(seq 1 60); do
  if curl -sf -H "Authorization: Bearer $ALICE" "$SERVER/projects" >/dev/null 2>&1; then break; fi
  sleep 2
done
curl -sf -H "Authorization: Bearer $ALICE" "$SERVER/projects" | jq -e \
  --argjson id "$PROJECT_ID" '[.[].id] | index($id)' >/dev/null

echo "==> cleanup test workstations"
for _ in $(seq 1 10); do
  if curl -sf -H "Authorization: Bearer $BOB" -X DELETE "$SERVER/workstations/$WS2_ID" >/dev/null 2>&1; then
    break
  fi
  # Порт-форвард мог разорваться во время рестарта ядра — повторяем.
  sleep 2
done
for _ in $(seq 1 30); do
  if ! $KUBECTL get pod "ws-$WS2_ID" -n "$NS" >/dev/null 2>&1; then break; fi
  sleep 2
done
if $KUBECTL get pod "ws-$WS2_ID" -n "$NS" >/dev/null 2>&1; then
  echo "FAIL: ws-$WS2_ID pod still exists after delete" >&2
  exit 1
fi

echo "==> OK"