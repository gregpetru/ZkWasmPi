# Pi 5 zkWasm optimization summary

Run: `pi5-optimization-overnight-20260918-v4`

| Variant | Runs verified | Prove mean ± sd | Range | Delta vs baseline | Speedup | RSS mean | CPU mean |
|---|---:|---:|---:|---:|---:|---:|---:|
| baseline-profile | 5/5 | 19.378 ± 0.052 s | 19.32–19.46 s | +0.00% | 1.000× | 294950 KiB | 355.0% |
| lto-lean | 5/5 | 20.018 ± 0.066 s | 19.96–20.13 s | +3.30% | 0.968× | 290266 KiB | 345.6% |
| pgo-training | 3/3 | 23.997 ± 0.012 s | 23.99–24.01 s | +23.83% | 0.808× | 303723 KiB | 343.0% |
| pgo-lto | 0 | n/a | n/a | n/a | n/a | n/a | n/a |

## Selected result

Fastest validated candidate: **lto-lean**, 20.018 s mean, +3.30% versus baseline.
