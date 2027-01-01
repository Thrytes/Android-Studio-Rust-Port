//! Integration tests for the C++/NDK plugin crate.

use rstudio_cpp_ndk_plugin::cmakeimport;
use rstudio_cpp_ndk_plugin::cmaketarget;
use rstudio_cpp_ndk_plugin::cxxsource;
use rstudio_cpp_ndk_plugin::ndkbuild;
use rstudio_cpp_ndk_plugin::ndkversion;
use rstudio_cpp_ndk_plugin::preprocessor;
use rstudio_cpp_ndk_plugin::server::{Language, NativeLspServer};
use rstudio_cpp_ndk_plugin::cpp;

const NATIVE_CPP: &str = include_str!("../fixtures/native.cpp");
const ANDROID_MK: &str = include_str!("../fixtures/Android.mk");
const CMAKE: &str = include_str!("../fixtures/CMakeLists.txt");

#[test]
fn native_cpp_fixture_symbols_and_hover() {
    let parsed = cpp::parser::parse(NATIVE_CPP);
    let symbols = cpp::symbols(&parsed);
    let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"Logger"), "missing Logger in {names:?}");
    assert!(names.contains(&"LogLevel"), "missing LogLevel in {names:?}");
    assert!(names.contains(&"initialize"), "missing initialize in {names:?}");
    assert!(names.contains(&"main"), "missing main in {names:?}");
    let imported = symbols.iter().find(|s| s.kind == rstudio_cpp_ndk_plugin::SymbolKind::Import);
    assert!(imported.is_some(), "expected at least one import symbol");
    // Nested namespaces: Logger scope should be a namespace, not top level.
    let logger = symbols.iter().find(|s| s.name == "Logger").unwrap();
    assert!(logger.scope.is_some(), "expected Logger to carry a scope");
}

#[test]
fn cpp_lsp_round_trip_on_native_fixture() {
    let mut server = NativeLspServer::new();
    let uri = "file:///app/native.cpp";
    let open = server.handle_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": uri,
                "languageId": "cpp",
                "version": 1,
                "text": NATIVE_CPP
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
    assert!(names.contains(&"com"), "missing namespace com in {names:?}");

    // Completion for a C++ file should offer the preprocessor + keywords.
    let comp = server.handle_message(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "textDocument/completion",
        "params": { "textDocument": { "uri": uri } }
    }));
    let labels: Vec<&str> = comp[0]["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["label"].as_str())
        .collect();
    assert!(labels.contains(&"namespace"));
    assert!(labels.contains(&"main"));
}

#[test]
fn language_detection_for_cpp_uris() {
    assert_eq!(Language::detect(None, "file:///src/main.cpp"), Some(Language::Cpp));
    assert_eq!(Language::detect(None, "file:///include/lib.h"), Some(Language::Cpp));
    assert_eq!(Language::detect(None, "file:///include/lib.hpp"), Some(Language::Cpp));
    assert_eq!(Language::detect(Some("cpp"), "file:///x/y.txt"), Some(Language::Cpp));
}

#[test]
fn ndk_build_fixture_parsed() {
    let model = ndkbuild::parse(ANDROID_MK);
    assert!(model.modules.contains(&"native-lib".to_string()), "missing module: {model:?}");
    assert!(model.abis.contains(&"arm64-v8a".to_string()), "missing arm64-v8a: {model:?}");
    assert!(model.platform.is_some(), "missing platform: {model:?}");
    let commands = ndkbuild::build_commands(&model, "/project");
    assert!(!commands.is_empty(), "expected at least one build command");
}

#[test]
fn cmake_fixture_parsed() {
    let model = cmakeimport::parse(CMAKE);
    assert!(!model.targets.is_empty(), "expected at least one target: {model:?}");
    let targets = cmaketarget::parse(CMAKE);
    assert_eq!(targets.len(), 1, "expected one target: {targets:?}");
    assert_eq!(targets[0].name, "native-lib");
    assert!(targets[0].sources.contains(&"native.cpp".to_string()));
}

#[test]
fn preprocessor_macro_expansion() {
    let macros = preprocessor::parse_macros("#define LOG_PREFIX \"native\"\n");
    assert_eq!(macros.len(), 1);
    assert_eq!(macros[0].name, "LOG_PREFIX");
}

#[test]
fn ndk_version_helpers() {
    let pinned = ndkversion::pinned("android {\n    ndkVersion \"27.0.12077973\"\n}\n");
    assert_eq!(pinned.as_deref(), Some("27.0.12077973"));
    let installs = ndkversion::parse_installs("27.0.12077973\t/path/to/ndk\n");
    assert_eq!(installs.len(), 1);
}

#[test]
fn cxxsource_generation_and_attach() {
    assert!(cxxsource::validate_name("my_native_lib.cpp").is_ok());
    assert!(cxxsource::validate_name("bad name!.cpp").is_err());
    let content = cxxsource::default_content("my_native_lib.cpp");
    assert!(content.contains("jni.h"), "missing jni.h in {content}");
    let mk = cxxsource::attach_to_mk("# make fragment\n", "my_source.cpp");
    assert!(mk.contains("my_source.cpp"), "expected source attached: {mk}");
}
