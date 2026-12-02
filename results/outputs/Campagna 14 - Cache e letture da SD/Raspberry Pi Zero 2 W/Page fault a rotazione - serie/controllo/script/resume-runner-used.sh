#!/usr/bin/env bash
set -Eeuo pipefail

ROOT=/home/debian/zkwasm-bench/diagnostics/pi0-filefault-rotating-series-20261102-v1
SOURCE=/home/debian/zkwasm-bench/diagnostics/pi0-process-io-v3/payload
NAME=temperature-preprocess-low-k-checked-k12
CLI=$SOURCE/zkwasm-cli-low-k-checked-profile
WASM=$SOURCE/temperature-preprocess.wasm
PROFILER=$SOURCE/scripts/profile-process-io.py
OOM_TARGET=$ROOT/oom-target.py
VM_SAMPLER=$ROOT/sample-vmstat.py

mkdir -p "$ROOT/control" "$ROOT/runs"
exec >>"$ROOT/control/launcher.log" 2>&1
exec 9>"$ROOT/control/lock"
flock -n 9 || exit 2

status() { printf 'status=%s\nstage=%s\nupdated=%s\n' "$1" "$2" "$(date -Is)" > "$ROOT/control/status"; }
snapshot() {
  { date -Is; cat /proc/swaps; grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):' /proc/meminfo;
    grep -E '^(oom_kill|pgmajfault|pswpin|pswpout) ' /proc/vmstat;
    vcgencmd get_throttled; vcgencmd measure_temp;
  } > "$1"
}
restore() {
  sudo -n systemctl unmask --runtime dev-zram0.swap systemd-zram-setup@zram0.service rpi-zram-writeback.timer rpi-zram-writeback.service
  if [[ ! -e /sys/block/zram0 ]]; then sudo -n cat /sys/class/zram-control/hot_add; fi
  sudo -n systemctl reset-failed systemd-zram-setup@zram0.service
  sudo -n systemctl start dev-zram0.swap
  [[ $(awk 'NR>1 {print $1}' /proc/swaps) == /dev/zram0 ]]
  sudo -n systemctl start rpi-zram-writeback.timer
}
modified=0
cleanup() {
  rc=$?
  trap - EXIT
  set +e
  restore_rc=0
  if ((modified)); then restore > "$ROOT/control/restore.log" 2>&1 || restore_rc=$?; fi
  snapshot "$ROOT/control/end.log"
  printf 'script_rc=%s\nrestore_rc=%s\n' "$rc" "$restore_rc" > "$ROOT/control/exit"
  if ((rc==0 && restore_rc==0)); then status complete finished; else status failed "rc_${rc}_restore_${restore_rc}"; fi
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

status running preflight
[[ -e "$ROOT/control/started" && ! -e "$ROOT/control/resume-started" ]] || exit 3
[[ $(tr -d '\000' </proc/device-tree/model) == *'Raspberry Pi Zero 2 W'* ]]
sudo -n true
[[ $(awk 'NR>1 {print $1}' /proc/swaps) == /dev/zram0 ]]
[[ $(vcgencmd get_throttled) == 'throttled=0x0' ]] || exit 4
[[ -s "$OOM_TARGET" && -s "$PROFILER" && -s "$VM_SAMPLER" ]]
for f in "$CLI" "$WASM" "$SOURCE/K12.params" "$SOURCE/$NAME.circuit.finalized.data" "$SOURCE/$NAME.zkwasm.config"; do [[ -s "$f" ]] || exit 5; done
if pgrep -f '[z]kwasm-cli.*prove' >/dev/null; then echo 'another prover is active'; exit 6; fi
sha256sum "$CLI" "$WASM" "$PROFILER" "$OOM_TARGET" "$VM_SAMPLER" "$SOURCE/K12.params" "$SOURCE/$NAME.circuit.finalized.data" "$SOURCE/$NAME.zkwasm.config" > "$ROOT/control/artifacts.sha256"
cp "$0" "$ROOT/control/resume-runner-used.sh"
date -Is > "$ROOT/control/resume-started"
snapshot "$ROOT/control/resume-before.log"

sudo -n systemctl stop rpi-zram-writeback.timer rpi-zram-writeback.service dev-zram0.swap systemd-zram-setup@zram0.service
sudo -n swapoff -a
sudo -n zramctl --reset /dev/zram0
modified=1
[[ $(wc -l </proc/swaps) == 1 && $(awk '/SwapTotal:/{print $2}' /proc/meminfo) == 0 ]] || exit 7
snapshot "$ROOT/control/resume-noswap.log"
printf 'run,prove_rc,verify_rc,oom_kill_delta,oom_log_lines,wall_seconds\n' > "$ROOT/control/resume-results.csv"

for i in $(seq 9 16); do
  [[ $(wc -l </proc/swaps) == 1 && $(awk '/SwapTotal:/{print $2}' /proc/meminfo) == 0 ]] || exit 8
  D=$ROOT/runs/r$(printf '%03d' "$i")
  mkdir -p "$D/proof"
  snapshot "$D/before.log"
  sudo -n dmesg -T > "$D/kernel-before.log"
  kernel_lines_before=$(wc -l < "$D/kernel-before.log")
  oom_before=$(awk '$1=="oom_kill" {print $2}' /proc/vmstat)
  status running "prove:r${i}"
  python3 "$VM_SAMPLER" "$D/vmstat.csv" &
  sampler_pid=$!
  set +e
  RAYON_NUM_THREADS=4 python3 "$PROFILER" --output-dir "$D/profile" --interval 0.1 -- \
    timeout --kill-after=15s 900s /usr/bin/time -v -o "$D/prove.time" \
    sudo -n perf record -q -g -e major-faults -c 100 \
    -e filemap:mm_filemap_fault -c 50 --switch-output=10s \
    --switch-max-files=30 -o "$D/perf.data" -- \
    runuser -u debian -- python3 "$OOM_TARGET" "$CLI" --params "$SOURCE" "$NAME" prove --wasm "$WASM" --output "$D/proof" \
    --public=2345678:i64 --public=1250:i64 --public=1:i64 --public=12345:i64 > "$D/prove.log" 2>&1
  prove_rc=$?
  kill "$sampler_pid" 2>/dev/null || true
  wait "$sampler_pid" 2>/dev/null || true
  set -e
  oom_after=$(awk '$1=="oom_kill" {print $2}' /proc/vmstat)
  sudo -n dmesg -T > "$D/kernel-after.log"
  snapshot "$D/after.log"
  tail -n "+$((kernel_lines_before+1))" "$D/kernel-after.log" | grep -Ei 'out of memory|oom-kill|killed process|memory cgroup out of memory' > "$D/oom-kernel.log" || true
  verify_rc=not_run
  if (( prove_rc==0 )); then
    status running "verify:r${i}"
    set +e
    timeout --kill-after=15s 120s "$CLI" --params "$SOURCE" "$NAME" verify --output "$D/proof" > "$D/verify.log" 2>&1
    verify_rc=$?
    set -e
    if ! grep -q 'Verification succeeded' "$D/verify.log"; then verify_rc=1; fi
  fi
  sudo -n chown debian:debian "$D"/perf.data* 2>/dev/null || true
  wall_seconds=$(awk -F': ' '/Elapsed \(wall clock\) time/ {split($2,a,":"); print a[1]*60+a[2]}' "$D/prove.time")
  printf '%s,%s,%s,%s,%s,%s\n' "$i" "$prove_rc" "$verify_rc" "$((oom_after-oom_before))" "$(wc -l < "$D/oom-kernel.log")" "$wall_seconds" >> "$ROOT/control/resume-results.csv"
  if [[ -n "$wall_seconds" ]] && awk -v x="$wall_seconds" 'BEGIN { exit !(x > 100) }'; then
    status running "slow-run-captured:r${i}"
    break
  fi
  sleep 15
done
