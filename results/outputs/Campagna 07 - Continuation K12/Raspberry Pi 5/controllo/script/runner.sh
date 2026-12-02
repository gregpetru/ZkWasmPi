#!/usr/bin/env bash
set -euo pipefail
TASK_ROOT=$(cd "$(dirname "$0")/.." && pwd)
ID=${1:?Usage: bash scripts/run-fft-canaries.sh new-run-id fft-build-run statement-directory}
BUILD_ID=${2:?Missing FFT build run}
STATEMENTS=${3:?Missing trusted reference statements}
[[ "$ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
[[ "$BUILD_ID" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]+$ ]] || exit 2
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
WASM="$TASK_ROOT/logs/$BUILD_ID/fft-scaling.wasm"
[[ -f "$WASM" && -d "$STATEMENTS" ]] || exit 2
for N in 8 16 32 64 128 256 512 1024 2048 4096; do
  MODE=mock-sample
  if [[ "$N" == 8 ]]; then MODE=mock-all; fi
  bash scripts/run-experimental-cli.sh "$ID-n$N-trace" trace "$WASM" "$STATEMENTS/fft-$N.json" @run "$MODE"
done
PROOF_ID="$ID-n8-prove"
bash scripts/run-experimental-cli.sh "$PROOF_ID" prove "$WASM" "$STATEMENTS/fft-8.json" @run
ARTIFACTS="$TASK_ROOT/logs/$PROOF_ID/artifacts"
# Count comes from the separate trusted execution/reference canary, not the proof bundle.
COUNT=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["slices"])' "$TASK_ROOT/logs/$ID-n8-trace/artifacts/execution.json")
bash scripts/run-experimental-cli.sh "$ID-n8-verify" verify "$ARTIFACTS/params.TEST-ONLY.k12.bin" "$WASM" "$STATEMENTS/fft-8.json" "$COUNT" "$ARTIFACTS"
python3 - "$TASK_ROOT" "$ID" <<'PY'
import json
import sys
from pathlib import Path
root, run_id = Path(sys.argv[1]), sys.argv[2]
records = []
for n in [8,16,32,64,128,256,512,1024,2048,4096]:
    artifact = root / 'logs' / f'{run_id}-n{n}-trace' / 'artifacts'
    execution = json.loads((artifact / 'execution.json').read_text())
    mock = json.loads((artifact / 'mock-result.json').read_text())
    records.append({'n':n, 'instructions':execution['instructions'], 'slices':execution['slices'],
        'public_scalars':execution['public_scalars'], 'outputs':execution['outputs'],
        'reference_matches':execution['expected_io_matches'], 'mock_mode':mock['mode'],
        'mock_passed':mock['passed'], 'full_cryptographic_chain_verified':n==8})
path = root / 'logs' / run_id / 'result.json'
with path.open('x') as output:
    json.dump(records, output, indent=2)
    output.write('\n')
print(json.dumps(records, indent=2))
PY
