# Rust Studio - feature inventory

Everything ported so far, by area. Status vocabulary: **done** (implemented and
covered by automated tests), **partial** (working slice with a documented gap),
**pending live** (implemented, needs a real device/emulator session to verify).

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

## Rust Connect (device mirroring)

| Feature | Status | Where |
|---|---|---|
| External scrcpy mirror | done | `mirror.rs` |
| Embedded mirror pipeline (protocol -> openh264 -> texture) | partial: live session pending | `scrcpy_protocol.rs`, `video_decode.rs`, `frame_queue.rs`, `device_stream.rs` |
| Touch/keyboard mapping for the embedded view | done (math), UI pending | `device_input.rs` |
| Screenshot capture | done | `capture.rs` |
| Screen recording | partial (args ready, UI pending) | `capture.rs` |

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
