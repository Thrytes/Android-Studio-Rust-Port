# Rust Studio MCP server

`rstudio mcp` serves Rust Studio's project, editor, language, build, device,
debugger and plugin tools over the Model Context Protocol (MCP) on standard
input and output. It is for local agents and MCP clients that work without a
mouse or keyboard, with or without the GUI.

The server implementation lives in `src/mcp/` (`mod.rs`, `state.rs`, `jobs.rs`
and the `tools_*.rs` modules). It reuses the same library services as the IDE:
`studio::Document`, the project index and structure parser, inspections,
`lsp::LspClient`, plugin registry and catalog code, the Gradle wrapper, `adb`,
the Android SDK locator and the JDWP debugger client.

## Starting the server

```powershell
cargo build --locked --release
rstudio mcp
```

`mcp` takes no project path. Every project-scoped tool call carries its own
`project` or `workspace` argument.

Optional flags:

- `--session <DIR>` - read a live IDE session snapshot from `DIR`.
- `--token <VALUE>` - required with `--session`; the session's access token.

Without `--session`, the server is fully headless: it reads and writes disk,
starts hidden child processes and talks to adb/JDWP when available. With a
live session, the MCP server reads the IDE's published snapshot (open buffers
and project root) instead of stale disk contents. The snapshot is read-only:
MCP editing tools refuse to overwrite a differing unsaved live buffer unless
the call passes `force: true`, and open live documents cannot be edited or
saved through the MCP editor model. Live IDE editing (driving the GUI buffer
directly) is not implemented.

## Transport and protocol

- Newline-delimited JSON-RPC 2.0 over stdio: one JSON object per line.
- **stdout carries protocol messages only.** Logs go to stderr.
- Supported protocol versions: `2025-06-18`, `2025-03-26`, `2024-11-05`.
  An unsupported requested version falls back to `2024-11-05`.
- Server name `rstudio`, version `0.2.0`.
- Methods: `initialize`, `ping`, `tools/list`, `tools/call`,
  `resources/list`, `resources/templates/list`, `resources/read`,
  `prompts/list`, `logging/setLevel`, and the notification
  `notifications/cancelled`.
- Structured tool results (`structuredContent`) are emitted for protocol
  `2025-06-18`; older versions get `content` text and `isError` only.
- Progress: a `progressToken` in `_meta` produces `notifications/progress`
  messages before and after the tool runs.
- Cancellation: `notifications/cancelled` with a `requestId` marks the queued
  request; the server answers `-32800 request cancelled`. A running child job
  can be stopped separately with `job_cancel`.
- Resources: `rstudio://capabilities` (mode, versions, availability,
  limitations) and `rstudio://tools` (the tool catalogue).
- Malformed JSON lines are dropped. Invalid params return JSON-RPC `-32602`;
  execution failures return `-32603`; unknown methods/tools return `-32601`.

Requests are handled in arrival order on one worker thread. Background jobs,
logcat streams and JDWP attach use their own child processes or sockets, so
the reader thread stays free to accept cancellation notifications.

## Tool inventory (87 tools, 7 categories)

Call `get_capabilities` (or read `rstudio://capabilities`) for the live
availability and reasons for this machine.

### Workspace (8)

`workspace_open`, `workspace_close`, `workspace_status`, `workspace_sync`,
`workspace_list_modules`, `workspace_list_files`, `workspace_refresh`,
`workspace_get_configuration`.

`workspace_open` detects the project kind (`android-gradle`, etc.), loads live
IDE buffers when configured, and returns a workspace id (`ws1`, ...). Closing
removes its documents, stops its LSP client and cancels its running jobs;
dirty documents require `force: true`.

### Files and editor (17)

`inspect_problems`, `read_source`, `write_source`, `create_file`,
`apply_text_edits`, `rename_file`, `delete_file`, `search_files`,
`find_in_files`, `editor_list_documents`, `editor_open_document`,
`editor_get_document`, `editor_save_document`, `editor_close_document`,
`editor_get_selection`, `editor_apply_edit`, `run_command`.

