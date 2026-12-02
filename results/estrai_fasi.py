#!/usr/bin/env python3
"""Extract comparable proof macro-phase durations from deterministic K12 logs."""

from __future__ import annotations

import argparse
import csv
import math
from pathlib import Path
import re
import statistics


END_RE = re.compile(
    r"^(?:··)*End:\s+(.*?)\s*\.{3,}([0-9]+(?:\.[0-9]+)?)(ns|µs|us|ms|s)\s*$"
)
UNIT_TO_MS = {"ns": 1e-6, "µs": 1e-3, "us": 1e-3, "ms": 1.0, "s": 1_000.0}

PRE_PROOF_COLUMNS = [
    "phase_prove_load_image_ms",
    "phase_prove_load_params_ms",
    "phase_prove_compile_wasm_runtime_ms",
    "phase_prove_execute_wasm_ms",
    "phase_prove_finalize_execution_tables_ms",
    "phase_prove_write_context_ms",
    "phase_prove_write_traces_ms",
    "phase_prove_build_public_instances_ms",
    "phase_prove_load_proving_key_ms",
]

FINAL_EVALUATION_EVENTS = [
    "vanishing construct",
    "eval poly",
    "eval poly vanishing",
    "eval poly permutation",
    "eval poly lookups",
    "eval poly shuffles",
]

PHASES = [
    (1, "Caricamento e proving key"),
    (2, "Preparazione, commit, MSM/FFT"),
    (3, "Costruzione polinomio h"),
    (4, "Valutazione espressioni"),
    (5, "Permutazioni e valutazioni finali"),
    (6, "Multi-open e salvataggio"),
]

WORKLOAD_LABELS = {
    "temperature-base": "1 sensore",
    "temperature-preprocess": "1 sensore + preprocessing",
    "dual-sensor-fusion": "2 sensori + fusione",
    "sensor-fft-8": "Sensor FFT (8 punti)",
    "cpu-bound-alu": "CPU-bound ALU (WF3)",
}


def find_workspace_root(start: Path) -> Path:
    for candidate in (start.resolve(), *start.resolve().parents):
        if (candidate / "results/outputs").is_dir():
            return candidate
    raise FileNotFoundError("results/outputs non trovato")


def number(row: dict[str, str], key: str) -> float:
    try:
        value = float(row.get(key, "0") or 0)
    except ValueError:
        return 0.0
    return value if math.isfinite(value) else 0.0


def parse_end_events(path: Path) -> dict[str, float]:
    events: dict[str, float] = {}
    for line in path.read_text(errors="replace").splitlines():
        match = END_RE.match(line)
        if not match:
            continue
        name = match.group(1).strip().rstrip(".").strip().lower()
        events[name] = float(match.group(2)) * UNIT_TO_MS[match.group(3)]
    return events


def selected_k12_runs(path: Path) -> list[dict[str, str]]:
    with path.open(newline="") as source:
        rows = list(csv.DictReader(source))
    selected: dict[tuple[str, str, str, int], dict[str, str]] = {}
    for row in rows:
        if row.get("status") != "complete" or number(row, "verified") != 1:
            continue
        if row.get("profile") != "low-k-checked" or number(row, "k") != 12:
            continue
        key = (row["workload"], row["profile"], row["k"], int(number(row, "repetition")))
        rank = (number(row, "attempt"), number(row, "sequence"))
        previous = selected.get(key)
        previous_rank = (
            (number(previous, "attempt"), number(previous, "sequence")) if previous else (-1.0, -1.0)
        )
        if rank >= previous_rank:
            selected[key] = row
    return list(selected.values())


