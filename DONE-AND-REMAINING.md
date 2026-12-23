# Rust Studio - Done and Remaining

Snapshot: 2026-12-23, HEAD `e91f5a6`, branch `main` (2+ commits ahead of `origin/main`, not pushed).
Only verified facts are listed; anything uncertain is marked.

## Done

### Committed today

| Commit | What |
|---|---|
| `588dba0` | `language_id` maps many extensions (python, ts/tsx, js/jsx/mjs/cjs, json/jsonc, yaml/yml, html/htm, css, md/markdown, rs, cpp/cc/cxx/hpp/hh, c, sh, toml, go, rb, php, swift, cs, lua, sql, vue, svelte, scss, less) plus Dockerfile by file name |
| `e2b0a65` | `LspClient` advertises `textDocument.publishDiagnostics` - this unblocked TypeScript diagnostics |
| `07256c7` | Docs batch: README, architecture, handoff/status pages, Flutter guide, plugin docs, VS Code import page, benchmarks |
| `eff202e` | Plugin model: `[contributes.filetypes]` routing ahead of the built-in table, registry reload, 5 new fixtures (python-lsp, typescript-lsp, gopls, clangd, rust-analyzer), `tests/plugins.rs` (12 tests) |
| `2fef45e` | VS Code settings mapper (`src/vscodeimport.rs`, 10 tests) - library only, no product UI |
| `37f249c` | Branding: logo assets (master/256/64 PNG + raw RGBA) and window icon |
| `e91f5a6` | Docs: real-server acceptance recorded for TypeScript, Python, YAML; Reload button documented as wired |

### Real-server acceptance (actually run on this machine, verified in the shell)

| Language | Server | Result |
|---|---|---|
| Dart | Dart Analysis Server (SDK at `D:\src\flutter\bin`) | `1 passed`, 4.39s - diagnostics, completion, hover, symbols |
| TypeScript | typescript-language-server 6.1.0 + typescript 5.9.3 (scratch prefix) | `1 passed`, 5.05s - diagnostics reported and cleared, no leftover process |
| Python | pyright 1.1.414 (scratch prefix) | `1 passed`, 3.73s - diagnostics, definition, 209 completions, hover, symbols, didChange clear |
| YAML | yaml-language-server 1.22.0 (scratch prefix) | `1 passed`, 3.65s - syntax-error diagnostic, hover/completion |

Scratch prefixes live under `C:\Users\ADMIN\AppData\Local\Temp\opencode\` (not on `PATH`, global npm untouched).

### Also implemented (uncommitted at this snapshot)

- DAP client (`src/dapclient.rs`): framed transport, 64 MiB message cap, event reader thread with channel, kill-race test (21 tests).
- DAP event channel wired into `Studio` (`dap_events`, bounded 250 ms `recv_timeout` in `dap_next_event`, fallback blocking read, teardown on stop/close).
- Piped run stdin + `Studio::send_run_input`; Build panel Hot Reload (`r`) / Hot Restart (`R`) buttons for running plugin configs.
- Plugins dialog Reload button (`Studio::reload_plugins`).
- GUI: glyph tofu fixes, Ctrl+S chord-order fix, Rename Symbol input accessible name, dialog batches 27/28.
- GUI test suite: 196 tests passing at last run.
- Benchmarks: plugin parse/load/expand/route (route x1000 = 0.202 ms median on a shared machine).

## Remaining

### Must do to finish the current batch

1. Commit the remaining src batch: `src/dapclient.rs`, `src/studio_debug.rs`, `src/studio.rs`, `src/lib.rs`, `src/dartdebug.rs`, `src/gui.rs` (one coherent commit - they only compile together).
2. Commit the remaining tests: `tests/gui.rs`, `tests/dart_flutter_acceptance.rs`, `tests/python_acceptance.rs`, `tests/typescript_acceptance.rs`, `tests/yaml_acceptance.rs`.
3. Commit `benchmarks/ide.rs`.
4. Re-run the full gates on the committed tree: lib suite, integration targets, GUI suite, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`.
5. Push to `origin/main`.
6. Preserve forever: `fixtures/variants-app/products/client/src/main/res/values/strings.xml` is a pre-existing user change - never commit it.

### Known risks / open fixes (from the diff review)

- HIGH (unproven): `DapClient::kill()` kills only the direct child, then joins the event reader without a timeout. A grandchild (e.g. `dart.exe` under `cmd.exe /c flutter.bat`) can hold stdout and hang stop/close/exit. Needs tree-kill + bounded join.
- MEDIUM: `Run::spawn` now pipes stdin for every run, not just plugin runs - a child that reads stdin can block where it used to get EOF.
- LOW: first DAP channel message is assumed to be the `initialize` response (no type/command/success check).
- LOW: acceptance tests use hardcoded scratch-prefix paths and pass trivially when their env var is absent.

### Not done (bigger gaps)

- Widget Inspector / DevTools tool windows (M3, not started).
- Device run: no device attached (`adb devices` empty), so hot reload/restart is unproven end to end on a real Flutter app.
- Real-server acceptance for Go, Rust, C/C++, Java, Kotlin, Ruby, PHP, Swift, C#, Lua, JSON, HTML, CSS, shell: those servers are not installed here - manifest/registry/routing level only.
- Binary IntelliJ/JetBrains plugin support: out of scope by design (no JVM IntelliJ Platform API).
- Executable icon (`.ico` + build script) still missing; window icon exists.
- Signed installer / marketplace: needs credentials. Linux/macOS untested.

## Verification commands

```powershell
# lib suite
cargo test --locked --lib
# GUI suite
cargo test --locked --test gui
# real servers (opt-in)
$env:RUSTUDIO_DART_LSP='1';      cargo test --locked --test dart_flutter_acceptance -- --ignored
$env:RUSTUDIO_TS_LSP='1';        cargo test --locked --test typescript_acceptance -- --ignored
$env:RUST_STUDIO_REAL_PYRIGHT='1'; $env:PYRIGHT_LANG_SERVER='C:\Users\ADMIN\AppData\Local\Temp\opencode\pyright-lsp\node_modules\.bin\pyright-langserver.cmd'; cargo test --locked --test python_acceptance -- --ignored
$env:RUSTUDIO_YAML_LSP='1'; $env:PATH="C:\Users\ADMIN\AppData\Local\Temp\opencode\yaml-lsp\node_modules\.bin;$env:PATH"; cargo test --locked --test yaml_acceptance -- --ignored
```