The editor model uses `rstudio::studio::Document`, so encoding, dirty state,
undo history and version checks match the IDE. `apply_text_edits` and
`editor_apply_edit` take 0-based lines and UTF-16 columns and apply all edits
to the original text. `editor_apply_edit` and `editor_save_document` accept
`expected_version`; a mismatch returns `-32602 version conflict`.
`read_source` prefers open live buffers over disk.

### Language (14)

`find_symbol`, `document_symbols`, `workspace_symbols`, `get_diagnostics`,
`get_hover`, `go_to_definition`, `find_references`, `get_completions`,
`get_code_actions`, `apply_code_action`, `rename_symbol`, `format_document`,
`type_hierarchy`, `change_impact`.

- Native analysis: project index, structure parser, inspections, type
  hierarchy and change impact. These are marked `approximate: true` or
  `source: local-inspections` where they are text-based.
- `document_symbols` uses the local outline first (XML, Java, Kotlin). For
  files it does not parse (for example Python, Nim, Go), it falls back to an
  installed plugin language server's `textDocument/documentSymbol` and returns
  `source: "lsp", approximate: false` when the server answers.
- LSP-backed: hover, definition, references, completion, code actions, apply
  code action, rename and formatting. The server starts Kotlin LSP for
  Kotlin/Java files when available, otherwise a plugin language server that
  matches the file's type.
- Native file plugin: when the `rstudio-files` plugin is installed and its
  executable resolves (PATH or `%APPDATA%\RustStudio\tools\bin`), its plugin
  manifest supplies the language id for JSON, YAML, TOML, INI, XML, Markdown,
  HTML, CSS, Dockerfile, Makefile, Bash, SQL, GraphQL, Lua, HCL, Protocol
  Buffers, CMake, Properties, CSV/TSV, EditorConfig, Mermaid, DOT, GLSL, WGSL
  and Starlark, including special names such as `Dockerfile`, `Makefile`,
  `GNUmakefile`, `CMakeLists.txt`, `.editorconfig`, `.bashrc`, `BUILD` and
  `WORKSPACE`. `format_document` dispatches CSV/TSV, JSON, XML, YAML and
  Markdown through that server before its built-in formatters. If the plugin
  or server is unavailable, the tool says so (`available:false` or an explicit
  error/fallback); it never invents semantic results.
- Native additional-language plugins: 74 generated manifests (73 existing
  catalog ids plus `asciidoc-lsp`) share one bundled `rstudio-lang-lsp.exe`
  (2,140,160 bytes, SHA-256
  `ef15f5b09132bff569f2e744af1cf60159137bf3880589589d5e803986884384`).
  Installing one through `install_plugin` writes the native manifest, keeps
  any original external manifest as `plugin.external.toml`, copies the shared
  executable once to the managed tools folder, and reports `ready: true`.
  Routing uses the manifest `contributes.filetypes`, so extensions such as
  `nim`, `pas`, `adb`, `d`, `odin`, `hx`, `groovy`, `dhall`, `rkt`, `fnl`,
  `adoc`, `ps1`, `vhd`, `sv`, `cue`, `bicep`, `robot` and `cairo` work without
  extra host aliases. These servers are lexical/structural only (symbols,
  diagnostics, hover, completion, same-document definition/references,
  conservative formatting, incremental sync); they are not compiler-level
  semantic replacements for external servers, which remain available and are
  restored on uninstall.
- `format_document` built-in fallbacks: JSON, XML, Java, Kotlin and SQL.
  Formatting an open document updates its buffer without saving; formatting a
  closed file writes atomically to disk.

### Builds and jobs (13)

`gradle_list_tasks`, `gradle_get_model`, `gradle_sync`, `gradle_run_task`,
`build_project`, `clean_project`, `run_tests`, `get_test_results`,
`get_build_diagnostics`, `job_get_status`, `job_get_output`, `job_cancel`,
`job_list`.

