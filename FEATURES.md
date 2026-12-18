# Rust Studio - feature inventory

Everything ported so far, by area. Status vocabulary: **done** (implemented and
covered by automated tests), **partial** (working slice with a documented gap),
**pending live** (implemented, needs a real device/emulator session to verify).

Statuses taken from the `.coding-progress/features.json` ledger keep its words:
**wired** (the call path exists) or **partial** (working slice with a documented
gap). Neither means verified on a real device.

## IDE core

| Feature | Status | Where |
|---|---|---|
| Welcome screen, recent projects | done | `studio.rs` |
| New Project wizard (empty-activity app, Gradle wrapper) | done | `newproject.rs` |
| Project tree, Android view tree, jump to declaration | done | `studio.rs` |
| Tabs, recent files, session restore | done | `studio.rs` |
| Editor: syntax highlight, gutter, undo/redo, line commands | done | `gui.rs`, `history.rs`, `highlight.rs` |
| Structure tool window (local + LSP) | done | `structure.rs` |
| Find in file, Find in Files, replace, regex toggle, file masks | done | `studio.rs`, `findinfiles.rs`, `replace.rs`, `regexlite.rs`, `filemask.rs` |
| Go to File / Class / Symbol / Line, recent locations | done | `studio.rs`, `symbolindex.rs`, `recent_locations.rs` |
| Breadcrumbs, Back/Forward | done | `studio.rs` |
| Bookmarks, numbered bookmarks | done | `studio.rs`, `numberedbookmarks.rs` |
| TODO tool window | done | `studio.rs` |
| Terminal tool window with command history | done | `terminal.rs`, `terminalhistory.rs` |
| Local History + diff viewer | done | `studio.rs`, `diff.rs` |
| Scratch files | done | `scratch.rs` |
| Save actions | done | `saveactions.rs` |
| Clipboard history | done | `cliphistory.rs` |
| Color markers in the gutter | done | `colormarker.rs` |
| Copy reference / reveal in explorer | done | `pathactions.rs` |
| Git status panel, blame viewer | done | `gitparse.rs`, `gitblame.rs` |
| Coverage report viewer (JaCoCo) | done | `coverage.rs` |
| Emoji picker | done | `emojipicker.rs` |
| Live templates | done | `livetemplates.rs` |
| Word stats, occurrence count, bracket matching | done | `wordstats.rs`, `selectionhighlight.rs`, `bracketmatch.rs` |
| Markdown preview + HTML export | done | `markdown.rs`, `markdownexport.rs` |
| Properties / HTTP / JSON outlines | done | `properties.rs`, `httpfile.rs`, `jsonoutline.rs` |
| Hex viewer for binary files | done | `hexdump.rs` |
| Indent conversion (tabs <-> spaces), hard wrap, column align | done | `spaces.rs`, `wordwrap.rs`, `tabsalign.rs` |
| Fuzzy matching for Go to File | done | `fuzzy.rs` |
| TOML outline, CSV table preview | done | `tomlmini.rs`, `csvtable.rs` |
| JSON path query dialog | done | `jsonpointer.rs` |
| Color picker with WCAG contrast | done | `colorconv.rs` |
| Shell argument quoting | done | `shquote.rs` |
| Shell/Windows command splitting, range sets, HTML entities, version ranges | done | `shellsplit.rs`, `winargs.rs`, `rangeset.rs`, `htmlentities.rs`, `versionrange.rs` |
| IP/UUID/base64url helpers, Levenshtein suggestions, word diff | done | `ipaddr.rs`, `uuidfmt.rs`, `base64url.rs`, `levenshtein.rs`, `diffwords.rs` |
| Human sizes, plural counts, durations | done | `byteunit.rs`, `pluralize.rs`, `durationfmt.rs` |
| Semver + Maven coordinates for dependency views | done | `semver.rs`, `artifactcoords.rs` |
| Gradle dependency tree view | done | `dependencytree.rs` |
| Structured build errors in Problems | done | `builderror.rs` |
| Structured logcat levels + tag filter | done | `logcatfilter.rs` |
| Git diff viewer from the VCS panel | done | `patchparser.rs` |
| Incremental syntax highlighting (only changed lines re-tokenised) | wired | `highlight.rs`, `gui.rs`, `studio.rs` |
| Receiver-aware completion ranking | wired | `completionrank.rs`, `studio.rs` |
| Selection-aware formatting (Java local, Java/Kotlin range) | wired | `javafmt.rs`, `lsp.rs`, `studio.rs` |
| Replace in Files preview with per-line checkboxes | wired | `findinfiles.rs`, `studio.rs`, `gui.rs` |
| Scope-aware Find Usages fallback when no Kotlin server runs | wired | `usagescope.rs`, `studio.rs` |
| Type Hierarchy popup | wired | `typehierarchy.rs`, `gui.rs`, `studio.rs` |
| Project Intelligence map | wired | `projectintel.rs`, `gui.rs`, `studio.rs` |
| Change Impact analysis | wired | `impact.rs`, `gui.rs`, `studio.rs` |
| Linked live-template editing (slot navigation, mirrored placeholders) | wired | `livetemplates.rs`, `studio.rs`, `gui.rs` |

