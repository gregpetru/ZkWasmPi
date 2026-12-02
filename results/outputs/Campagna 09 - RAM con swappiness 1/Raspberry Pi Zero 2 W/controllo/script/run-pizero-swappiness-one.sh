#!/usr/bin/env bash
# Two repetitions per workload, original profiler, only swappiness is changed.
set -euo pipefail
BASE=/home/debian/zkwasm-bench
# Called by systemd only after all campaign processes have stopped. Do nothing
# if preflight failed or the wrapper already restored the value successfully.
if [[ "${1:-}" == --restore ]]; then
  RESTORE_ID=${2:?Missing restore run ID}
  [[ "$RESTORE_ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
  RESTORE_CONTROL="$BASE/campaigns/$RESTORE_ID/pizero2/control"
  if [[ -f "$RESTORE_CONTROL/swappiness.change-requested" && ! -f "$RESTORE_CONTROL/swappiness.restored" ]]; then
    RESTORE_VALUE=$(cat "$RESTORE_CONTROL/swappiness.original")
    [[ "$RESTORE_VALUE" =~ ^[0-9]+$ && "$RESTORE_VALUE" -le 200 ]] || exit 2
    sudo -n /usr/sbin/sysctl -w "vm.swappiness=$RESTORE_VALUE" > "$RESTORE_CONTROL/swappiness-fallback-restore.log" 2>&1
    [[ "$(cat /proc/sys/vm/swappiness)" == "$RESTORE_VALUE" ]]
    printf '%s\n' "$RESTORE_VALUE" > "$RESTORE_CONTROL/swappiness.restored"
  fi
  exit 0
fi
RUN_ID=${1:?Usage: bash run-pizero-swappiness-one.sh new-run-id expected-original-swappiness}
EXPECTED_ORIGINAL=${2:?Missing expected original swappiness}
[[ "$RUN_ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
[[ "$EXPECTED_ORIGINAL" =~ ^[0-9]+$ ]] || exit 2
MODEL=$(tr -d '\000' < /proc/device-tree/model)
[[ "$MODEL" == *'Raspberry Pi Zero 2 W'* ]] || { echo 'Pi Zero 2 W only'; exit 2; }
CLI="$BASE/bin/zkwasm-cli-low-k-checked-profile"
RUNNER="$BASE/project/scripts/raspberry/run-phase-memory-campaign.sh"
PROFILER="$BASE/project/scripts/raspberry/profile-process-memory.py"
CAMPAIGN="$BASE/campaigns/$RUN_ID/pizero2"
CONTROL="$CAMPAIGN/control"
exec 9>"$BASE/locks/deterministic-pizero2.lock"
flock -n 9 || { echo 'Node campaign lock busy'; exit 2; }
exec 8>"$BASE/locks/phase-memory-pizero2.lock"
flock -n 8 || { echo 'Memory campaign lock busy'; exit 2; }
sudo -n true
ORIGINAL=$(cat /proc/sys/vm/swappiness)
[[ "$ORIGINAL" == "$EXPECTED_ORIGINAL" ]] || { echo 'Original swappiness changed; abort'; exit 2; }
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
    raise SystemExit(f'Existing proof/build processes: {active}')
PY
check_hash() { printf '%s  %s\n' "$1" "$2" | sha256sum -c -; }
check_hash 027225bd73d27b213b0a83c228ba1e7ebab501fa5132f230dfa85d7cb105c9c1 "$CLI"
check_hash 7671faf809998e7a930344bff171868a6bfb5861470c6237702dd3002ddee53c "$RUNNER"
check_hash 6977f4d92c17ef55385627dd36fb27bf5ca30ef30fe66b51d5663488ee0bb942 "$PROFILER"
check_hash b317b67ee251f93a2e0d94dcfa0697f39328c384becb10d3ca06361e1a1bc69b "$BASE/params/deterministic-v1/K12.params"
check_hash 0b74d6b875cae35b6287b857caca51aad9f59990b900f9a4cf68b42d8585e42a "$BASE/workloads/phase-memory-v1/cpu-bound-alu.wasm"
check_hash 7124661d7870bafebdf01f843427e11f6e575b5b7ff01965523ca8df0628ac1f "$BASE/workloads/phase-memory-v1/dual-sensor-fusion.wasm"
check_hash b1a9942caa2bed65e3fa978e0d9348fd05045f34d0750320de09b5236b80d8fb "$BASE/workloads/phase-memory-v1/sensor-fft-8.wasm"
check_hash cb3ec137ba6a0da71eb58b263b6b0154eb21a7a82effe83445240f9fd79eeec6 "$BASE/workloads/phase-memory-v1/temperature-base.wasm"
check_hash 16f7efa3fde98e02f42b277c99f085073f1a0a3deb10d54628a602f3ff08ce93 "$BASE/workloads/phase-memory-v1/temperature-preprocess.wasm"
mkdir -p "$BASE/campaigns/$RUN_ID"
mkdir "$CAMPAIGN" # Never reuse or overwrite an existing run.
mkdir "$CONTROL" "$CONTROL/scripts"
cp "$RUNNER" "$PROFILER" "$0" "$CONTROL/scripts/"
exec >> "$CONTROL/launcher.log" 2>&1
CHANGED=0
snapshot() {
  date -Is; uname -a; uptime; free -m
  printf 'swappiness='; cat /proc/sys/vm/swappiness
  cat /proc/swaps
  for path in /sys/block/zram0/mm_stat /sys/block/zram0/bd_stat \
    /sys/block/zram0/backing_dev /sys/block/zram0/comp_algorithm \
    /sys/devices/system/cpu/cpufreq/policy0/scaling_governor; do
    printf '%s: ' "$path"; cat "$path" 2>/dev/null || true
  done
  vcgencmd get_throttled || true
  vcgencmd measure_temp || true
}
finish() {
  local rc=$?
  trap - EXIT
  set +e
  snapshot > "$CONTROL/environment-end-before-restore.log" 2>&1
  if (( CHANGED )); then
    sudo -n /usr/sbin/sysctl -w "vm.swappiness=$ORIGINAL" > "$CONTROL/swappiness-restore.log" 2>&1
    if [[ "$(cat /proc/sys/vm/swappiness)" != "$ORIGINAL" ]]; then
      printf 'restore_failed\n' > "$CONTROL/wrapper.status"
      rc=1
    else
      printf '%s\n' "$ORIGINAL" > "$CONTROL/swappiness.restored"
    fi
  fi
  if (( rc == 0 )); then printf 'complete\n' > "$CONTROL/wrapper.status";
  elif [[ ! -s "$CONTROL/wrapper.status" ]] || ! grep -q '^restore_failed$' "$CONTROL/wrapper.status"; then
    printf 'failed\n' > "$CONTROL/wrapper.status"
  fi
  printf '%s\n' "$rc" > "$CONTROL/launcher.exit_code"
  date -Is > "$CONTROL/finished_at"
  exit "$rc"
}
trap finish EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
printf '%s\n' "$$" > "$CONTROL/launcher.pid"
printf '%s\n' "$ORIGINAL" > "$CONTROL/swappiness.original"
date -Is > "$CONTROL/started_at"
printf 'preflight\n' > "$CONTROL/wrapper.status"
snapshot > "$CONTROL/environment-before.log" 2>&1
sha256sum "$CLI" "$BASE/params/deterministic-v1/K12.params" \
  "$BASE"/workloads/phase-memory-v1/*.wasm "$CONTROL"/scripts/* > "$CONTROL/artifacts.sha256"
printf '%s\n' 'node=pizero2' 'k=12' 'repetitions=2' 'total_proofs=10' 'threads=4' \
  'target_swappiness=1' "original_swappiness=$ORIGINAL" \
  'profiler_interval=0.1' 'extra_monitor=none' 'writeback_counters=start_and_end' \
  'cpu_bound_work_factor=2' 'swap_not_disabled=true' 'other_tuning=unchanged' \
  'baseline=phase-memory-5workloads-10x-20261023-v2:r001-r002' \
  > "$CONTROL/protocol.env"
CHANGED=1
date -Is > "$CONTROL/swappiness.change-requested"
sudo -n /usr/sbin/sysctl -w vm.swappiness=1 > "$CONTROL/swappiness-apply.log"
[[ "$(cat /proc/sys/vm/swappiness)" == 1 ]]
snapshot > "$CONTROL/environment-active.log" 2>&1
printf 'running_swappiness_1\n' > "$CONTROL/wrapper.status"
export ZKWASM_BENCH_ROOT="$BASE" ZKWASM_CHECKED_CLI="$CLI"
export ZKWASM_MEMORY_PROFILER="$CONTROL/scripts/profile-process-memory.py"
export ZKWASM_WORKLOAD_DIR="$BASE/workloads/phase-memory-v1"
export ZKWASM_PARAMS_ROOT="$BASE/params/deterministic-v1"
export ZKWASM_K_VALUES=12 ZKWASM_REPETITIONS=2 ZKWASM_RAYON_THREADS=4
export ZKWASM_MEMORY_INTERVAL=0.1
bash "$CONTROL/scripts/run-phase-memory-campaign.sh" pizero2 "$RUN_ID"
[[ "$(cat /proc/sys/vm/swappiness)" == 1 ]] || { echo 'Swappiness changed unexpectedly'; exit 1; }
[[ "$(find "$CAMPAIGN/runs" -name complete.marker | wc -l)" -eq 10 ]]
sha256sum -c "$CONTROL/artifacts.sha256" > "$CONTROL/artifacts-check-after.log"
echo 'All 10 proof/verify repetitions completed. Restoring swappiness on exit.'
