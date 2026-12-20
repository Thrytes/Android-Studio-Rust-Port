# Commit plan

> Historical snapshot: this plan describes the working tree on 2026-12-17 19:56.
> It is kept as a record of that grouping, not as a current to-do list.
>
> Resolution checked 2026-12-20: every file in G1-G11 and the in-flight list
> was committed after `f3faf85` (`git log f3faf85..HEAD --name-only`), so the
> groups below are marked resolved. The excluded fixture `strings.xml` is still
> uncommitted and was never part of this plan. Current gate numbers live in
> [`COMPATIBILITY.md`](../COMPATIBILITY.md) and
> [`RELEASE-CHECKLIST.md`](../RELEASE-CHECKLIST.md), not here.

Snapshot: 2026-12-17 19:56 local; 95 working-tree files. Generated from read-only `git status --short` / `git diff --stat` / `git log`; nothing was staged or committed.

Verification: each group command was run hidden on 2026-12-17 and recorded below. A failed group is marked blocked and left unfixed - its files may belong to another worker.

Recent history:
- f3faf85 Jump from render failures to the failing resource (RS-140)
- 1c31026 Draw system bars and use the content area in the layout preview (RS-159)
- 10b1e08 Resolve preview backgrounds through the selected theme (RS-137)

## How to read this plan

- One bullet per working-tree file, exactly once: grouped, in flight, or excluded.
- In flight means modified within 30 minutes of the snapshot or paired with a freshly created claim; several workers share this tree, so these wait for their owner.
- Claim files are never deleted, so an old claim alone is not treated as in flight; recency is the active signal.
- .coding-progress/ is local-only and gitignored, so it is not part of the plan.

Active claims at snapshot: ``bench-readme``, ``ledger-summary-refresh``, ``workspace-split``.

## G1 - Documentation and release notes - resolved

Suggested message: `docs: refresh README, developer guide, changelog and release metadata`

Verify before committing: `cargo check --locked`

Verified: PASS - `cargo check --locked` - 2026-12-17 19:50 - `Finished dev profile [unoptimized + debuginfo] target(s) in 19.06s`

- `AGENTS.md`
- `CHANGELOG.md`
- `compatibility/README.md`
- `CONTRIBUTING.md`
- `DEVELOPING.md`
- `docs/CLIPPY-TRIAGE.md`
- `docs/EDITOR-LIMITS.md`
- `docs/FIRST-CONTRIBUTION.md`
- `docs/mcp.md`
- `docs/PERFORMANCE-MODES.md`
- `docs/re/day-01-android-studio.md`
- `docs/re/day-11-android-studio-deep-inspection.md`
- `docs/re/INDEX.md`
- `docs/re/parity-ledger.md`
- `docs/re/rust-connect.md`
- `FEATURES.md`
- `HANDOFF.md`
- `README.md`
- `RELEASE-CHECKLIST.md`
- `ROADMAP.md`
- `THIRD_PARTY_NOTICES.md`

## G2 - Test-suite additions - resolved

Suggested message: `test: extend CLI, LSP, subprocess, terminal and workflow coverage`

Verify before committing: `cargo test --locked --test cli --test lsp --test subprocess_output --test terminal --test workflow_e2e`

Verified: PASS - `cargo test --locked --test cli --test lsp --test subprocess_output --test terminal --test workflow_e2e` - 2026-12-17 19:51 - 5 targets ok: 17, 10, 6, 5 and 12 passed; 0 failed

- `src/bin/fake_lsp.rs`
- `tests/cli.rs`
- `tests/gui_real_run.rs`
- `tests/lsp.rs`
- `tests/real_build.rs`
- `tests/real_new_project.rs`
- `tests/real_sync.rs`
- `tests/real_variants.rs`
- `tests/subprocess_output.rs`
- `tests/terminal.rs`
- `tests/workflow_e2e.rs`

## G3 - Device, AVD and deployment modules - resolved

Suggested message: `feat: complete device, AVD, deployment and session tooling`

Verify before committing: `cargo test --locked --lib`

Verified: PASS (shared run) - `cargo test --locked --lib` - 2026-12-17 19:51 - `test result: ok. 9787 passed; 0 failed; 0 ignored`

- `src/adb.rs`
- `src/avd.rs`
- `src/avdrename.rs`
- `src/avdwipe.rs`
- `src/batterycontrol.rs`
- `src/deeplink.rs`
- `src/deployonly.rs`
- `src/devicerotate.rs`
- `src/emulatorsnapshot.rs`
- `src/foldableposture.rs`
- `src/launchactivity.rs`
- `src/locationroute.rs`
- `src/mirror.rs`
- `src/multidevice.rs`
- `src/prelaunch.rs`
- `src/remotedevice.rs`
- `src/sdk.rs`
- `src/sessionrecord.rs`
- `src/splitinstall.rs`

