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
fn stale_publish_diagnostics_do_not_overwrite_newer_results() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");
    let file = root.join("Sample.kt");
    let uri = rstudio::lsp::path_to_uri(&file);

    client
        .did_open(&file, "kotlin", "fun main() {\n    missing()\n}\n")
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.diagnostics_for(&file).is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(client.diagnostics_for(&file).len(), 1);

    // The clean edit is version 2; the server publishes an empty list for it.
    client.did_change(&file, "fun main() {\n}\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !client.diagnostics_for(&file).is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        client.diagnostics_for(&file).is_empty(),
        "the clean edit did not clear the diagnostic"
    );

    // A late publish for version 1 must not bring the old diagnostic back.
    client
        .request(
            "rustStudio/publishVersioned",
            serde_json::json!({"uri": uri, "version": 1, "message": "stale result"}),
            Duration::from_secs(5),
        )
        .unwrap();
    assert!(
        client.diagnostics_for(&file).is_empty(),
        "a stale version overwrote newer diagnostics: {:?}",
        client.diagnostics_for(&file)
    );

    // A publish for the current version is accepted.
    client
        .request(
            "rustStudio/publishVersioned",
            serde_json::json!({"uri": uri, "version": 2, "message": "fresh result"}),
            Duration::from_secs(5),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.diagnostics_for(&file).is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(client.diagnostics_for(&file).len(), 1);
    assert_eq!(client.diagnostics_for(&file)[0].message, "fresh result");

    // Closing the document drops its cached diagnostics.
    client.did_close(&file).unwrap();
    assert!(
        client.diagnostics_for(&file).is_empty(),
        "diagnostics survived didClose"
    );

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

#[test]
fn range_formatting_sends_utf16_selection() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    // The emoji is one character but two UTF-16 code units, so character
    // offsets after it differ from the LSP positions the server must receive.
    let text = "val e = \"😀\"; val first = 1\nval second = 2\n";
    client.did_open(&file, "kotlin", text).unwrap();

    let char_offset = |needle: &str| -> usize {
        let byte = text.find(needle).expect("needle in text");
        text[..byte].chars().count()
    };
    let start = char_offset("first");
    let end = text.chars().count() - 1; // just before the final newline
    assert_eq!(start, 17, "character offset of the selection");

    let edits = client.range_formatting(&file, text, start, end).unwrap();
    assert_eq!(edits.len(), 1);

    let first_line = text.lines().next().unwrap();
    let width: usize = first_line.chars().map(char::len_utf16).sum();
    assert_eq!((edits[0].start_line, edits[0].start_col), (0, 0));
    assert_eq!((edits[0].end_line, edits[0].end_col), (0, width));
    assert_eq!(edits[0].new_text, format!("    {first_line}"));
    assert_eq!(
        rstudio::lsp::apply_text_edits(text, &edits).unwrap(),
        text.replacen(first_line, &format!("    {first_line}"), 1)
    );

    // The server saw UTF-16 columns (18 = 17 characters + the emoji's extra
    // unit), not the raw character offsets.
    let seen = client
        .request(
            "rustStudio/lastRangeFormatting",
            serde_json::json!({}),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(seen["start"]["line"], 0);
    assert_eq!(seen["start"]["character"], 18);
    assert_eq!(seen["end"]["line"], 1);
    assert_eq!(seen["end"]["character"], 14);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stale_diagnostics_disappear_after_the_fix() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let file = root.join("Sample.kt");
    client
        .did_open(&file, "kotlin", "fun main() {\n    missing()\n}\n")
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.diagnostics_for(&file).is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(client.diagnostics_for(&file).len(), 1);

    // Repair the call: the server republishes an empty list and the old
    // error must not survive.
    client
        .did_change(&file, "fun main() {\n    1 + 1\n}\n")
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !client.diagnostics_for(&file).is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        client.diagnostics_for(&file).is_empty(),
        "the fixed file still shows the old error"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn capabilities_reflect_the_server_advertisement() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    let capabilities = client.capabilities();
    assert_eq!(capabilities.sync_kind(), 1);
    for advertised in [
        "hover",
        "definition",
        "references",
        "document formatting",
        "range formatting",
    ] {
        assert!(
            capabilities.supports(advertised),
            "fake-lsp advertised {advertised}"
        );
    }
    // fake-lsp answers these but never advertised them, so the provider
    // display must not promise them.
    for unadvertised in ["rename", "completion", "code action"] {
        assert!(
            !capabilities.supports(unadvertised),
            "fake-lsp did not advertise {unadvertised}"
        );
    }
    assert_eq!(
        client.capability_summary(),
        "definition, document formatting, full sync, hover, range formatting, references"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn killed_server_wakes_a_pending_request_and_a_restart_works() {
    let root = unique_dir();
    let mut client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    // The request is in flight when the helper dies: it must fail on the
    // exit, not sit in the timeout.
    let started = Instant::now();
    let result = client.request(
        "rustStudio/crash",
        serde_json::json!({}),
        Duration::from_secs(10),
    );
    assert!(result.is_err(), "a dead server cannot answer");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the pending request wakes on exit instead of waiting for its timeout"
    );
    // The pipe closes slightly before the process is reaped; poll briefly.
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.is_running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !client.is_running(),
        "the killed server is reported as gone"
    );

    // Resume: a fresh client for the same root answers again.
    let restarted = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should restart");
    let file = root.join("Sample.kt");
    restarted.did_open(&file, "kotlin", "fun main()\n").unwrap();
    let hover = restarted
        .hover(&file, 0, 4)
        .unwrap()
        .expect("hover contents");
    assert!(hover.contains("fun main()"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_late_reply_cannot_corrupt_the_next_request() {
    let root = unique_dir();
    let client = LspClient::start(Command::new(env!("CARGO_BIN_EXE_fake-lsp")), &root)
        .expect("fake-lsp should start");

    // The reply arrives long after this request gave up.
    let timed_out = client.request(
        "rustStudio/echoAfter",
        serde_json::json!({"delayMs": 300, "value": "stale"}),
        Duration::from_millis(50),
    );
    assert!(timed_out.is_err(), "the request times out");

    // The server is still busy with the stale request; the next one must get
    // its own reply, never the late one.
    let fresh = client
        .request(
            "rustStudio/echoAfter",
            serde_json::json!({"delayMs": 0, "value": "fresh"}),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(fresh, serde_json::json!("fresh"));

    let _ = std::fs::remove_dir_all(&root);
}
