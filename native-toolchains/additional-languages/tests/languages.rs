//! Integration tests for the shared additional-languages service.

use rstudio_lang_lsp::engine;
use rstudio_lang_lsp::languages::{find_by_id, registry, PLUGINS};
use rstudio_lang_lsp::server::LanguageServer;
use rstudio_lang_lsp::types::position_to_byte;
use serde_json::{json, Value};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

fn fixture_text(lang: &rstudio_lang_lsp::languages::LanguageConfig) -> String {
    for ext in lang.extensions {
        let path = fixtures_dir().join(format!("{}.{}", lang.id, ext));
        if path.is_file() {
            return std::fs::read_to_string(path).unwrap();
        }
    }
    panic!("missing fixture for {}", lang.id);
}

#[test]
fn every_language_fixture_parses_cleanly_with_symbols() {
    for lang in registry() {
        let text = fixture_text(lang);
        let symbols = engine::symbols(lang, &text);
        assert!(!symbols.is_empty(), "{}: fixture produced no symbols", lang.id);
        let diagnostics = engine::diagnostics(lang, &text);
        let errors: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.severity == 1)
            .map(|d| d.message.clone())
            .collect();
        assert!(errors.is_empty(), "{}: valid fixture reported errors: {errors:?}", lang.id);
    }
}

#[test]
fn malformed_input_reports_diagnostics_for_every_profile() {
    for lang in registry() {
        let diagnostics = if lang.check_balanced {
            engine::diagnostics(lang, "(\n")
        } else if !lang.strings.is_empty() {
            let quote = lang.strings[0];
            engine::diagnostics(lang, &format!("{quote}unterminated"))
        } else {
            engine::diagnostics(lang, "Title\n===\n")
        };
        assert!(!diagnostics.is_empty(), "{}: malformed input produced no diagnostics", lang.id);
    }
}

#[test]
fn unicode_hover_completion_navigation_and_formatting() {
    let lang = find_by_id("python").unwrap();
    let text = "# 🚀\ndef greet(name: str) -> str:\n    return name  \n";
    let symbol = &engine::symbols(lang, text)[0];
    assert_eq!(symbol.name, "greet");
    let byte = position_to_byte(text, symbol.range.start).unwrap();
    let hover = engine::hover(lang, text, byte).unwrap();
    assert!(hover.contains("declaration"), "{hover}");
    assert!(engine::completion(lang, text, byte).iter().any(|i| i.label == "greet"));
    assert_eq!(engine::definition(lang, text, byte), Some(symbol.range));
    assert_eq!(engine::references(lang, text, byte), vec![symbol.range]);
    let formatted = engine::format(text).unwrap();
    assert!(formatted.ends_with("return name\n"));
    assert!(!formatted.lines().any(|l| l.ends_with(' ')));
    assert_eq!(engine::format(&formatted).unwrap(), formatted);
}

#[test]
fn every_language_supports_hover_completion_definition_references() {
    for lang in registry() {
        let text = fixture_text(lang);
        let symbols = engine::symbols(lang, &text);
        let symbol = symbols
            .iter()
            .find(|symbol| !symbol.name.contains(char::is_whitespace))
            .unwrap_or(&symbols[0]);
        let byte = position_to_byte(&text, symbol.range.start).unwrap();
        let end_byte = position_to_byte(&text, symbol.range.end).unwrap();
        let hover = engine::hover(lang, &text, byte)
            .unwrap_or_else(|| panic!("{}: no hover at symbol {}", lang.id, symbol.name));
        assert!(hover.contains("declaration") || hover.contains("keyword"), "{}: {hover}", lang.id);
        assert!(
            engine::completion(lang, &text, end_byte).iter().any(|item| item.label == symbol.name),
            "{}: completion omitted {}",
            lang.id,
            symbol.name
        );
        assert!(engine::definition(lang, &text, byte).is_some(), "{}: no definition", lang.id);
        assert!(!engine::references(lang, &text, byte).is_empty(), "{}: no references", lang.id);
        assert!(!engine::tokenize(lang, &text).is_empty(), "{}: no tokens", lang.id);
    }
}

#[test]
fn rst_title_underline_warning() {
    let rst = find_by_id("rst").unwrap();
    let diagnostics = engine::diagnostics(rst, "Title\n===\n");
    assert!(diagnostics.iter().any(|d| d.message.contains("underline")));
}

