# STATUS-FINAL

Current HEAD `bebdd37` (`chore: keep the fmt backup directory out of the repo`),
branch `main`, in sync with `origin/main` (both `bebdd37`) (git). Previous
commits: a9d25a0, 060bd95, c24c4db, 2e7e4c5 (git log --oneline -5).

## Gates and tests

- Full workspace (GATE-REPORT-9.md, 2026-12-23, HEAD 060bd95, dirty shared tree): 23 targets, **11237 passed / 0 failed / 6 ignored**, exit 0.
- lib **11061**, GUI **106** (GATE-REPORT-9.md).
- The 6 ignored are the real-environment checks needing SDK + JDK + warm Gradle cache and/or a device (GATE-REPORT-9.md).

## Clippy and fmt

- `cargo clippy --locked --all-targets`: **0 warning blocks** (CLIPPY-TRIAGE.md).
- rustfmt debt: 695 -> **473** distinct files failing `cargo fmt --check`; the rest is pre-existing in untouched files (CLIPPY-TRIAGE.md).

## Release build and package

- `cargo build --locked --release`: **PASS**, 139.9 s, 0 warnings (HEAD b434405); `rstudio.exe --help` exit 0 (RELEASE-BUILD-REPORT.md).
- Binary `target\release\rstudio.exe`: **1,073,664 bytes** (earlier run: 1,070,592 bytes) (RELEASE-BUILD-REPORT.md).
- Release-mode lib tests: **11061 passed / 0 failed** on rerun; the first run had 2 `StorageFull` failures with D: at 0 bytes free, not assertions (RELEASE-BUILD-REPORT.md).
- Portable zip: **7,870,519 B (7.51 MB)**, SHA256 `2111584e...e1dfd` matches the checksum file, 6 entries (RELEASE-BUILD-REPORT.md; BENCHMARKS.md's 5,829,020 B zip is the older 2026-12-16 measurement).

## Device evidence

- Redmi 6A `dea7de7b7d29`, Android 9 / API 28, MIUI V11: **40 rows PASS, 0 FAIL, 1 SKIPPED-API28** (wireless pairing needs API 30+), **9 BLOCKED**; `gui_real_run` integration PASS (1 passed, 0 failed, 45.47 s) (DEVICE-EVIDENCE.md). Phone is disconnected now; cleanup pending on reconnect (DEVICE-EVIDENCE.md).
- Compatibility tier 0: exit 0; operations pass 6 / failed 0 / blocked 0 / untested 3 / n/a 3; checks pass 2 (DEVICE-EVIDENCE.md).

## Real toolchain

- **4/4 tests PASS**, 0 failures: `real_build` 1/1 (2963.07 s), `real_sync` 2/2 (52.89 s), `real_variants` 1/1 (9.86 s), `real_new_project` 1/1 (39.91 s, deployed to `dea7de7b7d29`) (REAL-TOOLCHAIN-REPORT.md).

## Performance (optimized, median ms, 9 samples, 2026-12-21 95f133d)

`highlight_full` 2.552, `highlight_incremental_one_line` 3.015,
`line_index_lookup_x1000` 3.059, `bracket_match_nested_200` 0.003,
`livetemplate_fill_mirror` 0.001, `fuzzy_rank_10k` 10.214,
`json_format_medium` 0.107, `line_index_build_10k` 0.185, `diff_large` 0.523,
`find_in_files_generated` 0.759, `json_format_large` 4.600,
`studio_open_fixture` 5.926, `project_index_fixture` 0.075,
`workspace_restore_fixture` 0.002, `studio_open_stress` 21.886,
`project_index_stress` 13.091, `large_file_open_10mb` 11.586,
`large_file_full_highlight_10mb` 356.901, `tab_switch_fixture` 0.006,
`undo_100_edits` 0.006 (BENCHMARKS.md).

## Ledger

- `LEDGER-FINAL.md` does not exist; catalog ledger from `docs/LEDGER-SUMMARY.md` (snapshot 2026-12-21): 800 rows, **9 passed / 387 wired / 231 partial / 173 helper**, 40 groups of 20.
- Proposal ledger (INTEGRATION-CERTIFICATE.md, 2026-12-23): **365** proposals - rebased 17 / retired 91 / needs-author 3 / applied 2 / dropped 0 / no verdict 252; content check of the 56 open gui ids: 52 present / 4 partial / **0 truly missing**.

## Blocked, and why

- 9 device rows: emulator/AVD-only, Wear, Compose-only, multi-device or missing test dependencies (DEVICE-EVIDENCE.md).
- Remote device streaming: no hosted-device provider or account (DEVICE-EVIDENCE.md).
- 4 proposal ids present only in adapted form; 252 proposals have no verdict (INTEGRATION-CERTIFICATE.md).
- Compose preview: needs an external Kotlin/Compose host; signing: unsigned output only, no credentials; Linux/macOS untested; compatibility tiers 1-5 not started (COMPATIBILITY.md).

## Re-prove

```powershell
git status -sb
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1
cargo test --locked --no-fail-fast
cargo clippy --locked --all-targets
cargo fmt --check
cargo build --locked --release
cargo test --locked --release --lib
.\packaging\portable.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\compatibility\run.ps1 --tier 0
cargo test --locked --test real_build -- --ignored --nocapture
cargo test --locked --test real_sync -- --ignored --nocapture
cargo test --locked --test real_variants -- --ignored --nocapture
cargo test --locked --test real_new_project -- --ignored --nocapture
cargo bench --bench ide -- --runs 5
$rows = Get-Content '.coding-progress/features.json' -Raw | ConvertFrom-Json
$rows | Group-Object state | Sort-Object Name | ForEach-Object { "$($_.Name) $($_.Count)" }
```
