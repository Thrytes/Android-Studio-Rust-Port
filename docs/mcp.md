# Rust Studio MCP server

`rstudio mcp` serves Rust Studio's read-only project inspection over the
Model Context Protocol (MCP) on standard input and output. It is meant for
editor agents and other local MCP clients that need symbol, source, type and
impact information from an Android project without opening the GUI.

## Starting the server

Build the CLI and put the binary on `PATH` (or call it by full path):

```powershell
cargo build --locked --release
rstudio mcp
```

`mcp` takes no project: every tool call carries its own `project` argument.
It accepts two optional flags that `rstudio --help` does not list:

- `--session <DIR>` - read a live editor session's published snapshot from
  `DIR` instead of trusting stale disk contents.
- `--token <VALUE>` - required with `--session`; the session's access token.

Without `--session`, `workspace_sync` runs the project's Gradle wrapper exactly
like `rstudio sync`. With a live session, `workspace_sync`, `find_symbol` and
`read_source` prefer the session's unsaved buffers; `type_hierarchy` and
`change_impact` always read the files on disk.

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
- Protocol version: `2024-11-05`. Server name: `rstudio`, version `0.1.0`.

## Lifecycle examples

Initialize request:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"example","version":"1.0"}}}
```

Initialize response:

```json
{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"rstudio","version":"0.1.0"}}}
```

The client normally sends `{"jsonrpc":"2.0","method":"notifications/initialized"}`
next; it receives no response.

List the tools:

```json
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
```

```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "result": {
    "tools": [
      {
        "name": "workspace_sync",
        "description": "Sync an Android project and return its modules and variants.",
        "inputSchema": {
          "type": "object",
          "properties": { "project": { "type": "string" } },
          "required": ["project"]
        }
      },
      {
        "name": "inspect_problems",
        "description": "Run Rust Studio source inspections over a project.",
        "inputSchema": {
          "type": "object",
          "properties": { "project": { "type": "string" } },
          "required": ["project"]
        }
      },
      {
        "name": "find_symbol",
        "description": "Find declarations by name in an Android project.",
        "inputSchema": {
          "type": "object",
          "properties": {
            "project": { "type": "string" },
            "query": { "type": "string" }
          },
          "required": ["project", "query"]
        }
      },
      {
        "name": "read_source",
        "description": "Read numbered source lines around a 1-based line, inside the project root.",
        "inputSchema": {
          "type": "object",
          "properties": {
            "project": { "type": "string" },
            "path": { "type": "string" },
            "line": { "type": "integer", "minimum": 1 },
            "context": { "type": "integer", "minimum": 0 }
          },
          "required": ["project", "path", "line"]
        }
      },
      {
        "name": "type_hierarchy",
        "description": "Summarise the supertype/subtype tree of a declared type.",
        "inputSchema": {
          "type": "object",
          "properties": {
            "project": { "type": "string" },
            "type": { "type": "string" }
          },
          "required": ["project", "type"]
        }
      },
      {
        "name": "change_impact",
        "description": "List the files and lines a symbol change can reach.",
        "inputSchema": {
          "type": "object",
          "properties": {
            "project": { "type": "string" },
            "symbol": { "type": "string" }
          },
          "required": ["project", "symbol"]
        }
      }
    ]
  }
}
```

Call a tool:

```json
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"find_symbol","arguments":{"project":"C:/work/app","query":"MainActivity"}}}
```

```json
{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"MainActivity [class] C:/work/app/app/src/main/java/com/example/MainActivity.kt:12\n"}],"isError":false}}
```

Read source around a line (`context` defaults to 3):

```json
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read_source","arguments":{"project":"C:/work/app","path":"app/src/main/java/com/example/MainActivity.kt","line":6,"context":1}}}
```

```json
{"jsonrpc":"2.0","id":4,"result":{"content":[{"type":"text","text":"app/src/main/java/com/example/MainActivity.kt:6 (lines 5-7 of 20)\n5: class MainActivity : AppCompatActivity() {\n6:     override fun onCreate(savedInstanceState: Bundle?) {\n7:         super.onCreate(savedInstanceState)\n"}],"isError":false}}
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

All tools return MCP text content:

```json
{"content":[{"type":"text","text":"..."}],"isError":false}
```

## Error codes

| Code | Meaning | Examples |
| --- | --- | --- |
| `-32601` | Method not found | An unknown JSON-RPC method such as `tools/unknown`. |
| `-32602` | Invalid params | Missing tool name, missing or nonexistent `project`, missing `query`/`path`/`line`, `line` 0 or past EOF, a path outside the project root, or an unknown tool name. |
| `-32603` | Execution failure | A project root or file could not be resolved or read, a session snapshot was rejected, or the Gradle sync failed. |

Unknown method:

```json
{"jsonrpc":"2.0","id":5,"error":{"code":-32601,"message":"method not found: tools/unknown"}}
```

A path outside the project root:

```json
{"jsonrpc":"2.0","id":6,"error":{"code":-32602,"message":"path escapes the project root: ../../secret.txt"}}
```

An unreadable file:

```json
{"jsonrpc":"2.0","id":7,"error":{"code":-32603,"message":"could not read nope.kt"}}
```

Malformed JSON input is dropped without a response because there is no
request id to answer.

## Security model

- **Read-only inspection.** The four inspection tools (`find_symbol`,
  `read_source`, `type_hierarchy`, `change_impact`) and `inspect_problems`
  never write project files and never spawn a process.
- **Project-root scoped.** `project` must be an existing directory.
  `read_source` canonicalises the requested path and the project root, then
  refuses anything outside the root, including `..` segments and symlinks that
  leave it.
- **No arbitrary shell.** No tool accepts a command line or executes user
  supplied text. Without a session snapshot, `workspace_sync` runs the
  project's own Gradle wrapper for configuration, exactly like `rstudio sync`,
  so Gradle may update its caches and build metadata; the other tools only
  read files.
- **No device access.** The MCP server does not call adb, install APKs or
  launch apps.
- Paths and source text are treated as untrusted input: parsers are bounded
  and return errors instead of panicking.

## End-to-end PowerShell example

Pipe one `tools/call` request into the server and read the single response
line:

```powershell
$request = '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find_symbol","arguments":{"project":"C:/work/app","query":"MainActivity"}}}'
$request | rstudio mcp
```

```json
{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"MainActivity [class] C:/work/app/app/src/main/java/com/example/MainActivity.kt:12\n"}],"isError":false}}
```

To keep a session open, write requests to the server's stdin and read stdout
line by line instead of piping one line:

```powershell
$process = Start-Process rstudio -ArgumentList 'mcp' -NoNewWindow -PassThru -RedirectStandardInput request.txt -RedirectStandardOutput response.txt
$process.WaitForExit()
Get-Content response.txt
```

## Limits

- Symbol, type and impact results are text-scanner approximations, not a
  compiler or a resolved Kotlin type system.
- `workspace_sync` needs a project with a Gradle wrapper unless a live session
  snapshot is supplied; inspection tools work on any existing directory.
- The server exposes tools only: no prompts, resources, sampling or
  notifications beyond the protocol handshake.
