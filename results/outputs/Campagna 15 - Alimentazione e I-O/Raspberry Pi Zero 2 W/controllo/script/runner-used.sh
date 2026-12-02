#!/usr/bin/env bash
set -Eeuo pipefail
RUN=/home/debian/zkwasm-bench/diagnostics/pi0-power-io-trace-20261102-v1
SOURCE=/home/debian/zkwasm-bench/diagnostics/pi0-process-io-v3/payload
NAME=temperature-preprocess-low-k-checked-k12
CLI=$SOURCE/zkwasm-cli-low-k-checked-profile
WASM=$SOURCE/temperature-preprocess.wasm
PROFILER=$SOURCE/scripts/profile-process-io.py
mkdir -p "$RUN/control" "$RUN/runs"
exec >>"$RUN/control/launcher.log" 2>&1
exec 9>"$RUN/control/lock"; flock -n 9 || exit 2
status(){ printf 'status=%s\nstage=%s\nupdated=%s\n' "$1" "$2" "$(date -Is)" > "$RUN/control/status"; }
snapshot(){ { date -Is; uname -a; uptime; cat /proc/swaps; grep -E '^(MemAvailable|SwapTotal|SwapFree):' /proc/meminfo; cat /proc/vmstat; cat /proc/diskstats; vcgencmd get_throttled; vcgencmd measure_temp; } > "$1"; }
mode=zram
restore(){
  sudo -n systemctl unmask --runtime dev-zram0.swap systemd-zram-setup@zram0.service rpi-zram-writeback.timer rpi-zram-writeback.service
  if [[ ! -e /sys/block/zram0 ]]; then sudo -n cat /sys/class/zram-control/hot_add; fi
  sudo -n systemctl reset-failed systemd-zram-setup@zram0.service
  sudo -n systemctl start dev-zram0.swap
  [[ $(awk 'NR>1{print $1}' /proc/swaps) == /dev/zram0 ]]
  sudo -n systemctl start rpi-zram-writeback.timer
}
cleanup(){ rc=$?; trap - EXIT; set +e; restore_rc=0; if [[ $mode == noswap ]]; then restore > "$RUN/control/restore.log" 2>&1 || restore_rc=$?; fi; snapshot "$RUN/control/end.log"; printf 'script_rc=%s\nrestore_rc=%s\n' "$rc" "$restore_rc" > "$RUN/control/exit"; if (( rc==0 && restore_rc==0 )); then status complete finished; else status failed "rc_${rc}_restore_${restore_rc}"; fi; }
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
status running preflight
[[ ! -e "$RUN/control/started" ]] || exit 3
[[ $(tr -d '\000' </proc/device-tree/model) == *'Raspberry Pi Zero 2 W'* ]]
sudo -n true
[[ $(awk 'NR>1{print $1}' /proc/swaps) == /dev/zram0 ]]
[[ $(vcgencmd get_throttled) == 'throttled=0x0' ]] || { echo 'throttling flag already set on this boot'; exit 4; }
for f in "$CLI" "$WASM" "$PROFILER" "$SOURCE/K12.params" "$SOURCE/$NAME.circuit.finalized.data" "$SOURCE/$NAME.zkwasm.config"; do [[ -s "$f" ]] || exit 5; done
if pgrep -f '[z]kwasm-cli.*prove' >/dev/null; then echo 'another prover is active'; exit 6; fi
sha256sum "$CLI" "$WASM" "$PROFILER" "$SOURCE/K12.params" "$SOURCE/$NAME.circuit.finalized.data" > "$RUN/control/artifacts.sha256"
cp "$0" "$RUN/control/runner-used.sh"
date -Is > "$RUN/control/started"
snapshot "$RUN/control/before.log"
printf 'run,condition,prove_rc,verify_rc\n' > "$RUN/control/results.csv"
for i in 1 2 3 4 5 6 7 8; do
  want=zram; (( i%2==0 )) && want=noswap
  if [[ $want == noswap && $mode == zram ]]; then
    sudo -n systemctl stop rpi-zram-writeback.timer rpi-zram-writeback.service dev-zram0.swap systemd-zram-setup@zram0.service
    sudo -n swapoff -a
    sudo -n zramctl --reset /dev/zram0
    mode=noswap
  elif [[ $want == zram && $mode == noswap ]]; then restore; mode=zram; fi
  if [[ $want == noswap ]]; then [[ $(wc -l </proc/swaps) == 1 && $(awk '/SwapTotal:/{print $2}' /proc/meminfo) == 0 ]] || exit 7; else [[ $(awk 'NR>1{print $1}' /proc/swaps) == /dev/zram0 ]] || exit 8; fi
  D=$RUN/runs/r$(printf '%03d' "$i")-$want; mkdir -p "$D/proof"
  snapshot "$D/before.log"
  sudo -n dmesg -T > "$D/kernel-before.log"
  status running "prove:r${i}:${want}"
  set +e
  RAYON_NUM_THREADS=4 python3 "$PROFILER" --output-dir "$D/profile" --interval 0.1 -- \
    timeout --kill-after=15s 900s /usr/bin/time -v -o "$D/prove.time" \
    sudo -n perf record -q -g -e major-faults -c 100 -e filemap:mm_filemap_fault -c 50 -o "$D/perf.data" -- \
    runuser -u debian -- "$CLI" --params "$SOURCE" "$NAME" prove --wasm "$WASM" --output "$D/proof" \
    --public=2345678:i64 --public=1250:i64 --public=1:i64 --public=12345:i64 > "$D/wrapper.log" 2>&1
  prove_rc=$?
  sudo -n dmesg -T > "$D/kernel-after.log"
  snapshot "$D/after.log"
  verify_rc=not_run
  if (( prove_rc==0 )); then
    status running "verify:r${i}:${want}"
    timeout --kill-after=15s 120s "$CLI" --params "$SOURCE" "$NAME" verify --output "$D/proof" > "$D/verify.log" 2>&1
    verify_rc=$?
    if ! grep -q 'Verification succeeded' "$D/verify.log"; then verify_rc=1; fi
  fi
  set -e
  printf '%s,%s,%s,%s\n' "$i" "$want" "$prove_rc" "$verify_rc" >> "$RUN/control/results.csv"
  if [[ -s "$D/perf.data" ]]; then sudo -n chown debian:debian "$D/perf.data"; fi
  sleep 15
done
