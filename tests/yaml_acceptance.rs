//! Real YAML plugin acceptance: drives the installed YAML Language Server
//! through our own plugin LSP path (plugin manifest -> registry -> `LspClient`)
//! on a scratch YAML project.
//!
//! Ignored by default: it needs `yaml-language-server` on PATH. Opt in through
//! `RUSTUDIO_YAML_LSP`, the YAML counterpart of `RUSTUDIO_TS_LSP`:
//!
//! ```powershell
//! $env:RUSTUDIO_YAML_LSP = '1'
//! $env:PATH = "C:\Users\ADMIN\AppData\Local\Temp\opencode\yaml-lsp\node_modules\.bin;$env:PATH"
//! cargo test --locked --test yaml_acceptance -- --ignored --nocapture
//! ```
//!
//! The server is installed into a scratch prefix, never globally:
//!
//! ```powershell
//! npm install --prefix C:\Users\ADMIN\AppData\Local\Temp\opencode\yaml-lsp yaml-language-server
//! ```

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rstudio::lsp::{Diagnostic, Severity};
use rstudio::studio::Studio;

/// Scratch prefix the acceptance run installs the server into (npm
/// `--prefix`). It is only put on PATH for this test process, so nothing
/// outside the test depends on it.
const YAML_LSP_BIN: &str = r"C:\Users\ADMIN\AppData\Local\Temp\opencode\yaml-lsp\node_modules\.bin";

/// The YAML plugin manifest.
///
/// The other acceptance tests read a checked-in `fixtures/plugins/<id>`
/// manifest; this test owns only its own file, so the manifest is written
/// inline into the scratch APPDATA registry instead. It has the same shape as
/// the shipped TypeScript fixture: one LSP contribution plus file types.
const YAML_PLUGIN_MANIFEST: &str = r#"id = "yaml-lsp"
name = "YAML"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read"]

[contributes.lsp.yaml]
command = "yaml-language-server"
args = ["--stdio"]

[contributes.filetypes]
yaml = "yaml"
yml = "yaml"
"#;

/// A valid multi-key YAML document.
///
/// Line 0 is the inline schema directive: yaml-language-server reads the
/// schema from it without any client settings, which is what makes hover and
/// completion answer. Without a schema the server returns `null` hover and an
/// empty completion list (verified against yaml-language-server 2.0.0), so the
/// feature assertions below would have nothing real to check.
const VALID_YAML: &str = r#"# yaml-language-server: $schema=./schema.json
app: sample
version: 3
settings:
  theme: dark
  retries: 2
"#;

/// Minimal JSON schema for [`VALID_YAML`]; descriptions drive hover and the
/// `theme` enum drives value completion.
const SCHEMA_JSON: &str = r#"{
  "type": "object",
  "properties": {
    "app": {"type": "string", "description": "Application name"},
    "version": {"type": "number", "description": "Application version"},
    "settings": {
      "type": "object",
      "properties": {
        "theme": {"type": "string", "enum": ["dark", "light"], "description": "UI theme"},
        "retries": {"type": "number", "description": "Retry count"}
      }
    }
  }
}
"#;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-yaml-acceptance-{}-{}-{name}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Prepend the scratch npm prefix to PATH unless it is already there, so the
/// plugin's `yaml-language-server` command resolves to the scratch install and
/// not to a global one.
fn ensure_yaml_lsp_on_path() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    if std::env::split_paths(&current).any(|dir| dir == Path::new(YAML_LSP_BIN)) {
        return;
    }
    let mut dirs = vec![PathBuf::from(YAML_LSP_BIN)];
    dirs.extend(std::env::split_paths(&current));
    let joined = std::env::join_paths(dirs).expect("PATH entries join");
    std::env::set_var("PATH", joined);
}

/// The real tool version, printed into the evidence log.
///
/// Resolved through the same `pluginlsp` helper the language server uses:
/// on Windows npm installs a `.cmd` shim, so a bare `Command::new(...)`
/// would not run it.
fn tool_version(program: &str, args: &[&str]) -> String {
    let resolved = rstudio::pluginlsp::resolve(program)
        .unwrap_or_else(|| panic!("{program} is on PATH (installed in the scratch prefix)"));
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let output = rstudio::pluginlsp::command_for(program, &args)
        .output()
        .unwrap_or_else(|error| panic!("{program} {args:?} runs: {error}"));
    let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr.is_empty() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&stderr);
    }
    format!("{text} [{}]", resolved.display())
}

fn server_diagnostics(studio: &Studio, path: &Path) -> Vec<Diagnostic> {
    studio
        .lsp
        .as_ref()
        .map(|client| client.diagnostics_for(path))
        .unwrap_or_default()
}

