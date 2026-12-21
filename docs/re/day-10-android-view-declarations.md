# Day 10 — Android view, variant-aware Go to Declaration, resolver proof

Clock: started 20:36:01, finished 21:1x (see “Elapsed”).

## What is in place

**New Project (unchanged, re-verified).** Empty Views Activity wizard with Back,
Cancel, validation, atomic generation and an occupied-destination refusal. The
real end-to-end test still creates `Fresh & App` in a path with a space and `&`,
syncs `app · debug`, edits the greeting, builds the APK and checks the packaged
application ID `com.example.fresh`. Evidence: `tests/real_new_project.rs`,
`docs/re/day-09-wizard-template.png`, `docs/re/day-09-wizard-configure.png`.

**Android / Project selector.** The Project pane keeps the filesystem view and
adds an Android view built from the synced Gradle model:

- module row from `Variant.module_path` / `module_name`
- `manifests` from `Variant.manifests`
- `java` packages from `Variant.java_dirs` (packages compacted, like the IDE)
- `res` grouped by resource type from `Variant.resource_dirs`, deduplicated by
  type/name so each entry points at the highest-priority real file
- files open on selection; collapsing a group hides its subtree
- the cache key includes module and variant, so switching variants rebuilds the
  roots while open tabs and dirty buffers are untouched

The fixture module is Gradle `:mobile` but lives in `products/client`, so every
path assumption is exercised by `products > client > src > free > res > values`.

**Variant-aware Go to Declaration (XML).** `src/resources.rs` parses
`<string name="…">` declarations from every `values*/` directory, regardless of
file name, and resolves local `@string/name` against the active variant’s
`resource_dirs` order reported by the Gradle/AGP init script (build type →
flavors → main). Ctrl+B and Ctrl+click open the winning file, select the `name`
attribute text and record the jump in Back history. Qualified-only or duplicate
declarations are never guessed: the banner lists candidates. Java/Kotlin local
`R.string.name` references work too; a file importing another module’s `R` is
refused explicitly instead of opening a false match.

**Refresh without Gradle.** Saving a resource invalidates the Android rows;
while the Android view is visible, a cheap mtime/name fingerprint of the active
variant’s resource roots is compared at most every two seconds, so external file
changes refresh rows. Neither path starts a Gradle sync, and ordinary typing
touches neither.

## Demo

Launch (PowerShell):

```powershell
& "D:\PROJECTS\ANDROID STUDIO RUST PORT\target\release\rust-studio.exe"
```

or double-click `RustStudio.bat`. Create an app from Welcome → New Project,
Finish, wait for “Synced …”, edit the greeting, Run/Build.

Open the fixture and jump between variants (normal GUI):

1. Open `fixtures\variants-app`, press **Sync Project**.
2. Select `mobile · freeDebug`, open `activity_main.xml`, Ctrl+click or Ctrl+B on
   `@string/app_name` → `products/client/src/free/res/values/overlay.xml`, with
   `app_name` selected.
3. Switch to `mobile · proDebug`, repeat from the same reference → the *other*
   overlay, `products/client/src/pro/res/values/overlay.xml`.

Reproducible launch flags used for the screenshots:

```powershell
& "D:\PROJECTS\ANDROID STUDIO RUST PORT\target\release\rust-studio.exe" `
  --open "D:\PROJECTS\ANDROID STUDIO RUST PORT\fixtures\variants-app" `
  --sync --android-view --variant proDebug --goto app_name
```

(`--variant`/`--goto`/`--android-view` are demo helpers that run the same
commands as the UI.)

## Screenshots

- `docs/re/day-10-android-tree-jump.png` — Android view, `freeDebug`,
  breadcrumb `products > client > src > free > res > values > overlay.xml`,
  `app_name` selected, value “Free App”.
- `docs/re/day-10-android-tree-jump-pro.png` — same reference, `proDebug`,
  breadcrumb `products > client > src > pro > res > values > overlay.xml`,
  “Pro App”. Both overlay tabs remain open: switching variants preserved tabs.

## Resolver vs. packaged APK

Real build: `:mobile:assembleFreeDebug` and `:mobile:assembleProDebug`, then
`aapt2 dump resources` from SDK build-tools. `tests/real_variants.rs` asserts
every row below and that the same reference selects different files.

