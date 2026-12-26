#!/usr/bin/env bash
# Поднимает стенд STAND в namespace `aga-<STAND>`: права, конфиги и секреты,
# ядро, агент-рантайм, суперадмин, веб-клиент, Centrifugo, S3, станции, ingress,
# NetworkPolicy. Идемпотентен — повтор приводит стенд к манифестам. Образы уже
# должны быть собраны (infra/build.sh). Keycloak — только при SSO=1, доступ
# суперадмина ко всему кластеру — только при AGA_SUPERADMIN_CLUSTER=1.
#
# Конфиги не лежат в git: roles.yaml собирается из main/config/roles.yaml
# (infra/stand-roles.sh: centrifuge- и sso-блоки — стендовые), секреты — из .env
# (генерирует make init). Секреты попадают только в k8s Secret'ы.
#
# Плейсхолдеры манифестов: __NS__, __DOMAIN__, __APPS_HOST__, __DEV_URL__, __AUTH_URL__,
# __FRONT_SERVICE__, __IMAGE_*__, __*_CONFIG_HASH__ (хеш конфигов: сменился
# конфиг — под пересоздаётся, конфиги читаются при старте).
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/../lib.sh"
need_cluster

SSO="${SSO:-0}"
SUPERADMIN_CLUSTER="$(superadmin_cluster)"
ROLES_SRC="${AGA_ROLES_CONFIG:-$ROOT/main/config/roles.yaml}"
CORE_DIR="$ROOT/infra/k8s/core"
umask 077
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

required=(AGA_CENTRIFUGO_API_KEY AGA_CENTRIFUGO_SECRET AGA_S3_ACCESS_KEY AGA_S3_SECRET_KEY)
[ "$SSO" != 1 ] || required+=(AGA_KC_CLIENT_SECRET AGA_KC_ADMIN_PASSWORD)
for v in "${required[@]}"; do
  [ -n "${!v:-}" ] || die "$v не задан — make init (допишет секреты стенда в .env)"
done

sha16() { sha256sum | cut -c1-16; }

# Значения секретов — через файлы во временном каталоге (0700), не аргументами.
cat > "$WORK/stand.env" <<ENV
centrifugo-api-key=${AGA_CENTRIFUGO_API_KEY}
centrifugo-secret=${AGA_CENTRIFUGO_SECRET}
kc-client-secret=${AGA_KC_CLIENT_SECRET:-}
kc-admin-password=${AGA_KC_ADMIN_PASSWORD:-}
s3-access-key=${AGA_S3_ACCESS_KEY}
s3-secret-key=${AGA_S3_SECRET_KEY}
ENV
AGA_STAND_SSO="$SSO" bash "$ROOT/infra/stand-roles.sh" "$ROLES_SRC" "$AUTH_URL" > "$WORK/roles.yaml"

gen() { kubectl create "$@" --dry-run=client -o yaml; echo ---; }
{
  cat <<YAML
apiVersion: v1
kind: Namespace
metadata:
  name: $NS
  labels:
    aga/stand: $STAND
  annotations:
    aga/url: $DEV_URL
---
YAML
  # Дефолтной LLM в env нет — подключения к LLM живут в БД.
  gen configmap aga-env \
    --from-literal=AGA_FRONT_URL="$DEV_URL" \
    --from-literal=AGA_APPS_URL="$APPS_URL" \
    --from-literal=AGA_SSO="$SSO" \
    --from-literal=AGA_SUPERADMIN_CLUSTER="$SUPERADMIN_CLUSTER" \
    --from-literal=RUST_LOG="${RUST_LOG:-info}" \
    --from-literal=PORT=8080 \
    --from-literal=AGA_MAX_THREAD_DEPTH="${AGA_MAX_THREAD_DEPTH:-10}" \
    --from-literal=AGA_MAX_THREAD_MESSAGES="${AGA_MAX_THREAD_MESSAGES:-100}" \
    --from-literal=AGA_STATION_CORE_URL="http://aga.$NS.svc.cluster.local:8080"
  gen secret generic aga-stand --from-env-file="$WORK/stand.env"
  gen secret generic aga-roles --from-file=roles.yaml="$WORK/roles.yaml"
  if [ "$SSO" = 1 ]; then
    # Адреса для плейсхолдеров realm: redirect_uri ядра и post-logout origin.
    gen configmap aga-keycloak-env \
      --from-literal=AGA_KC_API_URL="$API_URL" --from-literal=AGA_KC_FRONT_URL="$DEV_URL"
    gen configmap aga-keycloak-realm --from-file=realm.json="$CORE_DIR/keycloak-realm.json"
  fi
} > "$WORK/config.yaml"

