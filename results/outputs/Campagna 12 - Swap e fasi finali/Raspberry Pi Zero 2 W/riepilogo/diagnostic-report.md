# Pi0 K12 phase-5 swap/I/O diagnostic — 2026-10-26

## Protocol

Four verified `temperature-preprocess` low-k-checked K12 proofs, ordered swappiness 60, 1, 1, 60. Existing verified setup and the same Wasm/input were reused. For each proof, the monitor sampled process RSS/PSS, swap occupancy, `/proc/vmstat`, zram block/mm/backing-device counters, SD block counters, CPU frequency, and temperature every 100 ms; phase start/end events were timestamped. GNU `time -v` wrapped each CLI proof. All four proofs verified. Swappiness was restored to 60; see `control/campaign.status` and `control/swappiness.restored`.

The monitor itself appends a timeline to the SD card, so `mmcblk0` deltas include measurement-log writes and background system activity; they are not a pure count of proof-only disk traffic. Across the four runs, the system SD counters recorded 87,968–167,736 sectors read (about 45–86 MB) and 1,448–1,832 sectors written (about 0.74–0.94 MB). The kernel exposed no `/proc/pressure/io` or `/proc/pressure/memory` (PSI columns are -1).

## Results

| Run | Swappiness | Proof wall | `creating proof` | Phase 5 | Peak swap | `pswpin/out` pages | Phase-5 `pswpin` | Major faults | File inputs | zram backing writes |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 60 | 1:24.94 | 78.15 s | 5.25 s | 214.6 MB | 41,992 / 48,677 | 8,417 | 47,096 | 336,880 | 0 |
| 2 | 1 | 1:27.37 | 80.27 s | 5.50 s | 187.0 MB | 48,160 / 62,973 | 13,577 | 49,492 | 403,080 | 0 |
| 3 | 1 | 1:24.68 | 77.60 s | 5.30 s | 173.4 MB | 35,879 / 38,029 | 8,625 | 39,593 | 312,456 | 0 |
| 4 | 60 | 1:24.54 | 77.41 s | 5.40 s | 172.9 MB | 38,908 / 43,317 | 9,295 | 39,982 | 332,368 | 0 |


The two swappiness-60 runs averaged **84.74 s** proof wall time and **5.33 s** in phase 5. The two swappiness-1 runs averaged **86.03 s** and **5.40 s** in phase 5. With only two repeats per condition, the 1.29 s wall-time difference is descriptive, not evidence that either setting is faster. Phase-5 component times are tightly clustered: `eval_h_lookups` is about 2.04–2.07 s and `eval_h_shuffles` about 0.76–0.79 s.

Swap definitely occurred even at swappiness 1: `/proc/vmstat` `pswpin/pswpout` and zram block read/write sectors increased during each run; swap occupancy peaked at roughly 173–215 MiB. During phase 5, pages were read back from zram (`pswpin` rose by about 8,400–13,600 pages), while no `pswpout` increase was sampled in that phase. The zram backing-device counters (`bd_stat`) stayed at zero for all four runs, so these pages were compressed in RAM without zram writeback to its configured backing device. `time -v` still prints `Swaps: 0`; GNU documents this as process swap-outs, not a page-in/page-out counter, so the `/proc/vmstat` and zram counters are the relevant evidence.

**This experiment does not reproduce the historical slowdown.** The old `temperature-preprocess r002` had a 120.64 s phase 5, dominated by `eval_h_lookups` (61.58 s) and `eval_h_shuffles` (55.15 s). Here phase 5 is 5.25–5.50 s under both swappiness settings despite substantial zram traffic. The original old-run `time.txt` also showed 127,368 major faults and about 1.66 million filesystem-input blocks, versus about 39,600–49,500 major faults and 312,000–403,000 inputs in these four runs. That is consistent with exceptional paging/I/O wait during the old run, but does not identify zram compression as the cause. Occupied zram alone does not explain the outlier; intermittent swap churn or unrelated storage/system contention remains possible.

CPU frequency samples stayed at 1,000 MHz; measured temperatures ranged from 37.6 to 62.8 °C, with `vcgencmd get_throttled` reporting `0x0` in the before/after snapshots. This argues against thermal throttling in these four reruns, but cannot establish the old run's temperature state.

## Files

- `control/diagnostic-summary.csv`: one row per proof with timings, paging, zram, SD, CPU, and temperature deltas.
- `control/phase5-components.csv`: individual timing components of phase 5.
- `runs/temperature-preprocess-low-k-checked-k12/rNNN/attempt-1/profile/`: 100 ms memory/system timeline, phase events, and combined command log.
- `runs/temperature-preprocess-low-k-checked-k12/rNNN/attempt-1/prove.time`: GNU time resource statistics.
- `runs/temperature-preprocess-low-k-checked-k12/rNNN/attempt-1/environment-before.log` and `environment-after-prove.log`: exact per-run counter snapshots.
