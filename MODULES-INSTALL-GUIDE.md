# Rust Studio — Modules & Installation Guide

This guide explains how Rust Studio is organized, how to install and run it from source or via the Windows installer, how each native module and plugin bundle is built, and how to connect external SDKs, MCP clients, and the REMU emulator.

---

## 1. Prerequisites

| Tool | Version / Notes | Required for |
|---|---|---|
| Windows 10 / 11 (x64) | PowerShell 5.1+ | Primary target platform |
| Rust toolchain (`rustup`, `rustc`, `cargo`) | `1.99.1` (edition 2021) | Building `rust-studio.exe`, `rstudio.exe`, and native crates |
| Visual Studio Build Tools (C++ MSVC) | Windows SDK + MSVC linker | Linking native Windows binaries |
| Git | 2.x | Cloning and updating the repository |
| Inno Setup 6 (`ISCC.exe`) | Optional | Building `RustStudio-Setup-0.1.0.exe` |
| Android SDK + JDK 17/21 | Optional | Real Gradle builds, APK deploys, `adb`, and `logcat` |
| Official Dart / Flutter SDK | Optional | Production Flutter builds and differential VM tests |

Verify your Rust environment:

```powershell
rustc --version
cargo --version
git --version
```

---

## 2. Repository & Module Map

```text
Android-Studio-Rust-Port/
├── src/                        # Main `rstudio` crate (headless core + egui GUI + CLI/MCP)
│   ├── lib.rs                  # Headless library entry point
│   ├── main.rs                 # `rstudio` CLI & MCP stdio server (`rstudio mcp`)
│   ├── bin/rust_studio.rs      # Native GUI window (`rust-studio.exe`)
│   ├── bin/fake_*.rs           # Test stand-ins (fake_adb, fake_remu, etc.)
│   ├── studio.rs               # Application state & workflows (no egui types)
│   ├── gui.rs                  # egui UI tree, dialogs, editor, tool windows
│   ├── ui/                     # Modular New UI kit (theme, icons, rail, modal helpers)
│   ├── mcp/                    # MCP server (98 tools incl. Android, plugins, devices, debug)
│   ├── toolchain/              # Native Kotlin, Java, C++ language server
│   ├── resources.rs            # 9-kind Android resource lookup/usages/rename/diagnostics
│   ├── dart_lsp.rs             # Dart LSP bridge
│   ├── dart_dap_client.rs      # Dart DAP client bridge
│   ├── dart_preview.rs         # Dart widget source -> Flutter preview bridge
│   ├── plugincatalog*.rs       # 500-entry Marketplace catalog & native binary pinning
│   ├── plugin*.rs              # Plugin registry, discovery, installer, SDK, repos, packages
│   └── remu.rs                 # Managed REMU virtual-device subprocess integration
├── crates/                     # 7 native Rust Dart & Flutter crates
│   ├── dart-syntax/            # Dart lexer/parser/AST
│   ├── dart-analysis/          # Static analysis, symbols, diagnostics
│   ├── dart-rust-lsp/          # Native Dart Language Server binary
│   ├── dart-vm/                # Native Dart VM prototype
│   ├── dart-dap/               # Native Dart Debug Adapter binary
│   ├── flutter-render/         # Native Flutter widget renderer
│   └── flutter-tools/          # Native pubspec/lockfile/build-plan/scaffolding tools
├── native-toolchains/          # Shared native plugin toolchain bundles & manifests
│   ├── additional-languages/   # `rstudio-lang-lsp.exe` (100 language profiles)
│   ├── dev-tools/              # `rstudio-devtools.exe` (308 developer tools)
│   ├── file-plugins/           # `rstudio-files.exe` (structured file LSP + formatters)
│   └── dart-flutter/           # `dart-rust-lsp.exe`, `dart-rust-dap.exe`, `dart-rust.exe`
├── remu/                       # REMU standalone Android emulator workspace
├── packaging/                  # Inno Setup script (`rust-studio.iss`) & `installer.ps1`
├── assets/                     # Bundled fonts (Inter), branding logo, language icons
├── examples/                   # Example custom plugins for the Plugin SDK
├── fixtures/                   # Sample Android & Flutter test projects
├── conformance/                # Differential conformance test suites
├── tests/                      # Host integration tests (gui, mcp, plugins, remu, etc.)
├── docs/                       # Architecture, MCP, Plugin SDK, and RE notes
└── scripts/                    # Verification (`verify.ps1`) and helper scripts
```

---

