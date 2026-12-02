#!/bin/bash
set -euo pipefail
ROOT=/home/debian/zkwasm-bench/diagnostics/pi0-noswap-20261102-v1
P=$ROOT/payload
CLI=$P/bin/zkwasm-cli-low-k-checked-profile
CFG=temperature-preprocess-low-k-checked-k12
mkdir -p "$ROOT/control" "$ROOT/runs"
exec >>"$ROOT/control/launcher.log" 2>&1
exec 9>"$ROOT/control/lock"
flock -n 9 || exit 1
status() { printf 'status=%s\nstage=%s\nupdated=%s\n' "$1" "$2" "$(date -Is)" > "$ROOT/control/status"; }
snapshot() {
 { date -Is; uname -a; cat /etc/os-release; cat /proc/swaps; cat /proc/meminfo; cat /proc/vmstat; cat /proc/diskstats; ps -eo pid,comm,rss --sort=-rss; vcgencmd get_throttled; vcgencmd measure_temp; cat /sys/block/zram0/{mm_stat,bd_stat,disksize} 2>/dev/null || true; } > "$1"
}
restore() {
 sudo -n systemctl unmask --runtime dev-zram0.swap systemd-zram-setup@zram0.service rpi-zram-writeback.timer rpi-zram-writeback.service
 sudo -n systemctl start dev-zram0.swap
 sudo -n systemctl start rpi-zram-writeback.timer
}
modified=0
cleanup() {
 rc=$?; trap - EXIT; set +e
 if ((modified)); then restore > "$ROOT/control/restore.log" 2>&1; restore_rc=$?; else restore_rc=0; fi
 snapshot "$ROOT/control/environment-end.log"
 sudo -n dmesg -T > "$ROOT/control/kernel-end.log"
 printf 'exit_code=%s\nrestore_exit_code=%s\n' "$rc" "$restore_rc" > "$ROOT/control/exit-status"
 if ((rc==0 && restore_rc==0)); then status complete finished; else status failed "runner_rc_${rc}_restore_${restore_rc}"; fi
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
status running preflight
sudo -n true
[[ ! -e "$ROOT/control/started" ]]
date -Is > "$ROOT/control/started"
[[ $(awk 'NR>1 {print $1}' /proc/swaps) == /dev/zram0 ]]
systemctl is-active --quiet rpi-zram-writeback.timer
(cd "$P" && sha256sum -c manifest.sha256) > "$ROOT/control/hash-check.log"
snapshot "$ROOT/control/environment-start.log"
sudo -n dmesg -T > "$ROOT/control/kernel-start.log"
export RAYON_NUM_THREADS=4
status running setup
/usr/bin/time -v -o "$ROOT/control/setup.time" "$CLI" --params "$P/params" "$CFG" setup -k 12 --host default --scheme shplonk --wasm "$P/workloads/temperature-preprocess.wasm" > "$ROOT/control/setup.log" 2>&1
printf 'run,condition,prove_rc,verify_rc\n' > "$ROOT/control/results.csv"
for n in 1 2 3 4 5 6; do
 if [[ $n == 2 ]]; then
  modified=1
  sudo -n systemctl stop rpi-zram-writeback.timer rpi-zram-writeback.service
  sudo -n systemctl mask --runtime dev-zram0.swap systemd-zram-setup@zram0.service rpi-zram-writeback.timer rpi-zram-writeback.service
  sudo -n swapoff -a
  sudo -n systemctl stop dev-zram0.swap systemd-zram-setup@zram0.service
 fi
 if [[ $n == 6 ]]; then restore > "$ROOT/control/restore-before-control.log" 2>&1; modified=0; fi
 condition=noswap
 if [[ $n == 1 || $n == 6 ]]; then condition=zram_control; fi
 if [[ $condition == noswap ]]; then
  [[ $(wc -l < /proc/swaps) == 1 ]]
  [[ $(awk '/SwapTotal:/ {print $2}' /proc/meminfo) == 0 ]]
  [[ ! -f /sys/block/zram0/disksize || $(cat /sys/block/zram0/disksize) == 0 ]]
 else [[ $(awk 'NR>1 {print $1}' /proc/swaps) == /dev/zram0 ]]; fi
 D=$ROOT/runs/r$(printf '%03d' "$n")-$condition
 mkdir -p "$D/proof"
 status running "prove:r$n:$condition"
 snapshot "$D/before.log"
 sudo -n dmesg -T > "$D/kernel-before.log"
 set +e
 python3 "$P/scripts/profile-swap-diagnostic.py" --output-dir "$D/profile" --interval 0.1 -- timeout --kill-after=15s 900s /usr/bin/time -v -o "$D/prove.time" python3 "$P/scripts/oom-target.py" "$CLI" --params "$P/params" "$CFG" prove --wasm "$P/workloads/temperature-preprocess.wasm" --output "$D/proof" --public=2345678:i64 --public=1250:i64 --public=1:i64 --public=12345:i64 > "$D/profiler.log" 2>&1
 rc=$?
 set -e
 sudo -n dmesg -T > "$D/kernel-after.log"
 snapshot "$D/after.log"
 verify_rc=not_run
 if ((rc==0)); then
  status running "verify:r$n:$condition"
  set +e
  timeout --kill-after=15s 120s "$CLI" --params "$P/params" "$CFG" verify --output "$D/proof" > "$D/verify.log" 2>&1
  verify_rc=$?
  set -e
 fi
 printf '%s,%s,%s,%s\n' "$n" "$condition" "$rc" "$verify_rc" >> "$ROOT/control/results.csv"
 # Success, OOM or timeout are observations, not a reason to skip later repeats.
 sleep 15
done
