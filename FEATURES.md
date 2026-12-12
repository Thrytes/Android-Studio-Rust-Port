# Android Studio Rust Port — Feature Plan

10 large-scale features and 70 sub-features, organized by module category. Each sub-feature maps to a concrete implementation target that can be added independently.

---

## 1. Editor & Code Intelligence

### Large-Scale: Smart Code Editor Engine

A next-gen editor layer built on egui with full language-aware intelligence beyond basic syntax highlighting.

| # | Sub-Feature | Module | Description |
|---|-------------|--------|-------------|
| 1.1 | **Symbol Navigation** | `src/symbolindex.rs` | Index all symbols (classes, methods, fields) per file; jump-to-definition via command palette |
| 1.2 | **Go-to-Implementation** | new | Find concrete implementations of interfaces/abstract classes across the project |
| 1.3 | **Find All References** | new | Cross-file reference search for symbols (extends `findinfiles.rs` to be symbol-aware) |
| 1.4 | **Rename Symbol** | new | Safe in-place rename across all usages with LSP integration |
| 1.5 | **Signature Help** | new | Inline parameter hint popup on method calls showing signature, param types, defaults |
| 1.6 | **Type-Ahead Completion** | new | Context-aware completion items (imports, variables, methods) ranked by usage frequency |
| 1.7 | **Hover Popover** | new | Hover tooltips showing type info, doc comments, source references for symbols under cursor |
| 1.8 | **Error Squiggle UI** | new | Visual underline for compiler/lint errors with quick-fix actions in egui tooltip |
| 1.9 | **Code Action Menu** | new | Contextual code actions (organize imports, fix formatting, apply suggestions) at cursor position |
| 1.10 | **Multi-Cursor Editing** | new | Multiple cursors via Ctrl+D (duplicate selection), Alt+Click, and drag-select with egui |

---

## 2. Version Control Integration

### Large-Scale: Git-Integrated Development Workflow

Deep Git integration that turns version control into a first-class IDE experience rather than an afterthought.

| # | Sub-Feature | Module | Description |
|---|-------------|--------|-------------|
| 2.1 | **Git Blame Annotation** | `src/gitblame.rs` | Inline blame annotations per line showing author + commit date |
| 2.2 | **Inline Diff View** | new | Side-by-side or inline diff viewer for unstaged/committed changes with hunk navigation |
| 2.3 | **Commit Browser** | new | Visual git log with commit diffs, graph view (merge history), and commit detail panel |
| 2.4 | **Stash & Apply UI** | new | Interactive stash management: list stashes, peek content, apply/drop via command palette |
| 2.5 | **Branch Manager** | new | Branch tree visualization, create/switch/delete/merge branches with conflict markers |
| 2.6 | **Cherry-Pick Picker** | new | Pick commits from any branch with diff preview before applying |
| 2.7 | **Rebase Assistant** | new | Rebase progress indicator with conflict resolution hints during interactive rebase |
| 2.8 | **Git Stage / Unstage** | new | Interactive hunk staging (choose which changes to include in commit) |
| 2.9 | **Commit Message Templates** | new | Conventional-commit templates, auto-prefix based on branch name, body suggestions |
| 2.10 | **Push/Pull Visual Queue** | new | Upstream tracking indicator, push/pull with progress bar and conflict alerts |

---

## 3. Performance Profiling & Analytics

### Large-Scale: Integrated Performance Studio

Real-time profiling tools for CPU, memory, network, and energy that give developers actionable performance insights.

