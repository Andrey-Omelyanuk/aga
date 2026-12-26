#!/usr/bin/env bash
# Проверка поднятого стенда STAND (make verify): всё отвечает по своим адресам,
# станции и рантайм изолированы так, как обещает infra/k8s/AGENTS.md. Стенд не
# меняет — можно гонять на рабочем. Сценарии пользователя — e2e/run.sh.
# Подробно — e2e/README.md.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/../infra/lib.sh"
need_stand

ok() { echo "ok    $*"; }
FAILED=0
fail() { echo "FAIL  $*" >&2; FAILED=1; }
check() { local what="$1"; shift; if "$@" >/dev/null 2>&1; then ok "$what"; else fail "$what"; fi; }
# Ingress узнаёт о новом поде на секунды позже, чем под готов.
soon() { for _ in $(seq 15); do "$@" && return 0; sleep 1; done; return 1; }
refuse() { local what="$1"; shift; if "$@" >/dev/null 2>&1; then fail "$what"; else ok "$what"; fi; }

# ОС не резолвит *.localhost (это делает браузер) — адреса подставляем сами.
RESOLVE=()
for host in dev api auth pub-sub; do RESOLVE+=(--resolve "$host.$DOMAIN:$PORT_ON_HOST:127.0.0.1"); done
web() { curl -s -m 10 "${RESOLVE[@]}" "$@"; }
code() { web -o /dev/null -w '%{http_code}' "$@"; }
answers() { [ "$(code "${@:2}")" = "$1" ]; }

echo "== стенд '$STAND' — $DEV_URL"
for r in $(k get deploy,statefulset -o name); do
  check "$r готов" k rollout status "$r" --timeout=60s
done

echo "== адреса"
spa() { web -f "$DEV_URL/" | grep -q '<main\|id="root"\|/src/main'; }
check "SPA отвечает" soon spa
check "API без токена — 401" soon answers 401 "$API_URL/users"
check "API с чужим токеном — 401" answers 401 -H "Authorization: Bearer invalid.token.x" "$API_URL/users"
check "неверный пароль — 401" answers 401 -H 'content-type: application/json' \
  -d '{"username":"__no_such_user__","password":"wrong"}' "$API_URL/auth/login"
check "Centrifugo отвечает" soon answers 200 "http://pub-sub.$DOMAIN$URL_PORT/health"
allows() { web -D- -o /dev/null -H "Origin: $1" "$API_URL/users" | grep -qiF "access-control-allow-origin: $1"; }
check "CORS пускает SPA стенда" allows "$DEV_URL"
refuse "CORS не пускает чужой адрес" allows "http://evil.example"
# Зона публикаций: её хосты ведут в ядро, но API по ним не отвечает.
no_app() { curl -s -m 10 --resolve "$1:$PORT_ON_HOST:127.0.0.1" "http://$1$URL_PORT$2" | grep -q 'ничего не опубликовано'; }
check "публикации: неизвестное имя — «ничего не опубликовано»" soon no_app "no-such-app.$APPS_HOST" /
check "публикации: API ага по их адресу нет" no_app "no-such-app.$APPS_HOST" /healthz
loopback_only() { ! docker port "$CLUSTER" | grep -v ' -> 127\.0\.0\.1:' | grep -q .; }
check "порты кластера — только на loopback" loopback_only

config="$(web -f "$API_URL/auth/config")"
if k get deploy/keycloak >/dev/null 2>&1; then
  echo "== SSO"
  check "SSO включён" jq -e .sso_enabled <<< "$config"
  login="$(web -o /dev/null -w '%{redirect_url}' "$API_URL/auth/login")"
  check "Keycloak принимает redirect_uri ядра" answers 200 "$login"
  foreign="$(sed 's|redirect_uri=[^&]*|redirect_uri=http%3A%2F%2Fevil.example%2Fauth%2Fcallback|' <<< "$login")"
  check "Keycloak отвергает чужой redirect_uri" answers 400 "$foreign"
else
  check "SSO выключен" jq -e '.local_enabled and (.sso_enabled | not)' <<< "$config"
fi