## 3. Native Toolchain Binaries (Pinned SHA-256)

`src/plugincatalog_data.rs` embeds the 6 prebuilt native toolchain executables from `native-toolchains/*/dist/` using `include_bytes!`. All 6 binaries **must be present** at their `dist/` paths when compiling `rstudio`.

| Binary | Relative Path |
|---|---|
| `rstudio-lang-lsp.exe` | `native-toolchains\additional-languages\dist\rstudio-lang-lsp.exe` |
| `rstudio-devtools.exe` | `native-toolchains\dev-tools\dist\rstudio-devtools.exe` |
| `rstudio-files.exe` | `native-toolchains\file-plugins\dist\rstudio-files.exe` |
| `dart-rust-lsp.exe` | `native-toolchains\dart-flutter\dist\dart-rust-lsp.exe` |
| `dart-rust-dap.exe` | `native-toolchains\dart-flutter\dist\dart-rust-dap.exe` |
| `dart-rust.exe` | `native-toolchains\dart-flutter\dist\dart-rust.exe` |

If you modify and rebuild any native toolchain crate, copy the rebuilt release `.exe` into its `dist/` directory and update the matching SHA-256 constant in `src/plugincatalog_data.rs`:

```powershell
# Example: rebuild the shared developer tools binary
cargo build --manifest-path native-toolchains\dev-tools\Cargo.toml --release
Copy-Item native-toolchains\dev-tools\target\release\rstudio-devtools.exe native-toolchains\dev-tools\dist\rstudio-devtools.exe -Force
(Get-FileHash -Algorithm SHA256 native-toolchains\dev-tools\dist\rstudio-devtools.exe).Hash.ToLower()

# Example: rebuild the shared 100-language LSP binary
cargo build --manifest-path native-toolchains\additional-languages\Cargo.toml --release
Copy-Item native-toolchains\additional-languages\target\release\rstudio-lang-lsp.exe native-toolchains\additional-languages\dist\rstudio-lang-lsp.exe -Force
(Get-FileHash -Algorithm SHA256 native-toolchains\additional-languages\dist\rstudio-lang-lsp.exe).Hash.ToLower()

# Example: rebuild the structured file-plugins binary
cargo build --manifest-path native-toolchains\file-plugins\Cargo.toml --release
Copy-Item native-toolchains\file-plugins\target\release\rstudio-files.exe native-toolchains\file-plugins\dist\rstudio-files.exe -Force
(Get-FileHash -Algorithm SHA256 native-toolchains\file-plugins\dist\rstudio-files.exe).Hash.ToLower()
```

### Rebuilding the 7 Dart & Flutter workspace crates

```powershell
cargo build --locked --release -p dart-rust-lsp -p dart-rust-dap -p dart-vm
```

Copy the resulting binaries into `native-toolchains\dart-flutter\dist\` and update `NATIVE_DART_LSP_SHA256`, `NATIVE_DART_DAP_SHA256`, and `NATIVE_DART_VM_SHA256` in `src/plugincatalog_data.rs`.

---

## 4. Building Rust Studio from Source

### Release build (recommended)

```powershell
cargo build --locked --release --bin rust-studio --bin rstudio
```

Outputs:
- GUI IDE: `target\release\rust-studio.exe`
- Headless CLI & MCP server: `target\release\rstudio.exe`

> Tip: Stay on `--release` to avoid creating multi-GB duplicate `target\debug` artifacts.

### Launching

```powershell
.\target\release\rust-studio.exe
```

Or use `.\RustStudio.bat` (builds release and launches; refuses to start if `rust-studio.exe` is already running).

---

## 5. Building & Installing the Windows Installer

The installer bundles `rust-studio.exe`, `rstudio.exe`, all 6 native toolchain executables, and all 410 native plugin manifests into a single per-user `.exe` (no Administrator privileges required).

```powershell
# Full build + package installer
powershell -NoProfile -ExecutionPolicy Bypass -File .\packaging\installer.ps1

# Reuse existing target\release binaries
powershell -NoProfile -ExecutionPolicy Bypass -File .\packaging\installer.ps1 -SkipBuild

