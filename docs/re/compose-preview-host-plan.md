# Compose preview — compiled host feasibility plan (Milestone G)

Date: 2026-12-26. Status: **plan only — no compiled preview rendering exists.**
A parsed `@Preview` annotation, a `render_plan` string or a `RenderRequest`
does **not** render anything.

## 1. What exists today (verified from source)

| Layer | Module | What it actually does | Production caller / test |
|---|---|---|---|
| Discovery | `src/composepreview.rs::targets` | Finds `@Preview*` annotations followed by `@Composable` and `fun name(` within three lines; expands `@PreviewLightDark` into normal + night targets | Preview panel list in `src/gui.rs` (~12611–12640); unit tests in `composepreview.rs` |
| Plan | `render_plan`, `summary`, `ui_mode`, `device_spec` | Produces stable one-line job descriptions and width/height/mode from annotation params | Hover text and list labels in the GUI preview panel |
| Request | `render_request` | Assembles plan, size, mode and `R.kind.name` resources resolved from `values*/`; `ready` stays `false` | Helper only; exercised by unit tests |
| Pipeline | `pipeline`, `can_render` | Reports `compile to class` = `BlockedExternal("kotlin compiler")`, `render` = `BlockedExternal("compose runtime")`; `can_render` is always `false` | Helper only; the GUI never claims a rendered preview |
| Resource helpers | `preview_resources`, `previewtheme.rs`, `previewdims.rs`, `previewlocale.rs`, `previewbackground.rs`, `previewsystemui.rs`, `previewrotate.rs`, `previewlabel.rs`, `previewparams.rs`, `previewgroups.rs`, `previewdevice.rs` | Text-only parsing of themes, dimensions, locales, device profiles and parameters; some feed the design/preview panel controls | Panel display helpers; unit tests |
| Interaction model | `src/composeinteract.rs` | Text-only reading of `remember`/`rememberSaveable { mutableStateOf(...) }` declarations and reset/operation helpers | Helper only; no renderer calls it |
| XML layout preview | `src/layout_preview.rs` | Tolerant XML parser + box layout for classic Android XML layouts (structural preview, density ignored); separate from Compose | Design panel for XML layouts; GUI test `design_panel_previews_with_project_theme_and_device_density` |
| GUI | `src/gui.rs` preview panel | Lists targets, summaries and sizes; hovering shows `render_plan`; no image surface, no pixel output | GUI only |

**Gap:** there is no Kotlin compiler invocation, no Compose compiler plugin,
no Android resource compilation (AAPT2/R class), no Compose runtime on the
host, and no renderer or pixel surface. `can_render` correctly stays `false`;
no preview image can be produced today.

## 2. Minimal feasible compiled host

Two approaches were compared:

- **A. JVM-side rendering with Robolectric + Compose UI test capture.** A host
  Gradle module compiles the preview source with the Compose compiler plugin,
  loads the project's compiled resources/classes, inflates the composable in a
  Robolectric test (`createComposeRule`, `onNodeWithTag(...).captureToImage()`)
  and writes a PNG. Runs headlessly, no emulator, no device. Needs the
  project's Android resources and dependency graph; Robolectric native
  graphics is the main external risk (needs matching SDK jars and network /
  warmed cache).
- **B. Android Studio LayoutLib.** LayoutLib needs the platform's native
  layout library and its own IDE integration; maintaining that binding is a
  much larger project and is not a minimal slice.

**Recommended first slice: A (Gradle-managed host module, Robolectric
capture), one preview at a time.** Gradle already resolves the project's
dependencies, AGP version and resource compilation; a hand-rolled `kotlinc`
invocation would still miss AAPT2-processed resources and the `R` class.

### 2.1 Host project

Add a dedicated host project under `tools/compose-preview-host/` (new,
separate Gradle build; version catalog pinned to Kotlin/AGP/Compose/Robolectric
versions tested together). It has two source sets:

1. **Workspace bridge module** generated per request in a temp directory:
   - Applies `com.android.application` or `com.android.library` + Kotlin +
     Compose compiler plugin (versions matched to what the synced project
     model reports; if the project uses a Kotlin version the host does not
     support, fail with a clear `BlockedExternal` message instead of guessing).
   - `settings.gradle.kts` includes the target module via `includeBuild` or
     `projectDir` substitution, or (simpler, slower) copies the target module's
     sources and takes its dependencies from `rstudio dependencies`/the synced
     Gradle model.
   - `build.gradle.kts` adds `implementation(project(":target-module"))` (plus
     its flavors mapped to debug) and `testImplementation` on Compose UI test,
     Robolectric and a PNG writer.
2. **Capture harness** (`PreviewCaptureTest.kt`): a generated JUnit test with
   one test per `PreviewTarget`:
   - sets `@Config(sdk = [target compileSdk])`, `@GraphicsMode(NATIVE)`,
     required qualifiers (locale, night mode, `w<N>dp-h<M>dp` from
     `device_spec`, font scale, layout direction);
   - installs the preview function as content (`setContent { PreviewTheme {
     TargetFn(...) } }`) using a generated wrapper that supplies default
     arguments or calls a parameterless target like Android Studio does;
   - calls `captureToImage()` and writes RGBA/PNG to `build/preview-out/<id>.png`;
   - reports errors (compilation, missing resource, runtime exception) as
     structured lines on stdout, not just a failed test.

The host's own Gradle wrapper should be pinned; the target module's wrapper
may be used instead when its Gradle version is compatible with the host AGP
(prefer the project's own wrapper when possible to reuse its dependency graph,
with a fallback to the host wrapper).

