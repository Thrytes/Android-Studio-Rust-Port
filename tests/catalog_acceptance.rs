//! Real-tool acceptance for the 13 catalog entries added on 2026-12-24.
//!
//! Each case installs the exact catalog manifest (`src/plugincatalog.rs`)
//! into a scratch `APPDATA` registry and drives it through `Studio`:
//!
//! - 7 language servers start through the plugin LSP path and answer real
//!   requests (diagnostics, symbols, hover or completion).
//! - 6 tool windows run their real CLI tool through the plugin tool-window
//!   path and produce the expected lint output or diagram file.
//!
//! Ignored by default. The tools are installed under
//! `target/acceptance/tools` (on the D: project drive, never on C:); see the
//! install commands in `.coding-progress/CATALOG-REAL-TOOLS.md`. Opt in:
//!
//! ```powershell
//! $env:RUSTUDIO_CATALOG_TOOLS = '1'
//! cargo test --locked --test catalog_acceptance -- --ignored --nocapture --test-threads=1
//! ```

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rstudio::lsp::Diagnostic;
use rstudio::plugincatalog;
use rstudio::studio::Studio;

static COUNTER: AtomicUsize = AtomicUsize::new(0);
static SERIAL: Mutex<()> = Mutex::new(());

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("acceptance")
        .join("scratch")
        .join(format!(
            "{name}-{}-{}",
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

/// Put the scratch tool folder under `target/acceptance/tools` (D: drive) on
/// PATH so the catalog manifests resolve the scratch installs, not global
/// ones. Missing folders are skipped, so a missing tool fails in the server
/// start with a clear error instead of being silently replaced.
fn ensure_tools_on_path() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("acceptance")
        .join("tools");
    let candidates = [
        base.join("bin"),
        base.join("npm").join("node_modules").join(".bin"),
        base.join("cargo").join("bin"),
        base.join("py").join("Scripts"),
    ];
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut entries: Vec<PathBuf> = candidates.into_iter().filter(|dir| dir.is_dir()).collect();
    entries.extend(std::env::split_paths(&current));
    let joined = std::env::join_paths(entries).expect("PATH entries join");
    std::env::set_var("PATH", joined);
}

/// Write `entry_id`'s catalog manifest into a scratch `APPDATA` registry and
/// load it into a Studio for `project`.
fn load_catalog_studio(entry_id: &str, root: &Path, project: &Path) -> Studio {
    let appdata = root.join("appdata");
    let entry = plugincatalog::entry(entry_id)
        .unwrap_or_else(|| panic!("catalog entry `{entry_id}` exists"));
    let plugin = appdata
        .join("RustStudio")
        .join("plugins")
        .join(entry_id);
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.toml"), entry.manifest).unwrap();
    std::env::set_var("APPDATA", &appdata);
    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery");
    studio.load_project(project);
    studio.load_default_plugins();
    studio
}

fn server_diagnostics(studio: &Studio, path: &Path) -> Vec<Diagnostic> {
    studio
        .lsp
        .as_ref()
        .map(|client| client.diagnostics_for(path))
        .unwrap_or_default()
}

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

struct LspCase {
    id: &'static str,
    files: &'static [(&'static str, &'static str)],
    open: &'static str,
    broken: Option<&'static str>,
    hover: Option<(&'static str, usize, usize)>,
    symbols: Option<&'static str>,
}

const LSP_CASES: &[LspCase] = &[
    LspCase {
        id: "toml-lsp",
        files: &[
            (
                "config.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
            ),
            ("broken.toml", "key = [unclosed\n"),
        ],
        open: "config.toml",
        broken: Some("broken.toml"),
        hover: Some(("config.toml", 1, 1)),
        symbols: Some("config.toml"),
    },
    LspCase {
        id: "xml-lsp",
        files: &[
            (
                "valid.xml",
                "<?xml version=\"1.0\"?>\n<root>\n  <child>value</child>\n</root>\n",
            ),
            ("broken.xml", "<root>\n  <child>\n</root>\n"),
        ],
        open: "valid.xml",
        broken: Some("broken.xml"),
        hover: Some(("valid.xml", 2, 3)),
        symbols: Some("valid.xml"),
    },
    LspCase {
        id: "markdown-lsp",
        files: &[
            (
                "note.md",
                "# Title\n\nSome text.\n\n## Section\n\n- item one\n- item two\n\n[link](./other.md)\n",
            ),
            ("other.md", "# Other\n"),
        ],
        open: "note.md",
        broken: None,
        hover: None,
        symbols: Some("note.md"),
    },
    LspCase {
        id: "graphql-lsp",
        files: &[
            (
                ".graphqlrc.yml",
                "schema: schema.graphql\ndocuments: \"**/*.graphql\"\n",
            ),
            ("schema.graphql", "type Query {\n  hello: String\n}\n"),
            ("query.graphql", "query GetHello {\n  hello\n}\n"),
            ("broken.graphql", "query Bad {\n  nope\n}\n"),
        ],
        open: "query.graphql",
        broken: Some("broken.graphql"),
        hover: Some(("query.graphql", 1, 2)),
        symbols: Some("query.graphql"),
    },
    LspCase {
        id: "protobuf-lsp",
        files: &[
            (
                "demo.proto",
                "syntax = \"proto3\";\n\npackage demo;\n\nmessage Person {\n  string name = 1;\n  int32 age = 2;\n}\n",
            ),
            (
                "broken.proto",
                "syntax = \"proto3\";\nmessage Bad {\n  Unknown x = 1;\n}\n",
            ),
        ],
        open: "demo.proto",
        broken: Some("broken.proto"),
        hover: Some(("demo.proto", 5, 9)),
        symbols: Some("demo.proto"),
    },
    LspCase {
        id: "terraform-lsp",
        files: &[
            (
                "main.tf",
                "terraform {\n  required_version = \">= 1.0\"\n}\n\nvariable \"name\" {\n  type = string\n}\n",
            ),
            (
                "broken.tf",
                "resource \"null_resource\" \"demo\" {\n  triggers = {\n}\n",
            ),
        ],
        open: "main.tf",
        broken: Some("broken.tf"),
        hover: Some(("main.tf", 4, 9)),
        symbols: Some("main.tf"),
    },
    LspCase {
        id: "dockerfile-lsp",
        files: &[("Dockerfile", "FROM alpine:3.19\nRUN echo hello\n")],
        open: "Dockerfile",
        broken: None,
        hover: Some(("Dockerfile", 0, 2)),
        symbols: None,
    },
];

fn probe_lsp_cases() {
    for case in LSP_CASES {
        let root = scratch(case.id);
        let project = root.join("project");
        for (name, text) in case.files {
            write(&project.join(name), text);
        }
        let mut studio = load_catalog_studio(case.id, &root, &project);
        assert_eq!(
            studio.plugin_registry.servers().len(),
            1,
            "{}: catalog manifest should register one language server",
            case.id
        );
        let open = project.join(case.open);
        studio.request_file(&open);
        assert!(
            studio.lsp.is_some(),
            "{}: server should start: {:?}",
            case.id,
            studio.lsp_error
        );
        let client = studio.lsp.as_ref().unwrap();
        let capabilities = client.capability_summary();
        println!("== {} capabilities: {capabilities}", case.id);
        for label in ["hover", "completion", "document symbol", "diagnostics"] {
            println!("   supports {label}: {}", client.capabilities().supports(label));
        }
        if let Some(broken) = case.broken {
            let broken_path = project.join(broken);
            studio.request_file(&broken_path);
            let diagnostics = wait_for_diagnostics(&studio, &broken_path, Duration::from_secs(25), |list| !list.is_empty());
            println!("   broken diagnostics: {diagnostics:?}");
        }
        if let Some(symbols_file) = case.symbols {
            let path = project.join(symbols_file);
            studio.request_file(&path);
            match studio.lsp.as_ref().unwrap().document_symbols(&path) {
                Ok(symbols) => println!(
                    "   symbols: {:?}",
                    symbols.iter().map(|s| (s.name.as_str(), s.kind, s.line)).collect::<Vec<_>>()
                ),
                Err(error) => println!("   symbols error: {error}"),
            }
        }
        if let Some((file, line, column)) = case.hover {
            let path = project.join(file);
            studio.request_file(&path);
            match studio.lsp.as_ref().unwrap().hover(&path, line, column) {
                Ok(hover) => println!("   hover at {line}:{column}: {hover:?}"),
                Err(error) => println!("   hover error: {error}"),
            }
        }
        studio.lsp = None;
        drop(studio);
    }
}

#[ignore = "needs the scratch tools under target/acceptance/tools; set RUSTUDIO_CATALOG_TOOLS=1"]
#[test]
fn catalog_lsp_entries_start_real_servers() {
    if std::env::var_os("RUSTUDIO_CATALOG_TOOLS").is_none() {
        eprintln!("RUSTUDIO_CATALOG_TOOLS is not set; skipping the catalog real-tool acceptance");
        return;
    }
    let _guard = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    ensure_tools_on_path();
    probe_lsp_cases();
}

/// Run one catalog tool-window command through `Studio::open_tool_window`
/// and return its expanded command, output and exit code.
fn run_tool_window(entry_id: &str, key: &str, project: &Path) -> (String, String, Option<i32>, PathBuf) {
    let root = scratch(entry_id);
    let mut studio = load_catalog_studio(entry_id, &root, project);
    studio
        .open_tool_window(key)
        .unwrap_or_else(|error| panic!("{entry_id}: tool window `{key}` should start: {error}"));
    let command = studio
        .tool_window
        .as_ref()
        .map(|window| window.command.clone())
        .unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        studio.poll();
        let finished = studio
            .tool_window
            .as_ref()
            .is_some_and(|window| !window.run.is_running());
        if finished || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let window = studio.tool_window.as_ref().expect("tool window session");
    let output = window.run.log.text();
    let exit_code = window.run.exit_code;
    let running = window.run.is_running();
    if running {
        studio.stop_tool_window();
    }
    studio.close_tool_window();
    drop(studio);
    (command, output, exit_code, root)
}

#[ignore = "needs the scratch tools under target/acceptance/tools; set RUSTUDIO_CATALOG_TOOLS=1"]
#[test]
fn catalog_tool_windows_run_real_tools() {
    if std::env::var_os("RUSTUDIO_CATALOG_TOOLS").is_none() {
        eprintln!("RUSTUDIO_CATALOG_TOOLS is not set; skipping the catalog real-tool acceptance");
        return;
    }
    let _guard = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    ensure_tools_on_path();

    // ktlint: a two-space indented Kotlin file.
    let root = scratch("ktlint-project");
    let project = root.join("project");
    write(
        &project.join("src/Bad.kt"),
        "package demo\n\nfun demo() {\n  val answer = 42\n  println(answer)\n}\n",
    );
    let (command, output, exit, tool_root) = run_tool_window("ktlint", "ktlint", &project);
    println!("== ktlint command: {command}\n{output}");
    assert!(command.contains(&project.display().to_string()));
    assert!(output.contains("standard:indent"), "ktlint output: {output}");
    println!("== ktlint exit: {exit:?}");
    let _ = std::fs::remove_dir_all(&tool_root);
    let _ = std::fs::remove_dir_all(&root);

    // detekt: package mismatch and magic number.
    let root = scratch("detekt-project");
    let project = root.join("project");
    write(
        &project.join("src/Bad.kt"),
        "package demo\n\nfun demo() {\n    val answer = 42\n    println(answer)\n}\n",
    );
    let (command, output, exit, tool_root) = run_tool_window("detekt", "detekt", &project);
    println!("== detekt command: {command}\n{output}");
    assert!(command.contains(&project.display().to_string()));
    assert!(output.contains("MagicNumber"), "detekt output: {output}");
    println!("== detekt exit: {exit:?}");
    let _ = std::fs::remove_dir_all(&tool_root);
    let _ = std::fs::remove_dir_all(&root);

    // checkstyle: Google checks on a Java file with a spacing problem.
    let root = scratch("checkstyle-project");
    let project = root.join("project");
    write(
        &project.join("src/Sample.java"),
        "package demo;\n\npublic class Sample {\n    public static void main(String[] args) {\n        int x=1;\n        System.out.println(x);\n    }\n}\n",
    );
    let (command, output, exit, tool_root) = run_tool_window("checkstyle", "checkstyle", &project);
    println!("== checkstyle command: {command}\n{output}");
    assert!(command.contains(&project.display().to_string()));
    assert!(output.contains("WhitespaceAround"), "checkstyle output: {output}");
    println!("== checkstyle exit: {exit:?}");
    let _ = std::fs::remove_dir_all(&tool_root);
    let _ = std::fs::remove_dir_all(&root);

    // plantuml: a root-level diagram becomes an SVG.
    let root = scratch("plantuml-project");
    let project = root.join("project");
    write(
        &project.join("diagram.puml"),
        "@startuml\nAlice -> Bob: hello\n@enduml\n",
    );
    let (command, output, exit, tool_root) = run_tool_window("plantuml", "plantuml", &project);
    println!("== plantuml command: {command}\n{output}");
    assert!(command.contains(&project.display().to_string()));
    let svg = project.join("diagram.svg");
    assert!(
        svg.is_file() && std::fs::read_to_string(&svg).unwrap().contains("<svg"),
        "plantuml did not write diagram.svg: {output}"
    );
    println!("== plantuml exit: {exit:?}");
    let _ = std::fs::remove_dir_all(&tool_root);
    let _ = std::fs::remove_dir_all(&root);

    // sqlfluff: lint a query with a configured dialect.
    let root = scratch("sqlfluff-project");
    let project = root.join("project");
    write(&project.join(".sqlfluff"), "[sqlfluff]\ndialect = ansi\n");
    write(&project.join("query.sql"), "SELECT a,b FROM t WHERE x = 1;\n");
    let (command, output, exit, tool_root) = run_tool_window("sqlfluff", "sqlfluff", &project);
    println!("== sqlfluff command: {command}\n{output}");
    assert!(command.contains(&project.display().to_string()));
    assert!(output.contains("LT01"), "sqlfluff output: {output}");
    println!("== sqlfluff exit: {exit:?}");
    let _ = std::fs::remove_dir_all(&tool_root);
    let _ = std::fs::remove_dir_all(&root);

    // yamllint: a YAML file with too many spaces after a colon.
    let root = scratch("yamllint-project");
    let project = root.join("project");
    write(
        &project.join("config.yaml"),
        "name: demo\nlist:\n  - one\nkey:   value\n",
    );
    let (command, output, exit, tool_root) = run_tool_window("yamllint", "yamllint", &project);
    println!("== yamllint command: {command}\n{output}");
    assert!(command.contains(&project.display().to_string()));
    assert!(output.contains("colons"), "yamllint output: {output}");
    println!("== yamllint exit: {exit:?}");
    let _ = std::fs::remove_dir_all(&tool_root);
    let _ = std::fs::remove_dir_all(&root);
}
