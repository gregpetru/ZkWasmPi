#!/usr/bin/env bash
set -euo pipefail
TASK_ROOT=$(cd "$(dirname "$0")/.." && pwd)
ID=${1:?Usage: bash scripts/build-fft-workload.sh new-run-id}
[[ "$ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
RUN="$TASK_ROOT/logs/$ID"
mkdir "$RUN"
cp "$0" "$RUN/runner.sh"
printf 'running\n' > "$RUN/status"
finish() {
  local rc=$?
  printf '%s\n' "$rc" > "$RUN/exit_code"
  date -Iseconds > "$RUN/finished_at"
  if ((rc==0)); then printf 'passed\n' > "$RUN/status"; else printf 'failed\n' > "$RUN/status"; fi
}
trap finish EXIT
export PATH="/home/debian/.cargo/bin:$PATH"
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1
export CARGO_TARGET_DIR="$TASK_ROOT/target/fft-workload"
export RUSTFLAGS='-C link-arg=-zstack-size=65536 -C link-arg=--initial-memory=196608 -C link-arg=--max-memory=524288'
cd "$TASK_ROOT/workloads/fft-scaling"
{
  date -Iseconds
  rustc +nightly-2023-10-08 --version
  shasum -a 256 src/lib.rs Cargo.toml Cargo.lock
  printf 'RUSTFLAGS=%s\n' "$RUSTFLAGS"
} > "$RUN/environment.log"
CMD=(cargo +nightly-2023-10-08 build --offline --locked --release --target wasm32-unknown-unknown)
printf '%q ' "${CMD[@]}" > "$RUN/command.log"
printf '\n' >> "$RUN/command.log"
/usr/bin/time -v -o "$RUN/resources.log" "${CMD[@]}" > "$RUN/build.log" 2>&1
cp "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/zkmain_sensor_fft.wasm" "$RUN/fft-scaling.wasm"
shasum -a 256 "$RUN/fft-scaling.wasm" > "$RUN/wasm.sha256"
cat "$RUN/build.log" "$RUN/wasm.sha256"
