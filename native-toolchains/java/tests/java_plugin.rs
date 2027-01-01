//! Integration tests for the Java + Android plugin crate.

use rstudio_java_plugin::server::{Language, NativeLspServer};
use rstudio_java_plugin::java;

const MAIN: &str = include_str!("../fixtures/MainActivity.java");
const MALFORMED: &str = include_str!("../fixtures/Malformed.java");

#[test]
fn main_fixture_symbols_and_hover() {
    let parsed = java::parser::parse(MAIN);
    let symbols = java::symbols(&parsed);
    let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"MainActivity"), "missing MainActivity in {names:?}");
    assert!(names.contains(&"title"), "missing title in {names:?}");
    assert!(names.contains(&"onCreate"), "missing onCreate in {names:?}");
    assert!(names.contains(&"android.os.Bundle"), "missing import in {names:?}");
}

#[test]
fn malformed_fixture_reports_diagnostics() {
    let parsed = java::parser::parse(MALFORMED);
    assert!(!parsed.diagnostics.is_empty(), "expected at least one diagnostic");
}

#[test]
fn lsp_round_trip_on_main_fixture() {
    let mut server = NativeLspServer::new();
    let uri = "file:///app/MainActivity.java";
    let open = server.handle_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": uri,
                "languageId": "java",
                "version": 1,
                "text": MAIN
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
    assert!(names.contains(&"MainActivity"));

    let hover = server.handle_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "textDocument/hover",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": 6, "character": 13 }
        }
    }));
    assert!(hover[0]["result"]["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("MainActivity"));
}

#[test]
fn language_detection_for_java_uris() {
    assert_eq!(Language::detect(None, "file:///app/MainActivity.java"), Some(Language::Java));
    assert_eq!(Language::detect(Some("java"), "file:///app/a.txt"), Some(Language::Java));
}
