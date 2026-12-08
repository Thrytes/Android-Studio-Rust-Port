//! Launcher for the IntelliJ-based Kotlin language server (`Kotlin/kotlin-lsp`).
//!
//! The server is the IntelliJ Kotlin engine packaged as a headless LSP process:
//! real language intelligence without the Android Studio IDE shell. It is
//! opt-in through `RUSTUDIO_KOTLIN_LSP` so tests and CLI runs never spawn a JVM.

use std::path::{Path, PathBuf};
use std::process::Command;

pub const ENV_VAR: &str = "RUSTUDIO_KOTLIN_LSP";

/// Whether the integration was requested. Without the environment variable the
/// editor behaves exactly as before: local highlighting and local navigation.
pub fn enabled() -> bool {
    std::env::var_os(ENV_VAR).is_some()
}

/// Find the server: an explicit path, the environment variable (binary or
/// install directory), then `kotlin-lsp` on `PATH`.
pub fn locate(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Some(path.to_path_buf());
        }
    }
    if let Some(value) = std::env::var_os(ENV_VAR) {
        let configured = PathBuf::from(value);
        if configured.is_file() {
            return Some(configured);
        }
        let binary = if cfg!(windows) {
            "intellij-server.exe"
        } else {
            "intellij-server"
        };
        let candidate = configured.join("bin").join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    which("kotlin-lsp")
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let extensions: &[&str] = if cfg!(windows) {
        &["exe", "cmd", "bat", ""]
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

/// Start the Kotlin server for `project`, or explain why it could not start.
pub fn start(project: &Path) -> Result<crate::lsp::LspClient, String> {
    let binary = locate(None).ok_or_else(|| {
        format!("kotlin-lsp not found; set {ENV_VAR} to the server binary or install directory")
    })?;
    let command = Command::new(&binary);
    crate::lsp::LspClient::start(command, project)
        .map_err(|e| format!("kotlin-lsp ({}) failed: {e}", binary.display()))
}
