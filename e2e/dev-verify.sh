#!/usr/bin/env bash
# Быстрая проверка, что dev-стенд поднят: ядро с локальным входом (и SSO, если
# AGA_STAND_SSO=1), воркстейшны, маленькая LLM, фронт и прокси *.localhost;
# порты стенда — только на loopback. Сценариев здесь нет — они в e2e/run.sh.
# Подробно — e2e/README.md.
set -euo pipefail
cd "$(dirname "$0")/.."

SSO="${AGA_STAND_SSO:-0}"
# Инстанс = Linux-пользователь (переменные экспортирует makefile).
INSTANCE="${AGA_INSTANCE:-${INSTANCE:-$USER}}"
NAME_PREFIX="${NAME_PREFIX:-aga-${INSTANCE}}"
WS_PREFIX="${WS_PREFIX:-${NAME_PREFIX}-}"
# Порты опубликованы только на 127.0.0.1 (dev-compose.yml).
CORE="${CORE:-http://127.0.0.1:${AGA_CORE_PORT:-8080}}"
FRONT="http://127.0.0.1:${AGA_FRONT_PORT:-8081}"
PROXY_PORT="${AGA_PROXY_PORT:-80}"
# В адресе порт 80 браузер опускает — так же строит адреса стенд.
URL_PORT="$([ "$PROXY_PORT" = 80 ] || echo ":$PROXY_PORT")"
DOMAIN="${AGA_DEV_DOMAIN:-${INSTANCE}.localhost}"
DEV_HOST="dev.${DOMAIN}"
API_HOST="api.${DOMAIN}"
AUTH_HOST="auth.${DOMAIN}"
LOCAL=(--resolve "$DEV_HOST:$PROXY_PORT:127.0.0.1" --resolve "$API_HOST:$PROXY_PORT:127.0.0.1"
       --resolve "$AUTH_HOST:$PROXY_PORT:127.0.0.1")
DEV="http://$DEV_HOST$URL_PORT"
API="http://$API_HOST$URL_PORT"
AUTH="http://$AUTH_HOST$URL_PORT"

ok() { echo "$* OK"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
code() { curl -s -o /dev/null -w '%{http_code}' "${LOCAL[@]}" "$@"; }

# wait_for <секунды> <команда...> — повторяет команду раз в 2 с до успеха.
wait_for() {
  local timeout="$1"; shift
  for _ in $(seq 1 $((timeout / 2))); do
    "$@" >/dev/null 2>&1 && return 0
    sleep 2
  done
  return 1
}

if [ "$SSO" = "1" ]; then
  echo "Waiting for Keycloak realm (${AUTH_HOST})..."
  wait_for 120 sh -c "curl -s ${LOCAL[*]} $AUTH/realms/aga | grep -q '\"realm\"'" \
    || fail "Keycloak realm aga"
fi
# Ядро поднимает HTTP только после JWKS Keycloak (если SSO включён) — ждём и его.
wait_for 120 sh -c "[ \"\$(curl -s -o /dev/null -w '%{http_code}' $CORE/users)\" = 401 ]" \
  || fail "core API"

[ "$(code "$CORE/users")" = "401" ] && ok "core auth: anonymous rejected" || fail "core auth"
CFG="$(curl -fsS "$CORE/auth/config")"
echo "$CFG" | grep -q '"local_enabled":true' && ok "core auth/config: local login" || fail "core auth/config local"
if [ "$SSO" = "1" ]; then
  echo "$CFG" | grep -q '"sso_enabled":true' && ok "core auth/config: sso" || fail "core auth/config sso"
  [ "$(code "$CORE/auth/login")" = "307" ] && ok "core auth/login redirect" || fail "core auth/login"
else
  echo "$CFG" | grep -q '"sso_enabled":false' && ok "core auth/config: sso disabled" || fail "core auth/config sso disabled"
  [ "$(code "$CORE/auth/login")" = "404" ] && ok "core auth/login SSO disabled" || fail "core auth/login should be 404 without SSO"
fi
BAD_LOGIN=$(curl -s -o /dev/null -w '%{http_code}' -H 'content-type: application/json' \
  -d '{"username":"__no_such_user__","password":"wrong"}' "$CORE/auth/login")
[ "$BAD_LOGIN" = "401" ] && ok "core local login rejects bad credentials" || fail "core local login ($BAD_LOGIN)"

for ws in ws-1 ws-2; do
  name="${WS_PREFIX}${ws}"
  docker exec "$name" sh -c "test -d /work/project/.git" && ok "$name" || fail "$name"
done

# Первый pull granite4:tiny-h — ~4,2 ГБ, поэтому ждём дольше.
echo "Waiting for LLM model (ollama:granite4:tiny-h)..."
wait_for 900 sh -c "docker exec ${NAME_PREFIX}-ollama ollama list | grep -q 'granite4:tiny-h'" || fail "ollama granite4:tiny-h"
ok "ollama small LLM"

curl -fsS "$FRONT/" >/dev/null && ok "front" || fail "front"
curl -fsS "${LOCAL[@]}" "$DEV/" >/dev/null && ok "proxy ${DEV_HOST}" || fail "proxy ${DEV_HOST}"
[ "$(code "$API/users")" = "401" ] && ok "proxy ${API_HOST} (auth)" || fail "proxy ${API_HOST}"

if [ "$SSO" = "1" ]; then
  curl -s "${LOCAL[@]}" "$AUTH/realms/aga" | grep -q '"realm"' \
    && ok "proxy ${AUTH_HOST} (keycloak)" || fail "proxy ${AUTH_HOST}"
  # Вход через api.localhost: Keycloak принимает redirect_uri ядра
  # (<api>/auth/callback из realm) и отвергает чужой.
  LOGIN=$(curl -s -o /dev/null -w '%{redirect_url}' "${LOCAL[@]}" "$API/auth/login")
  [ "$(code "$LOGIN")" = "200" ] && ok "keycloak accepts core redirect_uri" || fail "keycloak redirect_uri ($LOGIN)"
  FOREIGN=$(echo "$LOGIN" | sed 's|redirect_uri=[^&]*|redirect_uri=http%3A%2F%2Fevil.example%2Fauth%2Fcallback|')
  [ "$(code "$FOREIGN")" = "400" ] && ok "keycloak rejects foreign redirect_uri" || fail "keycloak accepted foreign redirect_uri"
fi

# Порты стенда не торчат наружу: всё опубликованное — на 127.0.0.1.
EXPOSED=$(docker ps --filter label=com.docker.compose.project=aga-${INSTANCE} --format '{{.Names}} {{.Ports}}' \
  | grep -E '(0\.0\.0\.0|\[::\]|::):[0-9]+->' || true)
[ -z "$EXPOSED" ] && ok "ports bound to loopback only" || fail "ports exposed beyond loopback: $EXPOSED"
