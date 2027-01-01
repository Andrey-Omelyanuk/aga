#!/usr/bin/env bash
# E2E (Playwright) на отдельном стенде `<STAND>-e2e`: прогон стирает БД, поэтому
# рабочий стенд он не трогает. Поднимает стенд из текущего дерева, заливает сид,
# ставит рядом mock-LLM и гоняет браузер в официальном образе Playwright (на
# хосте ставить ничего не нужно). Аргументы уходят в `playwright test`, например
# `bash e2e/run.sh -g "ask_human"`. Стенд после прогона остаётся — удалить:
# `make delete STAND=<STAND>-e2e YES=1`. Описание — e2e/README.md.
set -euo pipefail
E2E_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$E2E_DIR/../infra/lib.sh"

case "$STAND" in *-e2e) ;; *) export STAND="$STAND-e2e"; source "$E2E_DIR/../infra/lib.sh" ;; esac
PLAYWRIGHT_IMAGE="mcr.microsoft.com/playwright:v1.63.0-noble"

bash "$ROOT/infra/stand.sh" up
need_stand

# Станция, которую поднимает владелец кластера, а не манифесты стенда. От прошлого
# прогона она осталась — берём её: сид снова сделает её ничьей.
E2E_STATION="$(k get statefulset -l aga/station -o jsonpath='{.items[0].metadata.name}' 2>/dev/null || true)"
if [ -z "$E2E_STATION" ]; then
  MEMORY=1Gi bash "$ROOT/infra/stand.sh" station-add
  E2E_STATION="$(k get statefulset -l aga/station -o jsonpath='{.items[0].metadata.name}')"
fi

echo "==> сид, mock-LLM"
{
  kubectl create configmap llm-mock --from-file=s.js="$E2E_DIR/fixtures/mock-llm.js" \
    --from-file="$E2E_DIR/fixtures/clip.webm" --dry-run=client -o yaml
  cat <<'YAML'
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: llm-mock
spec:
  replicas: 1 # явно: после `make down` apply иначе оставит ноль
  selector:
    matchLabels:
      app: llm-mock
  template:
    metadata:
      labels:
        app: llm-mock
    spec:
      terminationGracePeriodSeconds: 0
      containers:
        - name: mock
          image: node:22-alpine
          command: ["node", "/mock/s.js"]
          readinessProbe:
            tcpSocket:
              port: 8000
            periodSeconds: 1
          volumeMounts:
            - name: script
              mountPath: /mock
      volumes:
        - name: script
          configMap:
            name: llm-mock
---
apiVersion: v1
kind: Service
metadata:
  name: llm-mock
spec:
  selector:
    app: llm-mock
  ports:
    - port: 8000
YAML
} | k apply -f - >/dev/null
bash "$ROOT/infra/stand.sh" seed >/dev/null
# Скрипт mock читается при запуске пода.
k rollout restart deploy/llm-mock >/dev/null
k rollout status deploy/llm-mock --timeout=300s >/dev/null

echo "==> playwright ($DEV_URL)"
rm -rf "${E2E_DIR:?}/.auth/$NS"
KUBECTL_BIN="$(readlink -f "$(command -v kubectl)")"
NODE_IP="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$CLUSTER")"
HOSTS=()
for host in dev api auth pub-sub; do HOSTS+=(--add-host "$host.$DOMAIN:127.0.0.1"); done
# Браузер открывает те же адреса, что и человек. Chromium сам ведёт *.localhost в
# loopback, поэтому внутри контейнера порт стенда пробрасываем на узел кластера.
# Сеть — кластера, а не хоста: перезапуск любого контейнера на машине меняет
# интерфейсы хоста, и Chromium обрывает загрузку страниц (ERR_NETWORK_CHANGED).
# kubectl с kubeconfig кластера — для тестов устойчивости.
docker run --rm --init --network "$CLUSTER" --ipc host "${HOSTS[@]}" \
  --user "$(id -u):$(id -g)" --sysctl net.ipv4.ip_unprivileged_port_start=0 \
  -e HOME=/tmp -e CI=1 -e E2E_LLM_MODEL="${E2E_LLM_MODEL:-}" -e E2E_STATION="$E2E_STATION" \
  -e E2E_BASE_URL="$DEV_URL" -e E2E_CORE="$API_URL" -e E2E_NAMESPACE="$NS" \
  -e KUBECONFIG=/kubeconfig -e NODE_IP="$NODE_IP" -e PORT_ON_HOST="$PORT_ON_HOST" \
  -v "$KUBECONFIG":/kubeconfig:ro -v "$KUBECTL_BIN":/usr/local/bin/kubectl:ro \
  -v "$E2E_DIR":/e2e -w /e2e "$PLAYWRIGHT_IMAGE" \
  sh -c '[ -d node_modules/@playwright/test ] || npm ci --no-audit --no-fund --loglevel=error
    node -e "const net = require(\"net\"); net.createServer((c) => { const s = net.connect(80, process.env.NODE_IP); c.pipe(s).pipe(c); c.on(\"error\", () => s.destroy()); s.on(\"error\", () => c.destroy()); }).listen(+process.env.PORT_ON_HOST, \"127.0.0.1\")" &
    exec npx playwright test "$@"' \
  playwright "$@"