## Android integration

| Feature | Status | Where |
|---|---|---|
| Gradle sync: modules, variants, run configs | done | `sync.rs` |
| Variant-aware resource resolution | done | `resources.rs` |
| Build via project wrapper, APK + app id resolution | done | `build.rs`, `apk.rs` |
| ADB deploy, launch, logcat, device selection | done | `adb.rs`, `main.rs` |
| Device Manager: devices, AVDs, SDK discovery | done | `devices.rs`, `avd.rs`, `sdk.rs`, `emulator.rs` |
| Emulator launch/stop state machine | done (pending live) | `emulator.rs` |
| AVD creation wizard | done | `avd.rs` |
| Wireless pairing (code + QR + mDNS) | QR scan pending | `wireless.rs`, `connect.rs` |
| Device File Explorer | done | `adbfiles.rs` |
| APK Analyzer, APK sharing server | done | `apkentries.rs`, `apkshare.rs` |
| Gradle task runner | done | `gradletasks.rs` |
| Sync dependency graph through Studio and the CLI | wired | `sync.rs`, `studio.rs`, `main.rs` |
| Composite build discovery from each build's settings | wired | `compositebuild.rs`, `studio.rs` |
| Gradle JDK selector | wired | `gradlejdk.rs`, `studio.rs`, `gui.rs` |
| AGP Upgrade Assistant with selectable edits | wired | `agpupgrade.rs`, `studio.rs`, `gui.rs` |
| Adaptive + legacy launcher icon generation | partial | `launchericon.rs`, `studio.rs` |
| Merged-manifest blame inspection | partial | `manifestmerge.rs`, `studio.rs` |
| Manifest permission origins | partial | `manifestinfo.rs` |
| Resource rename with undoable writes | partial | `resrename.rs`, `studio.rs` |
| Build cancel of the process tree, verified stopped | wired | `studio.rs` |

## Rust Connect (device mirroring)

| Feature | Status | Where |
|---|---|---|
| External scrcpy mirror | done | `mirror.rs` |
| Embedded mirror pipeline (protocol -> openh264 -> texture) | partial: live session pending | `scrcpy_protocol.rs`, `video_decode.rs`, `frame_queue.rs`, `device_stream.rs` |
| Touch/keyboard mapping for the embedded view | done (math), UI pending | `device_input.rs` |
| Screenshot capture | done | `capture.rs` |
| Screen recording | partial (args ready, UI pending) | `capture.rs` |

## Headless CLI, MCP and benchmarks

| Feature | Status | Where |
|---|---|---|
| Headless CLI subcommands (`run`, `open`, `sync`, `build`, `test`, `inspect`, `dependencies`, `profile`) | wired | `main.rs` |
| Read-only MCP stdio server (`rstudio mcp`) | wired | `main.rs` |
| Reproducible benchmark harness and micro-benchmarks | wired | `benchmarks/ide.rs`, `microbench.rs`, `macrobench.rs`, [BENCHMARKS.md](BENCHMARKS.md) |

