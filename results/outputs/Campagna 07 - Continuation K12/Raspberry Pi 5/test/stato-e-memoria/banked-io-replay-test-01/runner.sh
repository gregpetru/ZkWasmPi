#!/usr/bin/env bash
set -euo pipefail
TASK_ROOT=${LOW_K_VM_TASK_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}
ID=${1:?Usage: bash scripts/run-vm-tests.sh new-run-id [mock|constraints|stress|real|build|replay|io|io-vm|io-binding|io-replay|cursor-real|cursor-replay] [source-run-for-replay]}
MODE=${2:-mock}
SOURCE_ID=${3:-}
[[ "$ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
[[ "$MODE" == mock || "$MODE" == constraints || "$MODE" == stress || "$MODE" == real || "$MODE" == build || "$MODE" == replay || "$MODE" == io || "$MODE" == io-vm || "$MODE" == io-binding || "$MODE" == io-replay || "$MODE" == cursor-real || "$MODE" == cursor-replay ]] || exit 2
if [[ "$MODE" == replay || "$MODE" == io-replay || "$MODE" == cursor-replay ]]; then
  [[ "$SOURCE_ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
  [[ -d "$TASK_ROOT/logs/$SOURCE_ID/artifacts" ]] || exit 2
fi
RUN="$TASK_ROOT/logs/$ID"
if [[ ${LOW_K_VM_RUNNER_SNAPSHOT:-} != "$RUN" ]]; then
  mkdir "$RUN"
  cp "$0" "$RUN/runner.sh"
  export LOW_K_VM_TASK_ROOT="$TASK_ROOT" LOW_K_VM_RUNNER_SNAPSHOT="$RUN"
  exec bash "$RUN/runner.sh" "$@"
fi
printf 'preparing\n' > "$RUN/status"
finish() {
  local rc=$?
  printf '%s\n' "$rc" > "$RUN/exit_code"
  date -Iseconds > "$RUN/finished_at"
  (cd "$TASK_ROOT/engine" && rg --files crates/zkwasm/src crates/zkwasm/tests crates/specs/src | sort | xargs shasum -a 256) > "$RUN/final-source.sha256"
  if (( rc == 0 )); then printf 'passed\n' > "$RUN/status"; else printf 'failed\n' > "$RUN/status"; fi
}
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
exec 9>"$TASK_ROOT/component-tests.lock"
flock -n 9 || { echo 'Another experimental test is running' >&2; exit 2; }
export PATH="/home/debian/.cargo/bin:$PATH"
export RAYON_NUM_THREADS=4 CARGO_BUILD_JOBS=2 CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR="$TASK_ROOT/target"
export VM_ARTIFACT_DIR="$RUN/artifacts"
unset VM_REPLAY_DIR IO_ARTIFACT_DIR IO_REPLAY_DIR
if [[ "$MODE" == io ]]; then export IO_ARTIFACT_DIR="$RUN/artifacts"; fi
if [[ "$MODE" == replay || "$MODE" == cursor-replay ]]; then
  unset VM_ARTIFACT_DIR
  export VM_REPLAY_DIR="$TASK_ROOT/logs/$SOURCE_ID/artifacts"
fi
if [[ "$MODE" == io-replay ]]; then
  unset VM_ARTIFACT_DIR
  export IO_REPLAY_DIR="$TASK_ROOT/logs/$SOURCE_ID/artifacts"
fi
cd "$TASK_ROOT/engine"
{
  date -Iseconds
  uname -a
  cargo --version
  rustc --version
  shasum -a 256 Cargo.lock crates/zkwasm/Cargo.toml crates/specs/Cargo.toml
  rg --files crates/zkwasm/src crates/zkwasm/tests crates/specs/src | sort | xargs shasum -a 256
} > "$RUN/environment.log" 2>&1
CMD=(cargo test -p delphinus-zkwasm --release --locked --features experimental-banked-continuation,timing --test continuation_banked_vm)
if [[ "$MODE" == io ]]; then
  CMD=(cargo test -p delphinus-zkwasm --release --locked --features experimental-banked-continuation,timing --test continuation_banked_io -- --nocapture --test-threads=1)
elif [[ "$MODE" == io-replay ]]; then
  CMD=(cargo test -p delphinus-zkwasm --release --locked --features experimental-banked-continuation,timing --test continuation_banked_io io_saved_poseidon_proofs_replay -- --ignored --nocapture --test-threads=1)
elif [[ "$MODE" == build ]]; then
  CMD+=(--no-run)
elif [[ "$MODE" == cursor-real ]]; then
  CMD+=(banked_vm_real_terminal_cursor_forgery -- --ignored --nocapture --test-threads=1)
elif [[ "$MODE" == cursor-replay ]]; then
  CMD+=(banked_vm_saved_terminal_cursor_forgery -- --ignored --nocapture --test-threads=1)
elif [[ "$MODE" == real ]]; then
  CMD+=(banked_vm_real_chain_and_adversarial_bundles -- --ignored --nocapture --test-threads=1)
elif [[ "$MODE" == replay ]]; then
  CMD+=(banked_vm_saved_chain_replay -- --ignored --nocapture --test-threads=1)
elif [[ "$MODE" == io-vm ]]; then
  CMD+=(banked_vm_io_4105_zero_outputs -- --ignored --nocapture --test-threads=1)
elif [[ "$MODE" == io-binding ]]; then
  CMD+=(banked_vm_k12_empty_and_zero_public_io -- --nocapture --test-threads=1)
elif [[ "$MODE" == stress ]]; then
  CMD+=(banked_vm_eid_above_65535_and_late_call -- --ignored --nocapture --test-threads=1)
elif [[ "$MODE" == constraints ]]; then
  CMD+=(banked_vm_k12_ -- --nocapture --test-threads=1)
else
  CMD+=(banked_vm_k12_write_42_preserves_frames_globals_and_reads_after_boundary -- --nocapture --test-threads=1)
fi
printf '%q ' "${CMD[@]}" > "$RUN/command.log"
printf '\n' >> "$RUN/command.log"
printf 'running\n' > "$RUN/status"
set +e
/usr/bin/time -v -o "$RUN/resources.log" "${CMD[@]}" > "$RUN/tests.log" 2>&1
RC=$?
set -e
tail -50 "$RUN/tests.log"
exit "$RC"
