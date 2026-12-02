#!/usr/bin/env bash
# Run the Pi Zero FFT scaling campaign at swappiness=1 and restore its prior value.
set -uo pipefail

BASE=/home/debian/zkwasm-bench
RUNNER="$BASE/project/scripts/raspberry/run-fft-low-k-checked-scaling-v2.sh"
RUN_ID="${1:?unique run ID required}"
EXPECTED_ORIGINAL="${2:?expected starting swappiness required}"
NODE=pizero2
CAMPAIGN="$BASE/campaigns/$RUN_ID/$NODE"
CONTROL="$BASE/control/fft-$RUN_ID-$NODE"
CHANGED=0
RC=0

[[ "$RUN_ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
[[ "$EXPECTED_ORIGINAL" =~ ^[0-9]+$ ]] || exit 2
[[ "$(id -u)" -eq 0 ]] || { echo 'Run this wrapper as root from a system service'; exit 2; }
[[ ! -e "$CAMPAIGN" && ! -e "$CONTROL" ]] || { echo 'Run ID already exists'; exit 2; }
[[ "$(cat /proc/sys/vm/swappiness)" == "$EXPECTED_ORIGINAL" ]] || { echo 'Starting swappiness differs'; exit 2; }
[[ -x "$BASE/bin/zkwasm-cli-low-k-checked-profile" && -s "$BASE/workloads/fft-scaling-v1/sensor-fft-4096.wasm" ]] || exit 2
[[ -s "$BASE/params/deterministic-v1/K12.params" && -f "$RUNNER" ]] || exit 2

mkdir -p "$BASE/locks" "$BASE/control"
exec 9>"$BASE/locks/fft-scaling-pizero2.lock"
flock -n 9 || { echo 'Another FFT campaign holds the Pi Zero lock'; exit 2; }
mkdir "$CONTROL"
cp "$RUNNER" "$0" "$CONTROL/"

snapshot() {
  date -Is; uname -a; uptime; free -m
  printf 'swappiness='; cat /proc/sys/vm/swappiness
  cat /proc/swaps
  for path in /sys/block/zram0/mm_stat /sys/block/zram0/bd_stat \
    /sys/block/zram0/backing_dev /sys/block/zram0/comp_algorithm \
    /sys/devices/system/cpu/cpufreq/policy0/scaling_governor; do
    printf '%s: ' "$path"; cat "$path" 2>/dev/null || true
  done
  vcgencmd get_throttled 2>/dev/null || true
  vcgencmd measure_temp 2>/dev/null || true
}

finish() {
  RC=$?
  trap - EXIT
  set +e
  snapshot >"$CONTROL/environment-end-before-restore.log" 2>&1
  if (( CHANGED )); then
    /usr/sbin/sysctl -w "vm.swappiness=$EXPECTED_ORIGINAL" >"$CONTROL/swappiness-restore.log" 2>&1
    if [[ "$(cat /proc/sys/vm/swappiness)" != "$EXPECTED_ORIGINAL" ]]; then
      RC=1
      printf 'restore_failed\n' >"$CONTROL/wrapper.status"
    else
      printf '%s\n' "$EXPECTED_ORIGINAL" >"$CONTROL/swappiness.restored"
    fi
  fi
  if (( RC == 0 )); then printf 'complete\n' >"$CONTROL/wrapper.status"
  elif [[ ! -s "$CONTROL/wrapper.status" ]]; then printf 'failed\n' >"$CONTROL/wrapper.status"; fi
  printf '%s\n' "$RC" >"$CONTROL/launcher.exit_code"
  date -Is >"$CONTROL/finished_at"
  if [[ -d "$CAMPAIGN/control" ]]; then cp -a "$CONTROL"/. "$CAMPAIGN/control/"; fi
  exit "$RC"
}
trap finish EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

ORIGINAL=$(cat /proc/sys/vm/swappiness)
printf '%s\n' "$ORIGINAL" >"$CONTROL/swappiness.original"
printf 'running\n' >"$CONTROL/wrapper.status"
date -Is >"$CONTROL/started_at"
snapshot >"$CONTROL/environment-before.log" 2>&1
sha256sum "$BASE/bin/zkwasm-cli-low-k-checked-profile" \
  "$BASE/workloads/fft-scaling-v1/sensor-fft-4096.wasm" \
  "$BASE/params/deterministic-v1/K12.params" >"$CONTROL/artifacts.sha256"

CHANGED=1
/usr/sbin/sysctl -w vm.swappiness=1 >"$CONTROL/swappiness-apply.log" 2>&1 || exit 1
[[ "$(cat /proc/sys/vm/swappiness)" == 1 ]] || exit 1
snapshot >"$CONTROL/environment-active.log" 2>&1

runuser -u debian -- env HOME=/home/debian ZKWASM_BENCH_ROOT="$BASE" \
  ZKWASM_CHECKED_CLI="$BASE/bin/zkwasm-cli-low-k-checked-profile" \
  ZKWASM_FFT_WASM="$BASE/workloads/fft-scaling-v1/sensor-fft-4096.wasm" \
  ZKWASM_PARAMS_ROOT="$BASE/params/deterministic-v1" \
  ZKWASM_K_VALUES=12 ZKWASM_FFT_SIZES='8 16 32 64 128 256 512 1024 2048 4096' \
  ZKWASM_REPETITIONS=20 ZKWASM_RAYON_THREADS=4 \
  /bin/bash "$RUNNER" "$NODE" "$RUN_ID"
RC=$?
exit "$RC"