## Language intelligence (Kotlin LSP)

diagnostics, hover, completion, go-to-definition, find usages, rename,
formatting, quick fixes, parameter info, document symbols, workspace symbols,
incremental sync - all done in `lsp.rs` + `kotlin_lsp.rs` (server must be
installed separately).

## Big-feature foundations

| Foundation | Status |
|---|---|
| JDWP packet codec (`jdwp.rs`) | done |
| XML attribute source-range editing (`xmlattr.rs`) | done |
| Java debugger session (breakpoints, stack, locals, step/resume) | partial: JDWP stack + breakpoint gutter + attach slice; event loop pending |
| Visual layout editor (Code / Split / Design) | partial: modes, tree, clickable preview, attribute panel with undo; approximate rendering |

## Test totals

- Library: 1076 tests
- GUI: 34, CLI: 8, LSP: 8, session: 2, terminal: 1, doctest: 1

## Day 26 additions

- TOML/CSV/JSON-pointer previews, color picker, MIME, CRC32, natural sort,
  UTF-8 boundary helpers, search filter syntax, Markdown lint, manifest /
  style / Gradle / ProGuard summaries, `.env` preview, string templates in
  tasks, Find Action palette, line index navigation.
- Test Runner foundations: JUnit XML reports, test scopes, instrumentation.
- Database Inspector foundations: WAL-aware snapshot planning, read-only SQL
  classification, database/table/query models.

## Parity catalog wave (RS-001..RS-400)

Working through `Rust-Studio-400-Feature-Port-Catalog.md` in ID order. `docs/re/parity-ledger.md` is the per-ID record; this table is the done/partial subset (114 entries). New modules are std-only and standalone-verifiable; integration lives in `lib.rs`/`studio.rs`/`gui.rs`.

