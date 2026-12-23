//! Real Dart & Flutter plugin acceptance: drives the installed Dart Analysis
//! Server through our own plugin LSP path (plugin manifest -> registry ->
//! `LspClient`) on a scratch Dart package.
//!
//! Ignored by default: it needs Dart 3.14 on PATH and the real analysis
//! server. Opt in through `RUSTUDIO_DART_LSP`, the Dart counterpart of
//! `RUSTUDIO_KOTLIN_LSP`:
//!
//! ```powershell
//! $env:RUSTUDIO_DART_LSP = '1'
//! cargo test --locked --test dart_flutter_acceptance -- --ignored --nocapture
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
        "rstudio-dart-acceptance-{}-{}-{name}",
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

/// The real Dart version, printed into the evidence log.
///
/// Resolved through the same `pluginlsp` helper the language server uses:
/// on Windows `dart` is a `.bat` shim, so a bare `Command::new("dart")` would
/// not find it.
fn dart_version() -> String {
    let resolved =
        rstudio::pluginlsp::resolve("dart").expect("dart is on PATH (Dart 3.14 must be installed)");
    let output = rstudio::pluginlsp::command_for("dart", &["--version".to_string()])
        .output()
        .expect("dart --version runs");
    let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    text.push_str(String::from_utf8_lossy(&output.stderr).trim());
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
/// `LspClient::drop` kills the direct child (`cmd.exe`, because `dart` on
/// Windows is `dart.bat`) and waits for it; the `dart.exe` started by the
/// batch file can outlive that kill, so the test finishes the job itself
/// instead of leaving a server behind.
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

/// End to end through the plugin LSP path: the Dart plugin's manifest starts
/// the real analysis server, it reports the undefined name in `broken.dart`,
/// stays error-free on `main.dart`, and clears the error after a `didChange`
/// fix.
#[ignore = "needs Dart 3.14 on PATH; set RUSTUDIO_DART_LSP and run with --ignored"]
#[test]
fn dart_plugin_lsp_reports_and_clears_an_undefined_name() {
    if std::env::var_os("RUSTUDIO_DART_LSP").is_none() {
        eprintln!("RUSTUDIO_DART_LSP is not set; skipping the real Dart analysis server");
        return;
    }
    let version = dart_version();
    println!("dart: {version}");

    let root = scratch("plugin-lsp");
    let project = root.join("sample_dart");
    write(
        &project.join("pubspec.yaml"),
        "name: sample_dart\nenvironment:\n  sdk: '>=3.14.0 <4.0.0'\n",
    );
    let main_file = project.join("lib").join("main.dart");
    // Line 4 (`  String s = `) is the documented completion spot; the file
    // stays valid Dart so the error-free assertion below still applies.
    write(
        &main_file,
        "int add(int a, int b) => a + b;\n\nvoid main() {\n  final sum = add(1, 2);\n  String s = sum.toString();\n  print(s);\n}\n",
    );
    let broken_file = project.join("lib").join("broken.dart");
    write(&broken_file, "final x = undefinedSymbol;\n");

    // A scratch plugin registry under a scratch APPDATA, exactly like the
    // unit-level real Dart test: the shipped Dart plugin manifest is the only
    // plugin installed.
    let appdata = root.join("appdata");
    let plugin = appdata
        .join("RustStudio")
        .join("plugins")
        .join("dart-flutter");
    std::fs::create_dir_all(&plugin).unwrap();
    let manifest = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("plugins")
            .join("dart-flutter")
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
        "the Dart plugin's LSP server should be registered"
    );

    // Opening the broken file starts the real server through the plugin path.
    studio.request_file(&broken_file);
    assert!(
        studio.lsp.is_some(),
        "dart analysis server should start: {:?}",
        studio.lsp_error
    );

    let broken = wait_for_diagnostics(
        &studio,
        &broken_file,
        Duration::from_secs(60),
        |diagnostics| {
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("undefinedSymbol"))
        },
    );
    println!("broken.dart diagnostics: {broken:?}");
    let error = broken
        .iter()
        .find(|diagnostic| {
            diagnostic.severity == Severity::Error && diagnostic.message.contains("undefinedSymbol")
        })
        .unwrap_or_else(|| panic!("no error mentioning the undefined symbol: {broken:?}"));
    assert!(
        error.message.contains("Undefined name"),
        "unexpected Dart message: {}",
        error.message
    );

    // The clean file is opened in the same server; a definition request proves
    // the server actually analysed it before we judge its diagnostics.
    studio.request_file(&main_file);
    let definition = studio
        .lsp
        .as_ref()
        .unwrap()
        .definition(&main_file, 3, 14)
        .expect("definition request reaches the Dart server");
    assert!(
        !definition.is_empty(),
        "the Dart server did not resolve `add` in main.dart"
    );
    assert_eq!(
        definition[0].line, 0,
        "`add` should resolve to its declaration"
    );
    std::thread::sleep(Duration::from_millis(1500));
    let main_diagnostics = server_diagnostics(&studio, &main_file);
    println!("main.dart diagnostics: {main_diagnostics:?}");
    assert!(
        !main_diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "main.dart should be error-free: {main_diagnostics:?}"
    );

    // Completion at the documented spot `  String s = ` (line 4, after the
    // space at character 13): the real server must offer names in scope,
    // including the local `sum` declared one line above.
    let completion = studio
        .lsp
        .as_ref()
        .unwrap()
        .completion(&main_file, 4, 13)
        .expect("completion request reaches the Dart server");
    let completion_labels: Vec<&str> = completion.iter().map(|item| item.label.as_str()).collect();
    println!(
        "main.dart completions at 4:13: {} items, first labels: {:?}",
        completion.len(),
        completion_labels.iter().take(10).collect::<Vec<_>>()
    );
    assert!(
        completion
            .iter()
            .any(|item| item.label == "sum" || item.insert_text == "sum"),
        "the in-scope local `sum` should be completed: {completion_labels:?}"
    );

    // Hover over the declaration of `add`: the server's text must name the
    // function and carry its signature/type.
    let hover = studio
        .lsp
        .as_ref()
        .unwrap()
        .hover(&main_file, 0, 4)
        .expect("hover request reaches the Dart server")
        .expect("the Dart server describes `add` at its declaration");
    println!("main.dart hover on `add`: {hover}");
    assert!(
        hover.contains("add"),
        "hover should name the function: {hover}"
    );
    assert!(
        hover.contains("int add(int a, int b)"),
        "hover should carry the function signature: {hover}"
    );

    // Document symbols outline main.dart: both top-level functions listed.
    let symbols = studio
        .lsp
        .as_ref()
        .unwrap()
        .document_symbols(&main_file)
        .expect("documentSymbol request reaches the Dart server");
    let symbol_names: Vec<(&str, u64, usize)> = symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.kind, symbol.line))
        .collect();
    println!("main.dart document symbols: {symbol_names:?}");
    let add_symbol = symbols
        .iter()
        .find(|symbol| symbol.name == "add")
        .unwrap_or_else(|| panic!("`add` missing from the document outline: {symbol_names:?}"));
    assert_eq!(add_symbol.line, 0, "`add` is declared on line 0");
    assert!(
        symbols.iter().any(|symbol| symbol.name == "main"),
        "`main` missing from the document outline: {symbol_names:?}"
    );

    // Fix broken.dart in the editor buffer and push it with didChange; the
    // server must withdraw the undefined-name error.
    let fixed = "final x = 1;\n";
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
    println!("broken.dart diagnostics after didChange: {cleared:?}");
    assert!(
        !cleared
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "diagnostics did not clear after the fix: {cleared:?}"
    );
    assert!(
        std::fs::read_to_string(&broken_file)
            .unwrap()
            .contains("undefinedSymbol"),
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