#[test]
fn server_handles_multiple_documents_incremental_edits_and_versions() {
    let mut server = LanguageServer::new();
    let init = server
        .handle_message(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}))
        .unwrap();
    assert_eq!(init["result"]["capabilities"]["textDocumentSync"], 2);
    assert_eq!(init["result"]["serverInfo"]["name"], "rstudio-lang-lsp");

    for (uri, lang, text) in [
        ("file:///a.nim", "nim", "proc alpha() = discard\n"),
        ("file:///b.zig", "zig", "pub fn beta() void {}\n"),
    ] {
        let published = server
            .handle_message(&json!({
                "jsonrpc": "2.0", "method": "textDocument/didOpen",
                "params": {"textDocument": {"uri": uri, "languageId": lang, "version": 1, "text": text}}
            }))
            .unwrap();
        assert_eq!(published["method"], "textDocument/publishDiagnostics");
    }

    // Incremental edit in one document includes a Unicode prefix.
    server
        .handle_message(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": "file:///a.nim", "version": 2},
                "contentChanges": [
                    {"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "text": "# café\n"},
                    {"range": {"start": {"line": 1, "character": 5}, "end": {"line": 1, "character": 10}}, "text": "gamma"}
                ]
            }
        }))
        .unwrap();
    let syms = server
        .handle_message(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/documentSymbol",
            "params": {"textDocument": {"uri": "file:///a.nim"}}
        }))
        .unwrap();
    assert_eq!(syms["result"][0]["name"], "gamma");
    let other = server
        .handle_message(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "textDocument/documentSymbol",
            "params": {"textDocument": {"uri": "file:///b.zig"}}
        }))
        .unwrap();
    assert_eq!(other["result"][0]["name"], "beta");

    // Stale version must not regress the buffer.
    assert!(server
        .handle_message(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": {"textDocument": {"uri": "file:///a.nim", "version": 1}, "contentChanges": [{"text": "junk"}]}
        }))
        .is_none());

    let ws = server
        .handle_message(&json!({"jsonrpc": "2.0", "id": 4, "method": "workspace/symbol", "params": {"query": "gam"}}))
        .unwrap();
    assert_eq!(ws["result"][0]["name"], "gamma");

    let closed = server
        .handle_message(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didClose",
            "params": {"textDocument": {"uri": "file:///a.nim"}}
        }))
        .unwrap();
    assert_eq!(closed["params"]["diagnostics"], json!([]));
    let unknown = server
        .handle_message(&json!({"jsonrpc": "2.0", "id": 9, "method": "textDocument/unknown", "params": {}}))
        .unwrap();
    assert_eq!(unknown["error"]["code"], -32601);
}

#[test]
fn manifests_cover_all_plugins_and_include_grammar_rows() {
    for spec in PLUGINS {
        let manifest = rstudio_lang_lsp::plugin_manifest(spec);
        assert!(manifest.contains(&format!("id = \"{}\"", spec.catalog_id)));
        assert!(manifest.contains("api = 305"));
        assert!(manifest.contains("command = \"rstudio-lang-lsp\""));
        for lang_id in spec.languages {
            let lang = find_by_id(lang_id).unwrap();
            assert!(manifest.contains(&format!("[contributes.lsp.{lang_id}]")));
            for ext in lang.extensions {
                assert!(manifest.contains(&format!("{ext} = \"{lang_id}\"")));
                assert!(manifest.contains(&format!("[contributes.grammars.{ext}]")));
            }
        }
    }
    assert!(rstudio_lang_lsp::self_check().ok);
}

fn write_frame(stdin: &mut impl Write, message: &Value) {
    let body = serde_json::to_vec(message).unwrap();
    write!(stdin, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
    stdin.write_all(&body).unwrap();
    stdin.flush().unwrap();
}

#[test]
fn binary_starts_serves_lsp_and_shuts_down() {
    let exe = env!("CARGO_BIN_EXE_rstudio-lang-lsp");
    let version = Command::new(exe).arg("--version").output().unwrap();
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains("languages:"));
    let started = Instant::now();
    let mut child = Command::new(exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    write_frame(&mut stdin, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
    let init = rstudio_lang_lsp::protocol::read_message(&mut reader).unwrap().unwrap().unwrap();
    let elapsed = started.elapsed();
    assert_eq!(init["result"]["serverInfo"]["name"], "rstudio-lang-lsp");
    assert!(elapsed.as_millis() < 2000, "startup took {elapsed:?}");
    write_frame(&mut stdin, &json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": {"textDocument": {"uri": "file:///x.hs", "languageId": "haskell", "version": 1, "text": "greet :: String -> String\ngreet x = x\n"}}
    }));
    let diag = rstudio_lang_lsp::protocol::read_message(&mut reader).unwrap().unwrap().unwrap();
    assert_eq!(diag["method"], "textDocument/publishDiagnostics");
    write_frame(&mut stdin, &json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null}));
    let shutdown = rstudio_lang_lsp::protocol::read_message(&mut reader).unwrap().unwrap().unwrap();
    assert!(shutdown["result"].is_null());
    write_frame(&mut stdin, &json!({"jsonrpc": "2.0", "method": "exit", "params": null}));
    let status = child.wait().unwrap();
    assert!(status.success());
}
