# Day 8 — Gradle project sync drives Run

## What this adds

Opening a project still only scans files: `load_project` never starts Gradle, so
a large checkout is browsable immediately. Discovery is explicit (**Sync
Project**) and runs on a worker thread; the window keeps painting and the
toolbar shows a spinner until the result arrives.

`src/sync.rs` owns the whole flow:

1. Writes a versioned Gradle init script to the temp directory. Nothing is added
   to the project.
2. Runs the project's own wrapper: `gradlew --console=plain -q --init-script
   <script> help`.
3. The script registers Android Components callbacks before each project is
   evaluated, so it uses the supported variant API rather than the removed legacy
   one. It collects, per module: Gradle path, project name, real `projectDir`,
   application-vs-library kind, and every variant's name, application ID, build
   type and flavors.
4. Rust parses the JSON between `RUST_STUDIO_SYNC_BEGIN` / `END`, validates the
   schema, and builds `ProjectModel { gradle, agp, variants, library_modules }`.

Failure is explicit: no wrapper, Gradle configuration failure, timeout (240 s),
schema mismatch, or no runnable variant all become `SyncState::Failed` and an
error banner. There is no fixture fallback; an unsynced project has **no**
configurations and Run says so.

### Toolbar

- **Sync Project** with a spinner while running.
- `Gradle 9.5.0 · AGP 9.3.1 · 4 app variant(s), 1 library module(s)`.
- Configuration selector: `mobile · demoDebug`, populated only from the model.
- Red **Stale — Sync** appears when `settings.gradle[.kts]`, a module build
  file or `libs.versions.toml` is newer than the last sync.

### Run path

`RunConfig` now carries label, exact task, module path, module directory,
variant and application ID. Run passes `--module-dir <real dir>` to the existing
`rstudio run` CLI. The CLI forwards it to `apk::resolve_with`, which reads the
AGP `output-metadata.json` in that directory, so a module named `:mobile` living
in `products/android-client` resolves its own APK. The artifact and final
application ID still come from metadata, never from path guessing.

Built-in `Free Debug` / `Pro Debug` fixture configurations were removed.

## Verified stack

- Gradle **9.5.0** (fixture wrapper)
- Android Gradle Plugin **9.3.1**
- JDK 21 runtime (JAVA_HOME points at JDK 17)
- compileSdk 36, SDK platforms 35/36/37 present
- Windows release build of Rust Studio

## Acceptance fixture

`fixtures/modules-app`:

- `:mobile` → `products/android-client` (application, folder does not match)
- `:shared` (Android library)
- flavors `demo` (`com.example.mobile.demo`) and `full`
  (`com.example.mobile.full`), each with debug and release variants
- no `build/` outputs in the checked-in fixture

## Results

Real Gradle test (`cargo test --test real_sync -- --ignored`):

- sync discovered **4** variants (demo/full × debug/release) and the `shared`
  library; AGP 9.3.1 and Gradle 9.5.0 reported; sync took **1.59 s** with a warm
  daemon and warm caches.
- `demoDebug` maps to `:mobile:assembleDemoDebug`,
  `com.example.mobile.demo`, dir `…/products/android-client`;
  `fullDebug` maps to `:mobile:assembleFullDebug`, `com.example.mobile.full`.
- clean build of the first flavor: **16 s**; the second flavor: **2 s**
  (incremental). Both APKs were located through metadata from the real module
  directory, with the expected application IDs.

Real GUI test (`cargo test --test gui_real_run -- --ignored`): 18 s total.
The window synced `fixtures/demo-app`, chose `app · freeDebug` from the synced
toolbar, built it; the run stopped at deployment because no device is attached.
Then it chose `app · proDebug` and built that variant. Breaking the Java source
produced a failed run with no `install:` step and the previous APK still on
disk.

Offline suite: `cargo test --workspace --locked --offline` → 70 library, 6 CLI,
30 GUI tests pass; 4 real tests remain ignored (2 sync/build, 1 GUI run,
1 failed-rebuild).

Unit coverage for sync: JSON parsing with library exclusion, task/label
building, schema rejection, Gradle error surfacing, marker extraction, and
model → toolbar wiring in the GUI test
`synced_model_populates_configurations_and_the_run_target`.

## Screenshot

`docs/re/day-08-synced-toolbar.png` — release window opened on the clean
`fixtures/modules-app`, after Sync: selector reads `mobile · demoDebug`, summary
reads Gradle 9.5.0 / AGP 9.3.1 / 4 app variants, and the Project tree shows
`products/android-client`.

## Device check — where it stopped

`adb devices` lists no attached device. An AVD named `Pixel_10a` is installed,
but starting an emulator was deliberately skipped because the user asked for no
visible windows while studying. Therefore these remain unverified:

- foreground package after launch on a device,
- visible flavor label,
- the `RustStudio` Logcat line (`modules-fixture flavor=… appId=…`) in the app,
- each flavor installed from the GUI.

The fixture is ready for that check: run
`cargo test --test gui_real_run -- --ignored` with a device attached, or launch
Rust Studio, open `fixtures/modules-app`, Sync, and Run each flavor.

## Measurements

| Metric | Value | Conditions |
| --- | --- | --- |
| Project sync (Gradle configuration + variant discovery) | 1.59 s | warm Gradle daemon, warm caches |
| First clean assemble of `demoDebug` | 16 s | warm daemon/caches, no APK on disk |
| Incremental assemble of `fullDebug` | 2 s | after the first build |
| Time to an editable window | not measured | silent mode: app window was not opened |
| Memory before/during/after sync (Rust + Gradle JVM/daemon) | not measured | silent mode: requires launching the GUI |

Memory was not sampled rather than estimated; reporting a number without
opening the release window would not be honest.

## Reproduction

1. `cargo build --release`
2. Launch `RustStudio.bat` (Welcome), click **Open**, choose
   `fixtures/modules-app`.
3. Click **Sync Project**. Expect the banner "Synced 4 runnable variants …" and
   the selector `mobile · demoDebug`.
4. Choose `mobile · fullDebug` to see `:mobile:assembleFullDebug`.
5. Run. Without a device the build succeeds and deployment reports that no
   authorized device is attached; APK metadata still resolves.
6. Edit `settings.gradle.kts`; the red **Stale — Sync** indicator appears.

For automated verification:

```
cargo test --test real_sync -- --ignored --nocapture
cargo test --test gui_real_run -- --ignored --nocapture
cargo test --workspace --locked --offline
```

## Known limits

- Release variants are listed too; signing configurations are not checked before
  Run (Gradle will fail if the release build needs a keystore).
- The Gradle helper depends on the Android Components API (AGP 7+); older AGP
  produces an explicit sync error.
- Sync is per project and not persisted; reopening a project requires Sync again.
- New Project and Get from VCS remain disabled tickets on the Welcome screen.
