#!/usr/bin/env bash
set -Eeuo pipefail

ROOT=/home/debian/zkwasm-bench/diagnostics/pi0-new-sd-noswap-20x-20261109-v1
SOURCE=$ROOT/payload
NAME=temperature-preprocess-low-k-checked-k12
CLI=$SOURCE/zkwasm-cli-low-k-checked-profile
WASM=$SOURCE/temperature-preprocess.wasm
PROFILER=$SOURCE/profile-swap-diagnostic.py
OOM_TARGET=$SOURCE/oom-target.py

mkdir -p "$ROOT/control" "$ROOT/runs"
exec >>"$ROOT/control/launcher.log" 2>&1
exec 9>"$ROOT/control/lock"
flock -n 9 || exit 2

status() { printf 'status=%s\nstage=%s\nupdated=%s\n' "$1" "$2" "$(date -Is)" > "$ROOT/control/status"; }
snapshot() {
  {
    date -Is
    uname -a
    cat /etc/os-release
    printf 'swappiness='; cat /proc/sys/vm/swappiness
    cat /proc/swaps /proc/meminfo /proc/vmstat /proc/diskstats
    for resource in cpu io memory; do
      printf 'pressure_%s\n' "$resource"
      cat "/proc/pressure/$resource" 2>/dev/null || true
    done
    for f in /sys/block/zram0/{disksize,mm_stat,bd_stat,io_stat} /sys/block/mmcblk0/{stat,queue/rotational}; do
      if [[ -e "$f" ]]; then printf '%s: ' "$f"; cat "$f"; fi
    done
    vcgencmd get_throttled
    vcgencmd measure_temp
    cat /sys/devices/system/cpu/cpufreq/policy0/scaling_cur_freq 2>/dev/null || true
    ps -eo pid,comm,rss --sort=-rss | head -25
  } > "$1"
}
no_swap() {
  [[ $(wc -l </proc/swaps) -eq 1 ]]
  [[ $(awk '/^SwapTotal:/{print $2}' /proc/meminfo) -eq 0 ]]
  [[ ! -e /sys/block/zram0/disksize || $(cat /sys/block/zram0/disksize) -eq 0 ]]
  [[ $(cat /proc/sys/vm/swappiness) -eq 0 ]]
}
restore() {
  sudo -n sysctl -w "vm.swappiness=$(cat "$ROOT/control/original-swappiness")"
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
[[ ! -e "$ROOT/control/started" ]] || exit 3
[[ $(tr -d '\000' </proc/device-tree/model) == *'Raspberry Pi Zero 2 W'* ]]
sudo -n true
[[ $(awk 'NR>1 {print $1}' /proc/swaps) == /dev/zram0 ]]
[[ $(cat /proc/sys/vm/swappiness) -eq 60 ]]
[[ $(vcgencmd get_throttled) == 'throttled=0x0' ]] || exit 4
for command in /usr/bin/time /usr/bin/python3 /usr/bin/sha256sum /usr/bin/timeout; do [[ -x "$command" ]] || exit 5; done
for f in "$CLI" "$WASM" "$SOURCE/K12.params" "$PROFILER" "$OOM_TARGET"; do [[ -s "$f" ]] || exit 6; done
if pgrep -f '[z]kwasm-cli.*prove' >/dev/null; then echo 'another prover is active'; exit 7; fi
cd "$SOURCE"
sha256sum -c manifest.sha256 > "$ROOT/control/hash-check.log"
cp "$0" "$ROOT/control/runner-used.sh"
date -Is > "$ROOT/control/started"
snapshot "$ROOT/control/before.log"
sudo -n dmesg -T > "$ROOT/control/kernel-before.log"

status running setup
RAYON_NUM_THREADS=4 /usr/bin/time -v -o "$ROOT/control/setup.time" \
  "$CLI" --params "$SOURCE" "$NAME" setup -k 12 --host default --scheme shplonk --wasm "$WASM" \
  > "$ROOT/control/setup.log" 2>&1
for f in "$SOURCE/$NAME.circuit.finalized.data" "$SOURCE/$NAME.zkwasm.config"; do [[ -s "$f" ]] || exit 8; done
sha256sum "$SOURCE/$NAME.circuit.finalized.data" "$SOURCE/$NAME.zkwasm.config" > "$ROOT/control/setup-artifacts.sha256"

status running disable_swap
cat /proc/sys/vm/swappiness > "$ROOT/control/original-swappiness"
modified=1
sudo -n systemctl stop rpi-zram-writeback.timer rpi-zram-writeback.service dev-zram0.swap systemd-zram-setup@zram0.service
sudo -n systemctl mask --runtime dev-zram0.swap systemd-zram-setup@zram0.service rpi-zram-writeback.timer rpi-zram-writeback.service
sudo -n swapoff -a
if [[ -e /dev/zram0 ]]; then sudo -n zramctl --reset /dev/zram0; fi
sudo -n sysctl -w vm.swappiness=0
no_swap || exit 9
snapshot "$ROOT/control/noswap.log"
printf 'run,prove_rc,verify_rc,oom_kill_delta,oom_log_lines,swap_pages_delta,throttled_after\n' > "$ROOT/control/results.csv"

for i in $(seq 1 20); do
  no_swap || exit 10
  D=$ROOT/runs/r$(printf '%03d' "$i")
  mkdir -p "$D/proof"
  snapshot "$D/before.log"
  sudo -n dmesg -T > "$D/kernel-before.log"
  kernel_lines_before=$(wc -l < "$D/kernel-before.log")
  oom_before=$(awk '$1=="oom_kill" {print $2}' /proc/vmstat)
  swap_before=$(awk '$1=="pswpin" || $1=="pswpout" {sum+=$2} END {print sum}' /proc/vmstat)
  status running "prove:r${i}"
  set +e
  RAYON_NUM_THREADS=4 python3 "$PROFILER" --output-dir "$D/profile" --interval 0.1 -- \
    timeout --kill-after=15s 900s /usr/bin/time -v -o "$D/prove.time" \
    python3 "$OOM_TARGET" "$CLI" --params "$SOURCE" "$NAME" prove --wasm "$WASM" --output "$D/proof" \
    --public=2345678:i64 --public=1250:i64 --public=1:i64 --public=12345:i64 > "$D/prove.log" 2>&1
  prove_rc=$?
  set -e
  oom_after=$(awk '$1=="oom_kill" {print $2}' /proc/vmstat)
  swap_after=$(awk '$1=="pswpin" || $1=="pswpout" {sum+=$2} END {print sum}' /proc/vmstat)
  sudo -n dmesg -T > "$D/kernel-after.log"
  snapshot "$D/after.log"
  tail -n "+$((kernel_lines_before+1))" "$D/kernel-after.log" | grep -Ei 'out of memory|oom-kill|killed process|memory cgroup out of memory|mmc|timeout' > "$D/kernel-alerts.log" || true
  verify_rc=not_run
  if ((prove_rc==0)); then
    status running "verify:r${i}"
    set +e
    timeout --kill-after=15s 120s "$CLI" --params "$SOURCE" "$NAME" verify --output "$D/proof" > "$D/verify.log" 2>&1
    verify_rc=$?
    set -e
    if ! grep -q 'Verification succeeded' "$D/verify.log"; then verify_rc=1; fi
  fi
  printf '%s,%s,%s,%s,%s,%s,%s\n' "$i" "$prove_rc" "$verify_rc" "$((oom_after-oom_before))" \
    "$(wc -l < "$D/kernel-alerts.log")" "$((swap_after-swap_before))" \
    "$(vcgencmd get_throttled)" >> "$ROOT/control/results.csv"
  no_swap || exit 11
  sleep 15
done
