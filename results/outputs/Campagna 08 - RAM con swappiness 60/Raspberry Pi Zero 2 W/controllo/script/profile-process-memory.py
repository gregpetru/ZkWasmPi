#!/usr/bin/env python3
"""Profile RSS/PSS of a command and associate samples with streamed zkWasm phases."""

from __future__ import annotations

import argparse
import csv
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import threading
import time


BROAD_PHASE_RE = re.compile(r"^\[(\d+)/8\]\s*(.*?)(?:\.\.\.)?$")
START_RE = re.compile(r"^(?:··)*Start:\s*(.*?)\s*$")
END_RE = re.compile(r"^(?:··)*End:\s*(.*?)(?:\s+\.{3,}.*)?$")


def slug(value: str) -> str:
    value = value.strip().lower().replace("(s)", "")
    value = re.sub(r"[^a-z0-9]+", "_", value)
    return value.strip("_") or "unknown"


def process_group_members(pgid: int) -> list[int]:
    members: list[int] = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
            fields = stat[stat.rfind(")") + 2 :].split()
            if int(fields[2]) == pgid:  # field 5 (pgrp), after pid and comm
                members.append(int(entry.name))
        except (OSError, ValueError, IndexError):
            continue
    return members


def read_kib_value(path: Path, key: str) -> int:
    try:
        for line in path.read_text().splitlines():
            if line.startswith(key + ":"):
                return int(line.split()[1])
    except (OSError, ValueError):
        pass
    return 0


def process_memory(pids: list[int]) -> tuple[int, int]:
    rss_kib = 0
    pss_kib = 0
    for pid in pids:
        proc = Path("/proc") / str(pid)
        rss_kib += read_kib_value(proc / "status", "VmRSS")
        pss_kib += read_kib_value(proc / "smaps_rollup", "Pss")
    return rss_kib, pss_kib


def system_memory() -> tuple[int, int, int]:
    values: dict[str, int] = {}
    try:
        for line in Path("/proc/meminfo").read_text().splitlines():
            key, raw = line.split(":", 1)
            values[key] = int(raw.split()[0])
    except (FileNotFoundError, ValueError, IndexError):
        return 0, 0, 0
    swap_used = values.get("SwapTotal", 0) - values.get("SwapFree", 0)
    return values.get("MemTotal", 0), values.get("MemAvailable", 0), swap_used


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--interval", type=float, default=0.1)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    command = args.command[1:] if args.command[:1] == ["--"] else args.command
    if not command:
        parser.error("a command is required after --")
    if args.interval < 0.02:
        parser.error("--interval must be at least 0.02 seconds")

    output_dir = args.output_dir.resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    timeline_path = output_dir / "memory-timeline.csv"
    events_path = output_dir / "phase-events.csv"
    log_path = output_dir / "command.log"
    summary_path = output_dir / "profile-summary.json"

    state_lock = threading.Lock()
    state = {"broad_phase": "startup", "phase": "startup", "stack": []}
    start_epoch = time.time()
    start_monotonic = time.monotonic()

    process = subprocess.Popen(
        command,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        bufsize=1,
        start_new_session=True,
    )
    pgid = os.getpgid(process.pid)

    def forward_signal(signum: int, _frame: object) -> None:
        try:
            os.killpg(pgid, signum)
        except ProcessLookupError:
            pass

    signal.signal(signal.SIGINT, forward_signal)
    signal.signal(signal.SIGTERM, forward_signal)

    events_file = events_path.open("w", newline="", buffering=1)
    events_writer = csv.writer(events_file)
    events_writer.writerow(["epoch", "elapsed_ms", "event", "broad_phase", "phase", "message"])
    log_file = log_path.open("w", buffering=1)

    def read_output() -> None:
        assert process.stdout is not None
        for raw_line in process.stdout:
            elapsed_ms = int((time.monotonic() - start_monotonic) * 1000)
            epoch = time.time()
            line = raw_line.rstrip("\n")
            log_file.write(f"[{elapsed_ms:010d} ms] {line}\n")
            clean = line.strip()
            event = "log"
            with state_lock:
                broad_match = BROAD_PHASE_RE.match(clean)
                start_match = START_RE.match(clean)
                end_match = END_RE.match(clean)
                if broad_match:
                    state["broad_phase"] = f"{broad_match.group(1)}_{slug(broad_match.group(2))}"
                    state["stack"] = []
                    state["phase"] = state["broad_phase"]
                    event = "broad_phase"
                elif start_match:
                    name = slug(start_match.group(1))
                    state["stack"].append(name)
                    state["phase"] = name
                    event = "start"
                elif end_match:
                    name = slug(end_match.group(1))
                    state["phase"] = name
                    event = "end"
                    if state["stack"]:
                        state["stack"].pop()
                    state["phase"] = state["stack"][-1] if state["stack"] else state["broad_phase"]
                broad_phase = str(state["broad_phase"])
                phase = str(state["phase"])
            if event != "log" or "phase_timing" in clean:
                events_writer.writerow([f"{epoch:.6f}", elapsed_ms, event, broad_phase, phase, clean])

    reader = threading.Thread(target=read_output, name="output-reader", daemon=True)
    reader.start()

    peak_rss_kib = 0
    peak_pss_kib = 0
    sample_count = 0
    with timeline_path.open("w", newline="", buffering=1) as timeline_file:
        writer = csv.writer(timeline_file)
        writer.writerow([
            "epoch", "elapsed_ms", "broad_phase", "phase", "process_count",
            "rss_tree_kib", "pss_tree_kib", "system_mem_total_kib",
            "system_mem_available_kib", "swap_used_kib",
        ])
        next_sample = time.monotonic()
        while process.poll() is None:
            now = time.monotonic()
            pids = process_group_members(pgid)
            rss_kib, pss_kib = process_memory(pids)
            mem_total, mem_available, swap_used = system_memory()
            with state_lock:
                broad_phase = str(state["broad_phase"])
                phase = str(state["phase"])
            writer.writerow([
                f"{time.time():.6f}", int((now - start_monotonic) * 1000), broad_phase,
                phase, len(pids), rss_kib, pss_kib, mem_total, mem_available, swap_used,
            ])
            peak_rss_kib = max(peak_rss_kib, rss_kib)
            peak_pss_kib = max(peak_pss_kib, pss_kib)
            sample_count += 1
            next_sample += args.interval
            time.sleep(max(0.0, next_sample - time.monotonic()))

    return_code = process.wait()
    reader.join(timeout=5)
    events_file.close()
    log_file.close()
    end_epoch = time.time()
    summary = {
        "command": command,
        "return_code": return_code,
        "interval_seconds": args.interval,
        "samples": sample_count,
        "start_epoch": start_epoch,
        "end_epoch": end_epoch,
        "duration_seconds": end_epoch - start_epoch,
        "peak_rss_tree_kib": peak_rss_kib,
        "peak_pss_tree_kib": peak_pss_kib,
        "timeline": timeline_path.name,
        "phase_events": events_path.name,
        "log": log_path.name,
    }
    summary_path.write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))
    return return_code


if __name__ == "__main__":
    raise SystemExit(main())
