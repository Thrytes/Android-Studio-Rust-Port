# STATUS-FINAL

Current HEAD `588dba0` (`feat(lsp): map more extensions to language ids`),
branch `main`, 2 commits ahead of `origin/main` (`447440d`), shared working tree with
uncommitted worker edits (git status -sb); last 5 commits 588dba0, f6bee08, 447440d, e8874c9, e9e5230 (git log --oneline -5).

## Gates and tests

- Full workspace (GATE-REPORT-14.md, HEAD 447440d, dirty shared tree): 23 targets, **11415 passed / 0 failed / 7 ignored**, exit 0; lib **11176**, GUI **169**; no failing names. Current suite after later worker changes: lib **11194**, GUI **173**.
- The 7 ignored are real-environment checks needing SDK + JDK + warm Gradle cache and/or a device, plus the real Dart Analysis Server check (GATE-REPORT-14.md; PLUGIN-M1-EVIDENCE.md).
- Plugin system M1 (PLUGIN-M1-EVIDENCE.md): six plugin modules (`pluginmanifest`, `pluginregistry`, `pluginrun`, `plugininstall`, `pluginlsp`, `pluginlifecycle`) plus `dartdebug`; Plugins dialog; real Dart Analysis Server acceptance 1 passed (Dart 3.14) - M2 in progress, not done (PLUGIN-M2-EVIDENCE.md, PLUGIN-M2-WIRING.md, PLUGIN-M2-REMAINING.md): plugin `[contributes.filetypes]` routing is wired (`Registry.filetypes` + `pluginlsp::language_matches_with_filetypes`, used by `Studio::plugin_lsp_for` / `lsp_did_open`); `lsp::language_id` maps many extensions (python, ts/tsx, js/jsx/mjs/cjs, json/jsonc, yaml/yml, html/htm, css, md/markdown, rs, cpp/cc/cxx/hpp/hh, c, sh, toml, go, rb, php, swift, cs, lua, sql, vue, svelte, scss, less) plus `Dockerfile` by file name; run configurations, the Flutter App wizard template, the Dart DAP launch framing and Hot Reload (`r`) / Hot Restart (`R`) buttons in the Build panel for running plugin configs are in. Outstanding: run-on-device (no device attached; hot reload is unproven there), the breakpoint UI and the Widget Inspector/DevTools (not started); binary IntelliJ plugins are out of scope.

## Clippy and fmt

- `cargo clippy --locked --lib -- -D warnings`: **PASS**, exit 0 (verified 2026-12-23; the all-targets run by a concurrent worker is where CLIPPY-TRIAGE.md's **0 warning blocks** figure comes from).
- `cargo fmt --check`: **fails** on 7 files, all with uncommitted worker edits right now - plugininstall.rs, pluginlifecycle.rs, pluginlsp.rs, pluginmanifest.rs, studio.rs, tests/gui.rs, tests/plugins.rs; their HEAD versions are fmt-clean, so there is **no pre-existing debt**. Moving target while workers edit (verified 2026-12-23; the earlier "passes, 0 debt" claim predates these edits, and CLIPPY-TRIAGE.md's 695 -> 473 figure is stale).

## Release build and package

- `cargo build --locked --release`: **PASS**, 139.9 s, 0 warnings (HEAD b434405); `rstudio.exe --help` exit 0; binary `target\release\rstudio.exe` **1,073,664 bytes** (earlier run 1,070,592 bytes) (RELEASE-BUILD-REPORT.md).
- Release-mode lib tests: **11061 passed / 0 failed** on rerun; the first run had 2 `StorageFull` failures with D: at 0 bytes free, not assertions (RELEASE-BUILD-REPORT.md).
- Portable zip: **8,027,461 B (7.66 MB)**, SHA256 `03cf0048...20d771` matches the checksum file, 6 whitelisted entries, `rstudio.exe --help` exit 0, rebuilt 2026-12-23 (RELEASE-BUILD-REPORT.md; BENCHMARKS.md's 5,829,020 B zip is the older 2026-12-16 measurement).

## Device evidence

- Redmi 6A `dea7de7b7d29`, Android 9 / API 28, MIUI V11: **40 rows PASS, 0 FAIL, 1 SKIPPED-API28** (wireless pairing needs API 30+), **9 BLOCKED**; `gui_real_run` integration PASS (1 passed, 0 failed, 45.47 s); phone disconnected now, cleanup pending on reconnect (DEVICE-EVIDENCE.md).
- Compatibility tier 0: exit 0; operations pass 6 / failed 0 / blocked 0 / untested 3 / n/a 3; checks pass 2 (DEVICE-EVIDENCE.md).

## Real toolchain

- **4/4 tests PASS**, 0 failures: `real_build` 1/1 (2963.07 s), `real_sync` 2/2 (52.89 s), `real_variants` 1/1 (9.86 s), `real_new_project` 1/1 (39.91 s, deployed to `dea7de7b7d29`) (REAL-TOOLCHAIN-REPORT.md).

## Performance (optimized, median ms, 9 samples, 2026-12-21 95f133d)

`highlight_full` 2.552, `highlight_incremental_one_line` 3.015, `line_index_lookup_x1000` 3.059, `bracket_match_nested_200` 0.003, `livetemplate_fill_mirror` 0.001,
`fuzzy_rank_10k` 10.214, `json_format_medium` 0.107, `line_index_build_10k` 0.185, `diff_large` 0.523, `find_in_files_generated` 0.759,
`json_format_large` 4.600, `studio_open_fixture` 5.926, `project_index_fixture` 0.075, `workspace_restore_fixture` 0.002, `studio_open_stress` 21.886,
`project_index_stress` 13.091, `large_file_open_10mb` 11.586, `large_file_full_highlight_10mb` 356.901, `tab_switch_fixture` 0.006, `undo_100_edits` 0.006 (BENCHMARKS.md).

## Ledger

- Catalog ledger (LEDGER-FINAL.md, 2026-12-23): 800 rows (RS-001..RS-800), **9 passed / 394 wired / 228 partial / 169 helper**; `docs/LEDGER-SUMMARY.md`'s 387/231/173 snapshot is older.
- Proposal ledger (INTEGRATION-CERTIFICATE.md, 2026-12-23): **365** proposals - rebased 17 / retired 91 / needs-author 3 / applied 2 / dropped 0 / no verdict 252; content check of the 56 open gui ids: 52 present / 4 partial / **0 truly missing**.

## Blocked, and why

- 9 device rows: emulator/AVD-only, Wear, Compose-only, multi-device or missing test dependencies; remote device streaming has no hosted provider or account (DEVICE-EVIDENCE.md).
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
$rows = Get-Content '.coding-progress/features.json' -Raw | ConvertFrom-Json; $rows | Group-Object state | Sort-Object Name | ForEach-Object { "$($_.Name) $($_.Count)" }
```
