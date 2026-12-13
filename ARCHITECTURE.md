# Architecture

Rust Studio is one Rust crate (`rstudio`) with a headless core, an egui GUI and a
CLI that share the same services. The crate is intentionally still a single
package: splitting it into a Cargo workspace is an incremental migration, and a
module only moves when its boundary is exercised by a production caller.

```
src/
  lib.rs          module registry; every module is declared here
  studio.rs       application state and behaviour (no egui types)
  gui.rs          the egui window and widget tree
  main.rs         the `rstudio` CLI (open/sync/build/test/run/inspect/...)
  bin/
    rust_studio.rs  the `rust-studio` GUI binary
    fake_*.rs       test stand-ins for adb, gradle, lsp and a terminal
tests/
  cli.rs, gui.rs, workflow_e2e.rs, terminal.rs, lsp.rs, ...  fast suites
  real_*.rs       ignored tests that need the Android SDK, JDK and Gradle
fixtures/         small Android projects for flavour, module and variant cases
```

## Layers

| Layer | Where | Rule |
|---|---|---|
| Core state | `src/studio.rs` | Headless: no egui types, tested by the lib suite. |
| Feature services | `src/<feature>.rs` | Pure functions over text, paths or parsed data; std-only tests. |
| GUI | `src/gui.rs` | Draws state and sends user intent to core methods. |
| Process bridges | `src/sync.rs`, `build.rs`, `adb.rs`, `lsp.rs`, `processext.rs` | Spawn external tools hidden on Windows; all child processes are owned. |
| CLI / automation | `src/main.rs` | Same library services as the GUI, machine-readable output. |

## Shared services

- **Action registry** (`actionregistry`) - one typed registry for commands,
  shortcuts and capability checks.
- **Edit transactions** (`editransaction`) - grouped multi-file edits with
  rollback.
- **Debug session** (`debugsession`, `debugger_client`, `jdwp*`) - JDWP
  lifecycle and forwarding cleanup.
- **Task runner** (`generictasks`, `build`) - one Gradle child at a time, output
  streamed line by line.
- **Device operations** (`deviceops`, `adb`) - every command targets an explicit
  serial.
- **Repository audit** (`repoaudit`) - static signals for disconnected modules
  and catalog rows without evidence.

## Process rules

- Native children are spawned with `processext::hide_window` so no console
  window flashes on Windows.
- Blocking reads run on reader threads; the UI thread only drains channels.
- A failed build never reaches deployment: build -> resolve artifact -> install
  -> launch.
- Tests use the stub binaries in `src/bin/` and never need a device; tests that
  do need one are `#[ignore]`d and say so.

## What is intentionally not here

- A multi-crate workspace: the documented boundary is the module layer above;
  crates get extracted only when migration tests prove compatibility.
- A bundled Kotlin/Compose compiler host: Compose preview rendering needs an
  external host and is reported as blocked, not simulated.
- Embedded SDK/JDK/Gradle: Rust Studio drives the developer's existing
  toolchain.