### 2.2 Compilation

- Run a single Gradle invocation per request batch: `gradlew.bat --quiet
  :previewHost:testDebugUnitTest --tests ... -Dpreview.out=<dir>` hidden with
  a captured log and a bounded timeout (no console window).
- Compile only the target module and its dependencies (Gradle incremental
  build handles this). Incremental re-render on source save: debounce edits
  (for example 500 ms), re-run the capture for the edited target only, reuse
  Gradle's up-to-date outputs.
- On compile failure, return the Kotlin/Compose compiler diagnostics with
  file:line:column and keep showing the last good image (stale-marked).

### 2.3 Resource resolution

- Use the project's Android resources through Gradle/AAPT2, not the text-only
  `preview_resources` helpers. `render_request` still supplies the expected
  list of `R.kind.name` references and unresolved names for early error
  reporting; AAPT2/Compose do the real lookup.
- Apply the parsed preview configuration (`ui_mode`, locale from
  `previewlocale`, dimensions from `previewdims`, background from
  `previewbackground`, `previewsystemui`, rotation) as Robolectric qualifiers
  and Compose `CompositionLocalProvider`s where the platform allows.
- Theme: resolve the preview's theme/style (including project `values/styles`
  and night variants) to an Android theme resource for the capture activity.

### 2.4 Rendering

- Robolectric native graphics + Compose UI test `captureToImage()` yields a
  `Bitmap`; write PNG (RGBA) plus a small JSON sidecar:
  `{ "target": "...", "request": RenderRequest, "image": "<path>",
  "widthPx": ..., "heightPx": ..., "density": ..., "durationMs": ...,
  "stale": false }`.
- The Rust side keeps `RenderRequest::ready = false` until a compile+render
  stage actually succeeds; add a new `PreviewResult` state instead of
  flipping `can_render` optimistically.
- Pixel fidelity limits: Robolectric's graphics stack is not a device GPU.
  Shadows, some shaders and native text layout can differ; label output as a
  preview approximation, not device-exact.

### 2.5 Process lifecycle

- Host runs as a hidden child process group (same pattern as Gradle runs in
  `src/build.rs`), one job at a time per project; new request supersedes the
  pending one (cancel = kill the process tree, discard partial PNGs).
- Temp workspace under the system temp or project `.rstudio/preview-host/`
  (never inside the source tree outside ignored dirs); clean up on close.
- Bounded timeout (first run may need dependency downloads: minutes; cached
  runs: seconds). Report timeout as a distinct outcome.

### 2.6 Communication with Rust Studio

- Request: write `request.json` (workspace, target module, function name,
  `RenderRequest`, classpath/model information from the synced project,
  preview parameters) into the job directory.
- Response: parse the JSON sidecar / stdout protocol (`RSTUDIO_PREVIEW_OK`,
  `RSTUDIO_PREVIEW_ERROR <json>`). Rust validates the PNG exists and is a
  readable image before displaying it.
- Error reporting: propagate Kotlin compile diagnostics, Gradle failures and
  capture exceptions with their log tail; distinguish "host unavailable" from
  "user's composable failed to compile/render".

### 2.7 GUI display

- Add an image state to the preview panel: `Idle | Running | Ready { image,
  stale, duration } | Failed { message } | BlockedExternal { reason }`.
- Paint the PNG with `egui::Image` at the target's dp size scaled by the
  panel's zoom (`zoomfit`); show a stale/dirty badge while re-rendering; keep
  the existing `render_plan`/summary text for non-renderable targets.
- Interactive preview (`composeinteract.rs`) is out of scope for the first
  slice: it needs event injection into the host, not just capture.

## 3. Suggested milestones

| Step | Deliverable | Acceptance |
|---|---|---|
| G1 — Host spike (external to the IDE) | `tools/compose-preview-host/` with one hard-coded Compose preview compiled and captured to PNG on this machine | PNG produced on this machine with a documented Gradle/Robolectric/Compose version set; measurements of cold/warm duration |
| G2 — Rust job runner | Modules for request JSON, hidden Gradle child, timeout/cancel, sidecar parsing, error reporting, temp workspace cleanup | Fake-host unit/integration tests: pass, compile error, timeout, cancel/supersede, missing PNG, malformed sidecar |
| G3 — GUI image state | Preview panel shows rendered PNG, running state, stale badge, error text; `render_plan` list unchanged when blocked | `egui_kittest` GUI tests with a fake host binary; manual screenshot review on a real Compose project |
| G4 — Real-project validation | Run against a pinned Compose project (for example a `compose-samples` module) | One real preview PNG, recorded environment and timings; failures separated into upstream vs host vs IDE |

Until G1 passes locally, `can_render` stays `false` and the documentation
continues to state that Compose preview rendering is not implemented.

## 4. Risks and external prerequisites

- Robolectric + Compose capture requires matching Android SDK jars and
  Robolectric native-graphics artifacts; offline machines need a warmed cache.
- Kotlin/AGP/Compose compiler versions must match the target project; the
  host must detect version skew and fail clearly rather than misrender.
- First render is slow (Gradle configuration + dependency resolution);
  subsequent renders rely on Gradle incrementality. This needs measurement
  before promising interactive latency.
- The host project adds a separate Gradle build to maintain; it must not leak
  into the repository build or require network at test time unless opted in.
- This milestone is separate from REMU and Flutter debugging and does not
  change their behavior.
