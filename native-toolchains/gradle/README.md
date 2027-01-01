# Gradle integration

Rust-native Gradle integration plugin for Rust Studio. A pure library
crate — no binary is spawned and no server is started. The host wires these
modules to its own panels (toolbar run buttons, structure view, DSL
completion).

## What it does

| Module | Purpose |
|---|---|
| `gradleparser` | `build.gradle` / `build.gradle.kts` assignment parser — Groovy + Kotlin DSL
| `gradlestructure` | Android variant matrix from build scripts: flavors × build types
| `gradledsl` | Build-script DSL completion (`complete`, `context`, `word_prefix`, `is_build_script`)
| `gradletasks` | Module/task discovery from `gradlew tasks --all` output
| `gradlejdk` | JDK resolution: `org.gradle.java.home` → `JAVA_HOME` → wrapper → `PATH`
| `toolchain` | `toolchain` declarations: language, version, vendor, `chosen`, `differs`, `describe`
| `gradleflags` | Offline invocation args (`--offline` first), offline-failure detection, missing-artifact list
| `gradlehome` | Effective Gradle user home (CLI > env > property > default), wrapper dirs
| `buildoutput` | Gradle build-output diagnostics parsing (file/line/message)

## Layout

| Path | Role |
|---|---|
| `src/lib.rs` | Facade — wires canonical `src/` files via `#[path]` |
| `fixtures/` | Realistic Gradle sources used by tests |
| `tests/` | Integration tests over the fixtures |
| `plugin.toml` | Host plugin manifest (API 305, capabilities: spawn + project-read) |

## Build and test

```powershell
cd native-toolchains/gradle
cargo build --offline
cargo test --offline
```

## Production builds

The production build path is the **Gradle wrapper**. The studio invokes
`gradlew <task>` with `--offline` when offline mode is selected, using
`gradlehome::command` to pin the home and `gradleflags::invocation_args`
for the flag order (`--offline` first, then extra flags, then tasks).
The plugin reads build output to surface diagnostics and failures; it never
runs Gradle itself — that stays the host's job.