| ID | Feature | Size | Status |
|---|---|:---:|---|
| RS-001 | Project import | B | partial |
| RS-002 | Project creation wizard | B | implemented |
| RS-003 | Workspace session restoration | B | implemented |
| RS-004 | Integrated terminal | B | implemented |
| RS-005 | Module creation wizard | M | implemented |
| RS-006 | Keymap customization | M | partial |
| RS-007 | Editor split groups | M | partial |
| RS-008 | Recent projects | S | implemented |
| RS-009 | Close project | S | implemented |
| RS-012 | Reopen closed tab | S | implemented |
| RS-013 | Close other tabs | S | implemented |
| RS-015 | Hide tool windows | S | implemented |
| RS-016 | Resize a tool window | S | implemented |
| RS-018 | Editor font and zoom | S | implemented |
| RS-019 | Project scratch file | S | implemented |
| RS-020 | Reveal file in Explorer | S | implemented |
| RS-027 | Code folding | M | partial |
| RS-033 | Extend and shrink selection | S | implemented |
| RS-041 | Search Everywhere | B | implemented |
| RS-042 | Indexed symbol navigation | B | implemented |
| RS-045 | Type hierarchy | M | wired |
| RS-046 | Call hierarchy | M | partial |
| RS-047 | Structure view | M | implemented |
| RS-048 | Go to implementation | M | implemented |
| RS-049 | Go to file | S | implemented |
| RS-050 | Go to line and column | S | implemented |
| RS-051 | Go to last edit | S | implemented |
| RS-052 | Navigate back and forward | S | implemented |
| RS-053 | Recent files switcher | S | implemented |
| RS-054 | Named or numbered bookmarks | S | implemented |
| RS-055 | Breadcrumb navigation | S | implemented |
| RS-056 | File-mask filtering | S | implemented |
| RS-057 | Regex search | S | implemented |
| RS-058 | Whole-word matching | S | implemented |
| RS-059 | Find next occurrence | S | implemented |
| RS-060 | Preview a definition | S | implemented |
| RS-061 | Variant-aware Kotlin analysis | B | partial |
| RS-062 | Java–Kotlin cross-language navigation | B | partial |
| RS-063 | Typed code completion | B | wired |
| RS-064 | Cross-module rename | B | implemented |
| RS-065 | Change method signature | B | partial |
| RS-066 | Extract method | B | partial |
| RS-067 | Move class or package | B | implemented |
| RS-068 | Safe delete | M | implemented |
| RS-069 | Inline variable | M | implemented |
| RS-070 | Introduce variable | M | implemented |
| RS-071 | Implement interface methods | M | implemented |
| RS-072 | Generate overrides | M | implemented |
| RS-073 | Optimize imports | M | implemented |
| RS-074 | Type-aware quick fixes | M | partial |
| RS-075 | Parameter information | S | implemented |
| RS-076 | Quick documentation | S | implemented |
| RS-077 | Auto-import prompt | S | implemented |
| RS-078 | Generate getters and setters | S | implemented |
| RS-079 | Surround with try/catch | S | implemented |
| RS-080 | Highlight usages in file | S | implemented |
| RS-085 | Build Analyzer | B | implemented |
| RS-086 | AGP Upgrade Assistant | B | wired |
| RS-087 | Version catalog navigation | M | implemented |
| RS-088 | Composite build import | M | wired |
| RS-089 | Generated source roots | M | implemented |
| RS-090 | Build script editor support | M | implemented |
| RS-091 | Add a library dependency | M | implemented |
| RS-092 | Gradle JDK selector | S | wired |
| RS-093 | Offline Gradle mode | S | implemented |
| RS-094 | Resync action | S | implemented |
| RS-095 | Rebuild project | S | implemented |
| RS-096 | Cancel an active build | S | wired |
| RS-097 | Click a build error | S | implemented |
| RS-098 | Expand a task's output | S | implemented |
| RS-099 | Copy build output | S | implemented |
| RS-100 | Locate built artifact | S | implemented |
| RS-101 | Android resource browser | B | implemented |
| RS-102 | Resource reference resolution | B | implemented |
| RS-103 | Resource rename | B | partial |
| RS-104 | Merged manifest inspection | B | partial |
| RS-105 | Translations editor | B | implemented |
| RS-106 | Vector Asset Studio | M | implemented |
| RS-107 | Adaptive launcher icon generation | M | partial |
| RS-108 | Extract string resource | M | implemented |
| RS-109 | Resource qualifier creation | M | implemented |
| RS-110 | New resource file | S | implemented |
| RS-111 | New values resource | S | implemented |
| RS-112 | Resource name validation | S | implemented |
| RS-113 | Color gutter swatch | S | implemented |
| RS-114 | Edit color with picker | S | implemented |
| RS-115 | Preview a drawable | S | implemented |
| RS-116 | Filter translations by locale | S | implemented |
| RS-117 | Flag missing translations | S | implemented |
| RS-118 | Mark string non-translatable | S | implemented |
| RS-119 | Inspect manifest permissions | S | partial |
| RS-120 | Jump from manifest to component | S | implemented |
| RS-121 | Android layout rendering | B | partial |
| RS-122 | Layout design surface | B | partial |
| RS-123 | ConstraintLayout editing | B | partial |
| RS-125 | Bidirectional component tree | M | partial |
| RS-126 | Attribute inspector | M | implemented |
| RS-128 | Constraint chains | M | partial |
| RS-129 | Guidelines and barriers | M | implemented |
| RS-130 | Code, Split and Design modes | S | implemented |
| RS-131 | Widget palette search | S | implemented |
| RS-132 | Assign a view ID | S | implemented |
| RS-133 | Adjust a margin | S | implemented |
| RS-134 | Set wrap or match dimensions | S | implemented |
| RS-135 | Preview screen orientation | S | implemented |
| RS-136 | Select preview device | S | implemented |
| RS-137 | Select preview theme | S | implemented |
| RS-138 | Zoom to fit layout | S | implemented |
| RS-139 | Show sample design-time text | S | implemented |
| RS-140 | Surface render failures | S | implemented |
| RS-141 | Compiled Compose Preview | B | partial |
| RS-142 | Interactive Compose Preview | B | partial |
| RS-143 | Compose animation inspection | B | partial |
| RS-144 | Live Edit on a device | B | partial |

