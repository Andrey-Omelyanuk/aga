# shellcheck shell=bash
# Параметры кластера и стенда — общие для скриптов infra/ и e2e/ (подключают
# через `source`).
#
# Кластер один на машину (minikube, профиль `aga`), стендов в нём сколько
# угодно: стенд — namespace `aga-<STAND>` со своими БД, файлами, станциями и
# адресами. Все kubectl-команды стенда идут с отдельным kubeconfig, в котором
# есть только этот кластер: чужие кластеры из ~/.kube/config (в том числе прод)
# задеть нельзя, какой бы контекст там ни был текущим.
#
# Задать можно в окружении, аргументом make (`make up STAND=x`) или в .env —
# именно в таком порядке приоритета.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

die() { echo "FAIL: $*" >&2; exit 1; }

# Переменные .env, которых нет в окружении. Файл читается построчно, а не
# исполняется: значения в нём без кавычек.
load_env() {
  local file="$ROOT/.env" line key
  [ -f "$file" ] || return 0
  while IFS= read -r line || [ -n "$line" ]; do
    [[ "$line" =~ ^[A-Za-z_][A-Za-z0-9_]*= ]] || continue
    key="${line%%=*}"
    # Её значение из .env относится не ко всякому стенду — superadmin_cluster.
    [ "$key" != AGA_SUPERADMIN_CLUSTER ] || continue
    [ -n "${!key+x}" ] || export "$key=${line#*=}"
  done < "$file"
}

# Стенд по умолчанию — из .env или имя Linux-пользователя (одну машину могут
# делить несколько человек).
default_stand() {
  local from_env=""
  [ -f "$ROOT/.env" ] && from_env="$(sed -n 's/^STAND=//p' "$ROOT/.env" | tail -1)"
  echo "${from_env:-$(id -un | tr '[:upper:]_.' '[:lower:]--')}"
}

DEFAULT_STAND="$(default_stand)"
STAND="${STAND:-$DEFAULT_STAND}"
load_env

[[ "$STAND" =~ ^[a-z0-9]([a-z0-9-]{0,38}[a-z0-9])?$ ]] \
  || die "STAND='$STAND': нужны строчные латинские буквы, цифры и дефис (до 40 знаков)"

NS="aga-$STAND"
CLUSTER="${AGA_CLUSTER:-aga}"

# Адреса стенда: dev./api./auth./pub-sub.<домен>. Свой домен (например
# `localhost` — короткий http://dev.localhost) бывает только у стенда по
# умолчанию, у остальных — <стенд>.localhost.
DOMAIN="$STAND.localhost"
if [ "$STAND" = "$DEFAULT_STAND" ]; then DOMAIN="${AGA_DEV_DOMAIN:-$DOMAIN}"; fi