| # | Sub-Feature | Module | Description |
|---|-------------|---------|
| 3.1 | **CPU Trace Recorder** | new | Record method-level CPU traces during app execution; flamegraph visualization |
| 3.2 | **Memory Leak Detector** | new | Heap dump analysis, object allocation tracking, leak detection with stack traces |
| 3.3 | **Network Traffic Monitor** | new | Request/response log for app network calls with payload inspection and timing |
| 3.4 | **Energy/Efficiency Graph** | new | Battery drain estimation based on CPU + GPU + network usage over time |
| 3.5 | **Layout Inspector** | new | Live view of UI hierarchy per frame, measuring layout passes, detecting overdraw |
| 3.6 | **Frame Rate Monitor** | new | Real-time FPS graph with slow frame highlighting and animation trace |
| 3.7 | **Thread Activity View** | new | Thread timeline showing when each thread runs, blocked, or sleeping |
| 3.8 | **Profiler Data Export** | `src/profilerdata.rs` | Save profiler sessions as JSON, share with team members |
| 3.9 | **Hotspot Search** | new | Query profiler data for slow methods across time (find regressions) |
| 3.10 | **Profile Comparison** | new | Side-by-side diff of two profiler sessions to spot performance changes |

---

## 4. Debugging & Testing

### Large-Scale: Enhanced Debug & Test Framework

Comprehensive debugging and testing ecosystem that goes beyond JDWP to include unit testing, integration testing, and visual debugging.

| # | Sub-Feature | Module | Description |
|---|-------------|---------|-------------|
| 4.1 | **Breakpoint Conditions** | new | Conditional breakpoints (expression-based), hit count triggers, log points |
| 4.2 | **Remote Debugging** | new | Debug app on physical device via wireless JDWP over TCP (extends `jdwp.rs`) |
| 4.3 | **Variable Watch Points** | new | Watch specific variables for value changes with change history graph |
| 4.4 | **Evaluate-Expression** | new | REPL-style expression evaluation in debugger context (test & modify at runtime) |
| 4.5 | **Test Runner UI** | new | Visual test results panel with pass/fail counts, stack traces, rerun failed tests |
| 4.6 | **Code Coverage Heatmap** | `src/coverage.rs` | Line-by-line coverage coloring on editor (green = hit, red = missed) |
| 4.7 | **Test Fixture Generator** | new | Auto-generate test stubs from selected class/method with mock support |
| 4.8 | **Debugging History** | new | Session replay — record debugger steps and variables to replay debugging sessions |
| 4.9 | **Visual Debug Annotations** | new | Draw debug overlays on canvas views (custom views) during debug session |
| 4.10 | **断点管理面板** | new | Breakpoint management panel: enable/disable/remove/clear all, grouped by file |

---

## 5. Project & Dependency Management

### Large-Scale: Intelligent Project Manager

Smart project configuration and dependency management that auto-detects structure and resolves issues.

| # | Sub-Feature | Module | Description |
|---|-------------|---------|-------------|
| 5.1 | **Multi-Module Support** | new | Visual multi-module project tree, cross-module navigation, shared dependency graph |
| 5.2 | **Dependency Graph View** | new | Visual graph of build dependencies (Gradle modules, libraries) with cycle detection |
| 5.3 | **Build Configuration Editor** | new | Visual Gradle build file editor with auto-complete for build script DSL |
| 5.4 | **SDK Version Manager** | `src/sdk.rs` | Switch target SDK per module with deprecation warnings and migration hints |
| 5.5 | **Build Output Parser** | new | Parse Gradle output into clickable error links that jump to source location |
| 5.6 | **Project Structure Inspector** | new | Tree view of project structure (manifest, resources, src dirs) with validation |
| 5.7 | **Template Project Generator** | `src/newproject.rs` | Expanded templates: Kotlin Multiplatform, Jetpack Compose, Plain Java, Room, etc. |
| 5.8 | **Gradle Wrapper Auto-Update** | new | Detect newer Gradle wrapper versions and offer one-click upgrade |
| 5.9 | **Build Cache Visualizer** | new | Show Gradle cache hits/misses, identify build script inefficiencies |
| 5.10 | **Project Settings Dialog** | new | Unified settings panel (JVM args, Gradle properties, proxy, offline mode) |

---

## 6. Layout & UI Design Tools

### Large-Scale: Visual Layout Designer

A drag-and-drop layout editor with live preview, component hierarchy, and property editing for XML layouts.

