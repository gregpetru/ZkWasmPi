#!/usr/bin/env bash
set -uo pipefail

NODE="${1:?node tag required}"
RUN_ID="${2:?unique run ID required}"
BASE="${ZKWASM_BENCH_ROOT:-/home/debian/zkwasm-bench}"
CLI="${ZKWASM_CHECKED_CLI:-$BASE/bin/zkwasm-cli-low-k-checked-profile}"
WASM="${ZKWASM_FFT_WASM:-$BASE/workloads/fft-scaling-v1/sensor-fft-4096.wasm}"
PARAMS="${ZKWASM_PARAMS_ROOT:-$BASE/params/deterministic-v1}"
KS="${ZKWASM_K_VALUES:-12}"
SIZES="${ZKWASM_FFT_SIZES:-8 16 32 64 128 256 512 1024 2048 4096}"
REPS="${ZKWASM_REPETITIONS:-20}"
THREADS="${ZKWASM_RAYON_THREADS:-4}"
ROOT="$BASE/campaigns/$RUN_ID/$NODE"
STATUS="$ROOT/control/campaign.status"
TABLE="$ROOT/screening.tsv"
stage=preflight

test ! -e "$ROOT" || { echo "refusing existing run directory: $ROOT" >&2; exit 1; }
mkdir -p "$ROOT/control" "$ROOT/configs" "$ROOT/runs" "$ROOT/dry-runs"
exec >>"$ROOT/control/campaign.log" 2>&1

status() {
  printf 'status=%s\nstage=%s\nrun_id=%s\nnode=%s\nupdated_iso=%s\n' \
    "$1" "$2" "$RUN_ID" "$NODE" "$(date -Iseconds)" >"$STATUS"
}
fail() { status failed "$1"; echo "FAILED stage=$1"; exit 1; }
on_signal() { status interrupted "$stage"; exit 130; }
trap on_signal INT TERM

test -x "$CLI" || fail missing_cli
test -s "$WASM" || fail missing_wasm
for k in $KS; do test -s "$PARAMS/K$k.params" || fail "missing_K${k}_params"; done
sha256sum "$CLI" "$WASM" >"$ROOT/control/input-artifacts.sha256"
{
  echo "swappiness=$(cat /proc/sys/vm/swappiness)"
  echo "threads=$THREADS"
  echo "sizes=$SIZES"
  echo "repetitions=$REPS"
  echo "k_values=$KS"
  date -Iseconds
} >"$ROOT/control/environment.log"
printf 'fft_points\tk\tdry_run_rc\tguest_instructions\tevent_capacity\tprobe_rc\tverified_proofs\tresult\n' >"$TABLE"

make_args() {
  local n="$1" i v
  ARGS=("--public=$n:i64")
  for ((i=0;i<n;i++)); do
    case $((i%8)) in
      0|4) v=0;;
      1|3) v=707107;;
      2) v=1000000;;
      5|7) v=0xfffffffffff535dd;;
      6) v=0xfffffffffff0bdc0;;
    esac
    ARGS+=("--public=$v:i64")
  done
  ARGS+=(--public=8000:i64 --public=1:i64 --public=12345:i64)
}

