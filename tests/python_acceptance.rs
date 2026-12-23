//! Real Python plugin acceptance: drives the installed Pyright language
//! server through our own plugin LSP path (plugin manifest -> registry ->
//! `LspClient`) on a scratch Python project.
//!
//! Ignored by default: it needs `node` and `pyright-langserver`. Opt in
//! through `RUST_STUDIO_REAL_PYRIGHT` and point `PYRIGHT_LANG_SERVER` at the
//! `pyright-langserver.cmd` shim of a scratch npm prefix:
//!
//! ```powershell
//! $env:RUST_STUDIO_REAL_PYRIGHT = '1'
//! $env:PYRIGHT_LANG_SERVER = 'C:\Users\ADMIN\AppData\Local\Temp\opencode\pyright-lsp\node_modules\.bin\pyright-langserver.cmd'
//! cargo test --locked --test python_acceptance -- --ignored --nocapture
//! ```
//!
//! The server is installed into a scratch prefix, never globally:
//!
//! ```powershell
//! npm install --prefix C:\Users\ADMIN\AppData\Local\Temp\opencode\pyright-lsp pyright
//! ```

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rstudio::lsp::{Diagnostic, Severity};
use rstudio::studio::Studio;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-python-acceptance-{}-{}-{name}",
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

/// Put the scratch npm prefix's `.bin` on PATH so the plugin manifest's
/// `pyright-langserver` command resolves to the scratch install and not to a
/// global one (the manifest is the real fixture and is left untouched).
///
/// Returns the shim directory for the evidence log.
fn ensure_pyright_on_path() -> PathBuf {
    let server = std::env::var_os("PYRIGHT_LANG_SERVER")
        .map(PathBuf::from)
        .expect("PYRIGHT_LANG_SERVER must point at the scratch pyright-langserver.cmd");
    assert!(
        server.is_file(),
        "PYRIGHT_LANG_SERVER does not exist: {}",
        server.display()
    );
    let bin = server
        .parent()
        .expect("the pyright-langserver shim lives in a directory")
        .to_path_buf();
    let current = std::env::var_os("PATH").unwrap_or_default();
    if !std::env::split_paths(&current).any(|dir| dir == bin) {
        let mut dirs = vec![bin.clone()];
        dirs.extend(std::env::split_paths(&current));
        let joined = std::env::join_paths(dirs).expect("PATH entries join");
        std::env::set_var("PATH", joined);
    }
    bin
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

/// The key the server publishes diagnostics under.
///
/// Pyright lowercases the drive letter of file URIs on Windows
/// (`file:///c%3A/Users/...`), and `LspClient` stores diagnostics under the
/// decoded path, so a `C:\...` path from `temp_dir()` must be looked up as
/// `c:\...`. Only the drive letter is normalized; the rest keeps its case.
fn server_key(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_uppercase() && bytes[1] == b':' {
        return PathBuf::from(format!(
            "{}{}",
            (bytes[0] as char).to_ascii_lowercase(),
            &text[1..]
        ));
    }
    path.to_path_buf()
}

fn server_diagnostics(studio: &Studio, path: &Path) -> Vec<Diagnostic> {
    studio
        .lsp
        .as_ref()
        .map(|client| client.diagnostics_for(&server_key(path)))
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
/// `LspClient::drop` kills the direct child (`cmd.exe`, because the npm
/// shim on Windows is `pyright-langserver.cmd`) and waits for it; the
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

/// End to end through the plugin LSP path: the Python plugin's manifest
/// starts the real Pyright server, it reports the undefined name in
/// `broken.py`, stays error-free on `main.py`, answers completion, hover and
/// document-symbol requests, and clears the error after a `didChange` fix.
#[ignore = "needs pyright-langserver; set RUST_STUDIO_REAL_PYRIGHT and PYRIGHT_LANG_SERVER, run with --ignored"]
#[test]
fn python_plugin_lsp_reports_and_clears_an_undefined_name() {
    if std::env::var_os("RUST_STUDIO_REAL_PYRIGHT").is_none() {
        eprintln!("RUST_STUDIO_REAL_PYRIGHT is not set; skipping the real Pyright language server");
        return;
    }
    let bin = ensure_pyright_on_path();
    let resolved = rstudio::pluginlsp::resolve("pyright-langserver")
        .expect("pyright-langserver resolves from the scratch prefix");
    assert!(
        resolved.ends_with("pyright-langserver.cmd"),
        "expected the scratch .cmd shim, got {}",
        resolved.display()
    );
    println!("node: {}", tool_version("node", &["--version"]));
    println!("pyright: {}", tool_version("pyright", &["--version"]));
    println!("language server shim: {}", resolved.display());
    println!("scratch bin: {}", bin.display());

    let root = scratch("plugin-lsp");
    let project = root.join("sample_python");
    let main_file = project.join("main.py");
    // Line 10 (`    total = add(1, 2)`) is the completion/definition spot;
    // the file stays valid Python so the error-free assertion below applies.
    write(
        &main_file,
        "def add(a: int, b: int) -> int:\n    return a + b\n\n\nclass Greeter:\n    def hello(self) -> str:\n        return \"hi\"\n\n\ndef main() -> None:\n    total = add(1, 2)\n    message = Greeter().hello()\n    print(total, message)\n",
    );
    let broken_file = project.join("broken.py");
    write(&broken_file, "x = undefined_symbol\n");

    // A scratch plugin registry under a scratch APPDATA: the shipped Python
    // plugin manifest is the only plugin installed.
    let appdata = root.join("appdata");
    let plugin = appdata
        .join("RustStudio")
        .join("plugins")
        .join("python-lsp");
    std::fs::create_dir_all(&plugin).unwrap();
    let manifest = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("plugins")
            .join("python-lsp")
            .join("plugin.toml"),
    )
    .unwrap();
    std::fs::write(plugin.join("plugin.toml"), manifest).unwrap();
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
        "the Python plugin's LSP server should be registered"
    );

    // Opening the broken file starts the real server through the plugin path.
    studio.request_file(&broken_file);
    assert!(
        studio.lsp.is_some(),
        "pyright-langserver should start: {:?}",
        studio.lsp_error
    );

    let broken = wait_for_diagnostics(
        &studio,
        &broken_file,
        Duration::from_secs(60),
        |diagnostics| {
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("undefined_symbol"))
        },
    );
    println!("broken.py diagnostics: {broken:?}");
    let error = broken
        .iter()
        .find(|diagnostic| {
            diagnostic.severity == Severity::Error
                && diagnostic.message.contains("undefined_symbol")
        })
        .unwrap_or_else(|| panic!("no error mentioning the undefined symbol: {broken:?}"));
    assert!(
        error
            .message
            .contains("\"undefined_symbol\" is not defined"),
        "unexpected Pyright message: {}",
        error.message
    );

    // The clean file is opened in the same server; a definition request proves
    // the server actually analysed it before we judge its diagnostics.
    studio.request_file(&main_file);
    let definition = studio
        .lsp
        .as_ref()
        .unwrap()
        .definition(&main_file, 10, 13)
        .expect("definition request reaches the Pyright server");
    assert!(
        !definition.is_empty(),
        "the Pyright server did not resolve `add` in main.py"
    );
    assert_eq!(
        definition[0].line, 0,
        "`add` should resolve to its declaration"
    );
    std::thread::sleep(Duration::from_millis(1500));
    let main_diagnostics = server_diagnostics(&studio, &main_file);
    println!("main.py diagnostics: {main_diagnostics:?}");
    assert!(
        !main_diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "main.py should be error-free: {main_diagnostics:?}"
    );

    // Completion at the start of the right-hand side of `total = ` (line 10,
    // character 12): the real server must offer names in scope, including the
    // function `add` declared at the top of the file.
    let completion = studio
        .lsp
        .as_ref()
        .unwrap()
        .completion(&main_file, 10, 12)
        .expect("completion request reaches the Pyright server");
    let completion_labels: Vec<&str> = completion.iter().map(|item| item.label.as_str()).collect();
    println!(
        "main.py completions at 10:12: {} items, first labels: {:?}",
        completion.len(),
        completion_labels.iter().take(10).collect::<Vec<_>>()
    );
    assert!(
        completion.iter().any(|item| item.label == "add"),
        "the in-scope function `add` should be completed: {completion_labels:?}"
    );

    // Hover over the declaration of `add`: the server's text must name the
    // function and carry its signature.
    let hover = studio
        .lsp
        .as_ref()
        .unwrap()
        .hover(&main_file, 0, 4)
        .expect("hover request reaches the Pyright server")
        .expect("the Pyright server describes `add` at its declaration");
    println!("main.py hover on `add`: {hover}");
    assert!(
        hover.contains("add"),
        "hover should name the function: {hover}"
    );
    // Pyright wraps the signature across lines
    // (`(function) def add(\n    a: int,\n    b: int\n) -> int`), so the
    // signature is checked on the whitespace-normalized text instead of one
    // exact line.
    let hover_flat = hover.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        hover_flat.contains("def add(")
            && hover_flat.contains("a: int")
            && hover_flat.contains("b: int")
            && hover_flat.contains("-> int"),
        "hover should carry the function signature: {hover}"
    );

    // Document symbols outline main.py: both top-level functions and the
    // class. Pyright returns a flat outline without `children`, so `hello` is
    // asserted as its own entry (kind 6, Method) rather than nested under
    // `Greeter`.
    let symbols = studio
        .lsp
        .as_ref()
        .unwrap()
        .document_symbols(&main_file)
        .expect("documentSymbol request reaches the Pyright server");
    let symbol_names: Vec<(&str, u64, usize)> = symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.kind, symbol.line))
        .collect();
    println!("main.py document symbols: {symbol_names:?}");
    let add_symbol = symbols
        .iter()
        .find(|symbol| symbol.name == "add")
        .unwrap_or_else(|| panic!("`add` missing from the document outline: {symbol_names:?}"));
    assert_eq!(add_symbol.line, 0, "`add` is declared on line 0");
    let greeter = symbols
        .iter()
        .find(|symbol| symbol.name == "Greeter")
        .unwrap_or_else(|| panic!("`Greeter` missing from the document outline: {symbol_names:?}"));
    assert_eq!(greeter.kind, 5, "`Greeter` should be a Class symbol");
    assert_eq!(greeter.line, 4, "`Greeter` is declared on line 4");
    let hello = symbols
        .iter()
        .find(|symbol| symbol.name == "hello")
        .unwrap_or_else(|| panic!("`hello` missing from the document outline: {symbol_names:?}"));
    assert_eq!(hello.kind, 6, "`hello` should be a Method symbol");
    assert_eq!(hello.line, 5, "`hello` is declared on line 5");
    assert!(
        symbols.iter().any(|symbol| symbol.name == "main"),
        "`main` missing from the document outline: {symbol_names:?}"
    );

    // Fix broken.py in the editor buffer and push it with didChange; the
    // server must withdraw the undefined-name error.
    let fixed = "x = 1\n";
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
    println!("broken.py diagnostics after didChange: {cleared:?}");
    assert!(
        !cleared
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "diagnostics did not clear after the fix: {cleared:?}"
    );
    assert!(
        std::fs::read_to_string(&broken_file)
            .unwrap()
            .contains("undefined_symbol"),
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
