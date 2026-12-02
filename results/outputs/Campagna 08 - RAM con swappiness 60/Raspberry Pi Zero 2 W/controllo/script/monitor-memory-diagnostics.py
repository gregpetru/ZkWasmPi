#!/usr/bin/env python3
"""Read-only, low-rate Linux telemetry alongside the unchanged RAM profiler.

Missing counters are null, never zero. JSONL timestamps align with the original
memory timeline. System swap is not attributed to the prover; VmSwap is separate.
"""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import time


def read(path):
    try:
        return Path(path).read_text().strip()
    except (OSError, UnicodeError):
        return None


def counters(text):
    result = {}
    for line in (text or "").splitlines():
        fields = line.replace(":", " ", 1).split()
        if len(fields) > 1:
            try:
                result[fields[0]] = int(fields[1])
            except ValueError:
                pass
    return result


def integer(path):
    try:
        return int(read(path))
    except (TypeError, ValueError):
        return None


def processes(include_residents=False):
    provers, residents = [], []
    for entry in Path('/proc').iterdir():
        if not entry.name.isdigit():
            continue
        name = read(entry / 'comm')
        is_prover = bool(name and name.startswith('zkwasm-cli'))
        if not include_residents and not is_prover:
            continue
        status = counters(read(entry / 'status'))
        rss = status.get('VmRSS')
        if include_residents and rss is not None:
            residents.append({'pid': int(entry.name), 'name': name, 'rss_kib': rss,
                              'swap_kib': status.get('VmSwap')})
        if not is_prover:
            continue
        item = {'pid': int(entry.name), 'name': name,
                'rss_kib': rss, 'swap_kib': status.get('VmSwap'),
                'anonymous_rss_kib': status.get('RssAnon'),
                'file_rss_kib': status.get('RssFile'),
                'rss_high_water_kib': status.get('VmHWM')}
        raw = read(entry / 'stat')
        try:
            fields = raw[raw.rfind(')') + 2:].split()
            item.update(minor_faults=int(fields[7]), major_faults=int(fields[9]),
                        cpu_user_ticks=int(fields[11]), cpu_system_ticks=int(fields[12]),
                        start_ticks=int(fields[19]))
        except (AttributeError, ValueError, IndexError):
            item['stat_unavailable'] = True
        provers.append(item)
    top = sorted(residents, key=lambda x: x['rss_kib'], reverse=True)[:8]
    return provers, top if include_residents else None


def sample(status_path, firmware=True, include_residents=False):
    mem = counters(read('/proc/meminfo'))
    vm = counters(read('/proc/vmstat'))
    provers, residents = processes(include_residents)
    throttle = None
    if firmware:
        try:
            r = subprocess.run(['vcgencmd', 'get_throttled'], capture_output=True,
                               text=True, timeout=0.8)
            if r.returncode == 0:
                throttle = r.stdout.strip()
        except (OSError, subprocess.TimeoutExpired):
            pass
    swap = None
    if 'SwapTotal' in mem and 'SwapFree' in mem:
        swap = mem['SwapTotal'] - mem['SwapFree']
    return {
        'epoch': time.time(), 'monotonic': time.monotonic(),
        'campaign_status': read(status_path),
        'temperature_millic': integer('/sys/class/thermal/thermal_zone0/temp'),
        'cpu_khz': integer('/sys/devices/system/cpu/cpufreq/policy0/scaling_cur_freq'),
        'throttled': throttle, 'loadavg': read('/proc/loadavg'),
        'memory_kib': {k: mem.get(k) for k in
                       ('MemTotal', 'MemAvailable', 'AnonPages', 'Cached', 'SwapCached', 'Slab')},
        'system_swap_used_kib': swap,
        'vm_counters': {k: vm.get(k) for k in ('pswpin', 'pswpout', 'pgmajfault', 'oom_kill')},
        'pressure_memory': read('/proc/pressure/memory'),
        'pressure_cpu': read('/proc/pressure/cpu'),
        'pressure_io': read('/proc/pressure/io'),
        'zram_mm_stat': read('/sys/block/zram0/mm_stat'),
        'provers': provers, 'top_rss_processes': residents,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--status', type=Path, required=True)
    parser.add_argument('--interval', type=float, default=1.0)
    parser.add_argument('--samples', type=int, default=0, help='0 = until signal')
    args = parser.parse_args()
    if args.interval < 1 or args.samples < 0:
        parser.error('interval must be >= 1 second; samples must be >= 0')
    running = True

    def stop(_signum, _frame):
        nonlocal running
        running = False

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    count = 0
    with args.output.open('x', buffering=1) as output:
        while running:
            start = time.monotonic()
            cpu_start = time.process_time()
            row = sample(args.status, include_residents=(count % 30 == 0))
            row['sample_wall_seconds'] = time.monotonic() - start
            row['monitor_cpu_seconds'] = time.process_time() - cpu_start
            row['monitor_pid'] = os.getpid()
            output.write(json.dumps(row, separators=(',', ':')) + '\n')
            count += 1
            if args.samples and count >= args.samples:
                break
            time.sleep(max(0, args.interval - (time.monotonic() - start)))


if __name__ == '__main__':
    main()