echo "== станции"
probe() { # проверки одной станции: запускаются параллельно, вывод — по порядку
  local pod="$1"
  in_pod() { k exec "$pod" -- "$@"; }
  check "$pod: рабочая папка и свой Docker" in_pod sh -c 'test -d /work/project/.git && docker info'
  refuse "$pod: окружение станции меняет только root" in_pod su -s /bin/sh aga -c 'test -w /etc/aga || test -w /etc/aga/env'
  refuse "$pod: токена API кластера нет" in_pod test -e /var/run/secrets/kubernetes.io/serviceaccount/token
  check "$pod: ядро доступно (git и файлы проектов)" in_pod nc -z -w 3 "aga.$NS.svc.cluster.local" 8080
  refuse "$pod: Centrifugo закрыт" in_pod nc -z -w 3 "centrifugo.$NS.svc.cluster.local" 8000
  refuse "$pod: хранилище файлов закрыто" in_pod nc -z -w 3 "s3.$NS.svc.cluster.local" 9000
  refuse "$pod: API кластера закрыт" in_pod nc -z -w 3 kubernetes.default.svc.cluster.local 443
  # Приложение станции видит только ядро: слушаем порт и стучимся с двух подов.
  in_pod timeout 20 nc -lk -p 39999 -e true >/dev/null 2>&1 &
  reach() { k exec "deploy/$1" -- bash -c "exec 3<>/dev/tcp/$pod.ws.$NS.svc.cluster.local/39999" ; }
  check "$pod: порт приложения открыт ядру" soon reach aga-core
  refuse "$pod: порт приложения закрыт остальным подам" timeout 5 kubectl -n "$NS" exec deploy/aga-agent -- \
    bash -c "exec 3<>/dev/tcp/$pod.ws.$NS.svc.cluster.local/39999"
  check "$pod: интернет доступен" in_pod nc -z -w 5 registry-1.docker.io 443
  exit "$FAILED"
}
pids=(); logs=()
for pod in $(k get pods -l app=aga-workstation -o jsonpath='{.items[*].metadata.name}'); do
  log="$(mktemp)"; logs+=("$log")
  (probe "$pod") > "$log" 2>&1 & pids+=($!)
done
[ ${#pids[@]} -gt 0 ] || fail "станций нет"
for i in "${!pids[@]}"; do
  wait "${pids[$i]}" || FAILED=1
  cat "${logs[$i]}"; rm -f "${logs[$i]}"
done

echo "== права в кластере"
for deploy in aga-core aga-agent; do
  check "$deploy выполняет команды на станции" \
    k exec "deploy/$deploy" -- kubectl exec ws-1 -- true
  for verb in create delete; do
    refuse "$deploy не может $verb pods" k exec "deploy/$deploy" -- kubectl auth can-i "$verb" pods
  done
  refuse "$deploy не читает секреты" k exec "deploy/$deploy" -- kubectl auth can-i get secrets
  refuse "$deploy не видит соседние стенды" k exec "deploy/$deploy" -- kubectl auth can-i create pods/exec -n default
done

echo "== суперадмин"
# Оболочка — где идут команды модели, рантайм — под его собственной учёткой.
shell() { k exec deploy/aga-cluster -- "$@"; }
runtime() { k exec deploy/aga-superadmin -- "$@"; }
check "оболочка выполняет команды в кластере" shell kubectl get pods
check "оболочка поднимает и меняет ресурсы" shell kubectl auth can-i create statefulsets
for data in persistentvolumeclaims statefulsets secrets; do
  refuse "оболочка не удаляет $data" shell kubectl auth can-i delete "$data"
  check "рантайм удаляет $data (по согласию человека)" runtime kubectl auth can-i delete "$data"
done
check "рантайм выполняет команды на станции" runtime kubectl exec ws-1 -- true
refuse "в оболочке нет БД aga" shell test -e /var/lib/aga/trace.db
whole="$(k get configmap aga-env -o jsonpath='{.data.AGA_SUPERADMIN_CLUSTER}')"
if [ "$whole" = 1 ]; then
  check "открыт весь кластер (AGA_SUPERADMIN_CLUSTER=1)" shell kubectl auth can-i create pods -n default
  refuse "и в нём оболочка данных не удаляет" shell kubectl auth can-i delete namespaces
else
  for who in shell runtime; do
    refuse "$who: соседние стенды закрыты" "$who" kubectl auth can-i get pods -n default
    # Запросом, а не can-i: тот проверил бы узлы внутри namespace и ошибся.
    refuse "$who: ресурсы кластера закрыты" "$who" kubectl get nodes
  done
fi

[ "$FAILED" = 0 ] || die "проверка стенда '$STAND' не прошла"
echo "==> стенд '$STAND' в порядке"
