#!/usr/bin/env bash
set -euo pipefail
TASK_ROOT=$(cd "$(dirname "$0")/.." && pwd)
ID=${1:?Usage: bash scripts/run-checked-regressions.sh new-run-id}
[[ "$ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
RUN="$TASK_ROOT/logs/$ID"
mkdir "$RUN"
cp "$0" "$RUN/runner.sh"
printf 'preparing\n' > "$RUN/status"
finish() {
  local rc=$?
  printf '%s\n' "$rc" > "$RUN/exit_code"
  date -Iseconds > "$RUN/finished_at"
  if ((rc==0)); then printf 'passed\n' > "$RUN/status"; else printf 'failed\n' > "$RUN/status"; fi
}
trap finish EXIT
exec 9>"$TASK_ROOT/component-tests.lock"
flock -n 9 || { echo 'Another experimental test is running' >&2; exit 2; }
export PATH="/home/debian/.cargo/bin:$PATH"
export RAYON_NUM_THREADS=4 CARGO_BUILD_JOBS=2 CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR="$TASK_ROOT/target"
cd "$TASK_ROOT/engine"
{
  date -Iseconds
  rustc --version
  shasum -a 256 Cargo.lock crates/zkwasm/Cargo.toml
  rg --files crates/zkwasm/src crates/specs/src | sort | xargs shasum -a 256
} > "$RUN/environment.log"
printf 'running\n' > "$RUN/status"
CMD=(cargo test -p delphinus-zkwasm --release --locked --features low-k-checked,compact-circuit --lib sparse_ -- --nocapture --test-threads=1)
printf '%q ' "${CMD[@]}" > "$RUN/command.log"
printf '\n' >> "$RUN/command.log"
/usr/bin/time -v -o "$RUN/resources.log" "${CMD[@]}" > "$RUN/tests.log" 2>&1
set +e
cargo test -p delphinus-zkwasm --release --locked --no-run --lib --features low-k-checked,continuation,compact-circuit > "$RUN/guard.log" 2>&1
GUARD_RC=$?
set -e
if ((GUARD_RC==0)); then echo 'Checked+continuation guard unexpectedly compiled' >&2; exit 1; fi
rg -q 'low-k-checked.*continuation|continuation.*low-k-checked' "$RUN/guard.log"
printf 'guard_exit=%s expected_rejection=true\n' "$GUARD_RC" > "$RUN/guard-result.txt"
tail -8 "$RUN/tests.log"
cat "$RUN/guard-result.txt"
