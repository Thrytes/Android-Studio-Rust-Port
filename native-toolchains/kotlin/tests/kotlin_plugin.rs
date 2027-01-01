//! Integration tests for the Kotlin + Compose plugin crate.
//!
//! These tests exercise the plugin's facade: the analysis layer, the LSP
//! server and the incremental-edit path over the bundled fixtures.

use rstudio_kotlin_plugin::server::{Language, NativeLspServer};
use rstudio_kotlin_plugin::kotlin;

const COMPOSABLE: &str = include_str!("../fixtures/Composable.kt");
const MALFORMED: &str = include_str!("../fixtures/Malformed.kt");

#[test]
fn composable_fixture_symbols_and_hover() {
    let parsed = kotlin::parser::parse(COMPOSABLE);
    let symbols = kotlin::symbols(&parsed);
    let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"Greeting"), "missing Greeting in {names:?}");
    assert!(names.contains(&"GreetingPreview"), "missing GreetingPreview in {names:?}");
    assert!(names.contains(&"MainActivity"), "missing MainActivity in {names:?}");
    assert!(names.contains(&"android.os.Bundle"), "missing import in {names:?}");
}

#[test]
fn malformed_fixture_reports_diagnostics() {
    let parsed = kotlin::parser::parse(MALFORMED);
    assert!(!parsed.diagnostics.is_empty(), "expected at least one diagnostic");
}

#[test]
fn lsp_round_trip_on_composable_fixture() {
    let mut server = NativeLspServer::new();
    let uri = "file:///app/Composable.kt";
    let open = server.handle_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": uri,
                "languageId": "kotlin",
                "version": 1,
                "text": COMPOSABLE
            }
        }
    }));
    assert_eq!(open.len(), 1);
    assert_eq!(open[0]["method"], "textDocument/publishDiagnostics");

    let symbols = server.handle_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "textDocument/documentSymbol",
        "params": { "textDocument": { "uri": uri } }
    }));
    let names: Vec<&str> = symbols[0]["result"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["name"].as_str())
        .collect();
    assert!(names.contains(&"Greeting"));
    assert!(names.contains(&"MainActivity"));

    // Code lens: the @Composable and @Preview lines should produce lenses.
    let lenses = server.handle_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "textDocument/codeLens",
        "params": { "textDocument": { "uri": uri } }
    }));
    let lens_count = lenses[0]["result"].as_array().map(|a| a.len()).unwrap_or(0);
    assert!(lens_count >= 2, "expected at least 2 lenses, got {lens_count}");
}

#[test]
fn incremental_did_change_applies_ranged_edit() {
    let mut server = NativeLspServer::new();
    let uri = "file:///app/Edit.kt";
    let src = "package com.example\n\nfun hello() {\n  println(\"hi\")\n}\n";
    server.handle_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": uri,
                "languageId": "kotlin",
                "version": 1,
                "text": src
            }
        }
    }));

    // Replace the body line `println("hi")` with `println("yo")`.
    let edit = server.handle_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [{
                "range": {
                    "start": { "line": 3, "character": 2 },
                    "end": { "line": 3, "character": 21 }
                },
                "text": "println(\"yo\")"
            }]
        }
    }));
    assert_eq!(edit.len(), 1);

    let doc = server.document(uri).expect("document should be open");
    assert!(doc.source.text().contains("yo"), "edit not applied: {}", doc.source.text());
}

#[test]
fn language_detection_for_kt_uris() {
    assert_eq!(Language::detect(None, "file:///app/a.kt"), Some(Language::Kotlin));
    assert_eq!(Language::detect(None, "file:///app/a.kts"), Some(Language::Kotlin));
    assert_eq!(Language::detect(Some("kotlin"), "file:///app/a.txt"), Some(Language::Kotlin));
}