# Custom output folder
powershell -NoProfile -ExecutionPolicy Bypass -File .\packaging\installer.ps1 -SkipBuild -OutputDir .\dist-installer
```

When run, the installer places files at:
- Application binaries: `%LOCALAPPDATA%\Programs\Rust Studio\` (`rust-studio.exe`, `rstudio.exe`)
- Native toolchain executables: `%APPDATA%\RustStudio\tools\bin\`
- Native plugin manifests: `%APPDATA%\RustStudio\plugins\<id>\plugin.toml`
- Optional Desktop shortcut and user `PATH` entry for `rstudio.exe`

Note: The installer is currently unsigned, so Windows SmartScreen may prompt before first launch.

---

## 6. Plugin & Custom Plugin SDK Setup

- Open **Plugins** (left rail puzzle icon) or **Marketplace** inside Rust Studio.
- Click **Set up** / **Retry** on any bundled native plugin: Rust Studio verifies its SHA-256, extracts shared executables into `%APPDATA%\RustStudio\tools\bin\`, writes `plugin.toml`, and preserves any original external manifest as `plugin.external.toml` so uninstall restores it cleanly.
- Click **Verify all** to probe all installed plugins on a background worker thread without blocking the UI.
- For custom plugin development, see `docs/plugin-sdk.md` and the 4 sample plugins under `examples/`.
- Install/test custom plugins via the CLI:

```powershell
.\target\release\rstudio.exe plugin validate .\examples\<plugin-folder>
.\target\release\rstudio.exe plugin install .\examples\<plugin-folder>
```

---

## 7. Running Tests & Verification

### Fast repository gate

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify.ps1
```

### Release integration suites

```powershell
cargo test --locked --offline --release --test plugins
cargo test --locked --offline --release --test custom_plugins
cargo test --locked --offline --release --test remu
cargo test --locked --offline --release --test mcp -- --test-threads=2
cargo test --locked --offline --release --test native_languages -- --test-threads=1
cargo test --locked --offline --release --test native_devtools -- --test-threads=1
cargo test --locked --offline --release --test gui
```

### Dart & Flutter crate tests

```powershell
cargo test --locked --offline -p dart-syntax -p dart-analysis -p dart-rust-lsp -p dart-vm -p dart-dap -p flutter-render -p flutter-tools
cargo test --locked --offline --test dart_flutter_native
```

Real-Gradle tests remain `#[ignore]`d because they require a local Android SDK, JDK, and warm Gradle cache.

---

## 8. Connecting MCP Clients

Add `rstudio.exe mcp` to your MCP client configuration (stdio transport):

```json
{
  "mcpServers": {
    "rust-studio": {
      "command": "D:\\PROJECTS\\ANDROID STUDIO RUST PORT\\target\\release\\rstudio.exe",
      "args": ["mcp"]
    }
  }
}
```

(Or point `command` to `%LOCALAPPDATA%\Programs\Rust Studio\rstudio.exe` if installed via the Windows installer.)

`rstudio.exe mcp` exposes **98 tools** covering workspace/editor management, LSP navigation/diagnostics/formatting, Gradle jobs/cancellation, plugin catalog/status/reload/verify, device discovery/classification/logcat, JDWP debugging, and Android intelligence (`android_resource_lookup`, `android_resource_usages`, `android_resource_missing`, `android_compose_previews`, `android_project_modules`).

---

## 9. Connecting the REMU Emulator

1. Start REMU with its loopback ADB bridge (`127.0.0.1:15555`):
   - Managed from Rust Studio (`remu start --control-stdin --adb-port 15555`), or
   - Manually, then run `adb connect 127.0.0.1:15555`.
2. In Rust Studio's top toolbar, click the device selector (`No devices v` -> `Refresh devices`) or open **Device Manager**.
3. Rust Studio classifies REMU devices, official emulators, physical phones, and unknown TCP targets separately and persists your selected deployment target.

---

## 10. Troubleshooting

- **`rust-studio.exe` cannot be overwritten during build:** Close any running `rust-studio.exe` instance first (`Get-Process rust-studio`), then re-run `cargo build`.
- **Missing `dist/*.exe` errors during `cargo build`:** Ensure the 6 prebuilt executables exist under `native-toolchains/*/dist/` (included in this source archive) or rebuild them as shown in Section 3.
- **No devices listed:** Ensure Android platform-tools (`adb.exe`) is installed and on `PATH` (or configured via `ANDROID_HOME` / `ANDROID_SDK_ROOT`).
- **SmartScreen warning on installer:** Expected until the installer is code-signed.
- **Git `NativeCommandError` in PowerShell:** PowerShell prints normal `git` stderr output in red; check `$LASTEXITCODE` to confirm success or failure.
- **Compose preview shows source analysis only:** Live compiled Jetpack Compose rendering requires an external Kotlin/Compose host runtime.
