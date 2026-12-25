# Rust Studio MCP server

`rstudio mcp` serves Rust Studio's project inspection and direct control tools
over the Model Context Protocol (MCP) on standard input and output. It is for
editor agents and other local MCP clients that need to read, edit, build, run
and manage plugins without opening the GUI or moving the mouse.

The server has no GUI dependency: every tool runs headlessly against the
project folder and the per-user plugin folder. Commands run hidden, in the
project root, with a timeout.

## Starting the server

Build the CLI and put the binary on `PATH` (or call it by full path):

```powershell
cargo build --locked --release
rstudio mcp
```

`mcp` takes no project: every project tool call carries its own `project`
argument. It accepts two optional flags that `rstudio --help` does not list:

- `--session <DIR>` - read a live editor session's published snapshot from
  `DIR` instead of trusting stale disk contents.
- `--token <VALUE>` - required with `--session`; the session's access token.

Without `--session`, `workspace_sync` runs the project's Gradle wrapper exactly
like `rstudio sync`. With a live session, `workspace_sync`, `find_symbol` and
`read_source` prefer the session's unsaved buffers; `type_hierarchy` and
`change_impact` always read the files on disk. The direct control tools
(`write_source`, `run_command`, plugin tools) operate on disk and child
processes; they do not need a live session.

The server runs until standard input closes and exits `0`.

## Transport

- Newline-delimited JSON-RPC 2.0 over stdio: one JSON object per line on
  stdin, one response per line on stdout.
- There is no LSP-style `Content-Length` framing.
- Blank lines are ignored. A line that is not valid JSON is dropped.
- Requests with an `id` get exactly one response with the same `id`.
  Notifications (no `id`, such as `notifications/initialized`) get none.
- **stdout carries protocol responses only.** Logs and diagnostics go to
  stderr, so a client may parse stdout as JSON line by line.
- Protocol version: `2024-11-05`. Server name: `rstudio`, version `0.2.0`.
- The `initialize` result includes `instructions` that describe the direct
  control tools to an agent.

## Lifecycle examples