## G4 - Preview, layout and Compose tooling - resolved

Suggested message: `feat: complete layout preview, Compose tooling and preview settings`

Verify before committing: `cargo test --locked --lib`

Verified: PASS (shared run) - `cargo test --locked --lib` - 2026-12-17 19:51 - `test result: ok. 9787 passed; 0 failed; 0 ignored`

- `src/composeanim.rs`
- `src/composeinteract.rs`
- `src/composepreview.rs`
- `src/fontscale.rs`
- `src/guidelines.rs`
- `src/layout_editor.rs`
- `src/layout_preview.rs`
- `src/liveedit.rs`
- `src/multipreview.rs`
- `src/previewbackground.rs`
- `src/previewdims.rs`
- `src/previewlocale.rs`
- `src/previewparams.rs`
- `src/previewsystemui.rs`
- `src/recomposition.rs`
- `src/runpreview.rs`

## G5 - Debugger, build output and logcat - resolved

Suggested message: `feat: complete debugger client, build output and logcat filtering`

Verify before committing: `cargo test --locked --lib`

Verified: PASS (shared run) - `cargo test --locked --lib` - 2026-12-17 19:51 - `test result: ok. 9787 passed; 0 failed; 0 ignored`

- `src/build.rs`
- `src/buildoutput.rs`
- `src/debugger.rs`
- `src/debugger_client.rs`
- `src/logcatfilter.rs`

## G6 - Refactoring, inspection and translation tools - resolved

Suggested message: `feat: complete inline variable, surround, UI check and translation tools`

Verify before committing: `cargo test --locked --lib`

Verified: PASS (shared run) - `cargo test --locked --lib` - 2026-12-17 19:51 - `test result: ok. 9787 passed; 0 failed; 0 ignored`

- `src/inlinevar.rs`
- `src/resourcebrowser.rs`
- `src/surround.rs`
- `src/translations.rs`
- `src/uicheck.rs`

## G8 - Repository hygiene and scripts - resolved

Suggested message: `chore: add the verification script and ignore secret patterns`

Verify before committing: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1`

Verified: PASS - `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1` - 2026-12-17 19:53 - `summary: 8 passed, 0 failed, 8 steps`

- `.gitignore`
- `scripts/README.md`
- `scripts/verify.ps1`

## G9 - Benchmark harness and measured tables - resolved

Suggested message: `bench: expand the IDE startup benchmark and measured tables`

Verify before committing: `cargo bench --bench ide -- --runs 5`

Verified: PASS - `cargo bench --bench ide -- --runs 5` - 2026-12-17 19:54 - exit 0, 5 runs per benchmark

- `benchmarks/ide.rs`

## G10 - Compatibility evidence - resolved

Suggested message: `docs(compatibility): refresh the measured results and harness`

Verify before committing: `cargo test --locked --test workflow_e2e`

Verified: PASS - `cargo test --locked --test workflow_e2e` - 2026-12-17 19:53 - `test result: ok. 12 passed; 0 failed`

- `compatibility/run.ps1`

## G11 - GUI launcher and studio glue - resolved

Suggested message: `feat: complete the GUI launcher and studio glue`

Verify before committing: `cargo test --locked --test cli`

Verified: PASS - `cargo test --locked --test cli` - 2026-12-17 19:53 - `test result: ok. 17 passed; 0 failed`

- `src/bin/rust_studio.rs`
- `src/main.rs`

## In flight, wait - resolved (all nine files were committed later)

- `BENCHMARKS.md` - modified 19:48, within 30 min of the snapshot
- `benchmarks/README.md` - modified 19:53, within 30 min of the snapshot
- `benchmarks/soak.rs` - modified 19:54, within 30 min of the snapshot
- `Cargo.toml` - modified 19:48, within 30 min of the snapshot
- `compatibility/results.json` - modified 19:47, within 30 min of the snapshot
- `docs/LEDGER-SUMMARY.md` - modified 19:52, within 30 min of the snapshot
- `docs/WIRING-QUEUE.md` - modified 19:50, within 30 min of the snapshot
- `scripts/soak.ps1` - modified 19:48, within 30 min of the snapshot
- `src/gui.rs` - modified 19:48, within 30 min of the snapshot

## Excluded

- `fixtures/variants-app/products/client/src/main/res/values/strings.xml` - pre-existing change; leave alone (not mine)
- `docs/COMMIT-PLAN.md` - this plan document; commit separately

## Totals

- Groups: 10
- Files covered by groups: 84
- Files in flight: 9
- Files excluded: 2
- Unclassified: 0
