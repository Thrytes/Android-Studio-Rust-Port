# Workspace split plan

Status: **plan only.** The project is still one Cargo package (`rstudio` in
`Cargo.toml`: one `[lib]`, six `[[bin]]`s, two `[[bench]]`es), and
`src/lib.rs` declares every module. Nothing has been split; this document
proposes an order and the checkpoints that would make a split safe.

`ARCHITECTURE.md` states the rule this plan follows: the crate stays a single
package until a boundary is exercised by a production caller, and crates are
extracted only when migration tests prove compatibility.

## The module inventory

`src/lib.rs` has **871 `pub mod` entries** plus one `pub(crate) mod` (measured
2026-12-20). Grouped by subsystem, representative modules are:

| Subsystem | Representative modules | Role |
|---|---|---|
| Core state / workspace | `studio`, `startup`, `sync`, `project_index`, `projectintel`, `structure`, `workspacesession`, `reopen`, `recent_locations`, `filewatch`, `multiroot`, `compositebuild` | `studio.rs` is the headless application model and the main hub |
| Editor / text | `lines`, `lineindex`, `rangeset`, `highlight`, `history`, `selections`, `multicaret`, `bracketmatch`, `textconvert`, `utf8boundary`, `wordwrap` | Buffer, offsets, tokens, undo |
| Language services | `lsp`, `kotlin_lsp`, `inspections`, `completionrank`, `signaturechange`, `extractmethod`, `inlinevar`, `introducevar`, `moveclass`, `renamesites` | LSP plus the refactoring engine |
| Android services | `adb`, `apk`, `builtartifact`, `resources`, `sourceroots`, `gradleparser`, `gradleflags`, `gradlejdk`, `manifestmerge`, `manifestinfo`, `devices`, `emulator`, `avd`, `sdk`, `wireless`, `processext` | Gradle/SDK/device bridges and process ownership |
| GUI | `gui`, `preview*`, `layout_*`, `themeinspector`, `uihierarchy` | `gui.rs` is the only egui window hub |
| Debugger / test / profiler | `debugger`, `debugger_client`, `jdwp`, `debugsession`, `testrunner`, `testreport`, `hprof`, `perfetto`, `flamechart` | Run, debug and measure |
| CLI / automation | `main`, `startup`, `generictasks`, `orchestrator`, `git*`, `repoaudit` | The `rstudio` binary and tooling |

The grouping is by name and the `ARCHITECTURE.md` layer table; the complete,
authoritative list is `src/lib.rs`.

## Measured coupling

Recounted 2026-12-20 at HEAD `99e459b`: the 2026-12-17 figures could not be
reproduced with the described scan, so they are superseded.

Counted by scanning every module file declared in `src/lib.rs` (`872`: 871
`pub mod` plus one `pub(crate) mod`) for `crate::<module>` references
(self-references excluded), 2026-12-20:

| Measure | Value |
|---|---|
| Modules with **zero** inbound `crate::` references | **352 of 872** |
| Modules referenced by exactly one or two other modules | 502 |
| Modules that are std-only (no `crate::` and no external crate) | **825 of 872** |
| Pure modules consumed by `studio`/`gui` only (inbound set non-empty and contains nothing else) | **470** |
| Files using `egui` / `eframe` | `device_tools_panel`, `gui`, `highlight`, `rust_studio` |
| Files using `serde_json` | `apk`, `kotlin_lsp`, `lsp`, `main`, `studio`, `sync` (+ `fake_lsp`) |

Top inbound hubs (occurrences of `crate::<module>` in other modules):

| Module | Inbound refs |
|---|---|
| `lsp` | 92 |
| `processext` | 62 |
| `sync` | 58 |
| `adb` | 53 |
| `studio` | 43 |
| `emulator` | 31 |
| `structure` | 22 |
| `logcatfilter` | 22 |
| `resources` | 21 |

`gui` is mostly reached as `rstudio::gui` from the binaries (one `crate::gui`
reference remains), so it is still the egui hub. Among library modules the top
inbound hubs are `lsp`, `processext`, `sync` and `adb`, and `studio` (43)
remains the central application model.

## Proposed boundary sequence

### 1. `rstudio-text` (first extraction)

- **Modules included** (all measured std-only, zero outbound `crate::`
  references): `lines`, `lineindex`, `rangeset`, `utf8boundary`, `regexlite`,
  `wholewords`, `fuzzy`, `levenshtein`, `sortnatural`, `caseconv`, `spaces`,
  `wordwrap`, `wordstats`, `pluralize`, `textconvert`, `mime`, `durationfmt`,
  `byteunit`, `shquote`, `properties`, `tomlmini`, `xmlmin`, `xmlattr`,
  `csvtable`, `dotenv`, `htmlentities`, `markdown`, `mdoutline`, `diff`.
- **External dependencies:** none. These modules use only `std`.
- **Why extract it:** 29 modules with no external crates and no outbound
  crate edges, so the new crate has exactly one dependency direction
  (`rstudio` -> `rstudio-text`). It is the lowest-risk way to establish the
  workspace, the re-export shim and the migration checkpoints. It also isolates
  the text/offset layer that the editor, LSP boundary and log readers all use.
