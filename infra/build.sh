#!/usr/bin/env bash
# Образы стенда (core, front, workstation) — сборка прямо в Docker узла
# кластера: загружать их туда отдельно не нужно. Тег — хеш содержимого (lib.sh),
# поэтому неизменившийся образ пропускается. Образы собираются параллельно.
#
# Usage: bash infra/build.sh [core|front|workstation|voices ...]   (без аргументов —
# все, кроме voices: он не стенда, а кластера — make speech-up)
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
need_cluster

# Ядро для стенда — без LTO и с инкрементальной сборкой: иначе каждая правка
# компилируется минутами.
FAST_CORE=(--build-arg CARGO_PROFILE_RELEASE_LTO=off
  --build-arg CARGO_PROFILE_RELEASE_OPT_LEVEL=1
  --build-arg CARGO_PROFILE_RELEASE_INCREMENTAL=true)

build_one() {
  local name="$1" dir ref log args=()
  [ "$name" != core ] || args=("${FAST_CORE[@]}")
  dir="$(image_dir "$name")"
  ref="$(image_ref "$name")"
  if docker exec "$CLUSTER" docker image inspect "$ref" >/dev/null 2>&1; then
    echo "==> $ref — уже собран"
    return 0
  fi
  echo "==> $ref — сборка"
  log="$(mktemp)"
  # Контекст — ровно те файлы, по которым посчитан тег.
  if context_files "$dir" | tar -C "$ROOT/$dir" --null -T - -c \
      | docker exec -i "$CLUSTER" docker buildx build --progress=plain "${args[@]}" -t "$ref" - > "$log" 2>&1 \
      && docker exec "$CLUSTER" docker image inspect "$ref" >/dev/null 2>&1; then
    echo "==> $ref — готов"
    rm -f "$log"
  else
    tail -60 "$log" >&2
    echo "FAIL: $ref не собрался, лог: $log" >&2
    return 1
  fi
}

[ $# -gt 0 ] || set -- "${IMAGES[@]}"
# Прервали (Ctrl+C) — останавливаем сборку и в узле: сама она не остановится и
# держала бы кеш, которого ждёт следующая.
stop_builds() {
  for name in "$@"; do docker exec "$CLUSTER" pkill -f "buildx build .*$(image_ref "$name")" || true; done
  exit 130
}
trap 'stop_builds "$@"' INT TERM

pids=()
for name in "$@"; do
  [ -n "$(image_dir "$name")" ] || die "нет такого образа: $name (есть: ${IMAGES[*]})"
  build_one "$name" & pids+=($!)
done
rc=0
for pid in "${pids[@]}"; do wait "$pid" || rc=1; done
exit "$rc"
