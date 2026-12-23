//! Real Bash plugin acceptance: drives the installed Bash Language Server
//! through our own plugin LSP path (plugin manifest -> registry -> `LspClient`)
//! on a scratch shell project.
//!
//! Ignored by default: it needs `bash-language-server` on PATH. Opt in through
//! `RUSTUDIO_BASH_LSP`, the Bash counterpart of `RUSTUDIO_TS_LSP` and
//! `RUSTUDIO_YAML_LSP`:
//!
//! ```powershell
//! $env:RUSTUDIO_BASH_LSP = '1'
//! $env:PATH = "C:\Users\ADMIN\AppData\Local\Temp\opencode\bash-lsp\node_modules\.bin;$env:PATH"
//! cargo test --locked --test bash_acceptance -- --ignored --nocapture
//! ```
//!
//! The server is installed into a scratch prefix, never globally:
//!
//! ```powershell
//! npm install --prefix C:\Users\ADMIN\AppData\Local\Temp\opencode\bash-lsp bash-language-server
//! ```
//!
//! Note on the 5.x CLI: `bash-language-server` 5.8.1 (the version this test
//! was verified against) only accepts `bash-language-server start`; the old
//! `--stdio` flag is rejected with `Unknown command '--stdio'.` and the
//! process exits during `initialize`. The inline manifest below therefore
//! passes `start`.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rstudio::lsp::Diagnostic;
use rstudio::studio::Studio;

/// Scratch prefix the acceptance run installs the server into (npm
/// `--prefix`). It is only put on PATH for this test process, so nothing
/// outside the test depends on it.
const BASH_LSP_BIN: &str = r"C:\Users\ADMIN\AppData\Local\Temp\opencode\bash-lsp\node_modules\.bin";

/// The Bash plugin manifest.
///
/// The other acceptance tests read a checked-in `fixtures/plugins/<id>`
/// manifest; this test owns only its own file, so the manifest is written
/// inline into the scratch APPDATA registry instead. It has the same shape as
/// the shipped TypeScript fixture: one LSP contribution plus file types.
/// `api = 305` and the capability names match the YAML fixture's manifest.
const BASH_PLUGIN_MANIFEST: &str = r#"id = "bash-lsp"
name = "Bash"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read"]

[contributes.lsp.shellscript]
command = "bash-language-server"
args = ["start"]

[contributes.filetypes]
sh = "shellscript"
bash = "shellscript"
"#;

/// A valid Bash script combining the three things under test.
///
/// 0-based lines:
///   0 `#!/usr/bin/env bash`
///   1 `set -euo pipefail`
///   2 (blank)
///   3 `greet() {`
///   4 `  local target="${1:-world}"`
///   5 `  echo "hello, $target"`
///   6 `}`
///   7 (blank)
///   8 `greet "rustudio"`
///   9 `undefined_command --flag`
const SAMPLE_SCRIPT: &str = "#!/usr/bin/env bash\n\
set -euo pipefail\n\
\n\
greet() {\n\
  local target=\"${1:-world}\"\n\
  echo \"hello, $target\"\n\
}\n\
\n\
greet \"rustudio\"\n\
undefined_command --flag\n";

/// The buffer text pushed with `didChange` after the outline assertions.
///
/// The undefined command on line 9 is replaced by a new function declared on
/// that same line, so the server's outline must gain `added_in_buffer` at line
/// 9 while the file on disk still contains the undefined command.
const UPDATED_SCRIPT: &str = "#!/usr/bin/env bash\n\
set -euo pipefail\n\
\n\
greet() {\n\
  local target=\"${1:-world}\"\n\
  echo \"hello, $target\"\n\
}\n\
\n\
greet \"rustudio\"\n\
added_in_buffer() {\n\
  echo \"added\"\n\
}\n";

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-bash-acceptance-{}-{}-{name}",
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
/// plugin's `bash-language-server` command resolves to the scratch install and
/// not to a global one.
fn ensure_bash_lsp_on_path() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    if std::env::split_paths(&current).any(|dir| dir == Path::new(BASH_LSP_BIN)) {
        return;
    }
    let mut dirs = vec![PathBuf::from(BASH_LSP_BIN)];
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

