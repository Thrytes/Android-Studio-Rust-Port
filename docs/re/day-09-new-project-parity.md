# Day 9 — New Project workflow parity checklist

Durable checklist for the Welcome → New Project → Sync → Edit → Run workflow.
Rows are filled from what this build actually did; evidence is a test name, a
log line or an artifact path.

Status key: **Verified** (observed), **Partial** (some part missing or not
observed), **Missing** (not implemented).

## Reference capture

| Item | Observation | Rust Studio |
| --- | --- | --- |
| Reference build walked through | Not available on this machine: no reference IDE installation was found, so no live walkthrough was recorded. The repository's captured reference screenshot was used for layout only. | — |
| Version / template name | Recorded from the captured reference: **Empty Views Activity**. | Template shown with that name. **Verified** |
| Screen order | Welcome → template chooser → configuration → project opens. | Same order. **Verified** |
| Default fields | Name `My Application`; package `com.example.myapplication`; location under the user's home; Java; minimum SDK 24. | Same defaults. **Verified** (unit test `defaults_match_the_reference_fields`) |
| Buttons | Cancel / Next on the template page; Back / Cancel / Finish on configuration. | Same labels and positions. **Verified** (GUI test) |
| Back / Cancel | Back preserves entered values; Cancel writes nothing. | Same. **Verified** (`back_preserves_entered_values`, `welcome_new_project_wizard_keeps_values_when_going_back`, `cancelling_the_new_project_wizard_writes_nothing`) |
| What opens after Finish | The new project with its starter activity, sync starting in the background. | Same; sync is a worker thread and polls while the window paints. **Verified** (`create_sync_edit_and_build_a_fresh_app`) |

A live reference capture at a matching Windows scale could not be made because
the reference IDE is not installed here. The paired-screenshot requirement is
therefore **Partial**; see Evidence.

## Workflow checklist

| # | Step | Reference behavior | Rust Studio result | Status |
| --- | --- | --- | --- | --- |
| 1 | Launch and choose New Project | Opens template chooser | Welcome → **New Project** tile opens the wizard; only implemented templates are listed | Verified |
| 2 | Choose a template | Empty Views Activity configured next | Template card selected; **Next** enabled; no unsupported templates shown | Verified |
| 3 | Fill configuration | Name, Package name, Save location, Language, Minimum SDK; default focus Name; Tab moves between fields | Same order; Name focused on entry; Tab navigation through native fields | Verified (unit + GUI) |
| 4 | Validate input | Invalid name/package/location is explained before generation | Same, including an existing non-empty destination and a destination that is a file | Verified |
| 5 | Back / Cancel | Back keeps values; Cancel leaves the disk untouched | Same; nothing is written before Finish | Verified |
| 6 | Finish generates | Project with manifest, activity, layout, resources, Gradle files, wrapper | Original Java activity, XML layout, manifest, `strings.xml`, root/app Gradle files, wrapper jar + scripts, `local.properties` when the SDK is found | Verified |
| 7 | Existing files protected | Refuses to merge into an occupied folder | Refuses a non-empty destination; staging directory is removed on failure; existing files untouched | Verified (`generation_failure_leaves_the_destination_untouched`, `an_invalid_new_project_destination_keeps_the_wizard_and_writes_nothing`) |
| 8 | Project opens and syncs | Project window opens; sync starts without blocking | Project loads, starter activity opens, sync starts on a worker thread | Verified (real test) |
| 9 | Select module/variant | New app module selected | `app · debug` selected from synced variants | Verified (real test) |
| 10 | Edit greeting | Edit `strings.xml`, Run rebuilds | Greeting edited and saved; Run built `:app:assembleDebug` | Verified (real test) |
| 11 | Artifact and app id | APK built for the entered package | APK at `app/build/outputs/apk/debug/app-debug.apk`; metadata reports the entered application ID | Verified (real test) |
| 12 | Deploy to device | Greeting visible on device | No authorized device attached; deployment not attempted successfully | **Missing** (blocked: no device) |
| 13 | Keyboard navigation | Enter advances template page; Tab moves fields; Escape cancels | Enter advances; Tab moves fields; Escape cancels | Verified (GUI/unit) |
| 14 | Paired screenshots | Reference vs implementation at the same scale | Rust Studio wizard captured; reference capture unavailable | **Partial** |
| 15 | Build result / test evidence screenshots | Screenshot of build panel and tests | Text evidence recorded; screenshots not captured in this silent run | **Partial** |

## Evidence

- Real run of the complete path (`create_sync_edit_and_build_a_fresh_app`,
  10.69 s): generated `Fresh & App` at a destination with spaces, synced
  `app · debug`, saved an edited greeting, built
  `app/build/outputs/apk/debug/app-debug.apk`, and read
  `com.example.fresh` from its metadata. No device was attached, so deployment
  stopped at the device check and is unverified.
- Offline suite: 89 library, 8 CLI, 31 GUI, 2 subprocess-output tests pass;
  real sync/build/GUI/new-project tests remain explicitly ignored.
- Generator and wizard: `src/newproject.rs`; embedded wrapper provenance
  documented in the module header (the wrapper exercised against Gradle 9.5.0
  and AGP 9.3.1). The generated `gradlew.bat` quotes every `set` assignment so
  a project folder containing `&` works.
- GUI: `src/gui.rs` (`new_project_dialog`), `src/studio.rs`
  (`finish_new_project`).
- Tests: `cargo test --workspace --locked --offline`; real path
  `cargo test --test real_new_project -- --ignored --nocapture`.
- Build log: `target/real-new-project.log` (APK path, application ID, final
  phase).
- Screenshots: `docs/re/day-09-wizard-template.png`,
  `docs/re/day-09-wizard-configure.png` (Rust Studio side of the pair).
  Reference side: unavailable; see the reference-capture note above.

## Deferred

- Additional templates (the list shows only supported ones).
- Kotlin generation (only Java is offered; the UI says so).
- Device deployment proof until a device is attached.
- Import Project and New Project from Version Control remain disabled.