- **Compatibility risk:** low. `src/lib.rs` keeps
  `pub use rstudio_text::<module>;` for every moved module, so both
  `crate::<module>` inside the crate and `rstudio::<module>` in tests and
  binaries keep resolving. `lines` has three consumers (`adb`, `studio`,
  `sync`, 14 hits); every other module in the set is consumed by
  `studio`/`gui` only or by nobody.

### 2. `rstudio-android-services`

- **Modules included:** `adb`, `sync`, `build`, `apk`, `builtartifact`,
  `resources`, `sourceroots`, `gradleparser`, `gradleflags`, `gradledsl`,
  `gradlejdk`, `gradletasks`, `gradlehome`, `manifestmerge`, `manifestinfo`,
  `manifestmerger`, `devices`, `emulator`, `avd`, `avdrename`, `avdwipe`,
  `sdk`, `wireless`, `processext`.
- **External dependencies:** `serde_json` (`apk`, `sync`), `std`, and
  `rstudio-text` (`lines`).
- **Why extract it:** it is a real subsystem (Gradle/SDK/adb/emulator
  bridges) with its own process rules (`processext::hide_window`), and
  isolating it keeps device and build code out of the GUI crate.
- **Compatibility risk:** medium. `adb` (53 inbound occurrences) and `sync`
  (58) are heavily used by `studio`, `gui` and the binaries, so the re-export
  shim must cover all of them before the old paths are deleted.

### 3. `rstudio-editor`

- **Modules included:** `highlight`, `history`, `selections`, `multicaret`,
  `bracketmatch`, `lineops`, `linefilter`, `foldingmodel`, `foldregions`,
  `inlayhints`, `injections`.
- **External dependencies:** `eframe`/`egui` for `highlight`'s `LayoutJob`
  rendering (`src/highlight.rs` imports `eframe::egui::text::LayoutJob`), so
  this split needs either an `rstudio-editor-egui` companion or leaving the
  egui-facing half in the root crate.
- **Why extract it:** the editor is where the scaling limits documented in
  `docs/EDITOR-LIMITS.md` live; a crate boundary makes the layout/highlight
  dependencies explicit.
- **Compatibility risk:** high, because `highlight` mixes std tokenisation
  with egui types and `history` is used by `studio`'s `Document`.

## The rule

Avoid a crate per feature. Only extract a boundary with measurable value -
here, by the numbers above: a dependency direction with no cycle, a real
compile-time/test-isolation gain, or an external dependency that a subsystem
alone needs. The 352 modules with zero inbound references are not 352 crates;
most stay in the root package.

## Migration order and checkpoints

Each step is: **move -> re-export from the old paths -> run the full suite ->
only then delete the re-exports.**

1. **Baseline.** `cargo test --locked` (all targets) and record it.
2. **Skeleton.** Add `[workspace] members = ["crates/rstudio-text"]` while the
   root package stays a member with its current default members; move no
   modules yet. Run `cargo test --locked`.
3. **Move `rstudio-text`.** Move the 29 modules, add the crate's `lib.rs`, add
   `pub use rstudio_text::<module>;` lines in `src/lib.rs`. Run all suites.
4. **Retire the shims** for `rstudio-text` after every call site is migrated
   (`crate::<module>` -> `rstudio_text::<module>`); run all suites again.
5. **Repeat for `rstudio-android-services`**, then `rstudio-editor` (with the
   egui split decided first).
6. **Only then** consider touching `studio`/`gui`.

Checkpoint commands (all verified to exist):

```powershell
cargo test --locked --lib
cargo test --locked --test gui
cargo test --locked --test cli
cargo test --locked --test workflow_e2e
cargo test --locked --test lsp
cargo test --locked --test terminal
cargo test --locked --test subprocess_output
```

## What NOT to split

- `gui` and `studio` until the editor services are extracted: they are the
  hubs (`studio` 43 inbound occurrences; `gui` is the egui hub reached from the
  binaries), and moving them first would move almost everything.
- One crate per feature module: the 352 zero-inbound modules are evidence
  that most modules have no independent consumers.
- The `src/bin/` test doubles: they are part of the test contract, not a
  subsystem.

## Open questions and next action

- `highlight` mixes std tokenisation with egui `LayoutJob`: keep one crate
  with an optional egui feature, or two crates?
- Should `studio` eventually split into core state and UI-adjacent services,
  or stay one crate with `gui` on top?
- Where do the direct dependencies (`serde_json`, `egui`, `eframe`, `rfd`,
  `qrcode`, `openh264`; `egui_kittest` is dev-only) end up: only in the
  GUI/services crates?

**Exact next action:** run the baseline suite, then create the workspace
skeleton and move only `lines`, `lineindex`, `rangeset` and `utf8boundary` into
`crates/rstudio-text` with `pub use` shims in `src/lib.rs`, and run the
checkpoint commands.