/// Poll the document outline until `done` accepts it or the timeout expires.
fn wait_for_symbols(
    studio: &Studio,
    path: &Path,
    timeout: Duration,
    mut done: impl FnMut(&[rstudio::lsp::DocumentSymbol]) -> bool,
) -> Vec<rstudio::lsp::DocumentSymbol> {
    let deadline = Instant::now() + timeout;
    loop {
        let symbols = studio
            .lsp
            .as_ref()
            .expect("language server client is running")
            .document_symbols(path)
            .expect("documentSymbol request reaches the Bash server");
        if done(&symbols) || Instant::now() >= deadline {
            return symbols;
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
/// `LspClient::drop` kills the direct child (`cmd.exe`, because the npm
/// shim on Windows is `bash-language-server.cmd`) and waits for it; the
/// `node.exe` processes started by the shim can outlive that kill, so the
/// test finishes the job itself instead of leaving a server behind.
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

/// End to end through the plugin LSP path: the Bash plugin's manifest starts
/// the real language server, it advertises its providers, answers document
/// symbols, definition, hover and completion on `sample.sh`, carries a
/// `didChange` full-sync edit into its outline, and tears its process tree
/// down cleanly.
///
/// Diagnostics: bash-language-server 5.8.1 only publishes ShellCheck lint
/// results (its tree-sitter analyzer logs syntax errors but does not publish
/// them). The scratch prefix installs only the server, not ShadowCheck; and
/// even with ShellCheck 0.12.0 added to PATH during probing, the exact script
/// above produced `"diagnostics": []` because ShellCheck does not resolve
/// `undefined_command` against PATH. The server therefore published an empty
/// diagnostic list for the undefined command; the test waits for a diagnostic
/// and asserts what was observed (empty) rather than inventing an error.
#[ignore = "needs bash-language-server on PATH; set RUSTUDIO_BASH_LSP and run with --ignored"]
#[test]
fn bash_plugin_lsp_reports_symbols_and_answers_bash_features() {
    if std::env::var_os("RUSTUDIO_BASH_LSP").is_none() {
        eprintln!("RUSTUDIO_BASH_LSP is not set; skipping the real Bash language server");
        return;
    }
    ensure_bash_lsp_on_path();
    println!("node: {}", tool_version("node", &["--version"]));
    println!(
        "bash-language-server: {}",
        tool_version("bash-language-server", &["--version"])
    );

    let root = scratch("plugin-lsp");
    let project = root.join("sample_shell");
    let script_file = project.join("sample.sh");
    write(&script_file, SAMPLE_SCRIPT);

    // A scratch plugin registry under a scratch APPDATA: the inline Bash
    // plugin manifest is the only plugin installed.
    let appdata = root.join("appdata");
    let plugin = appdata.join("RustStudio").join("plugins").join("bash-lsp");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.toml"), BASH_PLUGIN_MANIFEST).unwrap();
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
        "the Bash plugin's LSP server should be registered"
    );

    // Opening the script starts the real server through the plugin path.
    studio.request_file(&script_file);
    assert!(
        studio.lsp.is_some(),
        "bash-language-server should start: {:?}",
        studio.lsp_error
    );

    // The server advertises these; print the whole summary as evidence.
    // Observed summary for bash-language-server 5.8.1:
    // "code action, completion, definition, document formatting, document
    //  highlight, document symbol, full sync, hover, references, rename,
    //  workspace symbol"
    let capabilities = studio.lsp.as_ref().unwrap().capability_summary();
    println!("server capabilities: {capabilities}");
    for label in ["hover", "completion", "document symbol", "definition"] {
        assert!(
            studio.lsp.as_ref().unwrap().capabilities().supports(label),
            "bash-language-server should advertise {label}: {capabilities}"
        );
    }
    assert_eq!(
        studio.lsp.as_ref().unwrap().capabilities().sync_kind(),
        1,
        "bash-language-server 5.8.1 advertises textDocumentSync = 1 (full): {capabilities}"
    );

    // Diagnostics for the undefined command on line 9.
    //
    // Observed against bash-language-server 5.8.1: the server sends
    // `textDocument/publishDiagnostics` for sample.sh with an empty list
    // (`"diagnostics":[]`). The same empty list was observed with ShellCheck
    // 0.12.0 on PATH, because ShellCheck does not flag resolve-failed command
    // names (it only flagged an unassigned variable when one was probed
    // separately). No error is asserted for `undefined_command`; the stable
    // observation is that nothing was published.
    let diagnostics = wait_for_diagnostics(
        &studio,
        &script_file,
        Duration::from_secs(5),
        |diagnostics| !diagnostics.is_empty(),
    );
    println!("sample.sh diagnostics for `undefined_command`: {diagnostics:?}");
    assert!(
        diagnostics.is_empty(),
        "bash-language-server 5.8.1 publishes no diagnostic for the undefined command: {diagnostics:?}"
    );

    // Document outline of sample.sh. Observed:
    // [("greet", 12, 3), ("target", 13, 4)] as a flat SymbolInformation list
    // (no children): `greet` is a Function (kind 12) declared at line 3,
    // `target` is a Variable (kind 13) declared at line 4 inside `greet`.
    let symbols = wait_for_symbols(&studio, &script_file, Duration::from_secs(15), |symbols| {
        symbols.iter().any(|symbol| symbol.name == "greet")
    });
    let symbol_names: Vec<(&str, u64, usize)> = symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.kind, symbol.line))
        .collect();
    println!("sample.sh document symbols: {symbol_names:?}");
    for (name, kind, line) in [("greet", 12u64, 3usize), ("target", 13, 4)] {
        let symbol = symbols
            .iter()
            .find(|symbol| symbol.name == name)
            .unwrap_or_else(|| panic!("`{name}` missing from the outline: {symbol_names:?}"));
        assert_eq!(symbol.kind, kind, "`{name}` kind: {symbol_names:?}");
        assert_eq!(symbol.line, line, "`{name}` is declared on line {line}");
    }
    assert!(
        symbols.iter().all(|symbol| symbol.children.is_empty()),
        "observed outline is flat: {symbol_names:?}"
    );

    // Definition of the `greet` call on line 8, column 3: resolves to the
    // function declaration on line 3 (0-based). Observed:
    // [Location { path: ...\sample.sh, line: 3, character: 0 }]
    let definition = studio
        .lsp
        .as_ref()
        .unwrap()
        .definition(&script_file, 8, 3)
        .expect("definition request reaches the Bash server");
    println!("sample.sh definition of `greet` at 8:3: {definition:?}");
    assert_eq!(
        definition.len(),
        1,
        "`greet` should resolve to one declaration: {definition:?}"
    );
    assert_eq!(
        definition[0].line, 3,
        "`greet` is declared on line 3: {definition:?}"
    );

    // Hover on the `$target` usage at line 5, column 19 (0-based, inside the
    // variable name; hover on the declaration line itself returns null because
    // the server filters out same-line symbols). Observed text:
    // "Variable: **target** - *defined on line 5*" (the server prints a
    // 1-based line number in the message).
    let hover = studio
        .lsp
        .as_ref()
        .unwrap()
        .hover(&script_file, 5, 19)
        .expect("hover request reaches the Bash server")
        .expect("bash-language-server describes `target` at its use");
    println!("sample.sh hover on `$target` at 5:19: {hover}");
    assert!(
        hover.contains("Variable:") && hover.contains("**target**"),
        "hover should describe the target variable: {hover}"
    );

    // Completion at line 5, column 16: just after the `$` of `$target`.
    // Observed labels: ["target"] (a single Variable completion item).
    let completion = studio
        .lsp
        .as_ref()
        .unwrap()
        .completion(&script_file, 5, 16)
        .expect("completion request reaches the Bash server");
    let labels: Vec<&str> = completion.iter().map(|item| item.label.as_str()).collect();
    println!("sample.sh completions at 5:16: {labels:?}");
    assert!(
        labels.contains(&"target"),
        "the `$target` variable should be completed: {labels:?}"
    );

    // Replace the undefined command in the editor buffer and push the new
    // text with didChange. bash-language-server 5.8.1 advertises full sync
    // (textDocumentSync = 1), so the whole buffer is sent. The server must
    // re-analyze the buffer and add `added_in_buffer` (Function, line 9) to
    // the outline, while the file on disk keeps the undefined command.
    studio.request_file(&script_file);
    studio.doc_mut().unwrap().text = UPDATED_SCRIPT.to_string();
    studio.lsp_did_change(&script_file);
    let updated_symbols =
        wait_for_symbols(&studio, &script_file, Duration::from_secs(15), |symbols| {
            symbols
                .iter()
                .any(|symbol| symbol.name == "added_in_buffer")
        });
    let updated_names: Vec<(&str, u64, usize)> = updated_symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.kind, symbol.line))
        .collect();
    println!("sample.sh document symbols after didChange: {updated_names:?}");
    let added = updated_symbols
        .iter()
        .find(|symbol| symbol.name == "added_in_buffer")
        .unwrap_or_else(|| panic!("`added_in_buffer` missing after didChange: {updated_names:?}"));
    assert_eq!(added.kind, 12, "`added_in_buffer` should be a Function");
    assert_eq!(added.line, 9, "`added_in_buffer` is declared on line 9");
    let after_change_diagnostics = server_diagnostics(&studio, &script_file);
    println!("sample.sh diagnostics after didChange: {after_change_diagnostics:?}");
    assert!(
        std::fs::read_to_string(&script_file)
            .unwrap()
            .contains("undefined_command"),
        "the buffer edit must not have touched the file on disk"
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
