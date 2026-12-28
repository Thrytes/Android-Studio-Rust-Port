//! Current-machine verification for catalog plugins.
//!
//! A manifest on disk and an executable on PATH are not proof that a plugin
//! works. The functions here run a real check and return a short evidence
//! string, or a clear error. They run on a worker thread started by the
//! studio setup job, so the GUI never blocks.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::plugincatalog::CatalogEntry;

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Result of verifying one catalog entry on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verification {
    /// Short proof shown in the UI, e.g. the server version or capabilities.
    pub evidence: String,
    /// Fingerprint of the executable and catalog manifest that were verified.
    /// A later change to either invalidates this result.
    pub fingerprint: String,
}

/// Stable fingerprint of the server currently reachable for `entry`.
///
/// Includes the resolved path, size, modification time and catalog manifest
/// text. Returns `None` when the server no longer resolves or cannot be read.
pub fn server_fingerprint(entry: &CatalogEntry) -> Option<String> {
    let path = crate::pluginlsp::resolve(entry.server)?;
    server_fingerprint_at(entry, &path)
}

/// Fingerprint using an executable path that has already been resolved, so a
/// discovery pass with its own cached resolver never probes PATH a second
/// time just to check persisted verification.
pub fn server_fingerprint_at(entry: &CatalogEntry, path: &std::path::Path) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mut hash = 2_166_136_261u64;
    for byte in entry.manifest.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    Some(format!(
        "{}|{}|{}|{:016x}",
        path.display(),
        metadata.len(),
        modified,
        hash
    ))
}

/// Verify `entry` with the executable that is currently reachable.
///
/// Language servers must complete an LSP `initialize` handshake in a
/// temporary workspace and answer `shutdown`/`exit`. CLI tool-window tools
/// must answer `--version` with exit code 0. The temporary folder is always
/// removed.
pub fn verify_entry(entry: &CatalogEntry) -> Result<Verification, String> {
    verify_entry_cancellable(entry, None)
}

/// Cancellable form of [`verify_entry`]. When `cancel` becomes true, a hung
/// initialize handshake or version probe is stopped and `Err("cancelled")` is
/// returned so the caller can keep the Cancelled job state.
pub fn verify_entry_cancellable(
    entry: &CatalogEntry,
    cancel: Option<&AtomicBool>,
) -> Result<Verification, String> {
    if cancelled(cancel) {
        return Err("cancelled".to_string());
    }
    let manifest = crate::plugincatalog::manifest(entry);
    let evidence = if let Some(spec) = manifest.lsp.first() {
        let root = temp_workspace(entry.id);
        let result = verify_lsp(entry, spec, &root, cancel);
        let _ = std::fs::remove_dir_all(&root);
        result?
    } else {
        verify_tool(entry, cancel)?
    };
    let fingerprint = server_fingerprint(entry)
        .ok_or_else(|| format!("{} is no longer available after verification", entry.server))?;
    Ok(Verification {
        evidence,
        fingerprint,
    })
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn temp_workspace(id: &str) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("rstudio-verify-{}-{}-{id}", std::process::id(), n));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn verify_lsp(
    entry: &CatalogEntry,
    spec: &crate::pluginmanifest::LspContribution,
    root: &std::path::Path,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    let command = crate::pluginlsp::command_for(&spec.command, &spec.args);
    let client = crate::lsp::LspClient::start_with_options_cancellable(
        command,
        root,
        serde_json::Value::Null,
        cancel,
    )
    .map_err(|error| format!("{} did not initialize: {error}", entry.server))?;
    if cancelled(cancel) {
        drop(client);
        return Err("cancelled".to_string());
    }
    let capabilities = client.capability_summary();
    client
        .shutdown()
        .map_err(|error| format!("{} did not shut down cleanly: {error}", entry.server))?;
    drop(client);
    Ok(if capabilities.is_empty() {
        format!("{} initialized and shut down", entry.server)
    } else {
        format!(
            "{} initialized and shut down ({capabilities})",
            entry.server
        )
    })
}

fn verify_tool(entry: &CatalogEntry, cancel: Option<&AtomicBool>) -> Result<String, String> {
    // CLI tools do not all agree on a version flag: PlantUML uses `-version`,
    // some tools answer `version`, and a few only exit zero for `--help`.
    // Try the common invocations in order and accept the first clean answer.
    let probes: [&[&str]; 5] = [
        &["--version"],
        &["-version"],
        &["version"],
        &["--help"],
        &["-h"],
    ];
    let mut failures = Vec::new();
    for probe in probes {
        match run_tool_probe(entry, probe, cancel) {
            Ok(answer) => return Ok(answer),
            Err(ToolProbeError::Cancelled) => return Err("cancelled".to_string()),
            Err(ToolProbeError::CannotStart(message)) => return Err(message),
            Err(ToolProbeError::Failed(message)) => failures.push(message),
        }
    }
    Err(format!(
        "{} could not be verified: {}",
        entry.server,
        failures.join("; ")
    ))
}

enum ToolProbeError {
    Cancelled,
    CannotStart(String),
    Failed(String),
}

fn run_tool_probe(
    entry: &CatalogEntry,
    probe: &[&str],
    cancel: Option<&AtomicBool>,
) -> Result<String, ToolProbeError> {
    let flag = probe.join(" ");
    let args = probe.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    let mut command = crate::pluginlsp::command_for(entry.server, &args);
    crate::processext::hide_window(&mut command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| {
        ToolProbeError::CannotStart(format!("could not start {}: {error}", entry.server))
    })?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let status = loop {
        if cancelled(cancel) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ToolProbeError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ToolProbeError::Failed(format!(
                        "{} {flag} did not answer within 8 seconds",
                        entry.server
                    )));
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(error) => {
                return Err(ToolProbeError::Failed(format!(
                    "{} {flag} failed: {error}",
                    entry.server
                )));
            }
        }
    };
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        use std::io::Read;
        let _ = pipe.read_to_string(&mut stdout);
    }
    if let Some(mut pipe) = child.stderr.take() {
        use std::io::Read;
        let _ = pipe.read_to_string(&mut stderr);
    }
    let text = if stdout.trim().is_empty() {
        stderr.trim().to_string()
    } else {
        stdout.trim().to_string()
    };
    if !status.success() {
        let tail = text
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(ToolProbeError::Failed(if tail.is_empty() {
            format!("{} {flag} exited with {:?}", entry.server, status.code())
        } else {
            format!(
                "{} {flag} exited with {:?}: {tail}",
                entry.server,
                status.code()
            )
        }));
    }
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("version probe passed");
    Ok(format!("{}: {first}", entry.server))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_tool_reports_a_clear_error_without_panicking() {
        let entry = CatalogEntry {
            id: "verify-missing-test",
            name: "Verify Missing Test",
            language: "na",
            server: "rstudio-definitely-missing-verify-tool",
            hint: "install it",
            manifest: "id = \"verify-missing-test\"\napi = 305\n[contributes.toolwindows.run]\nlabel = \"Run\"\ncommand = \"rstudio-definitely-missing-verify-tool {project}\"\nrequires = [\"project\"]\n",
        };
        let error = verify_entry(&entry).unwrap_err();
        assert!(error.contains("could not start"), "{error}");
    }
}
