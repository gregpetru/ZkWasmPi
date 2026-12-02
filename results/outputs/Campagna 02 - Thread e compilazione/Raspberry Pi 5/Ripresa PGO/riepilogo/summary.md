# Pi 5 PGO+LTO resume results

Run: `pi5-optimization-pgo-resume-20260919-v5`

| Variant | Verified | Prove mean ± sd | Range | Delta | Speedup | RSS mean | CPU mean |
|---|---:|---:|---:|---:|---:|---:|---:|
| baseline-profile | 5/5 | 19.378 ± 0.052 s | 19.32–19.46 s | +0.00% | 1.000× | 294950 KiB | 355.0% |
| lto-lean | 5/5 | 20.018 ± 0.066 s | 19.96–20.13 s | +3.30% | 0.968× | 290266 KiB | 345.6% |
| pgo-lto | 5/5 | 20.088 ± 1.663 s | 19.25–23.06 s | +3.66% | 0.965× | 290925 KiB | 343.2% |