Jobs run hidden as background processes and return a `job_id` immediately.
`job_get_status` reports `queued`, `running`, `succeeded`, `failed`,
`cancelled` or `timed_out` with exit code and timing. `job_get_output` reads
incrementally with `cursor`/`next_cursor` and is bounded by `max_lines` and
`max_bytes`. `job_cancel` kills the process tree; cancelling a finished job
reports `already_done: true`. `get_test_results` parses JUnit XML reports;
`get_build_diagnostics` parses compiler/Gradle output into structured
diagnostics and needs no `project` argument when `job_id` is given.

### Android devices, emulators and logcat (11)

`device_list`, `device_get_info`, `emulator_list`, `emulator_start`,
`emulator_stop`, `app_install`, `app_launch`, `app_stop`, `logcat_start`,
`logcat_read`, `logcat_stop`.

`adb` discovery order: explicit `adb` argument, `RSTUDIO_MCP_ADB`, then the SDK
(`ANDROID_SDK_ROOT`, `ANDROID_HOME`, `%LOCALAPPDATA%\Android\Sdk`). An invalid
`RSTUDIO_MCP_ADB` or SDK override is reported as unavailable instead of
silently using another SDK. When adb or the emulator is missing, list tools
return `available:false` with a reason. `logcat_start` starts a background
stream; `logcat_read` returns incremental lines from a cursor; `logcat_stop`
stops and removes the stream.

### Debugger (13)

`debug_start`, `debug_attach`, `debug_status`, `debug_stop`,
`debug_set_breakpoint`, `debug_remove_breakpoint`, `debug_continue`,
`debug_pause`, `debug_step_over`, `debug_step_into`, `debug_step_out`,
`debug_get_stack`, `debug_get_variables`.

`debug_attach` accepts either a direct JDWP `address` (`host:port`) or uses
`adb` + `pidof` + `adb forward`. `debug_start` starts the app with `-D` and
attaches. Sessions keep real JDWP state (threads, frames, breakpoints,
variables). Breakpoints take a project-relative `path` and 1-based `line`;
conditional breakpoints are rejected with `-32602`. `debug_get_stack` reads
the paused thread's frames and resolves method names, source files and line
tables through JDWP. `debug_stop` clears requests, removes owned adb forwards
and drops the connection.

### Plugins (10)

`list_plugins`, `plugin_catalog`, `search_plugins`, `install_plugin`,
`set_plugin_enabled`, `plugin_get_status`, `plugin_verify`, `plugin_reload`,
`plugin_list_commands`, `run_plugin`.

`plugin_get_status` reports installed plugins, state, readiness and
verification summary. `plugin_verify` probes a catalog plugin (real LSP
initialize or `--version`) and refuses disabled plugins. `plugin_reload`
reloads metadata from the plugins folder. `run_plugin` runs declared run
configurations hidden with placeholder `values` and `{project}`.

All 74 native additional-language plugins are available through these tools:
`plugin_catalog` shows `server: "rstudio-lang-lsp"`, `install_plugin` writes
the manifest/backup/shared binary, `plugin_get_status` reports `ready`,
`plugin_verify` performs the initialize handshake, and `set_plugin_enabled`
removes/restores routing.

## Error codes

| Code | Meaning |
| --- | --- |
| `-32601` | Method or tool not found |
| `-32602` | Invalid params: missing project/query/path/line/content/key, unknown id/job/workspace/session, path escape, version conflict, disabled/nonexistent plugin, conditional breakpoint |
| `-32603` | Execution failure: resolution/write failure, rejected session snapshot, Gradle wrapper missing, adb/JDWP failure, LSP start failure |
| `-32800` | Request cancelled |

## Headless versus live-session capabilities

