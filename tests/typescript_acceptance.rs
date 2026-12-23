//! Real TypeScript plugin acceptance: drives the installed TypeScript
//! Language Server through our own plugin LSP path (plugin manifest ->
//! registry -> `LspClient`) on a scratch TypeScript project.
//!
//! Ignored by default: it needs `typescript-language-server` (and
//! `typescript`) on PATH. Opt in through `RUSTUDIO_TS_LSP`, the TypeScript
//! counterpart of `RUSTUDIO_DART_LSP` and `RUSTUDIO_KOTLIN_LSP`:
//!
//! ```powershell
//! $env:RUSTUDIO_TS_LSP = '1'
//! $env:PATH = "C:\Users\ADMIN\AppData\Local\Temp\opencode\ts-lsp\node_modules\.bin;$env:PATH"
//! cargo test --locked --test typescript_acceptance -- --ignored --nocapture
//! ```
//!
//! The server is installed into a scratch prefix, never globally:
//!
//! ```powershell
//! npm install --prefix C:\Users\ADMIN\AppData\Local\Temp\opencode\ts-lsp typescript typescript-language-server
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
const TS_LSP_BIN: &str = r"C:\Users\ADMIN\AppData\Local\Temp\opencode\ts-lsp\node_modules\.bin";

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-typescript-acceptance-{}-{}-{name}",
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
/// plugin's `typescript-language-server` command resolves to the scratch
/// install and not to a global one.
fn ensure_ts_lsp_on_path() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    if std::env::split_paths(&current).any(|dir| dir == Path::new(TS_LSP_BIN)) {
        return;
    }
    let mut dirs = vec![PathBuf::from(TS_LSP_BIN)];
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

/// The key the server publishes diagnostics under.
///
/// tsserver canonicalizes file URIs with a lowercase drive letter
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
/// shim on Windows is `typescript-language-server.cmd`) and waits for it;
/// the `node.exe` processes started by the shim can outlive that kill, so
/// the test finishes the job itself instead of leaving a server behind.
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

/// End to end through the plugin LSP path: the TypeScript plugin's manifest
/// starts the real language server, it reports the undefined name in
/// `broken.ts`, stays error-free on `main.ts`, and clears the error after a
/// `didChange` fix.
#[ignore = "needs typescript-language-server on PATH; set RUSTUDIO_TS_LSP and run with --ignored"]
#[test]
fn typescript_plugin_lsp_reports_and_clears_an_undefined_name() {
    if std::env::var_os("RUSTUDIO_TS_LSP").is_none() {
        eprintln!("RUSTUDIO_TS_LSP is not set; skipping the real TypeScript language server");
        return;
    }
    ensure_ts_lsp_on_path();
    println!("node: {}", tool_version("node", &["--version"]));
    println!(
        "typescript-language-server: {}",
        tool_version("typescript-language-server", &["--version"])
    );
    println!("tsc: {}", tool_version("tsc", &["--version"]));

    let root = scratch("plugin-lsp");
    let project = root.join("sample_typescript");
    write(
        &project.join("tsconfig.json"),
        "{\n  \"compilerOptions\": {\n    \"target\": \"ES2020\",\n    \"module\": \"commonjs\",\n    \"strict\": true,\n    \"noEmit\": true\n  },\n  \"include\": [\"src/**/*.ts\"]\n}\n",
    );
    let main_file = project.join("src").join("main.ts");
    // Line 4 (`const sum = add(1, 2);`) is the definition spot; the file stays
    // valid TypeScript so the error-free assertion below still applies.
    write(
        &main_file,
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n\nconst sum = add(1, 2);\n",
    );
    let broken_file = project.join("src").join("broken.ts");
    write(&broken_file, "const x: number = undefinedSymbol;\n");

    // A scratch plugin registry under a scratch APPDATA: the shipped
    // TypeScript plugin manifest is the only plugin installed.
    let appdata = root.join("appdata");
    let plugin = appdata
        .join("RustStudio")
        .join("plugins")
        .join("typescript-lsp");
    std::fs::create_dir_all(&plugin).unwrap();
    let manifest = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("plugins")
            .join("typescript-lsp")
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
        "the TypeScript plugin's LSP server should be registered"
    );

    // Opening the broken file starts the real server through the plugin path.
    studio.request_file(&broken_file);
    assert!(
        studio.lsp.is_some(),
        "typescript-language-server should start: {:?}",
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
    println!("broken.ts diagnostics: {broken:?}");
    let error = broken
        .iter()
        .find(|diagnostic| {
            diagnostic.severity == Severity::Error && diagnostic.message.contains("undefinedSymbol")
        })
        .unwrap_or_else(|| panic!("no error mentioning the undefined symbol: {broken:?}"));
    assert!(
        error.message.contains("Cannot find name"),
        "unexpected TypeScript message: {}",
        error.message
    );

    // The clean file is opened in the same server; a definition request proves
    // the server actually analysed it before we judge its diagnostics.
    studio.request_file(&main_file);
    let definition = studio
        .lsp
        .as_ref()
        .unwrap()
        .definition(&main_file, 4, 13)
        .expect("definition request reaches the TypeScript server");
    assert!(
        !definition.is_empty(),
        "the TypeScript server did not resolve `add` in main.ts"
    );
    assert_eq!(
        definition[0].line, 0,
        "`add` should resolve to its declaration"
    );
    std::thread::sleep(Duration::from_millis(1500));
    let main_diagnostics = server_diagnostics(&studio, &main_file);
    println!("main.ts diagnostics: {main_diagnostics:?}");
    assert!(
        !main_diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error),
        "main.ts should be error-free: {main_diagnostics:?}"
    );

    // Fix broken.ts in the editor buffer and push it with didChange; the
    // server must withdraw the undefined-name error.
    let fixed = "const x: number = 1;\n";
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
    println!("broken.ts diagnostics after didChange: {cleared:?}");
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
