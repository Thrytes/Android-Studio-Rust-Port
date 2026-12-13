//! Integration test for the LSP boundary, driven by `fake-lsp` (the JVM-free
//! stand-in). Proves the client handshake, document sync, diagnostic delivery
//! and definition round trip without needing kotlin-lsp installed.

use rstudio::lsp::{LspClient, Severity};
use std::process::Command;
use std::time::{Duration, Instant};

fn unique_dir() -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rust-studio-lsp-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn diagnostics_and_definition_roundtrip() {
    let root = unique_dir();
    let command = Command::new(env!("CARGO_BIN_EXE_fake-lsp"));
    let client = LspClient::start(command, &root).expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    let text = "fun main() {\n    missing()\n}\n";
    client.did_open(&file, "kotlin", text).unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut diagnostics = Vec::new();
    while Instant::now() < deadline {
        diagnostics = client.diagnostics_for(&file);
        if !diagnostics.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(diagnostics.len(), 1, "expected one published diagnostic");
    assert_eq!(diagnostics[0].line, 1);
    assert_eq!(diagnostics[0].severity, Severity::Error);
    assert!(diagnostics[0].message.contains("missing"));

    let locations = client.definition(&file, 1, 4).unwrap();
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].line, 0);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn hover_references_and_formatting_roundtrip() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    let text = "fun  main() {\n}\n";
    client.did_open(&file, "kotlin", text).unwrap();

    let hover = client.hover(&file, 0, 4).unwrap().expect("hover contents");
    assert!(hover.contains("hover: fun  main() {"));

    let references = client.references(&file, 0, 4, true).unwrap();
    assert_eq!(references.len(), 1);

    let edits = client.formatting(&file).unwrap();
    assert_eq!(edits.len(), 1);
    let formatted = rstudio::lsp::apply_text_edits(text, &edits).unwrap();
    assert_eq!(formatted, "fun main() {\n}\n");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn completion_items_roundtrip() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    client
        .did_open(&file, "kotlin", "fun  main() {\n}\n")
        .unwrap();
    let items = client.completion(&file, 0, 5).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].label, "missing");

    let text = "fun  m";
    let (new_text, caret) =
        rstudio::lsp::apply_completion(text, text.chars().count(), &items[1]).unwrap();
    assert_eq!(new_text, "fun  main()");
    assert_eq!(caret, "fun  main()".chars().count());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn code_actions_return_workspace_edit() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    let text = "fun main() {\n}\n";
    client.did_open(&file, "kotlin", text).unwrap();
    let actions = client.code_actions(&file, 0, 4, &[]).unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "Replace with main()");

    let edit = actions[0].edit.as_ref().unwrap();
    let (path, edits) = &edit.changes[0];
    assert_eq!(path, &file);
    let new_text = rstudio::lsp::apply_text_edits(text, edits).unwrap();
    assert_eq!(new_text, "main main() {\n}\n");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn rename_returns_workspace_edit() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    let text = "fun main() {\n}\n";
    client.did_open(&file, "kotlin", text).unwrap();
    let edit = client.rename(&file, 0, 0, "entry").unwrap().unwrap();
    let (path, edits) = &edit.changes[0];
    assert_eq!(path, &file);
    assert_eq!(
        rstudio::lsp::apply_text_edits(text, edits).unwrap(),
        "entry main() {\n}\n"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn signature_help_returns_active_overload() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    client.did_open(&file, "kotlin", "missing()\n").unwrap();
    let help = client.signature_help(&file, 0, 8).unwrap().unwrap();
    assert_eq!(help.signatures.len(), 2);
    assert_eq!(help.active_signature, 0);
    assert_eq!(help.active_parameter, Some(0));
    assert!(help.signatures[0].contains("count: Int"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn did_change_updates_server_document() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    client.did_open(&file, "kotlin", "fun one()\n").unwrap();
    client.did_change(&file, "fun two()\n").unwrap();
    let hover = client.hover(&file, 0, 4).unwrap().unwrap();
    assert!(hover.contains("fun two()"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn configuration_change_reaches_the_server() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    // The same payload a variant switch sends: the active source roots and
    // classpath. The server must receive it verbatim.
    let settings = serde_json::json!({
        "kotlin": {
            "variant": "proDebug",
            "module": ":app",
            "sourceRoots": ["file:///D:/app/src/pro/java"],
            "classpath": ["file:///D:/app/build/intermediates/javac/proDebug/classes"]
        }
    });
    client.did_change_configuration(settings.clone()).unwrap();
    let seen = client
        .request(
            "rustStudio/configuration",
            serde_json::json!({}),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(seen, settings);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn document_and_workspace_symbols() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    client
        .did_open(&file, "kotlin", "class Sample {\n fun main() {}\n}\n")
        .unwrap();

    let symbols = client.document_symbols(&file).unwrap();
    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].name, "Sample");
    assert_eq!(symbols[0].line, 0);
    assert_eq!(symbols[0].children[0].name, "main()");
    let items = rstudio::structure::from_lsp_symbols(&symbols);
    assert_eq!(items[0].line, 1);
    assert_eq!(items[1].depth, 1);

    let infos = client.workspace_symbols("main").unwrap();
    assert_eq!(infos.len(), 1);
    assert!(infos[0].name.contains("main"));
    assert_eq!(infos[0].location.path, file);

    let _ = std::fs::remove_dir_all(&root);
}
