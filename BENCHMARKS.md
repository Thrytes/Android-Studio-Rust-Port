# Benchmarks

No benchmark numbers are published yet. This file records the harness design
and the measurement rules so the first numbers are reproducible and honest.

## Targets (engineering goals, not measurements)

| Metric | Target |
|---|---|
| Cold launch to usable empty workspace | < 2 s |
| Empty IDE private memory | < 150 MB |
| Medium-project IDE private memory | < 500 MB |
| Idle CPU after settling | < 1% of total system capacity |
| Input-to-present latency, p95 | < 10 ms on declared hardware |
| Open a 10 MB source file to first editable viewport | < 500 ms |
| Switch between resident tabs | < 20 ms |
| Warm indexed search, p95 | < 50 ms |
| Typical single editor undo, p95 | < 10 ms |
| Scrolling | 60 FPS sustained, aim 120 |
| Installer, excluding external SDKs | < 150 MB |

## Rules

- Measure optimized binaries (`cargo build --release`), same hardware, power
  mode, project revision, SDK/JDK and cache state.
- Separate cold and warm runs; report sample count, raw data, median, p95,
  peak memory and error rate.
- Report IDE-only and total process-tree memory separately. Count shared
  services once and document attribution.
- Never claim a speedup by postponing indexing or disabling a competing
  feature.
- Unavailable baselines are recorded as `unmeasured`, not estimated.

## Reproducing

Once the harness lands in `benchmarks/`, a run will be:

```powershell
# compile the release binaries first
cargo build --locked --release --bin rust-studio --bin rstudio
benchmarks\run.ps1 -Fixture fixtures\variants-app -Runs 5
```

Until then there is nothing to reproduce: the table above is a target list.
