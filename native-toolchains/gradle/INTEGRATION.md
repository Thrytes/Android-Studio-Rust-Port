# Gradle integration — host integration

## How the host consumes this plugin

The plugin is a **library** — it has no binary and no LSP server. The host
imports the crate and wires the modules to its own panels:

| Integration point | Module |
|---|---|
| Gradle structure view / variant dropdown | `gradlestructure` |
| Module & task runner | `gradletasks`, `gradlehome`, `gradleflags` |
| DSL completion in build scripts | `gradledsl` |
| JDK / toolchain selection UI | `gradlejdk`, `toolchain` |
| Build output / errors | `buildoutput` |

The host runs Gradle itself (never this crate). The production path is the
**Gradle wrapper**: `gradlehome::command` pins `--gradle-user-home` and
`gradleflags::invocation_args` builds the argument vector (`--offline` first,
then extra flags, then tasks).

## Sync semantics

N/A — this plugin serves no document requests. It is stateless and has no
protocol.

## Manifest

`plugin.toml` declares `capabilities = ["spawn", "project-read"]` and
`[contributes.filetypes]` for the `gradle`/`kts` suffixes. It intentionally
declares no `[contributes.lsp.*]` sections — there is no server.

## Notes

- The host currently does not have a Gradle plugin registered in
  `src/studio.rs` — this is wiring for the host, not a behavior of the host.
  Do not modify `src/studio.rs`/`src/lib.rs`/`src/gui.rs` to force a launch.
- Diagnostics parsing covers the `e:`/`warning:` line forms; unknown reporter
  output is skipped, never guessed.
