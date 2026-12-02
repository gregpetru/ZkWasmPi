#!/usr/bin/env bash
set -euo pipefail
TASK_ROOT=$(cd "$(dirname "$0")/.." && pwd)
ID=${1:?Usage: bash scripts/validate-experimental-cli.sh new-validation-id}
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
cd "$TASK_ROOT"
run_cli() { bash scripts/run-experimental-cli.sh "$ID-$1" "${@:2}"; }
for CASE in empty zero; do
  run_cli "$CASE-prove" prove "workloads/smoke/$CASE.wat" "workloads/smoke/$CASE.json" @run
  ARTIFACTS="$TASK_ROOT/logs/$ID-$CASE-prove/artifacts"
  run_cli "$CASE-verify" verify "$ARTIFACTS/params.TEST-ONLY.k12.bin" "workloads/smoke/$CASE.wat" "workloads/smoke/$CASE.json" 1 "$ARTIFACTS"
done
ARTIFACTS="$TASK_ROOT/logs/$ID-zero-prove/artifacts"
for CASE in wrong-zero extra-zero; do
  if run_cli "$CASE-reject" verify "$ARTIFACTS/params.TEST-ONLY.k12.bin" workloads/smoke/zero.wat "workloads/smoke/$CASE.json" 1 "$ARTIFACTS"; then
    echo 'Expected public IO rejection was accepted' >&2; exit 1
  fi
  rg -q 'invalid proof|state link mismatch' "$TASK_ROOT/logs/$ID-$CASE-reject/cli.log"
done
if run_cli wrong-program-reject verify "$ARTIFACTS/params.TEST-ONLY.k12.bin" workloads/smoke/empty.wat workloads/smoke/zero.json 1 "$ARTIFACTS"; then
  echo 'Expected wrong-program rejection was accepted' >&2; exit 1
fi
rg -q 'invalid proof|state link mismatch' "$TASK_ROOT/logs/$ID-wrong-program-reject/cli.log"
set +e
run_cli partial prove workloads/smoke/carried-42.wat workloads/smoke/carried-42.json @run 1
PARTIAL_RC=$?
set -e
[[ "$PARTIAL_RC" == 3 ]] || { echo 'Expected explicit partial exit3' >&2; exit 1; }
ARTIFACTS="$TASK_ROOT/logs/$ID-partial/artifacts"
shasum -a 256 "$ARTIFACTS/proof-0.bin" > "$RUN/prefix-before.sha256"
run_cli resume resume "$ARTIFACTS/params.TEST-ONLY.k12.bin" workloads/smoke/carried-42.wat workloads/smoke/carried-42.json "$ARTIFACTS"
shasum -a 256 -c "$RUN/prefix-before.sha256" > "$RUN/prefix-after-check.txt"
run_cli resumed-verify verify "$ARTIFACTS/params.TEST-ONLY.k12.bin" workloads/smoke/carried-42.wat workloads/smoke/carried-42.json 3 "$ARTIFACTS"
printf 'PASS: real empty/zero IO, separate verify, false IO/length/program rejected, partial/resume full3-proof chain, prefix SHA unchanged\n' > "$RUN/result.txt"
cat "$RUN/result.txt"