Initialize request:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"example","version":"1.0"}}}
```

Initialize response:

```json
{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"rstudio","version":"0.2.0"},"instructions":"Rust Studio headless control. ..."}}
```

The client normally sends `{"jsonrpc":"2.0","method":"notifications/initialized"}`
next; it receives no response.

List the tools:

```json
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
```

Call a tool:

```json
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"find_symbol","arguments":{"project":"C:/work/app","query":"MainActivity"}}}
```

```json
{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"MainActivity [class] C:/work/app/app/src/main/java/com/example/MainActivity.kt:12\n"}],"isError":false}}
```

## Tools

| Tool | Arguments | Returns |
| --- | --- | --- |
| `workspace_sync` | `project` (string, required) | Without a session: text summary of the Gradle model - project path, Gradle and AGP versions, every variant (`label -> applicationId [task]`) and library modules. With a live session: `session <pid> (<N> open document(s)):` and the open document paths. |
| `inspect_problems` | `project` (string, required) | One line per finding, `path:line: severity [rule] message`, then `N finding(s)`. |
| `find_symbol` | `project`, `query` (both required) | Up to 50 `name [kind] path:line` matches from the project index, a `... N more` line when truncated, or `no symbol matching <query>`. |
| `read_source` | `project`, `path`, `line` (required, 1-based); `context` (optional, default 3, max 1000) | Header `path:line (lines A-B of N)` followed by numbered lines `N: text`. `path` must resolve inside `project`. |
| `type_hierarchy` | `project`, `type` (both required) | `Name: X supertype(s), Y subtype(s)` followed by indented tree nodes `Name <- parent`. |
| `change_impact` | `project`, `symbol` (both required) | Impact summary, then one `path:line [kind] text` per dependent and a `tests:` line when probable tests were found. |
| `write_source` | `project`, `path`, `content` (all required) | Creates or overwrites one file inside the project root. Creates parent folders. Returns `wrote N byte(s) to <relative path>`. Refuses paths that escape the project root and paths that name a directory. |
| `run_command` | `project` (required); `argv` array or `command` string; `timeout_secs` (optional, default 60, 1..=600) | Runs one hidden child in the project root. Returns `command: ...`, `exit code: N` (or `timed out after Ns`), `--- stdout ---` and `--- stderr ---`. A non-zero exit or timeout sets `isError: true`. |
| `list_plugins` | `plugins_dir` (optional; default `%APPDATA%\RustStudio\plugins`) | Installed plugins with enabled/disabled state, registry summary and errors, and each manifest's lsp, dap, run, template, toolwindow, command and filetype contributions. |
| `plugin_catalog` | `plugins_dir` (optional) | Every built-in catalog entry with installed state and whether its language server is on `PATH`, including the install hint when missing. |
| `search_plugins` | `query` (optional); `plugins_dir` (optional) | Marketplace search (built-in catalog plus the external `RUSTUDIO_MARKETPLACE` JSON listing) over name, id, publisher, description and tags, with installed state. Empty `query` lists everything. |
| `install_plugin` | `id` (required); `plugins_dir` (optional) | Installs one built-in catalog manifest into the plugin folder and returns `Installed <name> (<id>).` |
| `set_plugin_enabled` | `id`, `enabled` (required); `plugins_dir` (optional) | Enables or disables an installed plugin by creating or removing its `disabled` marker. |
| `run_plugin` | `project`, `key` (required); `plugin` (optional when keys collide); `values` (optional object of strings); `timeout_secs` (optional, default 60, 1..=600); `plugins_dir` (optional) | Expands a plugin-contributed run configuration (for example `flutter`, `python`, `typescript`, `go`, `cargo`, `cmake`) and runs it hidden in the project root. Returns `plugin:`, `run:`, `command:`, exit code and stdout/stderr. A non-zero exit or timeout sets `isError: true`. |

All tools return MCP text content:

```json
{"content":[{"type":"text","text":"..."}],"isError":false}
```

`isError` is `true` when a command or plugin run exits non-zero or times out.
Protocol errors use the JSON-RPC `error` object described below.

### Direct control examples

Write a file without the GUI:

```json
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"write_source","arguments":{"project":"C:/work/app","path":"main.py","content":"print('hello from mcp')\n"}}}
```

Run a direct command (preferred; no shell):

```json
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run_command","arguments":{"project":"C:/work/app","argv":["python","main.py"],"timeout_secs":30}}}
```

Run a shell command line (used only when `argv` is absent):

```json
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"run_command","arguments":{"project":"C:/work/app","command":"python main.py && echo done"}}}
```

`argv` commands resolve `PATH` and Windows `.bat`/`.cmd` shims through the same
resolver as plugin children, so `["flutter","--version"]` or
`["npm","test"]` work without a shell.

Inspect and install plugins:

```json
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"list_plugins","arguments":{}}}
```

```json
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"install_plugin","arguments":{"id":"python-lsp"}}}
```

```json
{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"plugin_catalog","arguments":{}}}
```

Run a plugin run configuration headlessly:

```json
{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"run_plugin","arguments":{"project":"C:/work/app","key":"python"}}}
```

```json
{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"run_plugin","arguments":{"project":"C:/work/flutter_app","key":"flutter","values":{"device":"emulator-5554"}}}}
```

`values` supplies placeholders such as `device` or `vm_service`. The project
root is always supplied as `{project}`. A `requires` entry that is missing
(for example `Flutter Run` without `values.device`) is refused with a message
that names the value to pass.

## Error codes

| Code | Meaning | Examples |
| --- | --- | --- |
| `-32601` | Method not found | An unknown JSON-RPC method such as `tools/unknown`. |
| `-32602` | Invalid params | Missing tool name, missing or nonexistent `project`, missing `query`/`path`/`line`/`content`/`key`, `line` 0 or past EOF, a path outside the project root, a missing plugin placeholder value, an unknown tool id or unknown run key. |
| `-32603` | Execution failure | A project root or file could not be resolved or written, a session snapshot was rejected, the Gradle sync failed, a command could not start, or a plugin folder is unreadable. |

A command that starts and exits non-zero is a normal tool result with
`isError: true` and the exit code in the text. A command that exceeds
`timeout_secs` is killed (including its child processes on Windows) and returns
`isError: true` with `timed out after Ns` and the captured output.

Invalid path example:

```json
{"jsonrpc":"2.0","id":12,"error":{"code":-32602,"message":"path escapes the project root: ../../secret.txt"}}
```

Malformed JSON input is dropped without a response because there is no
request id to answer.

## Security model

- **Local trusted capability.** The MCP server runs with the user's
  permissions. `run_command` executes the program or shell command the caller
  supplies; it is not sandboxed and asks for no confirmation. `run_plugin`
  executes commands from installed plugin manifests. Only expose this server
  to clients you trust.
- **Project-root scoped edits.** `write_source` canonicalises the project root
  and the nearest existing ancestor, refuses `..` escapes and symlinks that
  leave the root, and refuses directory targets. It overwrites files in place
  without an undo log.
- **Hidden children.** Commands and plugin runs use `processext::hide_window`,
  so no console window flashes over the desktop. They run with the project
  root as the working directory and stdin closed.
- **Bounded output and time.** Each captured stream is capped at 64 KiB with a
  truncation note. `timeout_secs` is limited to 600; on timeout the child
  process tree is killed (Windows `taskkill /T /F`, then `kill`).
- **Read-only inspection tools.** `find_symbol`, `read_source`,
  `type_hierarchy`, `change_impact` and `inspect_problems` never write project
  files and never spawn a process.
  Without a session snapshot, `workspace_sync` runs the project's own Gradle
  wrapper for configuration, exactly like `rstudio sync`, so Gradle may update
  its caches and build metadata.
- **Plugin folder control.** `install_plugin` only writes one of the built-in
  catalog manifests and refuses an existing install. `set_plugin_enabled` only
  creates or removes the `disabled` marker file of an already installed plugin.
  `list_plugins`, `plugin_catalog` and `run_plugin` read manifests and execute
  only the run configurations those manifests declare.
- **No device access by the MCP server itself.** The server does not call adb
  or install APKs. A plugin run configuration may call a tool that does.
- Paths and source text are treated as untrusted input: parsers are bounded
  and return errors instead of panicking.

## End-to-end PowerShell example

Pipe one `tools/call` request into the server and read the single response
line:

```powershell
$request = '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find_symbol","arguments":{"project":"C:/work/app","query":"MainActivity"}}}'
$request | rstudio mcp
```

To keep a session open, write requests to the server's stdin and read stdout
line by line instead of piping one line:

```powershell
$process = Start-Process rstudio -ArgumentList 'mcp' -NoNewWindow -PassThru -RedirectStandardInput request.txt -RedirectStandardOutput response.txt
$process.WaitForExit()
Get-Content response.txt
```

One file with two requests - write a Python file and run it:

```powershell
@'
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"write_source","arguments":{"project":"C:/work/app","path":"hello.py","content":"print(6 * 7)\n"}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run_command","arguments":{"project":"C:/work/app","argv":["python","hello.py"]}}}
'@ | Set-Content request.txt
Get-Content request.txt | rstudio mcp
```

## Automated test evidence

- `cargo test --locked --bin rstudio` covers `write_source` (create, overwrite,
  escape and directory refusals), `run_command` (argv, shell, non-zero exit and
  timeout kill), and the plugin tools (list, install, catalog, enable/disable,
  run).
- `tests/cli.rs` test `mcp_direct_tools_write_run_and_manage_plugins_without_the_gui`
  starts the real `rstudio mcp` process and exercises `tools/list`,
  `write_source`, both refusal and success paths, `run_command`, `list_plugins`,
  `run_plugin`, `install_plugin`, `set_plugin_enabled` and `plugin_catalog`
  over stdio without a GUI.
- The existing read-only MCP tests remain in `src/main.rs` and `tests/cli.rs`
  (`mcp_lists_tools_and_reports_unknown_methods`,
  `find_symbol_agrees_between_the_cli_and_the_gui_index`).

## Limits

- Symbol, type and impact results are text-scanner approximations, not a
  compiler or a resolved Kotlin type system.
- `workspace_sync` needs a project with a Gradle wrapper unless a live session
  snapshot is supplied; inspection tools work on any existing directory.
- `run_command` and `run_plugin` return after the command exits or its timeout
  expires; they are not an interactive terminal (stdin is closed) and do not
  stream output while running.
- A `run_plugin` run configuration that starts a long-lived process (for
  example `flutter run`) is killed at the timeout. Use it for short commands;
  long-running device sessions still use the GUI or `rstudio run`.
- `run_plugin` executes run configurations only; plugin tool windows and
  plugin-declared commands are listed by `list_plugins` but are not started by
  this tool yet.
- The MCP server exposes tools only: no prompts, resources, sampling or
  notifications beyond the protocol handshake. It does not drive an already
  open GUI window; use the CLI tools or the GUI for interactive device work.