/// Poll the server's published diagnostics until `done` accepts them or the
/// timeout expires; returns the last published list either way.
fn wait_for_diagnostics(
    studio: &Studio,
    path: &Path,
    timeout: Duration,
    mut done: impl FnMut(&[Diagnostic]) -> bool,
) -> Vec<Diagnostic> {
    let deadline = Instant::now() + timeout;
    loop {
        let diagnostics = server_diagnostics(studio, path);
        if done(&diagnostics) || Instant::now() >= deadline {
            return diagnostics;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Every process below this test process, recursively, as PIDs.
fn descendant_pids() -> Vec<u32> {
    let script = format!(
        r#"$root = {root}
$self = $PID
$all = @(Get-CimInstance Win32_Process)
$seen = @()
$frontier = @($root)
while ($frontier.Count -gt 0) {{
  $next = @($all | Where-Object {{ $frontier -contains [int]$_.ParentProcessId -and [int]$_.ProcessId -ne $self }} | ForEach-Object {{ [int]$_.ProcessId }})
  $seen += $next
  $frontier = $next
}}
$seen | Sort-Object -Unique | ForEach-Object {{ $_ }}
"#,
        root = std::process::id()
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .expect("PowerShell process enumeration runs");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect()
}

/// Kill leftover language-server processes and prove none remain.
///
/// `LspClient::drop` kills the direct child (`cmd.exe`, because the npm shim
/// on Windows is `yaml-language-server.cmd`) and waits for it; the `node.exe`
/// processes started by the shim can outlive that kill, so the test finishes
/// the job itself instead of leaving a server behind.
fn kill_descendants() {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let pids = descendant_pids();
        if pids.is_empty() {
            return;
        }
        println!("leftover language-server pids after drop: {pids:?}");
        for pid in pids {
            let _ = Command::new("taskkill")
                .args(["/F", "/T", "/PID", &pid.to_string()])
                .output();
        }
        assert!(
            Instant::now() < deadline,
            "language-server processes still running: {:?}",
            descendant_pids()
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// End to end through the plugin LSP path: the YAML plugin's manifest starts
/// the real language server, it reports the unclosed flow sequence in
/// `broken.yaml`, stays error-free on `valid.yaml`, answers hover, completion
/// and document-symbol requests, and clears the error after a `didChange` fix.
#[ignore = "needs yaml-language-server on PATH; set RUSTUDIO_YAML_LSP and run with --ignored"]
#[test]
fn yaml_plugin_lsp_reports_a_syntax_error_and_answers_yaml_features() {
    if std::env::var_os("RUSTUDIO_YAML_LSP").is_none() {
        eprintln!("RUSTUDIO_YAML_LSP is not set; skipping the real YAML language server");
        return;
    }
    ensure_yaml_lsp_on_path();
    println!("node: {}", tool_version("node", &["--version"]));
    println!(
        "yaml-language-server: {}",
        tool_version("yaml-language-server", &["--version"])
    );

    let root = scratch("plugin-lsp");
    let project = root.join("sample_yaml");
    let valid_file = project.join("valid.yaml");
    write(&valid_file, VALID_YAML);
    write(&project.join("schema.json"), SCHEMA_JSON);
    let broken_file = project.join("broken.yaml");
    // An unclosed flow sequence: the server reports it at the end of input.
    write(&broken_file, "app: sample\nbroken: [unclosed\n");

    // A scratch plugin registry under a scratch APPDATA: the inline YAML
    // plugin manifest is the only plugin installed.
    let appdata = root.join("appdata");
    let plugin = appdata.join("RustStudio").join("plugins").join("yaml-lsp");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.toml"), YAML_PLUGIN_MANIFEST).unwrap();
    let previous_appdata = std::env::var_os("APPDATA");
    std::env::set_var("APPDATA", &appdata);

    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    // Keep recovery snapshots out of the real %APPDATA% as well.
    studio.recovery_root = root.join("recovery");
    studio.load_project(&project);
    studio.load_default_plugins();
    assert_eq!(
        studio.plugin_registry.servers().len(),
        1,
        "the YAML plugin's LSP server should be registered"
    );

    // Opening the broken file starts the real server through the plugin path.
    studio.request_file(&broken_file);
    assert!(
        studio.lsp.is_some(),
        "yaml-language-server should start: {:?}",
        studio.lsp_error
    );

    // The server advertises these; print the whole summary as evidence.
    let capabilities = studio.lsp.as_ref().unwrap().capability_summary();
    println!("server capabilities: {capabilities}");
    for label in ["hover", "completion", "document symbol"] {
        assert!(
            studio.lsp.as_ref().unwrap().capabilities().supports(label),
            "yaml-language-server should advertise {label}: {capabilities}"
        );
    }

    let broken = wait_for_diagnostics(
        &studio,
        &broken_file,
        Duration::from_secs(60),
        |diagnostics| {
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("Flow sequence"))
        },
    );
    println!("broken.yaml diagnostics: {broken:?}");
    let error = broken
        .iter()
        .find(|diagnostic| {
            diagnostic.severity == Severity::Error && diagnostic.message.contains("Flow sequence")
        })
        .unwrap_or_else(|| panic!("no error mentioning the flow sequence: {broken:?}"));
    assert_eq!(
        error.source.as_deref(),
        Some("YAML"),
        "the YAML server tags its diagnostics: {broken:?}"
    );
    // The server reports the unclosed sequence at the end of the document
    // (line 2, 0-based), not at the opening bracket.
    assert_eq!(error.line, 2, "unexpected diagnostic line: {broken:?}");

    // The valid multi-key document is opened in the same server. A document
    // symbol request proves the server actually analysed it before we judge
    // its diagnostics.
    studio.request_file(&valid_file);
    let symbols = studio
        .lsp
        .as_ref()
        .unwrap()
        .document_symbols(&valid_file)
        .expect("documentSymbol request reaches the YAML server");
    let symbol_names: Vec<(&str, u64, usize)> = symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.kind, symbol.line))
        .collect();
    println!("valid.yaml document symbols: {symbol_names:?}");
    // yaml-language-server returns a flat SymbolInformation outline (no
    // children), one entry per key, with the line of the key.
    for (name, line) in [
        ("app", 1usize),
        ("version", 2),
        ("settings", 3),
        ("theme", 4),
        ("retries", 5),
    ] {
        let symbol = symbols
            .iter()
            .find(|symbol| symbol.name == name)
            .unwrap_or_else(|| panic!("`{name}` missing from the outline: {symbol_names:?}"));
        assert_eq!(symbol.line, line, "`{name}` is declared on line {line}");
    }

    std::thread::sleep(Duration::from_millis(1500));
    let valid_diagnostics = server_diagnostics(&studio, &valid_file);
    println!("valid.yaml diagnostics: {valid_diagnostics:?}");
    assert!(
        valid_diagnostics.is_empty(),
        "valid.yaml should be error-free: {valid_diagnostics:?}"
    );

    // Hover on the `app` key: the schema description must come back.
    let hover = studio
        .lsp
        .as_ref()
        .unwrap()
        .hover(&valid_file, 1, 1)
        .expect("hover request reaches the YAML server")
        .expect("yaml-language-server describes `app` from the schema");
    println!("valid.yaml hover on `app`: {hover}");
    assert!(
        hover.contains("Application name"),
        "hover should carry the schema description: {hover}"
    );

    // Completion on the `theme` value: the schema enum is offered.
    let completion = studio
        .lsp
        .as_ref()
        .unwrap()
        .completion(&valid_file, 4, 9)
        .expect("completion request reaches the YAML server");
    let labels: Vec<&str> = completion.iter().map(|item| item.label.as_str()).collect();
    println!("valid.yaml completions at 4:9: {labels:?}");
    assert!(
        labels.contains(&"dark") && labels.contains(&"light"),
        "the theme enum should be completed: {labels:?}"
    );

    // Fix broken.yaml in the editor buffer and push it with didChange; the
    // server advertises incremental sync (textDocumentSync = 2), so this also
    // exercises the client's minimal-edit path. The syntax error must clear.
    let fixed = "app: fixed\n";
    studio.request_file(&broken_file);
    studio.doc_mut().unwrap().text = fixed.to_string();
    studio.lsp_did_change(&broken_file);
    let cleared = wait_for_diagnostics(
        &studio,
        &broken_file,
        Duration::from_secs(30),
        |diagnostics| {
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == Severity::Error)
        },
    );
    println!("broken.yaml diagnostics after didChange: {cleared:?}");
    assert!(
        !cleared
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "diagnostics did not clear after the fix: {cleared:?}"
    );
    assert!(
        std::fs::read_to_string(&broken_file)
            .unwrap()
            .contains("unclosed"),
        "the buffer fix must not have touched the file on disk"
    );

    // Drop the client (public field: `Studio::stop_lsp` is private) and make
    // sure the whole server process tree is gone.
    studio.lsp = None;
    drop(studio);
    kill_descendants();
    assert!(
        descendant_pids().is_empty(),
        "no language-server process should be left behind"
    );

    match previous_appdata {
        Some(value) => std::env::set_var("APPDATA", value),
        None => std::env::remove_var("APPDATA"),
    }
    let _ = std::fs::remove_dir_all(&root);
}
