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


def process_io_and_faults(pids: list[int]) -> tuple[int, int, int, int]:
    totals = [0, 0, 0, 0]
    for pid in pids:
        proc = Path("/proc") / str(pid)
        try:
            values = dict(line.split(":", 1) for line in (proc / "io").read_text().splitlines())
            for i, key in enumerate(("rchar", "read_bytes", "syscr")):
                totals[i] += int(values.get(key, "0"))
            fields = (proc / "stat").read_text().split(")", 1)[1].split()
            totals[3] += int(fields[9])  # majflt, field 12 in /proc/PID/stat
        except (OSError, ValueError, IndexError):
            continue
    return tuple(totals)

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


def read_integer_file(path: Path, default: int = -1) -> int:
    try:
        return int(path.read_text().strip())
    except (OSError, ValueError):
        return default


def read_counter_file(path: Path, count: int, default: int = -1) -> list[int]:
    try:
        values = [int(value) for value in path.read_text().split()]
        return (values + [default] * count)[:count]
    except (OSError, ValueError):
        return [default] * count


def vmstat_counters() -> dict[str, int]:
    wanted = {
        "pswpin", "pswpout", "pgmajfault", "pgfault", "pgscan_kswapd",
        "pgscan_direct", "pgsteal_kswapd", "pgsteal_direct",
    }
    try:
        values = {}
        for line in Path("/proc/vmstat").read_text().splitlines():
            name, raw = line.split()
            if name in wanted:
                values[name] = int(raw)
        return {name: values.get(name, -1) for name in sorted(wanted)}
    except (OSError, ValueError):
        return {name: -1 for name in sorted(wanted)}


def pressure_totals(resource: str) -> tuple[int, int]:
    totals = {"some": -1, "full": -1}
    try:
        for line in (Path("/proc/pressure") / resource).read_text().splitlines():
            fields = dict(item.split("=", 1) for item in line.split()[1:])
            if "total" in fields:
                totals[line.split()[0]] = int(fields["total"])
    except (OSError, ValueError, IndexError):
        pass
    return totals["some"], totals["full"]


def temperature_millic() -> int:
    for path in sorted(Path("/sys/class/thermal").glob("thermal_zone*/temp")):
        value = read_integer_file(path)
        if value >= 0:
            return value
    return -1


def cpu_frequency_khz() -> int:
    paths = sorted(Path("/sys/devices/system/cpu/cpufreq").glob("policy*/scaling_cur_freq"))
    return read_integer_file(paths[0]) if paths else -1


def system_counters() -> list[int]:
    vm = vmstat_counters()
    zram_stat = read_counter_file(Path("/sys/block/zram0/stat"), 11)
    zram_mm = read_counter_file(Path("/sys/block/zram0/mm_stat"), 9)
    zram_io = read_counter_file(Path("/sys/block/zram0/io_stat"), 4)
    zram_bd = read_counter_file(Path("/sys/block/zram0/bd_stat"), 3)
    mmc_stat = read_counter_file(Path("/sys/block/mmcblk0/stat"), 11)
    io_some, io_full = pressure_totals("io")
    mem_some, mem_full = pressure_totals("memory")
    cpu_freq = cpu_frequency_khz()
    temp = temperature_millic()
    try:
        swappiness = int(Path("/proc/sys/vm/swappiness").read_text().strip())
    except (OSError, ValueError):
        swappiness = -1
    return [
        swappiness,
        vm["pswpin"], vm["pswpout"], vm["pgmajfault"], vm["pgfault"],
        vm["pgscan_kswapd"], vm["pgscan_direct"],
        vm["pgsteal_kswapd"], vm["pgsteal_direct"],
        zram_stat[0], zram_stat[2], zram_stat[4], zram_stat[6],
        zram_mm[0], zram_mm[1], zram_mm[2], zram_mm[4],
        zram_io[0], zram_io[1], zram_io[2], zram_io[3],
        zram_bd[0], zram_bd[1], zram_bd[2],
        mmc_stat[0], mmc_stat[2], mmc_stat[4], mmc_stat[6],
        io_some, io_full, mem_some, mem_full, cpu_freq, temp,
    ]


SYSTEM_COUNTER_COLUMNS = [
    "swappiness", "vm_pswpin_pages", "vm_pswpout_pages", "vm_pgmajfault",
    "vm_pgfault", "vm_pgscan_kswapd", "vm_pgscan_direct", "vm_pgsteal_kswapd",
    "vm_pgsteal_direct", "zram_reads_completed", "zram_sectors_read",
    "zram_writes_completed", "zram_sectors_written", "zram_orig_data_bytes",
    "zram_compr_data_bytes", "zram_mem_used_bytes", "zram_mem_used_max_bytes",
    "zram_failed_reads", "zram_failed_writes", "zram_invalid_io", "zram_notify_free",
    "zram_bd_count_4k", "zram_bd_reads_4k", "zram_bd_writes_4k",
    "mmc_reads_completed", "mmc_sectors_read", "mmc_writes_completed",
    "mmc_sectors_written", "psi_io_some_total_us", "psi_io_full_total_us",
    "psi_mem_some_total_us", "psi_mem_full_total_us", "cpu_frequency_khz",
    "temperature_millic",
]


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
            "system_mem_available_kib", "swap_used_kib", *SYSTEM_COUNTER_COLUMNS,
            "process_rchar_bytes", "process_read_bytes", "process_read_syscalls", "process_major_faults",
        ])
        next_sample = time.monotonic()
        while process.poll() is None:
            now = time.monotonic()
            pids = process_group_members(pgid)
            rss_kib, pss_kib = process_memory(pids)
            mem_total, mem_available, swap_used = system_memory()
            counters = system_counters()
            proc_io = process_io_and_faults(pids)
            with state_lock:
                broad_phase = str(state["broad_phase"])
                phase = str(state["phase"])
            writer.writerow([
                f"{time.time():.6f}", int((now - start_monotonic) * 1000), broad_phase,
                phase, len(pids), rss_kib, pss_kib, mem_total, mem_available, swap_used,
                *counters, *proc_io,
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
