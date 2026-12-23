# Reverse-engineering notes index

These are historical reverse-engineering notes from the Android Studio comparison work. They describe what was inspected on a given day, not the current product state. The current architecture is in [`ARCHITECTURE.md`](../../ARCHITECTURE.md); current status is in [`HANDOFF.md`](../../HANDOFF.md) and [`docs/WIRING-QUEUE.md`](../WIRING-QUEUE.md).

## Day notes, chronological

- **Day 1** - [Android Studio startup, layout, and external-tool boundaries](day-01-android-studio.md)
- **Day 2** - [Workspace redesign to match Android Studio](day-02-workspace-redesign.md)
- **Day 3** - [Android Studio flow: Welcome, navigation, Structure, Find, Problems](day-03-android-studio-flow.md)
- **Day 4** - [Devices, Logcat and File Structure](day-04-devices-logcat.md)
- **Day 5** - [Recent Files and tab management](day-05-recent-files-tabs.md)
- **Day 6** - [Android Studio line commands](day-06-line-commands.md)
- **Day 7** - [Bug sweep](day-07-bug-sweep.md)
- **Day 8** - [Per-tab edit history, caret memory and truth-telling dirty state](day-08-editor-history.md)
- **Day 8** - [Gradle project sync drives Run](day-08-gradle-sync.md)
- **Day 8** - [Welcome screen and the startup bypass](day-08-welcome-startup.md)
- **Day 9** - [New Project workflow parity checklist](day-09-new-project-parity.md)
- **Day 10** - [Android view, variant-aware Go to Declaration, resolver proof](day-10-android-view-declarations.md)
- **Day 11** - [Android Studio deep inspection: what the installed IDE actually contains](day-11-android-studio-deep-inspection.md)
- **Day 12** - [Kotlin LSP boundary (Milestone 0)](day-12-kotlin-lsp.md)
- **Day 13** - [Bookmarks, TODO tool window, editor zoom](day-13-bookmarks-todo-zoom.md)
- **Day 14** - [Local History and Go to Line](day-14-local-history-goto-line.md)
- **Day 15** - [Five-feature batch (subagent modules + wiring)](day-15-multi-feature-batch.md)
- **Day 16** - [Second five-feature parity batch](day-16-parity-batch.md)
- **Day 17** - [Third five-feature parity batch](day-17-parity-batch.md)
- **Day 18** - [Fourth five-feature batch (regex, settings, clipboard, imports, JSON outline)](day-18-regex-settings-clipboard-imports-json.md)
- **Day 19** - [Fifth five-feature batch (Gradle tasks, APK analyzer, git status, device files, search history)](day-19-gradle-apk-git-device-search.md)
- **Day 20** - [Small-feature batch 1 (5 of 20)](day-20-small-features-batch-1.md)
- **Day 21** - [Small-feature batch 2 (10 of 20)](day-21-small-features-batch-2.md)
- **Day 22** - [Small-feature batch 3 (15 of 20)](day-22-small-features-batch-3.md)
- **Day 23** - [Small-feature batch 4 (20 of 20)](day-23-small-features-batch-4.md)
- **Day 24** - [The two big features (first real slices)](day-24-big-features.md)
- **Day 25** - [Bug report triage and feature batch](day-25-bug-triage-and-feature-batch.md)
- **Day 25** - [Twenty small features (4 waves of 5)](day-25-twenty-features.md)
- **Day 26** - [Twenty more small features + Test Runner / Database Inspector foundations](day-26-twenty-more-features.md)
- **Day 27** - [Twenty more small features (4 waves of 5)](day-27-twenty-more-features.md)

## Reference, gap and ledger notes

- [Real-device acceptance: parsers vs. Redmi 6A](device-acceptance.md)
- [Embedded mirroring and layout preview](embedded-mirror-and-preview.md)
- [Feature gap: build, run, debug and profile](feature-gap-build-debug.md)
- [Editor & code-intelligence feature gap](feature-gap-editor.md)
- [Feature gap: Tools & UI (Android Studio vs Rust Studio)](feature-gap-tools-ui.md)
- [Parity ledger - RS-001..RS-400](parity-ledger.md)
- [Plugin support: how Rust Studio handles plugins and what can be done](plugin-support-analysis.md)
- [Rust Connect - device development and streaming backend](rust-connect.md)

## Screenshots

Screenshots tied to a day note by their file name:

- [day-08-synced-toolbar.png](day-08-synced-toolbar.png) - Day 8, Gradle sync
- [day-08-welcome-first.png](day-08-welcome-first.png) - Day 8, Welcome screen and startup
- [day-09-wizard-configure.png](day-09-wizard-configure.png) - Day 9, New Project wizard
- [day-09-wizard-template.png](day-09-wizard-template.png) - Day 9, New Project wizard
- [day-10-android-tree-jump.png](day-10-android-tree-jump.png) - Day 10, Android view Go to Declaration
- [day-10-android-tree-jump-pro.png](day-10-android-tree-jump-pro.png) - Day 10, Android view Go to Declaration
- [day-11-find-in-files.png](day-11-find-in-files.png) - Day 11, Find in Files

Standalone references (no day in the name):

- [01-android-studio-reference.png](01-android-studio-reference.png)
- [02-rust-studio-editing.png](02-rust-studio-editing.png)
- [03-rust-studio-failed-build.png](03-rust-studio-failed-build.png)
- [04-gutter-while-scrolled.png](04-gutter-while-scrolled.png)
- [05-pro-build-no-device.png](05-pro-build-no-device.png)
- [06-structure-tool-window.png](06-structure-tool-window.png)