| # | Sub-Feature | Module | Description |
|---|-------------|---------|-------------|
| 6.1 | **Component Palette** | new | Draggable widget palette (Button, TextView, RecyclerView, etc.) with search |
| 6.2 | **Visual Drag-and-Drop** | new | Drag widgets onto design canvas; auto-layout with ConstraintLayout suggestions |
| 6.3 | **Design Canvas Zoom** | new | Pan and zoom on layout preview canvas with grid snapping |
| 6.4 | **Theme Preview Toggle** | new | Preview layouts across multiple device themes (dark/light, night mode) |
| 6.5 | **Accessibility Preview** | new | Show content descriptions, touch targets, contrast warnings for accessibility |
| 6.6 | **Multi-Screen Preview** | new | See how layout renders on different screen sizes simultaneously |
| 6.7 | **Constraint Editor** | new | Visual constraint builder for ConstraintLayout with bias and chain controls |
| 6.8 | **Style Resource Linking** | new | Click style references to jump to resource files; inline style editor |
| 6.9 | **Layout Lint Warnings** | new | Show layout XML lint issues directly on design canvas (overdraw, nested layouts) |
| 6.10 | **Animation Preview** | new | Preview property animations and transition animations in the design view |

---

## 7. Device & Deployment Tools

### Large-Scale: Universal Device Suite

Complete device management covering ADB integration, AVD management, wireless debugging, and multi-device deployment.

| # | Sub-Feature | Module | Description |
|---|-------------|---------|-------------|
| 7.1 | **Wireless Debug Toggle** | `src/wireless.rs` | One-click enable/disable wireless debugging on connected devices |
| 7.2 | **Device Screenshot & Screencap** | new | Capture device screenshots directly into the IDE; view and annotate |
| 7.3 | **App Install/Uninstall UI** | new | Visual app manager per device: install APK, uninstall, force stop, clear data |
| 7.4 | **File Browser (push/pull)** | `src/adbfiles.rs` | Browse device filesystem, push/pull files via drag-and-drop from project tree |
| 7.5 | **AVD Manager Dialog** | `src/avd.rs` | Visual AVD configuration dialog with device template picker and snapshot management |
| 7.6 | **Device Quick Actions** | new | Per-device action bar (run, debug, install, screenshot, shell command) |
| 7.7 | **SCRCpy Remote Preview** | `src/scrcpy_protocol.rs` | Stream device screen into IDE for interactive remote testing |
| 7.8 | **Multi-Device Deploy** | new | Deploy APK to multiple devices simultaneously with progress tracking |
| 7.9 | **Device Log Save & Share** | new | Save logcat sessions, share filtered logs with teammates via link |
| 7.10 | **ADB Shell Command Runner** | new | Execute arbitrary ADB shell commands with output formatting and history |

---

## 8. Code Quality & Refactoring

### Large-Scale: Automated Code Quality Engine

Static analysis, automated refactoring, and code quality scoring that maintains code standards automatically.

| # | Sub-Feature | Module | Description |
|---|-------------|---------|-------------|
| 8.1 | **Inline Function** | new | Extract selected code into a method; inline called methods |
| 8.2 | **Extract Variable/Constant** | new | Highlight expression → extract to local variable or const; rename in place |
| 8.3 | **Surround With Template** | `src/surround.rs` | Surround selection with if, try-catch, for, synchronized (extends existing) |
| 8.4 | **Code Style Formatter** | new | Configurable formatter (Kotlin style guide) with Apply Fix action |
| 8.5 | **Import Organizer** | `src/imports.rs` | Auto-sort imports: std first, then third-party, then local; remove unused |
| 8.6 | **Duplicate Code Detector** | new | Highlight duplicated code blocks (>3 lines) with similarity percentage |
| 8.7 | **TODO / FIXME Navigator** | new | Extract TODOs/FIXMEs into a side panel with navigation and filtering |
| 8.8 | **Code Complexity Heatmap** | `src/wordstats.rs` | Show cyclomatic complexity per file/method in editor gutter |
| 8.9 | **Dead Code Highlight** | new | Detect unreferenced methods, variables, imports; suggest removal |
| 8.10 | **Lint Rule Configurator** | new | Enable/disable lint rules per-file or project-wide with severity control |

---

## 9. Terminal & Command-Line Tools

### Large-Scale: Integrated Development Terminal Suite

