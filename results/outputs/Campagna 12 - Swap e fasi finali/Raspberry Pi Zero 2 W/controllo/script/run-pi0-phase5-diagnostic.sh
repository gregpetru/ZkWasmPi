#!/usr/bin/env bash
set -euo pipefail

BASE=/home/debian/zkwasm-bench
RUN_ID=pi0-phase5-swap-diagnostic-20261026-v1
NODE=pizero2
WORKLOAD=temperature-preprocess
CONFIG=${WORKLOAD}-low-k-checked-k12
CLI=$BASE/bin/zkwasm-cli-low-k-checked-profile
PROFILER=$BASE/campaigns/$RUN_ID/$NODE/control/scripts/profile-swap-diagnostic.py
WORKLOAD_WASM=$BASE/workloads/phase-memory-v1/${WORKLOAD}.wasm
REUSED_CONFIG=$BASE/campaigns/phase-memory-5workloads-2x-swappiness1-20261025-v1/$NODE/configs/$CONFIG
ROOT=$BASE/campaigns/$RUN_ID/$NODE
CONTROL=$ROOT/control
RUNS=$ROOT/runs/$CONFIG
LOCKS=$BASE/locks

mkdir -p "$CONTROL" "$RUNS"
exec >>"$CONTROL/campaign.log" 2>&1

status() { printf 'status=%s\nstage=%s\nupdated_iso=%s\n' "$1" "$2" "$(date -Is)" > "$CONTROL/campaign.status"; }
fail() { status failed "$1"; echo "failed: $1" >&2; exit 1; }
snapshot() {
  local path=$1
  {
    date -Is; uname -a; uptime; free -m
    printf 'swappiness='; cat /proc/sys/vm/swappiness
    cat /proc/swaps
    grep -E '^(MemAvailable|SwapTotal|SwapFree|Dirty|Writeback):' /proc/meminfo || true
    grep -E '^(pswpin|pswpout|pgmajfault|pgfault|pgscan_kswapd|pgscan_direct|pgsteal_kswapd|pgsteal_direct) ' /proc/vmstat || true
    for f in /sys/block/zram0/stat /sys/block/zram0/mm_stat /sys/block/zram0/io_stat /sys/block/zram0/bd_stat /sys/block/zram0/backing_dev /sys/block/zram0/comp_algorithm /sys/block/mmcblk0/stat /sys/devices/system/cpu/cpufreq/policy0/scaling_governor /sys/devices/system/cpu/cpufreq/policy0/scaling_cur_freq; do
      printf '%s: ' "$f"; cat "$f" 2>/dev/null || true
    done
    for f in /proc/pressure/io /proc/pressure/memory /sys/class/thermal/thermal_zone0/temp; do
      printf '%s\n' "--- $f"; cat "$f" 2>/dev/null || true
    done
    vcgencmd get_throttled 2>/dev/null || true
  } > "$path"
}
restore() {
  local rc=$?
  trap - EXIT
  set +e
  sudo -n /usr/sbin/sysctl -w "vm.swappiness=$ORIGINAL" > "$CONTROL/swappiness-restore.log" 2>&1
  snapshot "$CONTROL/environment-end.log"
  if [[ "$(cat /proc/sys/vm/swappiness)" != "$ORIGINAL" ]]; then
    echo 'restore_failed' > "$CONTROL/wrapper.status"
    rc=1
  else
    printf '%s\n' "$ORIGINAL" > "$CONTROL/swappiness.restored"
    echo 'complete' > "$CONTROL/wrapper.status"
  fi
  printf '%s\n' "$rc" > "$CONTROL/launcher.exit_code"
  status "$([[ $rc -eq 0 ]] && echo complete || echo failed)" "$([[ $rc -eq 0 ]] && echo complete || echo failed)"
  date -Is > "$CONTROL/finished_at"
  exit "$rc"
}

status running preflight
[[ "$(tr -d '\000' < /proc/device-tree/model)" == *'Raspberry Pi Zero 2 W'* ]] || fail wrong_device
mkdir -p "$LOCKS"
exec 9>"$LOCKS/phase-memory-pizero2.lock"
flock -n 9 || fail phase_memory_lock_busy
exec 8>"$LOCKS/deterministic-pizero2.lock"
flock -n 8 || fail deterministic_lock_busy
sudo -n true || fail sudo_unavailable
ORIGINAL=$(cat /proc/sys/vm/swappiness)
[[ "$ORIGINAL" =~ ^[0-9]+$ ]] || fail invalid_original_swappiness
for proc in /proc/[0-9]*; do
  name=$(cat "$proc/comm" 2>/dev/null || true)
  [[ "$name" == zkwasm-cli* || "$name" == cargo || "$name" == rustc ]] && fail "active_process_${name}_pid_${proc##*/}"