KC_HASH="$(cat "$CORE_DIR/keycloak-realm.json" "$WORK/config.yaml" | sha16)"
CENTRIFUGO_HASH="$(grep '^centrifugo-' "$WORK/stand.env" | sha16)"
CORE_HASH="$(sha16 < "$WORK/config.yaml")"

# Пока работает `make front-dev`, адрес dev. ведёт на vite, а не на образ.
FRONT_SERVICE=aga-front
if vite="$(k get service aga-front-dev -o jsonpath='{.metadata.annotations.aga/vite}' 2>/dev/null)" \
    && curl -s -o /dev/null -m 2 "$vite"; then
  FRONT_SERVICE=aga-front-dev
fi

for f in "$CORE_DIR"/*.yaml; do
  case "$(basename "$f")" in
    *keycloak*) [ "$SSO" = 1 ] || continue ;;
    *-superadmin-cluster.yaml) [ "$SUPERADMIN_CLUSTER" = 1 ] || continue ;;
  esac
  cat "$f"
  echo
  echo ---
done | sed \
  -e "s|__NS__|$NS|g" -e "s|__DOMAIN__|$DOMAIN|g" -e "s|__APPS_HOST__|$APPS_HOST|g" \
  -e "s|__DEV_URL__|$DEV_URL|g" -e "s|__AUTH_URL__|$AUTH_URL|g" \
  -e "s|__FRONT_SERVICE__|$FRONT_SERVICE|g" \
  -e "s|__IMAGE_CORE__|$(image_ref core)|g" \
  -e "s|__IMAGE_FRONT__|$(image_ref front)|g" \
  -e "s|__IMAGE_WORKSTATION__|$(image_ref workstation)|g" \
  -e "s|__CORE_CONFIG_HASH__|$CORE_HASH|g" \
  -e "s|__KEYCLOAK_CONFIG_HASH__|$KC_HASH|g" \
  -e "s|__CENTRIFUGO_CONFIG_HASH__|$CENTRIFUGO_HASH|g" > "$WORK/manifests.yaml"

echo "==> стенд '$STAND' (namespace $NS, $([ "$SSO" = 1 ] && echo 'SSO + локальный вход' || echo 'локальный вход'))"
[ "$SUPERADMIN_CLUSTER" = 0 ] || echo "==> суперадмину этого стенда открыт весь кластер (AGA_SUPERADMIN_CLUSTER=1)"
cat "$WORK/config.yaml" "$WORK/manifests.yaml" | k apply -f - | grep -v ' unchanged$' || true
[ "${PIPESTATUS[1]}" = 0 ] || die "манифесты не применились"
[ "$SSO" = 1 ] || k delete deploy/keycloak service/keycloak --ignore-not-found
[ "$SUPERADMIN_CLUSTER" = 1 ] || drop_cluster_access

# Станции, созданные суперадмином, манифесты не описывают: это его наборы. Здесь
# они только получают новый образ и поднимаются после `make down`.
for set in $(k get statefulset -l aga/station -o name); do
  k set image "$set" "workstation=$(image_ref workstation)" >/dev/null
  k scale "$set" --replicas=1 >/dev/null
done