Full terminal integration with task runner, shell history, and build automation tools.

| # | Sub-Feature | Module | Description |
|---|-------------|---------|-------------|
| 9.1 | **Multi-Terminal Tabs** | new | Multiple terminal tabs with per-tab title, icons, and quick-switch |
| 9.2 | **Terminal Presets** | new | Pre-configured terminals: Bash, PowerShell, CMD, ADB Shell, Gradle |
| 9.3 | **Task Runner Panel** | new | Visual Gradle task runner (extends `gradletasks.rs`) with run/debug/clean buttons |
| 9.4 | **Build Configuration Presets** | new | Save custom build configurations (debug/release variants) as one-click actions |
| 9.5 | **Terminal History Search** | `src/terminalhistory.rs` | Fuzzy search through terminal command history (Ctrl+R reverse-search) |
| 9.6 | **Split Terminal Pane** | new | Horizontal and vertical terminal splits for comparing build output vs shell |
| 9.7 | **Script Runner** | new | Run selected script file in terminal with working directory context |
| 9.8 | **Terminal Theme Editor** | new | Customize terminal colors, fonts, opacity, and background via settings |
| 9.9 | **Command Output Filter** | new | Real-time output filtering (regex-based) with highlight preservation |
| 9.10 | **Build Artifact Viewer** | new | Inspect APK contents (decompress, view AndroidManifest, resources) directly in IDE |

---

## 10. IDE Productivity & UX

### Large-Scale: Developer Experience Enhancement Suite

Tools and UI enhancements that make everyday development faster, smoother, and more enjoyable.

| # | Sub-Feature | Module | Description |
|---|-------------|---------|-------------|
| 10.1 | **Recent Files Wheel** | new | Ctrl+Tab recent files switcher with preview thumbnails |
| 10.2 | **Navigation History Back/Forward** | new | Cursor navigation history: go back, then forward (like browser) |
| 10.3 | **Bookmark Manager** | `src/numberedbookmarks.rs` | Visual bookmarks panel with rename and search across all files |
| 10.4 | **Scratch Files** | `src/scratch.rs` | Create temporary scratch files that don't affect project structure |
| 10.5 | **Code Snippet Library** | new | User-defined snippet library with syntax highlighting and insertion preview |
| 10.6 | **Live Templates Engine** | `src/livetemplates.rs` | Expandable template shortcuts (fori → for(int i=0;...), psvm → public static void) |
| 10.7 | **Emoji & Symbol Picker** | `src/emojipicker.rs` | Insert emoji and special Unicode characters via search dialog |
| 10.8 | **Clipboard History** | `src/cliphistory.rs` | Multi-item clipboard history with searchable paste buffer |
| 10.9 | **File Watcher Auto-Reload** | `src/filewatch.rs` | Auto-reload files changed externally (by another editor or git checkout) |
| 10.10 | **IDE Theme & Appearance** | new | Dark/light/custom themes, font size adjustment, UI scaling for readability |

---

## Feature Dependency Map

```
1.5 Signature Help ──> 4.4 Evaluate-Expression
2.3 Commit Browser <── 2.8 Stage/Unstage
3.5 Layout Inspector <── 6.1 Component Palette
8.1 Inline Function <── 8.2 Extract Variable
9.3 Task Runner <──── 5.3 Build Configuration Editor
```

## Priority Recommendation (MVP Order)

| Phase | Features | Rationale |
|-------|----------|-----------|
| P0 — MVP | 1.1-1.4, 7.1-7.2, 9.3, 10.6-10.8 | Core dev loop: code navigation, device control, templates |
| P1 — Beta | 2.1-2.5, 3.5-3.6, 4.1-4.2, 8.1-8.5 | Version control + profiling + refactoring |
| P2 — Stable | 5.1-5.7, 6.1-6.5, 9.1-9.6, 10.1-10.5 | Project management + layout tools + terminal |
| P3 — Advanced | 3.1-3.4, 4.3-4.10, 7.3-7.10, 8.6-8.10, 9.7-9.10, 10.9-10.10 | Deep analytics + advanced device tools + quality engine |