| Area | Headless (`rstudio mcp`) | Live session (`--session`) |
| --- | --- | --- |
| Workspace inspect/sync | Reads disk, runs wrapper | Reads snapshot and disk; `workspace_sync` uses snapshot |
| Read file/source | Disk or MCP editor buffer | Live unsaved buffer wins over disk |
| Symbols/diagnostics/hover/navigation/formatting | Native services and LSP over disk/MCP buffers | Read-only over live text; formatting of live documents is refused |
| `write_source`, `apply_text_edits`, editor tools | Edits disk or MCP editor model | Refuses to overwrite differing live buffers unless `force:true`; live docs are read-only |
| Builds, jobs, run_command | Execute hidden children | Same (disk) |
| Devices, emulator, logcat | adb/SDK children | Same |
| Debugger | Real JDWP TCP or adb forward | Same |
| Plugins | Plugin folder operations | Same |
| GUI buffer editing | Not applicable | Not implemented |

## Security model and limits

- The server runs with the user's permissions. `run_command`, `run_plugin`
  and build jobs are not sandboxed and ask for no confirmation.
- Project-root edits canonicalise paths and refuse `..` escapes, symlinks
  that leave the root and directory targets.
- Child processes run hidden, with project root as cwd, stdin closed, bounded
  output (64 KiB per command capture) and a timeout (1..=600 s).
- Symbol, type, impact and structure results are text-scanner/parser
  approximations, not compiler semantic analysis.
- `gradle_sync` cancellation is cooperative; the underlying Gradle process
  keeps its own timeout.
- Conditional breakpoints and breakpoint log templates are not exposed yet.
- `run_plugin` executes run configurations only; plugin tool windows and
  commands are listed but not started.
- Real hardware verification (physical device, emulator boot, real app
  debugging) is separate from the automated tests; see the handoff document.

## Automated test evidence

- `cargo test --locked --test mcp` drives a real `rstudio mcp` process over
  stdio with a small blocking MCP client (10 tests). It includes
  `native_language_plugin_tools_work_over_mcp`: install `python-lsp` over MCP,
  external backup, status/verify, workspace lifecycle, LSP-backed
  `document_symbols`, hover, completion, definition, references, diagnostics
  (`source: rstudio-lang-lsp`), formatting and disable/enable routing. Other
  cases cover: protocol versions, tool
  discovery (all 87 tools), structured results, progress notifications,
  resources, ping/errors; workspace open/status/list/modules/close; read and
  precise edits; editor model versions, conflict, save, close; diagnostics;
  create/search/rename/delete; Gradle jobs with a stub wrapper (success,
  failure diagnostics, JUnit results, cancellation, input validation);
  fake-adb device list/info/launch/stop/logcat/stop cleanup and unavailable
  SDK reporting; a fake JDWP server for attach, breakpoints, pause, stack
  frames, removal, second attach failure, stop; live-session snapshot
  read-only and buffer precedence; plugin status/commands/reload/verify/run;
  and the native file plugin language/formatting path over MCP.
- `native-toolchains/file-plugins/tests/host/client.rs` links the host `rlib`
  and exercises the installed plugin through `Studio::open_tab`,
  `lsp_hover_at_caret`, `lsp_format_active`, catalog installation and the
  managed executable.
- `tests/native_languages.rs` (3 tests) is the host integration matrix for
  all 74 generated manifests: catalog id/language/filetypes, shared binary
  checksum, marketplace installation, single shared executable copy,
  `Studio::open_tab`, symbols, hover, completion, definition, references,
  formatting, incremental edits, diagnostics, disable/enable/uninstall and
  provider switching.
- `native-toolchains/file-plugins`: `cargo test --locked`,
  `tests/host/check.rs`, `tests/wire.py` (all language/formatter wire cases)
  and the host `cargo test --locked --test plugins` suite.

## Manual and hardware verification still needed

- Real Gradle build/sync against an Android project with a working JDK and
  warm Gradle cache (automated tests use a stub wrapper).
- Real Android device or emulator: install/launch/stop, logcat, emulator
  start/stop (automated tests use `fake-adb`).
- Real JDWP session against a debuggable APK (automated test uses an
  in-process fake JDWP endpoint).
- Interactive GUI checks: hover/format in the editor, marketplace install
  button, provider switching and reload, undo/unsaved buffers.
