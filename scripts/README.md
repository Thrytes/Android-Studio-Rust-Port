# Verification scripts

`verify.ps1` runs the fast verification suites in order, each as its own hidden
cargo process. It keeps going after a failure and exits 1 if any step failed.
Every child process is started with `Start-Process -WindowStyle Hidden` and its
output is redirected to a log file - the script never opens a visible window.

## Usage

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1 -Full
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1 -Bench
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1 -Full -Bench
```

## Steps (default)

```text
cargo check --locked
cargo test --locked --lib
cargo test --locked --test gui
cargo test --locked --test cli
cargo test --locked --test workflow_e2e
cargo test --locked --test terminal
cargo test --locked --test lsp
cargo test --locked --test subprocess_output
```

`-Full` adds:

```text
cargo test --locked --workspace --no-fail-fast
```

`-Bench` adds:

```text
cargo bench --bench ide -- --runs 5
```

Benchmark numbers live in `BENCHMARKS.md`; do not quote them elsewhere.

## Logs

Each step writes stdout and stderr to
`$env:TEMP\rstudio-verify\<timestamp>\NN-<step>.log` (stderr in `.log.err`).
The summary line prints the directory for the run.

## Exit codes

- `0` - every step passed.
- `1` - at least one step failed. All steps still ran; read the FAIL lines and
  their logs.

## Notes

The repository has pre-existing `cargo fmt` and `clippy` debt, so those checks
are not part of this fast gate; see `.coding-progress/blockers.md`.

## Full gate runs

| Date | Command | Per-step result | Exit code |
|---|---|---|---|
| 2026-12-17 | `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1 -Full` | check PASS, lib PASS, gui PASS, cli PASS, workflow_e2e PASS, terminal PASS, lsp FAIL, subprocess_output PASS, workspace PASS | 1 |

The `lsp` step failed with a transient compile error from another worker's
mid-edit of `src/studio.rs` (`no associated function or constant named
custom_preview_targets`). The isolated hidden re-run passed: `test result: ok.
10 passed; 0 failed`. Summary of the full run: `8 passed, 1 failed, 9 steps`.
