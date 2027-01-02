#!/usr/bin/env bash
# Поднимает стенд STAND в namespace `aga-<STAND>` из того же чарта, которым aga ставят
# в любой кластер (infra/chart), и добавляет к нему стендовое (stand/): имена
# моделей кластера и, при SSO=1, Keycloak. Идемпотентен — повтор приводит стенд к
# манифестам. Образы уже должны быть собраны (infra/build.sh).
#
# Чарт рендерит helm, а применяет kubectl: стенды, поднятые до чарта, helm своими не
# признал бы. Секреты — из .env (генерирует make init), попадают только в Secret
# `aga-stand`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/../lib.sh"
need_cluster

SSO="${SSO:-0}"
STAND_DIR="$ROOT/infra/k8s/stand"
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
sso-client-secret=${AGA_KC_CLIENT_SECRET:-}
kc-admin-password=${AGA_KC_ADMIN_PASSWORD:-}
s3-access-key=${AGA_S3_ACCESS_KEY}
s3-secret-key=${AGA_S3_SECRET_KEY}
ENV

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
  gen secret generic aga-stand --from-env-file="$WORK/stand.env"
  if [ "$SSO" = 1 ]; then
    # Адреса для плейсхолдеров realm: redirect_uri ядра и post-logout origin.
    gen configmap aga-keycloak-env \
      --from-literal=AGA_KC_API_URL="$API_URL" --from-literal=AGA_KC_FRONT_URL="$DEV_URL"
    gen configmap aga-keycloak-realm --from-file=realm.json="$STAND_DIR/keycloak-realm.json"
  fi
} > "$WORK/config.yaml"
# Сменились секреты или realm (Keycloak заведёт новые ключи) — поды пересоздаются.
CONFIG_HASH="$(sha16 < "$WORK/config.yaml")"

SSO_ON=false
[ "$SSO" != 1 ] || SSO_ON=true
cat > "$WORK/values.yaml" <<YAML
domain: $DOMAIN
hosts: {web: dev.$DOMAIN}
scheme: http
port: "${URL_PORT#:}"
ingress:
  className: nginx
  tls: {enabled: false}
apps:
  url: $APPS_URL
  ingress:
    tls: {enabled: false}
images:
  core: $(image_ref core)
  front: $(image_ref front)
  workstation: $(image_ref workstation)
secrets:
  existingSecret: aga-stand
  checksum: $CONFIG_HASH
sso:
  enabled: $SSO_ON
  issuer: $AUTH_URL/realms/aga
  internalIssuer: http://keycloak:8080/realms/aga
  syncUsers: true
# Размеры томов после создания не меняются: эти — с первых стендов.
persistence: {size: 1Gi}
s3: {size: 2Gi}
# Общая речь кластера (make speech-up).
speech:
  url: http://whisper:8000/v1
  model: deepdml/faster-whisper-large-v3-turbo-ct2
# Голос, который читает, пока админ не выбрал другой: у него свободная лицензия и
# отвечает он быстро.
narrator:
  url: http://voices:8000/v1
  model: voices
  voice: ru_ekaterina
logLevel: "${RUST_LOG:-info}"
threads:
  maxDepth: ${AGA_MAX_THREAD_DEPTH:-10}
  maxMessages: ${AGA_MAX_THREAD_MESSAGES:-100}
YAML
helm template aga "$ROOT/infra/chart" --namespace "$NS" --no-hooks -f "$WORK/values.yaml" \
  > "$WORK/manifests.yaml" || die "чарт не собрался"

for f in "$STAND_DIR"/*.yaml; do
  case "$(basename "$f")" in
    *keycloak*) [ "$SSO" = 1 ] || continue ;;
  esac
  echo ---
  sed -e "s|__DOMAIN__|$DOMAIN|g" -e "s|__AUTH_URL__|$AUTH_URL|g" \
    -e "s|__KEYCLOAK_CONFIG_HASH__|$CONFIG_HASH|g" "$f"
done >> "$WORK/manifests.yaml"

echo "==> стенд '$STAND' (namespace $NS, $([ "$SSO" = 1 ] && echo 'SSO + локальный вход' || echo 'локальный вход'))"
# До новых подов: прежний рантайм отвечал бы в чате настроек рядом с новым.
drop_superadmin
cat "$WORK/config.yaml" "$WORK/manifests.yaml" | k apply -f - | grep -v ' unchanged$' || true
[ "${PIPESTATUS[1]}" = 0 ] || die "манифесты не применились"
[ "$SSO" = 1 ] || k delete deploy/keycloak service/keycloak ingress/keycloak --ignore-not-found
# Остались от стендов, поднятых до чарта.
k delete configmap/aga-env secret/aga-roles --ignore-not-found

# Пока работает `make front-dev`, адрес dev. ведёт на vite, а не на образ.
if vite="$(k get service aga-front-dev -o jsonpath='{.metadata.annotations.aga/vite}' 2>/dev/null)" \
    && curl -s -o /dev/null -m 2 "$vite"; then
  front_backend aga-front-dev
fi

# Станции, поднятые отдельно (`make station-add`), манифесты не описывают. Здесь они
# только получают новый образ и поднимаются после `make down`: файлы, предел памяти и
# остальные настройки — те, с которыми их подняли.
for set in $(k get statefulset -l aga/station -o name); do
  k set image "$set" "workstation=$(image_ref workstation)" >/dev/null
  k scale "$set" --replicas=1 >/dev/null
done
