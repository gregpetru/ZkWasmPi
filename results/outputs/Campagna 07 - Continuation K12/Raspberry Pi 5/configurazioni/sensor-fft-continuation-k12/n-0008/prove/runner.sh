#!/usr/bin/env bash
set -euo pipefail
TASK_ROOT=${LOW_K_CLI_TASK_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}
ID=${1:?Usage: bash scripts/run-experimental-cli.sh new-run-id CLI_ARGS... (@run becomes the new artifact directory)}
shift
[[ "$ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
RUN="$TASK_ROOT/logs/$ID"
if [[ ${LOW_K_CLI_SNAPSHOT:-} != "$RUN" ]]; then
  mkdir "$RUN"
  cp "$0" "$RUN/runner.sh"
  export LOW_K_CLI_TASK_ROOT="$TASK_ROOT" LOW_K_CLI_SNAPSHOT="$RUN"
  exec bash "$RUN/runner.sh" "$ID" "$@"
fi
printf 'preparing\n' > "$RUN/status"
finish() {
  local rc=$?
  printf '%s\n' "$rc" > "$RUN/exit_code"
  date -Iseconds > "$RUN/finished_at"
  if ((rc==0)); then printf 'passed\n' > "$RUN/status"
  elif ((rc==3)); then printf 'partial\n' > "$RUN/status"
  else printf 'failed\n' > "$RUN/status"; fi
}
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
exec 9>"$TASK_ROOT/component-tests.lock"
flock -n 9 || { echo 'Another experimental run is active' >&2; exit 2; }
export RAYON_NUM_THREADS=4
cd "$TASK_ROOT"
CMD=("$TASK_ROOT/target/release/zkwasm-banked-experimental")
for ARG in "$@"; do
  if [[ "$ARG" == @run ]]; then CMD+=("$RUN/artifacts"); else CMD+=("$ARG"); fi
done
{
  date -Iseconds
  uname -a
  tr -d '\0' < /proc/device-tree/model
  printf '\n'
  cat /sys/class/thermal/thermal_zone0/temp
  shasum -a 256 target/release/zkwasm-banked-experimental engine/Cargo.lock
  rg --files engine/crates/zkwasm/src engine/crates/specs/src | sort | xargs shasum -a 256
} > "$RUN/environment.log" 2>&1
printf '%q ' "${CMD[@]}" > "$RUN/command.log"
printf '\n' >> "$RUN/command.log"
printf 'running\n' > "$RUN/status"
set +e
/usr/bin/time -v -o "$RUN/resources.log" "${CMD[@]}" > "$RUN/cli.log" 2>&1
RC=$?
set -e
tail -25 "$RUN/cli.log"
exit "$RC"
