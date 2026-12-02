#!/usr/bin/env bash
# Isolated repeat of the original campaign; no circuit, profiler or OS changes.
set -euo pipefail
BASE=/home/debian/zkwasm-bench
RUN_ID=${1:?Usage: bash run-pizero-phase-memory-recheck.sh new-run-id}
[[ "$RUN_ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
SCRIPTS=$(cd "$(dirname "$0")" && pwd)
CAMPAIGN="$BASE/campaigns/$RUN_ID/pizero2"
CONTROL="$CAMPAIGN/control"
CLI="$BASE/bin/zkwasm-cli-low-k-checked-profile"
RUNNER="$BASE/project/scripts/raspberry/run-phase-memory-campaign.sh"
PROFILER="$BASE/project/scripts/raspberry/profile-process-memory.py"
MONITOR="$SCRIPTS/monitor-memory-diagnostics.py"

# Coordinate with the old deterministic launcher, and with this diagnostic run.
exec 9>"$BASE/locks/deterministic-pizero2.lock"
flock -n 9 || { echo 'Another deterministic campaign holds the node lock'; exit 2; }
exec 8>"$BASE/locks/phase-memory-pizero2.lock"
flock -n 8 || { echo 'Another RAM diagnostic campaign holds the node lock'; exit 2; }

python3 - <<'PY'
from pathlib import Path
active = []
for proc in Path('/proc').iterdir():
    if not proc.name.isdigit():
        continue
    try:
        name = (proc / 'comm').read_text().strip()
        if name.startswith('zkwasm-cli') or name in ('cargo', 'rustc'):
            active.append((proc.name, name))
    except OSError:
        pass
if active:
    raise SystemExit(f'Refusing to overlap active proof/build processes: {active}')
PY

check_hash() {
  local expected=$1 path=$2
  printf '%s  %s\n' "$expected" "$path" | sha256sum -c -
}
check_hash 027225bd73d27b213b0a83c228ba1e7ebab501fa5132f230dfa85d7cb105c9c1 "$CLI"
check_hash 7671faf809998e7a930344bff171868a6bfb5861470c6237702dd3002ddee53c "$RUNNER"
check_hash 6977f4d92c17ef55385627dd36fb27bf5ca30ef30fe66b51d5663488ee0bb942 "$PROFILER"
test -s "$MONITOR"
test -s "$BASE/params/deterministic-v1/K12.params"

mkdir -p "$BASE/campaigns/$RUN_ID"
mkdir "$CAMPAIGN" # Fail closed if this run ID already exists.
mkdir "$CONTROL" "$CONTROL/scripts"
cp "$RUNNER" "$PROFILER" "$MONITOR" "$0" "$CONTROL/scripts/"
MONITOR_PID=
finish() {
  local rc=$?
  trap - EXIT
  if [[ -n "$MONITOR_PID" ]]; then
    kill -TERM "$MONITOR_PID" 2>/dev/null || true
    wait "$MONITOR_PID" 2>/dev/null || true
  fi
  printf '%s\n' "$rc" > "$CONTROL/launcher.exit_code"
  if (( rc == 0 )); then printf 'complete\n' > "$CONTROL/wrapper.status";
  else printf 'failed\n' > "$CONTROL/wrapper.status"; fi
  date -Is > "$CONTROL/finished_at"
  exit "$rc"
}
trap finish EXIT
printf '%s\n' "$$" > "$CONTROL/launcher.pid"
date -Is > "$CONTROL/started_at"
{
  hostname; date -Is; uname -a; uptime; free -m; df -h "$BASE"
  cat /proc/swaps /proc/sys/vm/swappiness
  cat /sys/devices/system/cpu/cpufreq/policy0/scaling_governor
  vcgencmd get_throttled || true
  vcgencmd measure_temp || true
  ps -eo pid,etime,pcpu,pmem,comm --sort=-pcpu | head -25 || true
} > "$CONTROL/environment-before.log" 2>&1
sha256sum "$CLI" "$BASE/params/deterministic-v1/K12.params" \
  "$BASE"/workloads/phase-memory-v1/*.wasm "$CONTROL"/scripts/* \
  > "$CONTROL/artifacts.sha256"
printf '%s\n' 'node=pizero2' 'k=12' 'repetitions=10' 'threads=4' \
  'profiler_interval=0.1' 'diagnostic_interval=1' \
  'baseline=phase-memory-5workloads-2x-20261019-v1' \
  'order=workload-major within each block' 'cpu_bound_public_work_factor=2' \
  'control_block=r001-r002,no extra monitor' \
  'diagnostic_block=r003-r010,with extra monitor' \
  'os_tuning=unchanged' > "$CONTROL/protocol.env"

# Unchanged runner and profiler, same Wasm/input/params paths as the old run.
export ZKWASM_BENCH_ROOT="$BASE" ZKWASM_CHECKED_CLI="$CLI"
export ZKWASM_MEMORY_PROFILER="$CONTROL/scripts/profile-process-memory.py"
export ZKWASM_WORKLOAD_DIR="$BASE/workloads/phase-memory-v1"
export ZKWASM_PARAMS_ROOT="$BASE/params/deterministic-v1"
export ZKWASM_K_VALUES=12 ZKWASM_REPETITIONS=10 ZKWASM_RAYON_THREADS=4
export ZKWASM_MEMORY_INTERVAL=0.1
# First reproduce the old two-repeat protocol with NO extra resident monitor.
printf 'running_control_block\n' > "$CONTROL/wrapper.status"
ZKWASM_REPETITIONS=2 bash "$CONTROL/scripts/run-phase-memory-campaign.sh" pizero2 "$RUN_ID"
date -Is > "$CONTROL/control-block-finished_at"
printf 'running_diagnostic_block\n' > "$CONTROL/wrapper.status"
python3 "$CONTROL/scripts/monitor-memory-diagnostics.py" \
  --output "$CONTROL/system-diagnostics.jsonl" \
  --status "$CONTROL/campaign.status" &
MONITOR_PID=$!
sleep 2
kill -0 "$MONITOR_PID"
test -s "$CONTROL/system-diagnostics.jsonl"
# Existing complete markers skip r001/r002; only eight more runs per workload.
bash "$CONTROL/scripts/run-phase-memory-campaign.sh" pizero2 "$RUN_ID"
kill -0 "$MONITOR_PID" || { echo 'Diagnostics monitor died; investigate log'; exit 1; }
{
  date -Is; free -m; vcgencmd get_throttled; vcgencmd measure_temp
} > "$CONTROL/environment-after.log" 2>&1
sha256sum -c "$CONTROL/artifacts.sha256" > "$CONTROL/artifacts-check-after.log"
echo "Finished $RUN_ID. Keep this diagnostic batch separate from the baseline."