done
[[ -x "$CLI" ]] || fail missing_cli
[[ -f "$PROFILER" ]] || fail missing_profiler
[[ -s "$WORKLOAD_WASM" ]] || fail missing_wasm
[[ -s "$REUSED_CONFIG/params/$CONFIG.circuit.finalized.data" ]] || fail missing_reusable_setup
[[ -s "$REUSED_CONFIG/params/K12.params" ]] || fail missing_K12_params
[[ ! -e "$ROOT/control/run-order.csv" ]] || fail run_already_started

mkdir -p "$CONTROL/scripts"
sha256sum "$CLI" "$WORKLOAD_WASM" "$REUSED_CONFIG/params/K12.params" "$REUSED_CONFIG/params/$CONFIG.circuit.finalized.data" "$PROFILER" > "$CONTROL/artifacts.sha256"
cp "$REUSED_CONFIG/params/$CONFIG.zkwasm.config" "$CONTROL/reused-setup.zkwasm.config"
cp "$REUSED_CONFIG/setup.log" "$CONTROL/reused-setup.log"
printf 'run,swappiness,workload,k,order\n1,60,%s,12,1\n2,1,%s,12,2\n3,1,%s,12,3\n4,60,%s,12,4\n' "$WORKLOAD" "$WORKLOAD" "$WORKLOAD" "$WORKLOAD" > "$CONTROL/run-order.csv"
printf 'run_id=%s\nworkload=%s\nk=12\nrepetitions=2_per_swappiness\nsettings_order=60,1,1,60\noriginal_swappiness=%s\nthreads=4\ninterval_seconds=0.1\nmeasurement=proc_vmstat+zram+mmcblk+pressure+temperature+cpu_frequency+phase_events\nsetup=reused_from_phase-memory-5workloads-2x-swappiness1-20261025-v1\n' "$RUN_ID" "$WORKLOAD" "$ORIGINAL" > "$CONTROL/protocol.env"
cp "$0" "$CONTROL/scripts/runner-used.sh"
printf '%s\n' "$ORIGINAL" > "$CONTROL/swappiness.original"
date -Is > "$CONTROL/started_at"
snapshot "$CONTROL/environment-before.log"
trap restore EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

settings=(60 1 1 60)
inputs=(2345678:i64 1250:i64 1:i64 12345:i64)
for index in 0 1 2 3; do
  repetition=$((index + 1))
  setting=${settings[$index]}
  run_dir="$RUNS/r$(printf '%03d' "$repetition")/attempt-1"
  mkdir -p "$run_dir/proof" "$run_dir/verify" "$run_dir/profile"
  sudo -n /usr/sbin/sysctl -w "vm.swappiness=$setting" > "$CONTROL/swappiness-run$(printf '%03d' "$repetition").log"
  [[ "$(cat /proc/sys/vm/swappiness)" == "$setting" ]] || fail "swappiness_not_applied_run_$repetition"
  snapshot "$run_dir/environment-before.log"
  status running "prove:r$(printf '%03d' "$repetition"):swappiness_$setting"
  public_args=()
  for value in "${inputs[@]}"; do public_args+=("--public=$value"); done
  RAYON_NUM_THREADS=4 python3 "$PROFILER" \
    --output-dir "$run_dir/profile" --interval 0.1 -- \
    /usr/bin/time -v -o "$run_dir/prove.time" \
    "$CLI" --params "$REUSED_CONFIG/params" "$CONFIG" prove \
    --wasm "$WORKLOAD_WASM" --output "$run_dir/proof" "${public_args[@]}"
  snapshot "$run_dir/environment-after-prove.log"
  printf 'proof_exit_code=0\n' > "$run_dir/proof.status"
  status running "prove_done:r$(printf '%03d' "$repetition")"
done

sudo -n /usr/sbin/sysctl -w "vm.swappiness=$ORIGINAL" > "$CONTROL/swappiness-before-verify.log"
for repetition in 1 2 3 4; do
  run_dir="$RUNS/r$(printf '%03d' "$repetition")/attempt-1"
  status running "verify:r$(printf '%03d' "$repetition")"
  RAYON_NUM_THREADS=4 "$CLI" --params "$REUSED_CONFIG/params" "$CONFIG" verify \
    --output "$run_dir/proof" > "$run_dir/verify/output.log" 2>&1
  grep -q 'Verification succeeded' "$run_dir/verify/output.log" || fail "verify_failed_run_$repetition"
  printf 'verified\n' > "$RUNS/r$(printf '%03d' "$repetition")/complete.marker"
done
sha256sum -c "$CONTROL/artifacts.sha256" > "$CONTROL/artifacts-check-after.log"
status complete complete
