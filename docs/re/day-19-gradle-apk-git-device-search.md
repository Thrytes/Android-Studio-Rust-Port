# Day 19 - Fifth five-feature batch (Gradle tasks, APK analyzer, git status, device files, search history)

Five dependency-free modules from parallel subagents, wired into
`studio.rs` / `gui.rs`.

## Features

1. **Gradle tool window** (`src/gradletasks.rs`) - `Gradle` button in the Build
   header runs `gradlew tasks --all` on a worker thread, parses tasks with
   their group and description, filters live, and runs the chosen task through
   the existing build chain.
2. **APK Analyzer** (`src/apkentries.rs`, Ctrl+Alt+A) - pick an APK/AAB/ZIP and
   list its entries with uncompressed sizes (largest first), read straight from
   the ZIP central directory. ZIP64 is rejected with a clear message.
3. **Git panel** (`src/gitparse.rs`) - `Git` tab lists `git status --porcelain`
   entries with status letters and click-to-open. Runs in the background.
4. **Device File Explorer** (`src/adbfiles.rs`) - `Devices` tab browses the
   selected device (`adb shell ls -la`), navigates directories, and pulls a
   file into a temp folder and opens it (`adb pull`).
5. **Search history** (`src/searchhistory.rs`) - Up/Down in the find field
   recalls previous queries, newest first, deduped and capped.

## Subagent modules and their own tests

| Module | Tests |
|---|---|
| `gradletasks.rs` | 5 |
| `apkentries.rs` | 5 |
| `gitparse.rs` | 11 |
| `adbfiles.rs` | 7 |
| `searchhistory.rs` | 7 |

## Verification

- Build clean, zero warnings.
- Full suite: 337 library tests plus all integration suites pass.
- New adb helpers (`shell`, `pull`) are thin checked wrappers over the existing
  `adb.exe` runner.