for k in $KS; do
  config="sensor-fft-low-k-checked-k$k"
  cfg="$ROOT/configs/$config"
  mkdir -p "$cfg/params"
  ln -sfn "$PARAMS/K$k.params" "$cfg/params/K$k.params"
  stage="setup:k$k"; status running "$stage"
  /usr/bin/time -v -o "$cfg/setup.time" env RAYON_NUM_THREADS="$THREADS" "$CLI" \
    --params "$cfg/params" "$config" setup -k "$k" --host default --scheme shplonk \
    --wasm "$WASM" >"$cfg/setup.log" 2>&1 || fail "$stage"
  capacity=$(sed -n 's/.*circuit_capacity .*event_entries=\([0-9][0-9]*\).*/\1/p' "$cfg/setup.log" | tail -1)
  test -n "$capacity" || fail "capacity_not_reported_k$k"
  boundary_confirmed=0

  for n in $SIZES; do
    make_args "$n"
    dry="$ROOT/dry-runs/n${n}-k${k}.log"
    stage="dry-run:n$n:k$k"; status running "$stage"
    /usr/bin/time -v -o "$ROOT/dry-runs/n${n}-k${k}.time" env RAYON_NUM_THREADS="$THREADS" \
      "$CLI" --params "$cfg/params" "$config" dry-run --wasm "$WASM" \
      --output "$ROOT/dry-runs/n${n}-k${k}-output" "${ARGS[@]}" >"$dry" 2>&1
    drc=$?
    guest=$(sed -n 's/.*total guest instructions used \([0-9][0-9]*\).*/\1/p' "$dry" | tail -1)
    guest="${guest:-NA}"
    if [ "$drc" -ne 0 ]; then
      printf '%s\t%s\t%s\t%s\t%s\tNA\t0\tdry-run-failed\n' "$n" "$k" "$drc" "$guest" "$capacity" >>"$TABLE"
      continue
    fi

    # A dry-run count above capacity is a screening signal. Confirm its first
    # boundary with file-backed prove so large traces don't fill RAM unnecessarily.
    if [ "$guest" != NA ] && [ "$guest" -gt "$capacity" ]; then
      if [ "$boundary_confirmed" -eq 1 ]; then
        printf '%s\t%s\t0\t%s\t%s\tNA\t0\tover-capacity-after-confirmed-boundary\n' \
          "$n" "$k" "$guest" "$capacity" >>"$TABLE"
        continue
      fi
      probe="$ROOT/runs/n${n}-k${k}/boundary-probe"
      mkdir -p "$probe/proof"
      stage="boundary-probe:n$n:k$k"; status running "$stage"
      /usr/bin/time -v -o "$probe/prove.time" env RAYON_NUM_THREADS="$THREADS" "$CLI" \
        --params "$cfg/params" "$config" prove --file --wasm "$WASM" \
        --output "$probe/proof" "${ARGS[@]}" >"$probe/prove.log" 2>&1
      prc=$?
      if grep -Eq 'Only support single slice|Etable entries\(|Allocated pages\(' "$probe/prove.log"; then
        boundary_confirmed=1
        printf '%s\t%s\t0\t%s\t%s\t%s\t0\tcircuit-capacity-confirmed\n' \
          "$n" "$k" "$guest" "$capacity" "$prc" >>"$TABLE"
      else
        printf '%s\t%s\t0\t%s\t%s\t%s\t0\tboundary-probe-other-failure\n' \
          "$n" "$k" "$guest" "$capacity" "$prc" >>"$TABLE"
      fi
      continue
    fi

    verified=0; probe_rc=NA; result=supported
    for ((rep=1;rep<=REPS;rep++)); do
      run="$ROOT/runs/n${n}-k${k}/r$(printf '%03d' "$rep")"
      mkdir -p "$run/proof"
      stage="prove:n$n:k$k:r$rep"; status running "$stage"
      /usr/bin/time -v -o "$run/prove.time" env RAYON_NUM_THREADS="$THREADS" "$CLI" \
        --params "$cfg/params" "$config" prove --wasm "$WASM" \
        --output "$run/proof" "${ARGS[@]}" >"$run/prove.log" 2>&1
      prc=$?
      [ "$rep" -ne 1 ] || probe_rc="$prc"
      if [ "$prc" -ne 0 ]; then
        if grep -Eq 'Only support single slice|Etable entries\(|Allocated pages\(' "$run/prove.log"; then
          result=circuit-capacity-confirmed; boundary_confirmed=1
        else
          result=proof-failed-other
        fi
        break
      fi
      /usr/bin/time -v -o "$run/verify.time" env RAYON_NUM_THREADS="$THREADS" "$CLI" \
        --params "$cfg/params" "$config" verify --output "$run/proof" >"$run/verify.log" 2>&1
      if [ "$?" -ne 0 ] || ! grep -q 'Verification succeeded' "$run/verify.log"; then
        result=verify-failed; break
      fi
      date -Iseconds >"$run/complete.marker"
      verified=$((verified+1))
    done
    printf '%s\t%s\t0\t%s\t%s\t%s\t%s\t%s\n' \
      "$n" "$k" "$guest" "$capacity" "$probe_rc" "$verified" "$result" >>"$TABLE"
  done
done
status complete complete
echo "campaign complete: $RUN_ID/$NODE"
