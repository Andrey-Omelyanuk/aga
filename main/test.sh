#!/usr/bin/env bash
# Тесты ядра в нескольких процессах: в одном потоки тестов ждут друг друга на
# памяти процесса, и почти половина времени уходит в ядро Linux. Тесты раскладываются
# по процессам из полного списка — новый модуль дописывать сюда не нужно.
#
# Usage: bash main/test.sh   (AGA_TEST_PROCS — сколько процессов)
# Один тест или модуль быстрее так: cd main && cargo test <имя>
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

BIN="$("${CARGO:-cargo}" test --no-run --message-format=json-render-diagnostics \
  | jq -r 'select(.executable != null and .profile.test) | .executable')"
CPUS="$(nproc)"
PROCS="${AGA_TEST_PROCS:-$(((CPUS + 2) / 3))}"
THREADS=$(((CPUS + PROCS - 1) / PROCS))

LOGS="$(mktemp -d)"
trap 'rm -rf "$LOGS"' EXIT
"$BIN" --list --format terse | sed -n 's/: test$//p' > "$LOGS/all"
TOTAL="$(wc -l < "$LOGS/all")"

pids=()
for ((i = 0; i < PROCS; i++)); do
  # Через один: тяжёлые тесты стоят в списке рядом.
  mapfile -t names < <(awk -v n="$PROCS" -v i="$i" 'NR % n == i' "$LOGS/all")
  # Без имён бинарь запустил бы все тесты.
  [ "${#names[@]}" -gt 0 ] || continue
  "$BIN" --test-threads "$THREADS" --exact "${names[@]}" > "$LOGS/$i.log" 2>&1 & pids+=("$!:$i")
done

rc=0
for pid in "${pids[@]}"; do
  if ! wait "${pid%%:*}"; then
    rc=1
    # Прошедшие тесты в выводе упавшего процесса только мешают.
    grep -vE '^test .* \.\.\. (ok|ignored.*)$' "$LOGS/${pid##*:}.log" >&2 || true
  fi
done

read -r passed failed ignored < <(cat "$LOGS"/*.log | awk '/^test result:/ {
  for (i = 2; i <= NF; i++) { if ($i == "passed;") p += $(i-1); if ($i == "failed;") f += $(i-1); if ($i == "ignored;") g += $(i-1) }
} END { print p + 0, f + 0, g + 0 }')
echo "Тестов $TOTAL: прошло $passed, упало $failed, пропущено $ignored (процессов $PROCS)"
if [ $((passed + failed + ignored)) -ne "$TOTAL" ]; then
  echo "FAIL: выполнились не все тесты" >&2
  rc=1
fi
exit "$rc"