| Variant | Resource | Value packaged in APK (aapt2) | Declaration Rust Studio opens |
| --- | --- | --- | --- |
| freeDebug | `app_name` | `Free App` | `products/client/src/free/res/values/overlay.xml:2` |
| freeDebug | `debug_override` | `Debug Override` | `products/client/src/debug/res/values/overlay.xml:2` |
| freeDebug | `only_main` | `Only Main` | `products/client/src/main/res/values/strings.xml:3` |
| proDebug | `app_name` | `Pro App` | `products/client/src/pro/res/values/overlay.xml:2` |
| proDebug | `debug_override` | `Debug Override` | `products/client/src/debug/res/values/overlay.xml:2` |
| proDebug | `only_main` | `Only Main` | `products/client/src/main/res/values/strings.xml:3` |

`app_name` is also declared in `main/strings.xml:2` (“Main App”), which never
wins. `debug_override` is declared in `main:4`; the debug overlay wins. The
declaration in `overlay.xml` proves resolution is by `name`, not file name.

APK application IDs are checked as `com.example.variants.free` and
`com.example.variants.pro` through `apk::resolve_with`. No device was attached,
so installing/launching the APK was not tested.

## Evidence levels

- **Real GUI, real Gradle:** both screenshots show a running Rust Studio after
  a real sync and real variant selection; the Android tree and editor are the
  actual widget rendering (captured from the app window).
- **Automated widget tests:** Android/Project selector, tree labels, opening
  `activity_main.xml`, Ctrl+B from the real editor to the free and then the pro
  declaration, selected name, preserved Project view, ambiguous chooser opening
  the picked declaration.
- **Automated unit tests:** overlay winner, declaration outside `strings.xml`,
  duplicate/qualified ambiguity, Java/Kotlin `R.string`, foreign `R` import,
  variant switch keeps dirty edits and rebuilds the variant-specific root cache,
  save/external-change refresh, typing does not rebuild or sync.
- **Real Gradle/APK:** `tests/real_variants.rs` (build + aapt2 + resolver
  agreement) and `tests/real_new_project.rs` (generate + sync + build).

## Test totals

`cargo test` (offline): **142 passed, 0 failed, 6 ignored**

- 99 lib (including 45 Studio, 3 resolver)
- 8 CLI
- 33 GUI
- 2 subprocess

Ignored real tests, all run separately and green:

- `real_new_project` (1) — 5.77 s (final rerun 5.90 s)
- `real_variants` (1) — 4.28 s (final rerun 5.22 s)
- `real_sync` (2)
- `real_build` (1), `gui_real_run` (1) — previously verified, not rerun today

Commands:

```powershell
cargo test
cargo test --test real_variants -- --ignored
cargo test --test real_new_project -- --ignored
```

Release build: `cargo build --release` succeeds.

## Stretch tasks

1. **Java/Kotlin `R.string.name`** — done. Local resolution that follows the
   active variant (`free` vs `pro` overlay), an unresolved-reference error, and
   a foreign-`R` import guard, all unit tested.
2. **Refresh after save/external change** — done. Save invalidates rows;
   fingerprint polling catches external changes; tests assert the sync state
   stays `Ready` (no Gradle run) and plain typing leaves the tree alone.
3. **Side-by-side with the installed IDE** — blocked: no Android Studio
   installation or window is available on this machine. The remaining
   comparison is limited to the checked-in screenshots and the documented
   surface, so the “largest observed mismatch” step could not be performed.

## Remaining parity gaps

- Configuration-qualified resources are not resolved by qualifier; when only
  qualified declarations exist (or a name repeats in one directory) a chooser
  dialog lists the candidates and opens the one picked. Unqualified strings are
  the directly supported path.
- Only string resources are indexed; colors/styles/dimens references still open
  nothing.
- Ctrl+B is exercised end to end in the GUI test. Ctrl+click uses the same
  resolution and is wired to the editor click and caret, but the automated test
  does not synthesise pointer input on the text; that path was not separately
  automated.
- No device: deployment and on-device greeting are unverified.
- The Android view shows the application module only; library modules from the
  model are not yet branches.

## Elapsed

20:36:01 → 21:16 (40 minutes of implementation, builds, screenshots and test
runs). While re-running the ignored suites, `real_sync` exposed a test-harness
race: its two tests shared one temp directory because the name used only the
process id. The directory name now includes an atomic counter, and both tests
pass when run in parallel (12.08 s).
