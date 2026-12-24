# Build19 benchmark baseline (before next audit batch)

Windows GNU native optimized executable SHA256 A4E0C50877805ADEFA763BEACE02176C9E3041E013BE82CBBEF28DD9BE4E6949, 0.0.1.build.19. This is the separately verified private candidate, before the next code changes. Fresh process per trial, 1100×725 logical px, 96 DPI, 100 synthetic rows. Three runs for every case, 80 confirmed input-to-paint events per run. 27/27 valid, 2160 samples, zero timeouts. No real account or intentional OBS/game load.

Median of three per-run warm p95 (ms). Min/max of per-run p95 in parentheses.

| Scenario | Flat | Static wallpaper | Animated wallpaper |
|---|---:|---:|---:|
| Short draft | 12.48 (7.28–22.77) | 8.00 (6.81–12.79) | 10.82 (9.89–11.36) |
| Long draft | 7.67 (7.48–15.76) | 7.28 (7.07–8.06) | 11.08 (10.80–11.60) |
| History scroll | 8.18 (7.80–8.69) | 8.64 (8.43–8.76) | 17.89 (14.50–18.83) |

Animated history scroll is measurably slower in this condition; do not claim relative improvement versus Build18 without a comparable baseline. These are native app input-to-paint times, not physical input-to-photon timing or a frame-rate benchmark. The raw machine/measurement JSON and native results are preserved separately. Repeat on the integrated candidate.
