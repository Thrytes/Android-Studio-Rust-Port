//! Launcher and plugin descriptor for the native Rust Dart language server
//! (`dart-rust-lsp`), with optional fallback to the official Dart SDK server.
//!
//! Keeps the official Dart SDK (`dart language-server --protocol=lsp`)
//! selectable without modifying existing project configurations.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Environment override for the native Dart LSP binary (or `"0"` / `"off"` to disable).
pub const ENV_VAR: &str = "RUSTUDIO_DART_LSP";

/// Backend selection for Dart language intelligence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DartLspBackend {
    /// Original Rust-native `dart-rust-lsp` binary (default when available).
    NativeRust,
    /// Official Dart SDK (`dart language-server`), kept selectable when installed.
    OfficialSdk,
    /// Disabled.
    Disabled,
}

/// Plugin metadata exposed to Rust Studio's status bar / plugin inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeDartPluginMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub language_id: &'static str,
    pub extensions: &'static [&'static str],
    pub command: &'static str,
    pub support_level: &'static str,
}

pub const PLUGIN_META: NativeDartPluginMeta = NativeDartPluginMeta {
    id: "com.ruststudio.dart.native",
    name: "Native Dart (Rust)",
    version: crate::dart::lsp_server::SERVER_VERSION,
    language_id: "dart",
    extensions: &[".dart"],
    command: crate::dart::lsp_server::SERVER_NAME,
    support_level: "Syntax + Analysis + LSP + VM prototype + DAP + Flutter preview prototype",
};

/// Whether the native Dart LSP integration is enabled.
pub fn enabled() -> bool {
    if let Some(value) = std::env::var_os(ENV_VAR) {
        let s = value.to_string_lossy();
        let trimmed = s.trim();
        if trimmed.is_empty()
            || matches!(
                trimmed.to_ascii_lowercase().as_str(),
                "0" | "off" | "false" | "none"
            )
        {
            return false;
        }
        return locate(None).is_some();
    }
    locate(None).is_some()
}

/// Locate the `dart-rust-lsp` executable:
/// 1. Explicit path argument
/// 2. `RUSTUDIO_DART_LSP` environment variable (file or directory containing the binary)
/// 3. Managed tools folder (`%APPDATA%\RustStudio\tools\bin\dart-rust-lsp.exe`)
/// 4. Sibling binary beside the currently running executable
/// 5. `dart-rust-lsp` on `PATH`
pub fn locate(explicit: Option<&Path>) -> Option<PathBuf> {
    let binary_name = if cfg!(windows) {
        "dart-rust-lsp.exe"
    } else {
        "dart-rust-lsp"
    };

    if let Some(path) = explicit {
        if path.is_file() {
            return Some(path.to_path_buf());
        }
    }
    if let Some(value) = std::env::var_os(ENV_VAR) {
        let configured = PathBuf::from(&value);
        if configured.is_file() {
            return Some(configured);
        }
        let candidate = configured.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
        let bin_candidate = configured.join("bin").join(binary_name);
        if bin_candidate.is_file() {
            return Some(bin_candidate);
        }
    }
    if let Some(tools) = crate::plugincatalog::managed_tools_root() {
        let managed = tools.join("bin").join(binary_name);
        if managed.is_file() {
            return Some(managed);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(binary_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    which("dart-rust-lsp")
}

/// Locate the official Dart SDK binary (`dart` / `dart.exe` / `dart.bat`) on `PATH`, if installed.
pub fn locate_official_dart_sdk() -> Option<PathBuf> {
    which("dart")
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let extensions: &[&str] = if cfg!(windows) {
        &["exe", "cmd", "bat"]
    } else {
        &[""]
    };
    for directory in std::env::split_paths(&path) {
        for extension in extensions {
            let candidate = if extension.is_empty() {
                directory.join(name)
            } else {
                directory.join(format!("{name}.{extension}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Start the selected Dart LSP backend for `project`.
pub fn start(
    project: &Path,
    backend: DartLspBackend,
    explicit: Option<&Path>,
) -> Result<crate::lsp::LspClient, String> {
    match backend {
        DartLspBackend::NativeRust => {
            let binary = locate(explicit).ok_or_else(|| {
                format!(
                    "dart-rust-lsp not found; build it with `cargo build -p dart-rust-lsp` or set {ENV_VAR}"
                )
            })?;
            let mut command = Command::new(&binary);
            crate::processext::hide_window(&mut command);
            crate::lsp::LspClient::start(command, project)
                .map_err(|e| format!("dart-rust-lsp ({}) failed: {e}", binary.display()))
        }
        DartLspBackend::OfficialSdk => {
            let dart = locate_official_dart_sdk().ok_or_else(|| {
                "Official Dart SDK (`dart`) not found on PATH".to_string()
            })?;
            let mut command = crate::pluginlsp::command_for(
                &dart.to_string_lossy(),
                &["language-server".to_string(), "--protocol=lsp".to_string()],
            );
            crate::processext::hide_window(&mut command);
            crate::lsp::LspClient::start(command, project)
                .map_err(|e| format!("dart language-server ({}) failed: {e}", dart.display()))
        }
        DartLspBackend::Disabled => Err("Dart LSP is disabled.".to_string()),
    }
}
