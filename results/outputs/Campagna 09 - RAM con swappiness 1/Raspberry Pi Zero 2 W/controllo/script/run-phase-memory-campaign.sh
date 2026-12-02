#!/usr/bin/env bash
# Small resumable campaign for phase-level RSS/PSS profiling.
set -uo pipefail

NODE_TAG="${1:?node tag required}"
RUN_ID="${2:-phase-memory-5workloads-2x-20261019-v1}"
BASE="${ZKWASM_BENCH_ROOT:-/home/debian/zkwasm-bench}"
CLI="${ZKWASM_CHECKED_CLI:-$BASE/bin/zkwasm-cli-low-k-checked-profile}"
PROFILER="${ZKWASM_MEMORY_PROFILER:-$BASE/project/scripts/raspberry/profile-process-memory.py}"
WORKLOAD_DIR="${ZKWASM_WORKLOAD_DIR:-$BASE/workloads/phase-memory-v1}"
PARAMS_ROOT="${ZKWASM_PARAMS_ROOT:-$BASE/params/deterministic-v1}"
K_VALUES="${ZKWASM_K_VALUES:-12}"
REPETITIONS="${ZKWASM_REPETITIONS:-2}"
THREADS="${ZKWASM_RAYON_THREADS:-4}"
INTERVAL="${ZKWASM_MEMORY_INTERVAL:-0.1}"

CAMPAIGN="$BASE/campaigns/$RUN_ID/$NODE_TAG"
CONFIGS="$CAMPAIGN/configs"
RUNS="$CAMPAIGN/runs"
CONTROL="$CAMPAIGN/control"
STATUS="$CONTROL/campaign.status"
LOG="$CONTROL/campaign.log"
mkdir -p "$CONFIGS" "$RUNS" "$CONTROL"
exec >>"$LOG" 2>&1

write_status() {
  {
    echo "status=$1"
    echo "stage=$2"
    echo "run_id=$RUN_ID"
    echo "node=$NODE_TAG"
    echo "k_values=$K_VALUES"
    echo "repetitions=$REPETITIONS"
    echo "updated_iso=$(date -Iseconds)"
  } >"$STATUS"
}

fail() {
  write_status failed "$1"
  echo "failed: $1" >&2
  exit 1
}

test -x "$CLI" || fail missing_cli
test -f "$PROFILER" || fail missing_profiler
for k in $K_VALUES; do test -f "$PARAMS_ROOT/K$k.params" || fail "missing_K${k}_params"; done

WORKLOADS=(temperature-base temperature-preprocess dual-sensor-fusion sensor-fft-8 cpu-bound-alu)
declare -A WASM INPUTS
WASM[temperature-base]="$WORKLOAD_DIR/temperature-base.wasm"
INPUTS[temperature-base]='2345678:i64 1:i64 12345:i64'
WASM[temperature-preprocess]="$WORKLOAD_DIR/temperature-preprocess.wasm"
INPUTS[temperature-preprocess]='2345678:i64 1250:i64 1:i64 12345:i64'
WASM[dual-sensor-fusion]="$WORKLOAD_DIR/dual-sensor-fusion.wasm"
INPUTS[dual-sensor-fusion]='2345678:i64 2412345:i64 12345:i64'
WASM[sensor-fft-8]="$WORKLOAD_DIR/sensor-fft-8.wasm"
INPUTS[sensor-fft-8]='0:i64 707107:i64 1000000:i64 707107:i64 0:i64 0xfffffffffff535dd:i64 0xfffffffffff0bdc0:i64 0xfffffffffff535dd:i64 8000:i64 1:i64 12345:i64'
WASM[cpu-bound-alu]="$WORKLOAD_DIR/cpu-bound-alu.wasm"
INPUTS[cpu-bound-alu]='305419896:i64 2:i64 12345:i64'

for workload in "${WORKLOADS[@]}"; do test -s "${WASM[$workload]}" || fail "missing_wasm_$workload"; done
write_status running preflight

for k in $K_VALUES; do
  for workload in "${WORKLOADS[@]}"; do
    config="$workload-low-k-checked-k$k"
    config_dir="$CONFIGS/$config"
    mkdir -p "$config_dir/params"
    ln -sfn "$PARAMS_ROOT/K$k.params" "$config_dir/params/K$k.params"
    if [ ! -s "$config_dir/params/$config.circuit.finalized.data" ]; then
      write_status running "setup:$config"
      RAYON_NUM_THREADS="$THREADS" "$CLI" --params "$config_dir/params" "$config" setup \
        -k "$k" --host default --scheme shplonk --wasm "${WASM[$workload]}" \
        >"$config_dir/setup.log" 2>&1 || fail "setup:$config"
    fi

    read -r -a values <<<"${INPUTS[$workload]}"
    public_args=()
    for value in "${values[@]}"; do public_args+=("--public=$value"); done

    for repetition in $(seq 1 "$REPETITIONS"); do
      run_dir="$RUNS/$config/r$(printf '%03d' "$repetition")"
      if [ -f "$run_dir/complete.marker" ]; then
        continue
      fi
      attempt=1
      while [ -e "$run_dir/attempt-$attempt" ]; do attempt=$((attempt + 1)); done
      attempt_dir="$run_dir/attempt-$attempt"
      mkdir -p "$attempt_dir/proof" "$attempt_dir/verify"
      write_status running "prove:$config:r$repetition:a$attempt"
      RAYON_NUM_THREADS="$THREADS" python3 "$PROFILER" \
        --output-dir "$attempt_dir/profile" --interval "$INTERVAL" -- \
        "$CLI" --params "$config_dir/params" "$config" prove \
        --wasm "${WASM[$workload]}" --output "$attempt_dir/proof" \
        "${public_args[@]}" || fail "prove:$config:r$repetition:a$attempt"
      write_status running "verify:$config:r$repetition:a$attempt"
      RAYON_NUM_THREADS="$THREADS" "$CLI" --params "$config_dir/params" "$config" verify \
        --output "$attempt_dir/proof" >"$attempt_dir/verify/output.log" 2>&1 \
        || fail "verify:$config:r$repetition:a$attempt"
      grep -q 'Verification succeeded' "$attempt_dir/verify/output.log" \
        || fail "verify_missing_success:$config:r$repetition:a$attempt"
      date -Iseconds >"$run_dir/complete.marker"
    done
  done
done

write_status complete complete
echo "campaign complete: $RUN_ID $NODE_TAG"
