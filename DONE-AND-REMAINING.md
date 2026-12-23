# Rust Studio - Done and Remaining

Snapshot: 2026-12-23, HEAD `c64692d`, branch `main` (14 commits ahead of `origin/main` at `447440d`, not pushed).
Only verified facts are listed; anything uncertain is marked.
Working tree at snapshot time: `M fixtures/variants-app/products/client/src/main/res/values/strings.xml` (pre-existing user change), plus in-flight, uncommitted worker edits (`Cargo.toml`, `Cargo.lock`, `src/dapclient.rs`, `src/studio.rs`, `src/studio_debug.rs`, untracked `build.rs`, untracked `assets/branding/rust-studio.ico`) - not reviewed, not verified, not committed.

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
| `544bc8d` | Src batch (`src/dapclient.rs`, `src/studio_debug.rs`, `src/studio.rs`, `src/lib.rs`, `src/dartdebug.rs`, `src/gui.rs`): framed DAP client (64 MiB message cap, background event reader, bounded 250 ms event pump, kill joins once) wired into `Studio` teardown; run stdin piped + `Studio::send_run_input`; Build panel Hot Reload (`r`) / Hot Restart (`R`) for running plugin configs; Plugins dialog reloads registry in place; GUI glyph, shortcut-order and Rename Symbol a11y fixes |
| `2904cf4` | Tests: GUI dialog batches 27-28, rename and hot reload tests (GUI suite now 196 tests, verified by count in `tests/gui.rs`) plus opt-in `#[ignore]` real-server acceptance tests for Dart/Flutter, TypeScript, Python and YAML, each gated by its own env var |
| `92aa871` | Benchmarks: plugin parse/load/expand/route in `benchmarks/ide.rs` (route x1000 = 0.202 ms median on a shared machine) |
| `24dc9b6` | Plugin `contributes.commands` parsing: `CommandContribution { key, label, command }` with round-trip, repeated table merge and missing-command tests; host API stays 305 |
| `f70b8ac` | Style: rustfmt `src/lsp.rs` and `src/vscodeimport.rs` |
| `c64692d` | Docs: initial done-and-remaining snapshot |

### Real-server acceptance (actually run on this machine, verified in the shell)

| Language | Server | Result |
|---|---|---|
| Dart | Dart Analysis Server (SDK at `D:\src\flutter\bin`) | `1 passed`, 4.39s - diagnostics, completion, hover, symbols |
| TypeScript | typescript-language-server 6.1.0 + typescript 5.9.3 (scratch prefix) | `1 passed`, 5.05s - diagnostics reported and cleared, no leftover process |
| Python | pyright 1.1.414 (scratch prefix) | `1 passed`, 3.73s - diagnostics, definition, 209 completions, hover, symbols, didChange clear |
| YAML | yaml-language-server 1.22.0 (scratch prefix) | `1 passed`, 3.65s - syntax-error diagnostic, hover/completion |

Scratch prefixes live under `C:\Users\ADMIN\AppData\Local\Temp\opencode\` (not on `PATH`, global npm untouched).
These runs predate `544bc8d`; the acceptance harness itself was committed in `2904cf4`.

### Also implemented (uncommitted at this snapshot)

None at `c64692d`. The work previously listed here landed in `544bc8d` (DAP client, event channel, run stdin, GUI actions and fixes), `2904cf4` (GUI and acceptance tests) and `92aa871` (benchmarks). Source edits visible in `git status` after rewrite were uncommitted worker changes, not part of this snapshot.

## Remaining

### Must do to finish the current batch

1. Re-run the full gates on the committed tree (`c64692d`): lib suite, GUI suite, integration targets, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`. Not yet verified on this HEAD.
2. Verify the dispatched risk fixes once they land (HIGH kill-tree, MEDIUM stdin scope, LOW initialize check) - none verified yet.
3. Push `main` to `origin/main` (14 commits ahead at snapshot).
4. Preserve forever: `fixtures/variants-app/products/client/src/main/res/values/strings.xml` is a pre-existing user change - never commit it.

### Known risks / open fixes (from the diff review)

- HIGH (unproven): `DapClient::kill()` kills only the direct child, then joins the event reader without a timeout. A grandchild (e.g. `dart.exe` under `cmd.exe /c flutter.bat`) can hold stdout and hang stop/close/exit. Needs tree-kill + bounded join. Status: fix dispatched to workers - not verified yet.
- MEDIUM: `Run::spawn` now pipes stdin for every run, not just plugin runs - a child that reads stdin can block where it used to get EOF. Status: fix dispatched to workers - not verified yet.
- LOW: first DAP channel message is assumed to be the `initialize` response (no type/command/success check). Status: fix dispatched to workers - not verified yet.
- LOW: acceptance tests use hardcoded scratch-prefix paths and pass trivially when their env var is absent.

### Not done (bigger gaps)

- Widget Inspector / DevTools tool windows (M3, not started).
- Device run: no device attached (`adb devices` empty), so hot reload/restart is unproven end to end on a real Flutter app.
- Real-server acceptance for Go, Rust, C/C++, Java, Kotlin, Ruby, PHP, Swift, C#, Lua, JSON, HTML, CSS, shell: those servers are not installed here - manifest/registry/routing level only.
- Binary IntelliJ/JetBrains plugin support: out of scope by design (no JVM IntelliJ Platform API).
- Executable icon (`.ico` + build script) still missing from the committed tree; window icon exists. (Untracked `assets/branding/rust-studio.ico` and `build.rs` appeared in the working tree while this snapshot was rewritten - not committed, not verified.)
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