def phase_durations_ms(row: dict[str, str], events: dict[str, float]) -> list[float]:
    required = {
        "prepare ev",
        "h_poly",
        "expressions",
        "permutations",
        "eval_h_lookups",
        "eval_h_shuffles",
        "multi open",
        *FINAL_EVALUATION_EVENTS,
    }
    missing = sorted(required - events.keys())
    if missing:
        raise ValueError("eventi mancanti: " + ", ".join(missing))

    total = number(row, "prove_wall_seconds") * 1_000
    create_proof = number(row, "phase_prove_create_proof_ms")
    prepare_ev = events["prepare ev"]
    h_poly = events["h_poly"]
    expressions = events["expressions"]
    permutations = events["permutations"]
    eval_h_lookups = events["eval_h_lookups"]
    eval_h_shuffles = events["eval_h_shuffles"]
    final_evaluations = sum(events[name] for name in FINAL_EVALUATION_EVENTS)
    multi_open = events["multi open"]

    phase_1 = sum(number(row, column) for column in PRE_PROOF_COLUMNS) - prepare_ev
    phase_2 = prepare_ev + create_proof - h_poly - final_evaluations - multi_open
    phase_3 = h_poly - expressions - permutations - eval_h_lookups - eval_h_shuffles
    phase_4 = expressions
    phase_5 = permutations + eval_h_lookups + eval_h_shuffles + final_evaluations
    phase_6 = total - sum((phase_1, phase_2, phase_3, phase_4, phase_5))
    durations = [phase_1, phase_2, phase_3, phase_4, phase_5, phase_6]
    if min(durations) < 0:
        raise ValueError(f"durata negativa: {durations}")
    return durations


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--workspace", type=Path, default=Path.cwd())
    parser.add_argument("--output-dir", type=Path)
    args = parser.parse_args()

    workspace = find_workspace_root(args.workspace)
    logs = workspace / "results" / "outputs"
    output_dir = args.output_dir or (
        workspace / "results" / "tabelle"
    )
    output_dir.mkdir(parents=True, exist_ok=True)

    sources = {
        "Raspberry Pi Zero 2 W": [
            logs / "Campagna 03 - Sensori" / "Raspberry Pi Zero 2 W",
            logs / "Campagna 05 - FFT statica e CPU" / "Raspberry Pi Zero 2 W",
        ],
        "Raspberry Pi 3": [
            logs / "Campagna 03 - Sensori" / "Raspberry Pi 3",
            logs / "Campagna 05 - FFT statica e CPU" / "Raspberry Pi 3",
        ],
        "Raspberry Pi 5": [
            logs / "Campagna 03 - Sensori" / "Raspberry Pi 5",
            logs / "Campagna 05 - FFT statica e CPU" / "Raspberry Pi 5",
        ],
    }

    long_rows: list[dict[str, object]] = []
    for hardware, campaigns in sources.items():
        for campaign in campaigns:
          for row in selected_k12_runs(campaign / "riepilogo" / "misure-per-prova.csv"):
                repetition = int(number(row, "repetition"))
                attempt = int(number(row, "attempt"))
                log_path = (
                    campaign / "configurazioni" / row["condition"] / f"prova-{repetition:03d}"
                    / f"tentativo-{attempt}" / "prove.log"
                )
                if not log_path.exists():
                    raise FileNotFoundError(log_path)
                durations = phase_durations_ms(row, parse_end_events(log_path))
                for (phase_order, phase), duration_ms in zip(PHASES, durations):
                    long_rows.append({
                        "hardware": hardware,
                        "workload": row["workload"],
                        "workload_label": WORKLOAD_LABELS[row["workload"]],
                        "profile": row["profile"],
                        "k": 12,
                        "repetition": repetition,
                        "attempt": attempt,
                        "phase_order": phase_order,
                        "phase": phase,
                        "duration_seconds": duration_ms / 1_000,
                        "source_log": str(log_path.relative_to(workspace)),
                    })

    runs_path = output_dir / "proof-phase-runs-k12.csv"
    with runs_path.open("w", newline="") as target:
        writer = csv.DictWriter(target, fieldnames=list(long_rows[0]))
        writer.writeheader()
        writer.writerows(long_rows)

    grouped: dict[tuple[str, str, str, int, str], list[float]] = {}
    for row in long_rows:
        key = (
            str(row["hardware"]), str(row["workload"]), str(row["workload_label"]),
            int(row["phase_order"]), str(row["phase"]),
        )
        grouped.setdefault(key, []).append(float(row["duration_seconds"]))

    summary_rows = []
    for key, values in sorted(grouped.items()):
        hardware, workload, workload_label, phase_order, phase = key
        mean = statistics.mean(values)
        stddev = statistics.stdev(values)
        margin = 1.96 * stddev / math.sqrt(len(values))
        summary_rows.append({
            "hardware": hardware,
            "workload": workload,
            "workload_label": workload_label,
            "phase_order": phase_order,
            "phase": phase,
            "verified_runs": len(values),
            "mean_seconds": mean,
            "stddev_seconds": stddev,
            "mean_ci95_low_seconds": mean - margin,
            "mean_ci95_high_seconds": mean + margin,
        })

    summary_path = output_dir / "proof-phase-summary-k12.csv"
    with summary_path.open("w", newline="") as target:
        writer = csv.DictWriter(target, fieldnames=list(summary_rows[0]))
        writer.writeheader()
        writer.writerows(summary_rows)

    print(f"Wrote {len(long_rows)} phase observations to {runs_path}")
    print(f"Wrote {len(summary_rows)} group means to {summary_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
