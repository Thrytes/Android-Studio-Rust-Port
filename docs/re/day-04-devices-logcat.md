# Day 4 — Devices, Logcat and File Structure

Goal: add the run-flow surfaces Android Studio always shows, with real behaviour
behind them and without touching the tested Gradle/deploy sequence.

## Device selector

The toolbar now follows Android Studio's order: Back/Forward, project menu, run
configuration, **device dropdown**, green Run. The dropdown is populated from
`adb devices -l` the first time it is opened and from `Refresh devices`; a ready
device is selected automatically when it is the only one, and non-ready entries
(`unauthorized`, `offline`) are listed but cannot be chosen. Tooltip: "Device used
by Run and Logcat (ADB)".

On this machine Android SDK platform-tools exist but `adb devices` lists nothing,
so the menu shows `No devices` — that is the true state, not a stub.

## Logcat tool window

`L` in the rail or the `Logcat` tab in the bottom panel opens it:

- device name with a running/selected colour, `Start` / `Stop`,
  `Refresh devices`, `Clear`, `Follow`;
- text filter and priority threshold (`Verbose`…`Fatal`), applied with
  `LogLevel::of_line` against `logcat -v threadtime`, plus the brief
  `I/Tag( pid):` form; non-log lines (separators, adb errors) are always shown;
- output is coloured by priority and capped by the existing `LogBuffer`
  (4,000 lines / 512 KB);
- `adb logcat` runs in a hidden console and its lines arrive over a channel, so a
  busy device cannot stall the UI; the stream is killed on Stop and on drop;
- without a device the panel says `No devices attached. Connect a device or start
  an emulator, then press Start.` and the device error from ADB (missing adb,
  unauthorized device) is shown in red.

`src/adb.rs` moved into the library so the window can use it; the `rstudio` CLI
uses the same module now (`use rstudio::adb;` in `src/main.rs`), so there is still
one implementation.

## File Structure popup

`Ctrl+F12` opens the Android Studio-style member list for the active file:
type/field badge, filter field, Up/Down selection, Enter or click to jump to the
member's line. It reuses the same outline parser as the Structure tool window, so
it works for Java, Kotlin and XML and updates with the buffer.

## Verification

`cargo test`: 38 library, 6 CLI-binary, 6 CLI-integration and 21 GUI tests pass;
the 2 real-Gradle tests remain ignored. New tests:

- threadtime and brief log level parsing, including lines that are not entries;
- priority + text filtering including always-visible separator lines;
- Logcat tab shows `Start`, `Refresh devices` and the no-device explanation;
- `Ctrl+F12` opens the popup, filters to `onStart`, Enter closes it and lands on
  line 5.

Not verified live: a real logcat stream. No device/emulator is attached here, and
opening the window was avoided at the user's request, so the streaming path and
device menu are covered by compile-time wiring and unit tests only.

## Still narrower than Android Studio

No emulator manager (AVD creation/launch), Gradle sync UI, logcat tag/package
filters, saved logcat sessions, completion/refactoring/inspections, plugins, or
VCS. The next visible gaps are AVD management and the Gradle sync/progress UI.