# Зона публикаций: приложения открываются на *.app.<домен>. Внешний домен
# (AGA_APPS_URL) — тоже только у стенда по умолчанию: два стенда на одних хостах
# ingress не разведёт.
APPS_EXTERNAL=""
if [ "$STAND" = "$DEFAULT_STAND" ]; then APPS_EXTERNAL="${AGA_APPS_URL:-}"; fi
if [ -n "$APPS_EXTERNAL" ]; then
  APPS_EXTERNAL="${APPS_EXTERNAL%/}"
  [[ "$APPS_EXTERNAL" =~ ^https?://([a-z0-9-]+(\.[a-z0-9-]+)+)(:[0-9]+)?$ ]] \
    || die "AGA_APPS_URL='$APPS_EXTERNAL': нужен адрес с доменом и без пути, например https://apps.example.com"
  APPS_HOST="${BASH_REMATCH[1]}"
  # Всё внутри зоны — приложения: ага в ней перестал бы открываться.
  case ".dev.$DOMAIN" in
    *".$APPS_HOST") die "AGA_APPS_URL='$APPS_EXTERNAL': домен публикаций должен быть отдельным от домена стенда ($DOMAIN)" ;;
  esac
else
  APPS_HOST="app.$DOMAIN"
fi

# Открыт ли суперадмину весь кластер, а не только свой стенд. Настройка явная, и
# .env отвечает только за стенд по умолчанию: остальным её задают в команде
# (`AGA_SUPERADMIN_CLUSTER=1 make up STAND=x`). Иначе суперадмин любого тестового
# стенда мог бы удалить рабочий.
superadmin_cluster() {
  local value="${AGA_SUPERADMIN_CLUSTER:-}"
  if [ -z "$value" ] && [ "$STAND" = "$DEFAULT_STAND" ] && [ -f "$ROOT/.env" ]; then
    value="$(sed -n 's/^AGA_SUPERADMIN_CLUSTER=//p' "$ROOT/.env" | tail -1)"
  fi
  if [ "$value" = 1 ]; then echo 1; else echo 0; fi
}
# Забрать доступ ко всему кластеру: роли кластера вместе с namespace не удаляются.
drop_cluster_access() {
  kubectl delete clusterrole,clusterrolebinding "$NS-superadmin" "$NS-cluster" \
    --ignore-not-found >/dev/null
}

export KUBECONFIG="${XDG_CACHE_HOME:-$HOME/.cache}/aga/kubeconfig-$CLUSTER"

cluster_running() {
  [ "$(docker inspect -f '{{.State.Running}}' "$CLUSTER" 2>/dev/null)" = "true" ]
}

# Лимит inotify — общий на всю машину для root: по одному занимает каждый
# контейнер, ещё десятки — Kubernetes и сама система. Кончится — не стартуют
# kubelet и новые поды, сбоят и системные службы машины. По умолчанию в Linux он
# 128, это 4 стенда. Настройка системная, поэтому её меняет человек.
INOTIFY_ENOUGH=1024
inotify_limit() { cat /proc/sys/fs/inotify/max_user_instances; }
inotify_help() {
  echo "увеличьте его один раз:
  echo fs.inotify.max_user_instances=$INOTIFY_ENOUGH | sudo tee /etc/sysctl.d/60-aga.conf && sudo sysctl --system"
}

# kubeconfig берём из узла, а не из ~/.kube/config: так кластером пользуется
# любой, у кого есть доступ к Docker, а не только тот, кто его создал.
write_kubeconfig() {
  local ip
  ip="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$CLUSTER")"
  mkdir -p "$(dirname "$KUBECONFIG")"
  (umask 077 && docker exec "$CLUSTER" cat /etc/kubernetes/admin.conf \
    | sed "s|server: .*|server: https://$ip:8443|" > "$KUBECONFIG.$$")
  mv "$KUBECONFIG.$$" "$KUBECONFIG"
}

need_cluster() {
  cluster_running || die "кластер '$CLUSTER' не запущен — make cluster-up"
  write_kubeconfig
  # Порт кластера на хосте. В адресе 80 не пишем: браузер его опускает, а
  # Keycloak и CORS сравнивают адреса строкой.
  PORT_ON_HOST="$(docker port "$CLUSTER" 80/tcp | sed -n 's/^127\.0\.0\.1://p' | head -1)"
  [ -n "$PORT_ON_HOST" ] || die "порт 80 кластера '$CLUSTER' не выставлен на 127.0.0.1 — make cluster-delete cluster-up"
  URL_PORT=""
  [ "$PORT_ON_HOST" = 80 ] || URL_PORT=":$PORT_ON_HOST"
  DEV_URL="http://dev.$DOMAIN$URL_PORT"
  API_URL="http://api.$DOMAIN$URL_PORT"
  AUTH_URL="http://auth.$DOMAIN$URL_PORT"
  APPS_URL="${APPS_EXTERNAL:-http://$APPS_HOST$URL_PORT}"
}

need_stand() {
  need_cluster
  kubectl get namespace "$NS" >/dev/null 2>&1 \
    || die "стенда '$STAND' нет — make up${1:+ $1} (список: make stands)"
}

# kubectl в namespace стенда.
k() { kubectl -n "$NS" "$@"; }

# Тег образа — хеш содержимого каталога сборки. Не менялся каталог — тег тот
# же: образ не пересобирается, поды не пересоздаются. Файлы — те, что видит git
# (отслеживаемые и новые, без .gitignore): конфиг с секретами и артефакты
# сборки в образ и в хеш не попадают.
context_files() {
  (cd "$ROOT/$1" && git ls-files -z -co --exclude-standard \
    | while IFS= read -r -d '' f; do [ -f "$f" ] && printf '%s\0' "$f"; done | sort -z)
}
image_tag() {
  (cd "$ROOT/$1" && { context_files "$1" | xargs -0 sha256sum
    context_files "$1" | xargs -0 stat -c '%a %n'; }) | sha256sum | cut -c1-12
}

IMAGES=(core front workstation)
image_dir() {
  case "$1" in
    core) echo main ;;
    front) echo front ;;
    workstation) echo infra/k8s/workstation-image ;;
    # Не образ стенда: собирается только в `make speech-up`.
    voices) echo infra/k8s/llm/voices ;;
  esac
}
image_ref() { echo "aga-$1:$(image_tag "$(image_dir "$1")")"; }
