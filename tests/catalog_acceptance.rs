//! Catalog acceptance: deterministic checks, a reusable inventory report and
//! opt-in real-tool acceptance for the 200-entry catalog (2026-12-27).
//!
//! Default (deterministic, offline) tests check LSP fixtures, filetype routing,
//! manifest validity, metadata and write:
//! - `target/acceptance/catalog-inventory.json` + `.md` (every catalog entry).
//!
//! The ignored opt-in test starts real language servers and runs real CLI
//! tools through Rust Studio's production plugin paths (`Studio` + LSP client
//! + `open_tool_window`). It records per-step results (init, diagnostics,
//! completion, hover, navigation, symbols, formatting, shutdown), respects
//! capability negotiation, marks missing executables as Blocked and writes:
//! - `target/acceptance/catalog-acceptance.json` + `.md`.
//!
//! Scratch tools are installed under `target/acceptance/tools` (D: drive,
//! never globally); pip scripts need `PYTHONPATH` pointing at
//! `target/acceptance/tools/py/Lib/site-packages` (set by the harness). Opt in:
//!
//! ```powershell
//! $env:RUSTUDIO_CATALOG_TOOLS = '1'
//! cargo test --locked --offline --test catalog_acceptance -- --ignored --nocapture --test-threads=1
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

/// Write `entry_id`'s catalog manifest into a scratch `APPDATA` registry and
/// load it into a Studio for `project`.
fn load_catalog_studio(entry_id: &str, root: &Path, project: &Path) -> Studio {
    let appdata = root.join("appdata");
    let entry = plugincatalog::entry(entry_id)
        .unwrap_or_else(|| panic!("catalog entry `{entry_id}` exists"));
    let plugin = appdata.join("RustStudio").join("plugins").join(entry_id);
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

/// One small representative fixture for every catalog language server.
/// Deterministic tests below check completeness, filetype routing and manifest
/// validity without starting any external process or using the network.
const LSP_FIXTURES: &[(&str, &str, &str)] = &[
    ("dart-flutter", "main.dart", "void main() {\n  print('hi');\n}\n"),
    ("python-lsp", "main.py", "def greet(name):\n    return 'hi ' + name\n"),
    ("typescript-lsp", "index.ts", "export function add(a: number, b: number): number {\n  return a + b;\n}\n"),
    ("gopls", "main.go", "package main\n\nfunc main() {\n\tprintln(\"hi\")\n}\n"),
    ("rust-analyzer", "main.rs", "fn main() {\n    println!(\"hi\");\n}\n"),
    ("clangd", "main.cpp", "int main() {\n    return 0;\n}\n"),
    ("java-lsp", "Main.java", "class Main {\n    public static void main(String[] args) {}\n}\n"),
    ("kotlin-lsp", "Main.kt", "fun main() {\n    println(\"hi\")\n}\n"),
    ("ruby-lsp", "main.rb", "def greet\n  puts 'hi'\nend\n"),
    ("php-lsp", "index.php", "<?php\necho 'hi';\n"),
    ("swift-lsp", "main.swift", "print(\"hi\")\n"),
    ("csharp-lsp", "Program.cs", "class Program {\n    static void Main() {}\n}\n"),
    ("lua-lsp", "main.lua", "local function greet()\n  return 'hi'\nend\n"),
    ("yaml-lsp", "config.yaml", "name: demo\nitems:\n  - one\n"),
    ("json-lsp", "data.json", "{\n  \"name\": \"demo\",\n  \"count\": 1\n}\n"),
    ("html-lsp", "index.html", "<!DOCTYPE html>\n<html><body><p>hi</p></body></html>\n"),
    ("css-lsp", "style.css", "body {\n  color: #333;\n}\n"),
    ("shellscript-lsp", "script.sh", "#!/bin/sh\necho \"hi\"\n"),
    ("sql-lsp", "query.sql", "SELECT id, name FROM users WHERE id = 1;\n"),
    ("toml-lsp", "config.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n"),
    ("xml-lsp", "sample.xml", "<?xml version=\"1.0\"?>\n<root><child>value</child></root>\n"),
    ("markdown-lsp", "note.md", "# Title\n\nSome text.\n"),
    ("graphql-lsp", "query.graphql", "query GetName {\n  name\n}\n"),
    ("protobuf-lsp", "demo.proto", "syntax = \"proto3\";\nmessage Person {\n  string name = 1;\n}\n"),
    ("terraform-lsp", "main.tf", "terraform {\n  required_version = \">= 1.0\"\n}\n"),
    ("dockerfile-lsp", "Dockerfile", "FROM alpine:3.19\nRUN echo hello\n"),
    ("vue", "App.vue", "<template><div>Hello</div></template>\n<script setup>\nconst msg = 'hi'\n</script>\n"),
    ("svelte", "App.svelte", "<script>\n  let name = 'world';\n</script>\n<h1>Hello {name}</h1>\n"),
    ("astro", "page.astro", "---\nconst title = 'Hi';\n---\n<h1>{title}</h1>\n"),
    ("scala-metals", "Main.scala", "object Main extends App {\n  println(\"hi\")\n}\n"),
    ("elixir-ls", "main.ex", "defmodule Main do\n  def greet, do: :world\nend\n"),
    ("haskell-hls", "Main.hs", "module Main where\n\nmain :: IO ()\nmain = putStrLn \"hi\"\n"),
    ("zig-zls", "main.zig", "const std = @import(\"std\");\npub fn main() void {}\n"),
    ("nix-nil", "flake.nix", "{\n  description = \"demo\";\n}\n"),
    ("ocaml-lsp", "main.ml", "let greet name = \"hi \" ^ name\n"),
    ("fsharp-lsp", "Program.fs", "module Program\nlet greet name = sprintf \"hi %s\" name\n"),
    ("clojure-lsp", "core.clj", "(ns demo.core)\n(defn greet [name] (str \"hi \" name))\n"),
    ("asm-lsp", "main.asm", ".text\n.global _start\n_start:\n  nop\n"),
    ("texlab", "paper.tex", "\\documentclass{article}\n\\begin{document}\nHello\n\\end{document}\n"),
    ("tinymist", "paper.typ", "= Title\n\nSome text.\n"),
    ("prisma-lsp", "schema.prisma", "datasource db {\n  provider = \"sqlite\"\n  url = \"file:./dev.db\"\n}\nmodel User {\n  id Int @id\n}\n"),
    ("fortls", "main.f90", "program main\n  print *, 'hi'\nend program main\n"),
    ("gleam-lsp", "main.gleam", "pub fn main() {\n  \"hi\"\n}\n"),
    ("vim-lsp", "plugin.vim", "function! Greet()\n  echo 'hi'\nendfunction\n"),
    ("solidity-lsp", "Token.sol", "pragma solidity ^0.8.0;\ncontract Token {\n  uint256 public total;\n}\n"),
    ("esbonio", "index.rst", "Title\n=====\n\nSome text.\n"),
    ("cmake-lsp", "module.cmake", "set(DEMO_NAME \"demo\")\n"),
    ("r-lsp", "main.r", "greet <- function(name) {\n  paste('hi', name)\n}\n"),
    ("perl-lsp", "main.pl", "use strict;\nsub greet { return 'hi'; }\n"),
    ("elm-lsp", "Main.elm", "module Main exposing (main)\n\nmain = \"hi\"\n"),
    ("purescript-lsp", "Main.purs", "module Main where\n\ngreet :: String\ngreet = \"hi\"\n"),
    ("jsonnet-lsp", "config.jsonnet", "{ name: 'demo' }\n"),
    ("cue-lsp", "schema.cue", "package demo\n\nname: string\n"),
    (
        "robotframework-lsp",
        "suite.robot",
        "*** Test Cases ***\nExample\n    Log    hi\n",
    ),
    (
        "bicep-lsp",
        "main.bicep",
        "param location string = resourceGroup().location\n",
    ),
    (
        "luau-lsp",
        "main.luau",
        "local function greet(name: string): string\n    return \"hi \" .. name\nend\n",
    ),
    (
        "vhdl-lsp",
        "main.vhd",
        "entity demo is\nend entity;\n\narchitecture rtl of demo is\nbegin\nend architecture;\n",
    ),
    (
        "verilog-lsp",
        "main.sv",
        "module demo (input logic clk);\nendmodule\n",
    ),
    (
        "erlang-ls",
        "demo.erl",
        "-module(demo).\n-export([greet/0]).\ngreet() -> ok.\n",
    ),
    (
        "groovy-lsp",
        "Main.groovy",
        "class Main {\n  static void main(String[] args) { println 'hi' }\n}\n",
    ),
    ("d-lsp", "main.d", "import std.stdio;\nvoid main() { writeln(\"hi\"); }\n"),
    (
        "ada-lsp",
        "main.adb",
        "procedure Main is\nbegin\n   null;\nend Main;\n",
    ),
    (
        "nim-lsp",
        "main.nim",
        "proc greet(name: string): string =\n  \"hi \" & name\n",
    ),
    (
        "odin-lsp",
        "main.odin",
        "package main\nmain :: proc() {\n}\n",
    ),
    (
        "dhall-lsp",
        "config.dhall",
        "{ name = \"demo\" }\n",
    ),
    (
        "racket-lsp",
        "main.rkt",
        "#lang racket\n(define (greet name) (string-append \"hi \" name))\n",
    ),
    (
        "cairo-lsp",
        "main.cairo",
        "fn greet(name: felt252) -> felt252 {\n    name\n}\n",
    ),
    (
        "pascal-lsp",
        "main.pas",
        "program Main;\nbegin\n  writeln('hi');\nend.\n",
    ),
    (
        "puppet-lsp",
        "site.pp",
        "class demo {\n  notify { 'hi': }\n}\n",
    ),
    (
        "powershell-lsp",
        "script.ps1",
        "function Greet($name) {\n    Write-Output \"hi $name\"\n}\n",
    ),
    (
        "starlark-lsp",
        "main.bzl",
        "def greet(name):\n    return \"hi \" + name\n",
    ),
    (
        "wgsl-lsp",
        "main.wgsl",
        "fn greet() -> f32 {\n    return 1.0;\n}\n",
    ),
    (
        "haxe-lsp",
        "Main.hx",
        "class Main {\n  static function main() {\n    trace('hi');\n  }\n}\n",
    ),
    (
        "fennel-lsp",
        "init.fnl",
        "(fn greet [name]\n  (.. \"hi \" name))\n",
    ),
    (
        "asciidoc-lsp",
        "guide.adoc",
        "= Hello\n\nText\n",
    ),
    (
        "rstudio-files",
        "app.json",
        "{\n  \"name\": \"demo\"\n}\n",
    ),
];

fn lsp_catalog_ids() -> Vec<&'static str> {
    plugincatalog::entries()
        .iter()
        .filter(|entry| !plugincatalog::manifest(entry).lsp.is_empty())
        .map(|entry| entry.id)
        .collect()
}

#[test]
fn every_lsp_catalog_entry_has_a_unique_representative_fixture() {
    let ids = lsp_catalog_ids();
    assert!(ids.len() >= 50, "only {} LSP entries", ids.len());
    let mut fixture_ids = std::collections::BTreeSet::new();
    for (id, file, content) in LSP_FIXTURES {
        assert!(fixture_ids.insert(*id), "duplicate fixture id {id}");
        assert!(
            plugincatalog::entry(id).is_some(),
            "fixture id {id} is not in the catalog"
        );
        assert!(
            !file.is_empty() && !content.trim().is_empty(),
            "{id}: empty fixture"
        );
    }
    for id in &ids {
        let fixture = LSP_FIXTURES
            .iter()
            .find(|(fixture_id, _, _)| fixture_id == id)
            .unwrap_or_else(|| panic!("{id} has no representative fixture"));
        let entry = plugincatalog::entry(id).unwrap();
        let manifest = plugincatalog::manifest(entry);
        let path = Path::new(fixture.1);
        let extension = path.extension().and_then(|value| value.to_str());
        let declared = extension.is_some_and(|extension| {
            manifest.filetypes.iter().any(|(key, language)| {
                key.eq_ignore_ascii_case(extension) && language == entry.language
            })
        });
        let builtin = rstudio::lsp::language_id(path) == Some(entry.language);
        assert!(
            declared || builtin,
            "{id}: fixture {} does not route to language {}",
            fixture.1,
            entry.language
        );
        // The registry must accept the manifest and expose the server.
        let mut registry = rstudio::pluginregistry::Registry::new();
        registry.add_manifest(&manifest);
        let server = registry
            .lsp_for(entry.language)
            .unwrap_or_else(|| panic!("{id}: registry has no server for {}", entry.language));
        assert!(
            rstudio::pluginlsp::language_matches_with_filetypes(server, path, &manifest.filetypes),
            "{id}: plugin filetype routing rejects fixture {}",
            fixture.1
        );
    }
}

#[test]
fn catalog_tool_windows_and_metadata_are_complete_without_external_tools() {
    let mut tool_windows = 0;
    for entry in plugincatalog::entries() {
        let manifest = plugincatalog::manifest(entry);
        let meta = plugincatalog::metadata(entry.id)
            .unwrap_or_else(|| panic!("{} has no metadata", entry.id));
        assert!(!entry.server.is_empty(), "{} has no executable", entry.id);
        assert!(
            !entry.hint.trim().is_empty(),
            "{} has no setup hint",
            entry.id
        );
        if !manifest.toolwindows.is_empty() {
            tool_windows += 1;
            let window = &manifest.toolwindows[0];
            assert_eq!(window.command.split_whitespace().next(), Some(entry.server));
            assert!(
                !window.requires.is_empty(),
                "{} tool window declares no requirement",
                entry.id
            );
            if window.requires.iter().any(|req| req == "project") {
                assert!(
                    window.command.contains("{project}"),
                    "{} tool window does not take the project: {}",
                    entry.id,
                    window.command
                );
            }
            // Every guided install command has a real distribution program.
            if let Some(command) = meta.install.command() {
                assert!(!command.program.is_empty());
            }
        }
    }
    assert!(tool_windows >= 40, "only {tool_windows} tool windows");
}

// ---------------------------------------------------------------------------
// Acceptance report (reusable, machine-readable and human-readable)
// ---------------------------------------------------------------------------

/// Result of one acceptance step or of the whole entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Pass,
    Partial,
    Failed,
    Blocked,
    Unsupported,
    Untested,
}

impl Outcome {
    const ALL: [Outcome; 6] = [
        Outcome::Pass,
        Outcome::Partial,
        Outcome::Failed,
        Outcome::Blocked,
        Outcome::Unsupported,
        Outcome::Untested,
    ];

    fn text(self) -> &'static str {
        match self {
            Outcome::Pass => "Pass",
            Outcome::Partial => "Partial",
            Outcome::Failed => "Failed",
            Outcome::Blocked => "Blocked",
            Outcome::Unsupported => "Unsupported",
            Outcome::Untested => "Untested",
        }
    }

    fn json(self) -> &'static str {
        match self {
            Outcome::Pass => "pass",
            Outcome::Partial => "partial",
            Outcome::Failed => "failed",
            Outcome::Blocked => "blocked",
            Outcome::Unsupported => "unsupported",
            Outcome::Untested => "untested",
        }
    }

    fn was_run(self) -> bool {
        matches!(self, Outcome::Pass | Outcome::Partial | Outcome::Failed)
    }

    fn from_text(text: &str) -> Outcome {
        Outcome::ALL
            .into_iter()
            .find(|outcome| outcome.text() == text)
            .unwrap_or(Outcome::Untested)
    }
}

const REPORT_DATE: &str = "2026-12-27";

#[derive(Clone)]
struct EntryResult {
    id: String,
    name: String,
    kind: &'static str,
    category: String,
    language: String,
    tool: String,
    version: String,
    os: String,
    date: String,
    fixture: String,
    init: Outcome,
    diagnostics: Outcome,
    completion: Outcome,
    hover: Outcome,
    navigation: Outcome,
    symbols: Outcome,
    formatting: Outcome,
    shutdown: Outcome,
    overall: Outcome,
    details: Vec<String>,
}

fn ability_os() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

fn acceptance_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("acceptance")
}

fn base_results() -> Vec<EntryResult> {
    let os = ability_os();
    plugincatalog::entries()
        .iter()
        .map(|entry| {
            let manifest = plugincatalog::manifest(entry);
            let is_lsp = !manifest.lsp.is_empty();
            let meta = plugincatalog::metadata(entry.id);
            EntryResult {
                id: entry.id.to_string(),
                name: entry.name.to_string(),
                kind: if is_lsp {
                    "language-server"
                } else {
                    "tool-window"
                },
                category: meta
                    .map(|meta| meta.category.label().to_string())
                    .unwrap_or_default(),
                language: entry.language.to_string(),
                tool: entry.server.to_string(),
                version: String::new(),
                os: os.clone(),
                date: REPORT_DATE.to_string(),
                fixture: String::new(),
                init: Outcome::Untested,
                diagnostics: Outcome::Untested,
                completion: Outcome::Untested,
                hover: Outcome::Untested,
                navigation: Outcome::Untested,
                symbols: Outcome::Untested,
                formatting: Outcome::Untested,
                shutdown: Outcome::Untested,
                overall: Outcome::Untested,
                details: Vec::new(),
            }
        })
        .collect()
}

/// Every entry whose executable is not resolvable is `Blocked`, never
/// `Untested` or `Failed`: the catalog row exists, the local prerequisite does
/// not. Entries with an executable but no run case stay `Untested`.
fn finalize_availability(results: &mut [EntryResult]) {
    for row in results.iter_mut() {
        if row.overall != Outcome::Untested {
            continue;
        }
        let Some(entry) = plugincatalog::entry(&row.id) else {
            continue;
        };
        if rstudio::pluginlsp::resolve(entry.server).is_none() {
            row.overall = Outcome::Blocked;
            row.details
                .push(format!("executable not found on PATH: {}", entry.server));
            let is_lsp = row.kind == "language-server";
            row.init = if is_lsp {
                Outcome::Blocked
            } else {
                Outcome::Untested
            };
        }
    }
}

fn md_cell(text: &str) -> String {
    text.replace('|', "\\|")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

fn write_acceptance_report(dir: &Path, results: &[EntryResult], title: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let count = |outcome: Outcome| results.iter().filter(|row| row.overall == outcome).count();
    let tested = results.iter().filter(|row| row.overall.was_run()).count();
    let os = ability_os();
    let json_entries: Vec<serde_json::Value> = results
        .iter()
        .map(|row| {
            serde_json::json!({
                "plugin_id": row.id,
                "name": row.name,
                "kind": row.kind,
                "category": row.category,
                "language": row.language,
                "tool": row.tool,
                "tool_version": row.version,
                "os": row.os,
                "test_date": row.date,
                "fixture": row.fixture,
                "init": row.init.json(),
                "diagnostics": row.diagnostics.json(),
                "completion": row.completion.json(),
                "hover": row.hover.json(),
                "navigation": row.navigation.json(),
                "symbols": row.symbols.json(),
                "formatting": row.formatting.json(),
                "shutdown": row.shutdown.json(),
                "overall": row.overall.json(),
                "details": row.details,
            })
        })
        .collect();
    let report = serde_json::json!({
        "title": title,
        "date": REPORT_DATE,
        "os": os,
        "summary": {
            "total_catalog_entries": results.len(),
            "real_tools_tested": tested,
            "functional_integrations_passed": count(Outcome::Pass),
            "partial_integrations": count(Outcome::Partial),
            "failed_integrations": count(Outcome::Failed),
            "missing_prerequisites": count(Outcome::Blocked),
            "unsupported": count(Outcome::Unsupported),
            "untested_entries": count(Outcome::Untested),
        },
        "entries": json_entries,
    });
    std::fs::write(
        dir.join("catalog-acceptance.json"),
        serde_json::to_string_pretty(&report).unwrap(),
    )
    .unwrap();

    let mut md = String::new();
    md.push_str(&format!("# {title}\n\n"));
    md.push_str(&format!(
        "Date: {REPORT_DATE}  \nOS: {os}  \nTotal catalog entries: {}  \n\n",
        results.len()
    ));
    md.push_str("## Summary\n\n| Result | Entries |\n|---|---|\n");
    md.push_str(&format!("| Real tools tested | {tested} |\n"));
    for outcome in Outcome::ALL {
        md.push_str(&format!("| {} | {} |\n", outcome.text(), count(outcome)));
    }
    md.push_str(
        "\n## Entries\n\n| Plugin ID | Name | Kind | Category | Tool | Version | Init | Diagnostics | Completion | Hover | Navigation | Symbols | Formatting | Shutdown | Overall | Details |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    for row in results {
        let steps = [
            row.init,
            row.diagnostics,
            row.completion,
            row.hover,
            row.navigation,
            row.symbols,
            row.formatting,
            row.shutdown,
            row.overall,
        ];
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            md_cell(&row.id),
            md_cell(&row.name),
            md_cell(row.kind),
            md_cell(&row.category),
            md_cell(&row.tool),
            md_cell(if row.version.is_empty() {
                "-"
            } else {
                &row.version
            }),
            md_cell(steps[0].text()),
            md_cell(steps[1].text()),
            md_cell(steps[2].text()),
            md_cell(steps[3].text()),
            md_cell(steps[4].text()),
            md_cell(steps[5].text()),
            md_cell(steps[6].text()),
            md_cell(steps[7].text()),
            md_cell(steps[8].text()),
            md_cell(&row.details.join("; ")),
        ));
    }
    std::fs::write(dir.join("catalog-acceptance.md"), md).unwrap();
}

fn truncate(text: &str, max: usize) -> String {
    let flat = text.replace(['\r', '\n'], " ");
    let flat = flat.trim();
    if flat.chars().count() <= max {
        flat.to_string()
    } else {
        let mut out: String = flat.chars().take(max).collect();
        out.push_str("...");
        out
    }
}

/// Inventory of every catalog entry (deterministic, no external tools).
/// Written by the default test suite so the report always matches the
/// catalog in `src/plugincatalog.rs` / `src/plugincatalog_data.rs`.
#[test]
fn catalog_inventory_report_is_complete_and_machine_readable() {
    let rows: Vec<serde_json::Value> = plugincatalog::entries()
        .iter()
        .map(|entry| {
            let manifest = plugincatalog::manifest(entry);
            let meta = plugincatalog::metadata(entry.id)
                .unwrap_or_else(|| panic!("{} has no metadata", entry.id));
            let meta = Some(meta).unwrap();
            let is_lsp = !manifest.lsp.is_empty();
            let (arguments, tool_command, extensions) = if is_lsp {
                let server = &manifest.lsp[0];
                let mut extensions: Vec<&str> = manifest
                    .filetypes
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect();
                extensions.sort_unstable();
                (
                    server.args.join(" "),
                    String::new(),
                    extensions.join(", "),
                )
            } else {
                (
                    String::new(),
                    manifest.toolwindows[0].command.clone(),
                    String::new(),
                )
            };
            let fixture = LSP_FIXTURES
                .iter()
                .find(|(id, _, _)| *id == entry.id)
                .map(|(_, file, _)| *file)
                .unwrap_or("");
            serde_json::json!({
                "plugin_id": entry.id,
                "name": entry.name,
                "category": meta.category.label(),
                "kind": if is_lsp { "language-server" } else { "tool-window" },
                "language": entry.language,
                "executable": entry.server,
                "arguments": arguments,
                "tool_window_command": tool_command,
                "file_extensions": extensions,
                "install_method": meta.install.label(),
                "install_command": meta.install.command().map(|command| command.display).unwrap_or_default(),
                "prerequisite_toolchain": meta.install.toolchain_program().unwrap_or(""),
                "prerequisites": entry.hint,
                "vscode_equivalent": meta.vscode_extension,
                "existing_verification": meta.verification.label(),
                "historical_real_run_verified": meta.verification.is_server_verified(),
                "verification_capabilities": meta.verification.capabilities(),
                "fixture": fixture,
                "manifest_validated": true,
                "local_status": "not checked by this deterministic inventory; see catalog-acceptance report",
            })
        })
        .collect();
    let dir = acceptance_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let inventory = serde_json::json!({
        "date": REPORT_DATE,
        "os": ability_os(),
        "total": rows.len(),
        "entries": rows,
    });
    std::fs::write(
        dir.join("catalog-inventory.json"),
        serde_json::to_string_pretty(&inventory).unwrap(),
    )
    .unwrap();
    let mut md = String::new();
    md.push_str("# Catalog inventory\n\n");
    md.push_str(&format!(
        "Date: {REPORT_DATE}  \nCatalog entries: {}  \n\n",
        plugincatalog::entries().len()
    ));
    md.push_str("| Plugin ID | Name | Category | Kind | Language | Executable | Arguments / command | Extensions | Install | Prerequisite | Existing verification | Fixture |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    for row in inventory["entries"].as_array().unwrap() {
        let field = |name: &str| md_cell(row[name].as_str().unwrap_or(""));
        let command = if row["tool_window_command"].as_str().unwrap_or("").is_empty() {
            field("arguments")
        } else {
            field("tool_window_command")
        };
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            field("plugin_id"),
            field("name"),
            field("category"),
            field("kind"),
            field("language"),
            field("executable"),
            command,
            field("file_extensions"),
            field("install_method"),
            field("prerequisite_toolchain"),
            field("existing_verification"),
            field("fixture"),
        ));
    }
    std::fs::write(dir.join("catalog-inventory.md"), md).unwrap();

    assert!(rows.len() >= 125, "catalog has only {} entries", rows.len());
    assert_eq!(rows.len(), plugincatalog::entries().len());
    for (row, entry) in rows.iter().zip(plugincatalog::entries()) {
        assert_eq!(row["plugin_id"], entry.id);
        assert!(!row["executable"].as_str().unwrap().is_empty());
        assert!(!row["existing_verification"].as_str().unwrap().is_empty());
        if entry.manifest.contains("[contributes.lsp.") {
            assert!(
                !row["fixture"].as_str().unwrap().is_empty(),
                "{} has no representative fixture",
                entry.id
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Opt-in real-tool acceptance
// ---------------------------------------------------------------------------

/// Put the scratch tool folder under `target/acceptance/tools` (D: drive) on
/// PATH so the catalog manifests resolve the scratch installs, not global
/// ones. Missing folders are skipped, so a missing tool fails in the server
/// start with a clear error instead of being silently replaced.
///
/// `PYTHONPATH` points at the scratch pip prefix (scripts installed with
/// `pip --prefix`), and `PYTEST_DISABLE_PLUGIN_AUTOLOAD` keeps unrelated
/// globally installed pytest plugins (for example `pytest-qt` without Qt)
/// from aborting the pytest tool-window run.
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
    let site = base.join("py").join("Lib").join("site-packages");
    if site.is_dir() {
        let current = std::env::var_os("PYTHONPATH").unwrap_or_default();
        let mut entries = vec![site];
        entries.extend(std::env::split_paths(&current));
        if let Ok(joined) = std::env::join_paths(entries) {
            std::env::set_var("PYTHONPATH", joined);
        }
    }
    std::env::set_var("PYTEST_DISABLE_PLUGIN_AUTOLOAD", "1");
}

/// A scratch folder outside the repository so tools that honour `.gitignore`
/// (Black, oxlint, Prettier and others) do not skip the fixture because it
/// sits under the repository's ignored `target/` tree.
fn temp_project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-acceptance-{name}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(windows)]
fn hide_console(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000);
}

/// Run a short probe command (`--version` and friends) with a hard timeout.
/// Returns the merged stdout/stderr text and exit code when the process ran.
fn bounded_output(
    program: &Path,
    args: &[&str],
    timeout: Duration,
) -> Option<(String, Option<i32>)> {
    let mut command = if program
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("bat") || extension.eq_ignore_ascii_case("cmd")
        }) {
        let mut command = std::process::Command::new("cmd.exe");
        command.arg("/C").arg(program);
        command
    } else {
        std::process::Command::new(program)
    };
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    hide_console(&mut command);
    let mut child = command.spawn().ok()?;
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                timed_out = true;
                let _ = child.kill();
                break;
            }
        }
    }
    let output = child.wait_with_output().ok()?;
    let mut text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if timed_out {
        text.push_str(" (timed out)");
        return Some((text, None));
    }
    Some((text, output.status.code()))
}

/// First version line a tool prints for `--version`, `-version` or `version`.
fn tool_version(program: &str) -> String {
    let Some(path) = rstudio::pluginlsp::resolve(program) else {
        return String::new();
    };
    for args in [&["--version"][..], &["-version"][..], &["version"][..]] {
        let Some((text, Some(0))) = bounded_output(&path, args, Duration::from_secs(6)) else {
            continue;
        };
        if let Some(line) = text.lines().map(str::trim).find(|line| !line.is_empty()) {
            return truncate(line, 120);
        }
    }
    String::new()
}

#[test]
fn outcome_round_trips_through_text_and_json() {
    for outcome in Outcome::ALL {
        assert_eq!(Outcome::from_text(outcome.text()), outcome);
        assert!(!outcome.json().is_empty());
    }
    assert!(Outcome::Pass.was_run());
    assert!(!Outcome::Blocked.was_run());
    assert!(!Outcome::Unsupported.was_run());
}

struct RealLsp {
    id: &'static str,
    files: &'static [(&'static str, &'static str)],
    open: &'static str,
    /// `(file, broken source, corrected source)` for the diagnostics step.
    broken: Option<(&'static str, &'static str, &'static str)>,
    /// `(file, anchor text)` for completion, hover, definition and symbols.
    probe: Option<(&'static str, &'static str)>,
    /// Prerequisite shown when the server cannot start on this machine.
    prerequisite: Option<&'static str>,
}

const REAL_LSP_CASES: &[RealLsp] = &[
    RealLsp {
        id: "dart-flutter",
        files: &[
            (
                "lib/main.dart",
                "import 'helper.dart';\n\nvoid main() {\n  print(greet('world'));\n}\n",
            ),
            (
                "lib/helper.dart",
                "String greet(String name) {\n  return 'hi $name';\n}\n",
            ),
        ],
        open: "lib/main.dart",
        broken: Some(("lib/broken.dart", "void main( {\n", "void main() {}\n")),
        probe: Some(("lib/main.dart", "greet")),
        prerequisite: None,
    },
    RealLsp {
        id: "python-lsp",
        files: &[
            (
                "main.py",
                "from helper import greet\n\nprint(greet(\"world\"))\n",
            ),
            (
                "helper.py",
                "def greet(name: str) -> str:\n    return \"hi \" + name\n",
            ),
        ],
        open: "main.py",
        broken: Some(("broken.py", "def broken(:\n    pass\n", "def broken():\n    pass\n")),
        probe: Some(("main.py", "greet")),
        prerequisite: None,
    },
    RealLsp {
        id: "typescript-lsp",
        files: &[
            (
                "tsconfig.json",
                "{\n  \"compilerOptions\": {\n    \"strict\": true,\n    \"target\": \"ES2020\"\n  }\n}\n",
            ),
            (
                "index.ts",
                "import { add } from \"./math\";\n\nconst total = add(1, 2);\nconsole.log(total);\n",
            ),
            (
                "math.ts",
                "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
            ),
        ],
        open: "index.ts",
        broken: Some(("broken.ts", "const value: number = \"text\";\n", "const value: number = 1;\n")),
        probe: Some(("index.ts", "add")),
        prerequisite: None,
    },
    RealLsp {
        id: "yaml-lsp",
        files: &[(
            "config.yaml",
            "name: demo\nitems:\n  - one\n  - two\n",
        )],
        open: "config.yaml",
        broken: Some(("broken.yaml", "name: [unclosed\n", "name: fixed\n")),
        probe: Some(("config.yaml", "name")),
        prerequisite: None,
    },
    RealLsp {
        id: "json-lsp",
        files: &[(
            "data.json",
            "{\n  \"name\": \"demo\",\n  \"count\": 1\n}\n",
        )],
        open: "data.json",
        broken: Some(("broken.json", "{ \"name\": }\n", "{ \"name\": \"ok\" }\n")),
        probe: Some(("data.json", "name")),
        prerequisite: None,
    },
    RealLsp {
        id: "html-lsp",
        files: &[(
            "index.html",
            "<!DOCTYPE html>\n<html>\n<body>\n  <h1>Hello</h1>\n</body>\n</html>\n",
        )],
        open: "index.html",
        broken: Some(("broken.html", "<div><span></div>\n", "<div><span>ok</span></div>\n")),
        probe: Some(("index.html", "h1")),
        prerequisite: None,
    },
    RealLsp {
        id: "css-lsp",
        files: &[("style.css", "body {\n  color: red;\n}\n")],
        open: "style.css",
        broken: Some(("broken.css", "body {\n  color: ;\n}\n", "body {\n  color: blue;\n}\n")),
        probe: Some(("style.css", "color")),
        prerequisite: None,
    },
    RealLsp {
        id: "shellscript-lsp",
        files: &[(
            "script.sh",
            "#!/bin/sh\nname=\"world\"\necho \"hi $name\"\n",
        )],
        open: "script.sh",
        broken: Some((
            "broken.sh",
            "if [ 1 = 1 ]; then\n  echo hi\n",
            "if [ 1 = 1 ]; then\n  echo hi\nfi\n",
        )),
        probe: Some(("script.sh", "echo")),
        prerequisite: None,
    },
    RealLsp {
        id: "php-lsp",
        files: &[(
            "index.php",
            "<?php\nfunction greet($name) {\n    return \"hi $name\";\n}\necho greet(\"world\");\n",
        )],
        open: "index.php",
        broken: Some(("broken.php", "<?php\necho ;\n", "<?php\necho \"ok\";\n")),
        probe: Some(("index.php", "greet")),
        prerequisite: None,
    },
    RealLsp {
        id: "toml-lsp",
        files: &[(
            "config.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        )],
        open: "config.toml",
        broken: Some(("broken.toml", "key = [unclosed\n", "key = [1, 2]\n")),
        probe: Some(("config.toml", "name")),
        prerequisite: None,
    },
    RealLsp {
        id: "xml-lsp",
        files: &[(
            "valid.xml",
            "<?xml version=\"1.0\"?>\n<root>\n  <child>value</child>\n</root>\n",
        )],
        open: "valid.xml",
        broken: Some((
            "broken.xml",
            "<root>\n  <child>\n</root>\n",
            "<root>\n  <child>ok</child>\n</root>\n",
        )),
        probe: Some(("valid.xml", "child")),
        prerequisite: None,
    },
    RealLsp {
        id: "markdown-lsp",
        files: &[
            (
                "note.md",
                "# Title\n\nSome text.\n\n## Section\n\n- item one\n- item two\n",
            ),
            ("other.md", "# Other\n"),
        ],
        open: "note.md",
        broken: None,
        probe: Some(("note.md", "Section")),
        prerequisite: None,
    },
    RealLsp {
        id: "graphql-lsp",
        files: &[
            (
                ".graphqlrc.yml",
                "schema: schema.graphql\ndocuments: \"**/*.graphql\"\n",
            ),
            ("schema.graphql", "type Query {\n  hello: String\n}\n"),
            ("query.graphql", "query GetHello {\n  hello\n}\n"),
        ],
        open: "query.graphql",
        broken: Some(("broken.graphql", "query Bad {\n  nope\n}\n", "query Bad {\n  hello\n}\n")),
        probe: Some(("query.graphql", "hello")),
        prerequisite: None,
    },
    RealLsp {
        id: "protobuf-lsp",
        files: &[(
            "demo.proto",
            "syntax = \"proto3\";\n\npackage demo;\n\nmessage Person {\n  string name = 1;\n  int32 age = 2;\n}\n",
        )],
        open: "demo.proto",
        broken: Some((
            "broken.proto",
            "syntax = \"proto3\";\nmessage Bad {\n  Unknown x = 1;\n}\n",
            "syntax = \"proto3\";\nmessage Bad {\n  string x = 1;\n}\n",
        )),
        probe: Some(("demo.proto", "name")),
        prerequisite: None,
    },
    RealLsp {
        id: "terraform-lsp",
        files: &[(
            "main.tf",
            "terraform {\n  required_version = \">= 1.0\"\n}\n\nvariable \"name\" {\n  type = string\n}\n",
        )],
        open: "main.tf",
        broken: Some((
            "broken.tf",
            "resource \"null_resource\" \"demo\" {\n  triggers = {\n}\n",
            "resource \"null_resource\" \"demo\" {\n  triggers = {}\n}\n",
        )),
        probe: Some(("main.tf", "variable")),
        prerequisite: None,
    },
    RealLsp {
        id: "dockerfile-lsp",
        files: &[("Dockerfile", "FROM alpine:3.19\nRUN echo hello\n")],
        open: "Dockerfile",
        broken: None,
        probe: Some(("Dockerfile", "alpine")),
        prerequisite: None,
    },
    RealLsp {
        id: "vim-lsp",
        files: &[(
            "plugin.vim",
            "function! Greet()\n  echo 'hi'\nendfunction\n",
        )],
        open: "plugin.vim",
        broken: None,
        probe: Some(("plugin.vim", "Greet")),
        prerequisite: None,
    },
    RealLsp {
        id: "vue",
        files: &[(
            "App.vue",
            "<template>\n  <div>{{ message }}</div>\n</template>\n\n<script setup>\nconst message = 'hi'\n</script>\n",
        )],
        open: "App.vue",
        broken: None,
        probe: Some(("App.vue", "message")),
        prerequisite: None,
    },
    RealLsp {
        id: "svelte",
        files: &[(
            "App.svelte",
            "<script>\n  let name = 'world';\n</script>\n\n<h1>Hello {name}</h1>\n",
        )],
        open: "App.svelte",
        broken: None,
        probe: Some(("App.svelte", "name")),
        prerequisite: None,
    },
    RealLsp {
        id: "prisma-lsp",
        files: &[(
            "schema.prisma",
            "datasource db {\n  provider = \"sqlite\"\n  url      = \"file:./dev.db\"\n}\n\nmodel User {\n  id   Int    @id\n  name String\n}\n",
        )],
        open: "schema.prisma",
        broken: Some((
            "broken.prisma",
            "model Bad {\n  id UnknownType @id\n}\n",
            "model Bad {\n  id Int @id\n}\n",
        )),
        probe: Some(("schema.prisma", "User")),
        prerequisite: None,
    },
    RealLsp {
        id: "solidity-lsp",
        files: &[(
            "Token.sol",
            "// SPDX-License-Identifier: MIT\npragma solidity ^0.8.0;\n\ncontract Token {\n    mapping(address => uint256) public balances;\n}\n",
        )],
        open: "Token.sol",
        broken: Some((
            "broken.sol",
            "contract Bad {\n  function f( {}\n}\n",
            "contract Bad {\n  function f() public {}\n}\n",
        )),
        probe: Some(("Token.sol", "balances")),
        prerequisite: None,
    },
    RealLsp {
        id: "robotframework-lsp",
        files: &[(
            "suite.robot",
            "*** Test Cases ***\nExample\n    Log    hi\n",
        )],
        open: "suite.robot",
        broken: Some((
            "broken.robot",
            "*** Test Cases ***\nBad\n    Unknown Keyword Here\n",
            "*** Test Cases ***\nBad\n    Log    ok\n",
        )),
        probe: Some(("suite.robot", "Example")),
        prerequisite: None,
    },
    RealLsp {
        id: "fortls",
        files: &[(
            "main.f90",
            "program main\n  implicit none\n  integer :: answer\n  answer = 42\n  print *, answer\nend program main\n",
        )],
        open: "main.f90",
        broken: Some((
            "broken.f90",
            "program broken\n  answer = \nend program broken\n",
            "program broken\n  implicit none\n  integer :: answer\n  answer = 1\nend program broken\n",
        )),
        probe: Some(("main.f90", "answer")),
        prerequisite: None,
    },
    RealLsp {
        id: "cmake-lsp",
        files: &[(
            "module.cmake",
            "set(DEMO_NAME \"demo\")\nmessage(STATUS \"${DEMO_NAME}\")\n",
        )],
        open: "module.cmake",
        broken: None,
        probe: Some(("module.cmake", "DEMO_NAME")),
        prerequisite: None,
    },
    RealLsp {
        id: "rust-analyzer",
        files: &[(
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ), (
            "src/main.rs",
            "fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\nfn main() {\n    println!(\"{}\", add(1, 2));\n}\n",
        )],
        open: "src/main.rs",
        broken: Some(("src/broken.rs", "fn broken() {\n    let x: i32 = \"text\";\n}\n", "fn broken() {\n    let x: i32 = 1;\n}\n")),
        probe: Some(("src/main.rs", "add")),
        prerequisite: Some("rustup component add rust-analyzer"),
    },
];

fn find_position(text: &str, needle: &str) -> Option<(usize, usize)> {
    let byte = text.find(needle)?;
    let before = &text[..byte];
    let line = before.matches('\n').count();
    let line_start = before.rfind('\n').map(|index| index + 1).unwrap_or(0);
    Some((line, byte - line_start))
}

fn run_lsp_case(case: &RealLsp, results: &mut Vec<EntryResult>) {
    let entry = plugincatalog::entry(case.id).expect("LSP case is a catalog entry");
    let index = results
        .iter()
        .position(|row| row.id == case.id)
        .expect("LSP case row");
    let mut row = results[index].clone();
    row.fixture = case
        .files
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    println!("== LSP {} (server {})", case.id, entry.server);
    let Some(_exe) = rstudio::pluginlsp::resolve(entry.server) else {
        row.overall = Outcome::Blocked;
        row.init = Outcome::Blocked;
        row.details
            .push(format!("executable not found on PATH: {}", entry.server));
        println!("   BLOCKED: executable not found");
        results[index] = row;
        return;
    };
    row.version = tool_version(entry.server);

    let root = scratch(&format!("lsp-{}", case.id));
    let project = root.join("project");
    for (name, text) in case.files {
        write(&project.join(name), text);
    }
    let mut studio = load_catalog_studio(case.id, &root, &project);
    let open = project.join(case.open);
    studio.request_file(&open);
    if studio.lsp.is_none() {
        let error = studio
            .lsp_error
            .clone()
            .unwrap_or_else(|| "server did not start".to_string());
        row.details.push(format!("LSP start failed: {error}"));
        if let Some(prerequisite) = case.prerequisite {
            row.init = Outcome::Failed;
            row.overall = Outcome::Blocked;
            row.details.push(format!("prerequisite: {prerequisite}"));
            println!("   BLOCKED at start: {error} (needs {prerequisite})");
        } else {
            row.init = Outcome::Failed;
            row.overall = Outcome::Failed;
            println!("   FAILED at start: {error}");
        }
        results[index] = row;
        return;
    }
    row.init = Outcome::Pass;
    let capabilities = studio.lsp.as_ref().unwrap().capabilities();
    let summary = studio.lsp.as_ref().unwrap().capability_summary();
    println!("   version: {} | capabilities: {summary}", row.version);
    row.details.push(format!("capabilities: {summary}"));

    // Completion, hover, definition and document symbols at the probe anchor.
    if let Some((file, needle)) = case.probe {
        let path = project.join(file);
        studio.request_file(&path);
        let content = case
            .files
            .iter()
            .find(|(name, _)| *name == file)
            .map(|(_, text)| *text)
            .unwrap_or("");
        let position = find_position(content, needle);
        let (line, column) = position.unwrap_or((0, 0));
        let client = studio.lsp.as_ref().unwrap();
        row.completion = if capabilities.supports("completion") {
            match client.completion(&path, line, column) {
                Ok(items) if !items.is_empty() => {
                    row.details
                        .push(format!("completion: {} item(s)", items.len()));
                    Outcome::Pass
                }
                Ok(_) => {
                    row.details
                        .push(format!("completion at {line}:{column}: empty"));
                    Outcome::Partial
                }
                Err(error) => {
                    row.details
                        .push(format!("completion error: {}", truncate(&error, 120)));
                    Outcome::Failed
                }
            }
        } else {
            Outcome::Unsupported
        };
        row.hover = if capabilities.supports("hover") {
            match client.hover(&path, line, column) {
                Ok(Some(text)) => {
                    row.details.push(format!("hover: {}", truncate(&text, 60)));
                    Outcome::Pass
                }
                Ok(None) => {
                    row.details
                        .push(format!("hover at {line}:{column}: no content"));
                    Outcome::Partial
                }
                Err(error) => {
                    row.details
                        .push(format!("hover error: {}", truncate(&error, 120)));
                    Outcome::Failed
                }
            }
        } else {
            Outcome::Unsupported
        };
        row.navigation = if let Some((probe_line, probe_column)) = position {
            if capabilities.supports("definition") {
                match client.definition(&path, probe_line, probe_column) {
                    Ok(locations) if !locations.is_empty() => {
                        let target = locations[0]
                            .path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("?");
                        row.details.push(format!(
                            "definition: {} location(s), first in {target}",
                            locations.len()
                        ));
                        Outcome::Pass
                    }
                    Ok(_) => {
                        row.details
                            .push(format!("definition at {probe_line}:{probe_column}: none"));
                        Outcome::Partial
                    }
                    Err(error) => {
                        row.details
                            .push(format!("definition error: {}", truncate(&error, 120)));
                        Outcome::Failed
                    }
                }
            } else {
                Outcome::Unsupported
            }
        } else {
            row.details
                .push(format!("probe anchor '{needle}' not found in {file}"));
            Outcome::Untested
        };
        row.symbols = if capabilities.supports("document symbol") {
            match client.document_symbols(&path) {
                Ok(symbols) if !symbols.is_empty() => {
                    row.details.push(format!("symbols: {}", symbols.len()));
                    Outcome::Pass
                }
                Ok(_) => {
                    row.details.push("symbols: empty".to_string());
                    Outcome::Partial
                }
                Err(error) => {
                    row.details
                        .push(format!("symbols error: {}", truncate(&error, 120)));
                    Outcome::Failed
                }
            }
        } else {
            Outcome::Unsupported
        };
        row.formatting = if capabilities.supports("document formatting") {
            match client.formatting(&path) {
                Ok(edits) => {
                    row.details
                        .push(format!("formatting: {} edit(s)", edits.len()));
                    // Zero edits still means the request was answered.
                    Outcome::Pass
                }
                Err(error) => {
                    row.details
                        .push(format!("formatting error: {}", truncate(&error, 120)));
                    Outcome::Failed
                }
            }
        } else {
            Outcome::Unsupported
        };
        let diagnostics = client.diagnostics_for(&path);
        if !diagnostics.is_empty() {
            row.details
                .push(format!("valid document diagnostics: {}", diagnostics.len()));
        }
    }

    // Diagnostics: open invalid source, wait for diagnostics, then correct it
    // and wait for the server to clear them.
    if let Some((file, broken, fixed)) = case.broken {
        let broken_path = project.join(file);
        write(&broken_path, broken);
        studio.request_file(&broken_path);
        let diagnostics =
            wait_for_diagnostics(&studio, &broken_path, Duration::from_secs(25), |list| {
                !list.is_empty()
            });
        if diagnostics.is_empty() {
            row.diagnostics = Outcome::Failed;
            row.details
                .push(format!("diagnostics: none for invalid {file} within 25 s"));
        } else {
            row.details.push(format!(
                "diagnostics: {} for invalid {file} (first: {})",
                diagnostics.len(),
                truncate(&diagnostics[0].message, 80)
            ));
            write(&broken_path, fixed);
            let corrected = studio.lsp.as_ref().unwrap().did_change(&broken_path, fixed);
            if let Err(error) = corrected {
                row.diagnostics = Outcome::Partial;
                row.details.push(format!(
                    "diagnostics clear failed: {}",
                    truncate(&error, 120)
                ));
            } else {
                let after =
                    wait_for_diagnostics(&studio, &broken_path, Duration::from_secs(15), |list| {
                        list.is_empty()
                    });
                if after.is_empty() {
                    row.diagnostics = Outcome::Pass;
                    row.details
                        .push("diagnostics: cleared after fix".to_string());
                } else {
                    row.diagnostics = Outcome::Partial;
                    row.details
                        .push(format!("diagnostics: {} remain after fix", after.len()));
                }
            }
        }
    }

    let shutdown = studio.lsp.as_ref().unwrap().shutdown();
    row.shutdown = if shutdown.is_ok() {
        Outcome::Pass
    } else {
        row.details.push(format!("shutdown error: {shutdown:?}"));
        Outcome::Failed
    };
    studio.lsp = None;
    drop(studio);
    let _ = std::fs::remove_dir_all(&root);

    let steps = [
        row.diagnostics,
        row.completion,
        row.hover,
        row.navigation,
        row.symbols,
        row.formatting,
    ];
    row.overall = if row.init != Outcome::Pass || row.shutdown != Outcome::Pass {
        Outcome::Failed
    } else if steps
        .iter()
        .any(|step| matches!(step, Outcome::Failed | Outcome::Partial))
    {
        Outcome::Partial
    } else if steps.iter().any(|step| *step == Outcome::Pass) {
        Outcome::Pass
    } else {
        Outcome::Partial
    };
    println!("   overall: {}", row.overall.text());
    results[index] = row;
}

struct RealTool {
    id: &'static str,
    key: &'static str,
    files: &'static [(&'static str, &'static str)],
    /// Lowercase text the tool output must contain.
    expect: &'static str,
    /// Optional output file (with expected content) the tool must create.
    expect_file: Option<(&'static str, &'static str)>,
}

const REAL_TOOL_CASES: &[RealTool] = &[
    RealTool {
        id: "ktlint",
        key: "ktlint",
        files: &[(
            "src/Bad.kt",
            "package demo\n\nfun demo() {\n  val answer = 42\n  println(answer)\n}\n",
        )],
        expect: "standard:indent",
        expect_file: None,
    },
    RealTool {
        id: "detekt",
        key: "detekt",
        files: &[(
            "src/Bad.kt",
            "package demo\n\nfun demo() {\n    val answer = 42\n    println(answer)\n}\n",
        )],
        expect: "magicnumber",
        expect_file: None,
    },
    RealTool {
        id: "checkstyle",
        key: "checkstyle",
        files: &[(
            "src/Sample.java",
            "package demo;\n\npublic class Sample {\n    public static void main(String[] args) {\n        int x=1;\n        System.out.println(x);\n    }\n}\n",
        )],
        expect: "whitespacearound",
        expect_file: None,
    },
    RealTool {
        id: "plantuml",
        key: "plantuml",
        files: &[(
            "diagram.puml",
            "@startuml\nAlice -> Bob: hello\n@enduml\n",
        )],
        expect: "",
        expect_file: Some(("diagram.svg", "<svg")),
    },
    RealTool {
        id: "sqlfluff",
        key: "sqlfluff",
        files: &[
            (".sqlfluff", "[sqlfluff]\ndialect = ansi\n"),
            ("query.sql", "SELECT a,b FROM t WHERE x = 1;\n"),
        ],
        expect: "lt01",
        expect_file: None,
    },
    RealTool {
        id: "yamllint",
        key: "yamllint",
        files: &[(
            "config.yaml",
            "name: demo\nlist:\n  - one\nkey:   value\n",
        )],
        expect: "colons",
        expect_file: None,
    },
    RealTool {
        id: "prettier",
        key: "prettier",
        files: &[("src/app.js", "const x={a:1,b:2}\nconsole.log(x)\n")],
        expect: "code style issues",
        expect_file: None,
    },
    RealTool {
        id: "eslint",
        key: "eslint",
        files: &[
            (
                "package.json",
                "{\n  \"name\": \"demo\",\n  \"version\": \"1.0.0\",\n  \"type\": \"commonjs\"\n}\n",
            ),
            (
                "eslint.config.js",
                "module.exports = [{ files: [\"**/*.js\"], rules: { \"no-undef\": \"error\", \"no-unused-vars\": \"error\" } }];\n",
            ),
            ("src/app.js", "var unused = 1;\nconsole.log(undefinedName);\n"),
        ],
        expect: "no-undef",
        expect_file: None,
    },
    RealTool {
        id: "biome",
        key: "biome",
        files: &[("src/app.js", "const x={a:1,b:2}\nexport function f(){return x}\n")],
        expect: "found",
        expect_file: None,
    },
    RealTool {
        id: "oxlint",
        key: "oxlint",
        files: &[("src/app.js", "var unused = 1;\n")],
        expect: "found 1 warning",
        expect_file: None,
    },
    RealTool {
        id: "black",
        key: "black",
        files: &[("src/bad.py", "x=1\n")],
        expect: "would be reformatted",
        expect_file: None,
    },
    RealTool {
        id: "ruff",
        key: "ruff",
        files: &[("src/bad.py", "import os\n\nprint(  \"x\" )\n")],
        expect: "f401",
        expect_file: None,
    },
    RealTool {
        id: "ruff-format",
        key: "ruff-format",
        files: &[("src/fmt.py", "x=1\n")],
        expect: "would be reformatted",
        expect_file: None,
    },
    RealTool {
        id: "isort",
        key: "isort",
        files: &[(
            "src/bad.py",
            "import sys\nimport os\n\nprint(sys.argv, os.name)\n",
        )],
        expect: "incorrectly sorted",
        expect_file: None,
    },
    RealTool {
        id: "mypy",
        key: "mypy",
        files: &[("src/bad.py", "def f() -> int:\n    return \"text\"\n")],
        expect: "error",
        expect_file: None,
    },
    RealTool {
        id: "flake8",
        key: "flake8",
        files: &[("src/bad.py", "import os\n\nprint(  \"x\" )\n")],
        expect: "f401",
        expect_file: None,
    },
    RealTool {
        id: "pylint",
        key: "pylint",
        files: &[("src/bad.py", "import os\n\ndef f():\n    return 1\n")],
        expect: "unused-import",
        expect_file: None,
    },
    RealTool {
        id: "pyright",
        key: "pyright",
        files: &[("src/bad.py", "x: int = \"s\"\n")],
        expect: "error",
        expect_file: None,
    },
    RealTool {
        id: "bandit",
        key: "bandit",
        files: &[(
            "src/bad.py",
            "import subprocess\n\nsubprocess.call(\"ls\", shell=True)\n",
        )],
        expect: "b602",
        expect_file: None,
    },
    RealTool {
        id: "codespell",
        key: "codespell",
        files: &[("README.md", "This sentance has a typo.\n")],
        expect: "sentance",
        expect_file: None,
    },
    RealTool {
        id: "cargo-fmt",
        key: "cargo-fmt",
        files: &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (
                "src/main.rs",
                "fn main(){let x=1;println!(\"{}\",x);}\n",
            ),
        ],
        expect: "diff in",
        expect_file: None,
    },
    RealTool {
        id: "cargo-clippy",
        key: "cargo-clippy",
        files: &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (
                "src/main.rs",
                "fn answer() -> i32 {\n    return 42;\n}\n\nfn main() {\n    println!(\"{}\", answer());\n}\n",
            ),
        ],
        expect: "needless_return",
        expect_file: None,
    },
    RealTool {
        id: "tsc",
        key: "tsc",
        files: &[
            (
                "tsconfig.json",
                "{\n  \"compilerOptions\": {\n    \"strict\": true,\n    \"noEmit\": true,\n    \"target\": \"ES2020\"\n  },\n  \"include\": [\"src\"]\n}\n",
            ),
            ("src/app.ts", "const value: number = \"text\";\n"),
        ],
        expect: "error ts",
        expect_file: None,
    },
    RealTool {
        id: "htmlhint",
        key: "htmlhint",
        files: &[(
            "index.html",
            "<!DOCTYPE html>\n<html>\n<body>\n  <div><p>hi</div>\n</body>\n</html>\n",
        )],
        expect: "paired",
        expect_file: None,
    },
    RealTool {
        id: "djlint",
        key: "djlint",
        files: &[(
            "page.html",
            "<div>{% if x %}<p>hi</p>{% endif %}</div>\n",
        )],
        expect: "would be updated",
        expect_file: None,
    },
    RealTool {
        id: "rstcheck",
        key: "rstcheck",
        files: &[("doc.rst", "Title\n=====\n\nSee `missing`_.\n")],
        expect: "unknown target name",
        expect_file: None,
    },
    RealTool {
        id: "doc8",
        key: "doc8",
        files: &[(
            "long.rst",
            "A very long line that goes on and on and on and on and on and on and on and on and on and on and on and on.\n",
        )],
        expect: "d001",
        expect_file: None,
    },
    RealTool {
        id: "markdownlint-cli2",
        key: "markdownlint-cli2",
        files: &[(
            "README.md",
            "#Title\nThis is a heading with no space.\n",
        )],
        expect: "md018",
        expect_file: None,
    },
    RealTool {
        id: "cspell",
        key: "cspell",
        files: &[("README.md", "This sentance has a typo.\n")],
        expect: "sentance",
        expect_file: None,
    },
    RealTool {
        id: "stylelint",
        key: "stylelint",
        files: &[
            (
                ".stylelintrc.json",
                "{\n  \"rules\": {\n    \"color-no-invalid-hex\": true,\n    \"property-no-unknown\": true\n  }\n}\n",
            ),
            ("style.css", "body {\n  color:#333;\n  bad-prop: 1px;\n}\n"),
        ],
        expect: "property-no-unknown",
        expect_file: None,
    },
    RealTool {
        id: "markdown-link-check",
        key: "markdown-link-check",
        files: &[("README.md", "# Demo\n\n[bad](./missing.md)\n")],
        expect: "dead link",
        expect_file: None,
    },
    RealTool {
        id: "spectral",
        key: "spectral",
        files: &[
            (
                ".spectral.yaml",
                "rules:\n  info-description:\n    description: Info must have a description\n    given: $.info\n    severity: error\n    then:\n      field: description\n      function: truthy\n",
            ),
            (
                "openapi.yaml",
                "openapi: 3.0.0\ninfo:\n  title: Demo\n  version: 1.0.0\npaths: {}\n",
            ),
        ],
        expect: "info-description",
        expect_file: None,
    },
    RealTool {
        id: "pytest",
        key: "pytest",
        files: &[
            (
                "mathmod.py",
                "def add(a, b):\n    \"\"\"Add two numbers.\"\"\"\n    return a + b\n",
            ),
            (
                "test_math.py",
                "from mathmod import add\n\n\ndef test_add():\n    assert add(1, 2) == 3\n",
            ),
        ],
        expect: "1 passed",
        expect_file: None,
    },
    RealTool {
        id: "vitest",
        key: "vitest",
        files: &[
            (
                "package.json",
                "{\n  \"name\": \"demo\",\n  \"version\": \"1.0.0\"\n}\n",
            ),
            (
                "math.js",
                "export function add(a, b) {\n  return a + b;\n}\n",
            ),
            (
                "math.test.js",
                "import { describe, it, expect } from \"vitest\";\nimport { add } from \"./math.js\";\n\ndescribe(\"add\", () => {\n  it(\"works\", () => {\n    expect(add(1, 1)).toBe(2);\n  });\n});\n",
            ),
        ],
        expect: "passed",
        expect_file: None,
    },
    RealTool {
        id: "jscpd",
        key: "jscpd",
        files: &[
            (
                "src/a.js",
                "function alpha() {\n  const values = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];\n  const total = values.reduce((sum, value) => sum + value, 0);\n  return total;\n}\nmodule.exports = { alpha };\n",
            ),
            (
                "src/b.js",
                "function beta() {\n  const values = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];\n  const total = values.reduce((sum, value) => sum + value, 0);\n  return total;\n}\nmodule.exports = { beta };\n",
            ),
        ],
        expect: "exact clone",
        expect_file: None,
    },
    RealTool {
        id: "depcheck",
        key: "depcheck",
        files: &[
            (
                "package.json",
                "{\n  \"name\": \"demo\",\n  \"version\": \"1.0.0\",\n  \"dependencies\": {\n    \"left-pad\": \"1.3.0\"\n  }\n}\n",
            ),
            (
                "index.js",
                "import leftPad from \"left-pad\";\nimport axios from \"axios\";\nexport const value = leftPad(\"x\", 3);\nexport const client = axios;\n",
            ),
        ],
        expect: "missing dependencies",
        expect_file: None,
    },
    RealTool {
        id: "clang-format",
        key: "clang-format",
        files: &[("main.cpp", "int main() {\n  int x=1;return x;\n}\n")],
        expect: "clang-formatted",
        expect_file: None,
    },
    RealTool {
        id: "vulture",
        key: "vulture",
        files: &[(
            "src/bad.py",
            "import os\n\ndef unused_function():\n    return 1\n",
        )],
        expect: "unused",
        expect_file: None,
    },
    RealTool {
        id: "radon",
        key: "radon",
        files: &[(
            "src/complex.py",
            "def classify(x):\n    if x > 0:\n        if x > 10:\n            return 2\n    elif x < 0:\n        for i in range(3):\n            if i == x:\n                return 3\n    return 0\n",
        )],
        expect: " - b",
        expect_file: None,
    },
    RealTool {
        id: "yamale",
        key: "yamale",
        files: &[
            ("schema.yaml", "name: str(min=1)\nage: int()\n"),
            ("data.yaml", "name: demo\nage: not-a-number\n"),
        ],
        expect: "not a int",
        expect_file: None,
    },
    RealTool {
        id: "mkdocs",
        key: "mkdocs",
        files: &[
            ("mkdocs.yml", "site_name: Demo\nnav:\n  - Home: index.md\n"),
            ("docs/index.md", "# Demo\n\nWelcome.\n"),
        ],
        expect: "documentation built",
        expect_file: None,
    },
    RealTool {
        id: "pydocstyle",
        key: "pydocstyle",
        files: &[("src/bad.py", "def undocumented(x):\n    return x\n")],
        expect: "d100",
        expect_file: None,
    },
    RealTool {
        id: "mdformat",
        key: "mdformat",
        files: &[("README.md", "*   item one\n* item two\n")],
        expect: "not formatted",
        expect_file: None,
    },
    RealTool {
        id: "pycodestyle",
        key: "pycodestyle",
        files: &[("src/bad.py", "def f(x,y):\n    return x+y\n")],
        expect: "e231",
        expect_file: None,
    },
    RealTool {
        id: "pyflakes",
        key: "pyflakes",
        files: &[("src/bad.py", "import os\n\ndef f():\n    return 1\n")],
        expect: "unused",
        expect_file: None,
    },
    RealTool {
        id: "sphinx-build",
        key: "sphinx-build",
        files: &[
            ("conf.py", "project = 'Demo'\n"),
            ("index.rst", "Demo\n====\n\nWelcome.\n"),
        ],
        expect: "build succeeded",
        expect_file: Some(("_build/html/index.html", "Welcome.")),
    },
    RealTool {
        id: "robot-framework",
        key: "robot-framework",
        files: &[("suite.robot", "*** Test Cases ***\nExample\n    Log    hi\n")],
        expect: "pass",
        expect_file: None,
    },
];

fn run_tool_case(case: &RealTool, results: &mut Vec<EntryResult>) {
    let entry = plugincatalog::entry(case.id).expect("tool case is a catalog entry");
    let index = results
        .iter()
        .position(|row| row.id == case.id)
        .expect("tool case row");
    let mut row = results[index].clone();
    row.fixture = case
        .files
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    println!("== TOOL {} (tool {})", case.id, entry.server);
    let Some(_exe) = rstudio::pluginlsp::resolve(entry.server) else {
        row.overall = Outcome::Blocked;
        row.details
            .push(format!("executable not found on PATH: {}", entry.server));
        println!("   BLOCKED: executable not found");
        results[index] = row;
        return;
    };
    row.version = tool_version(entry.server);
    let root = scratch(&format!("tool-{}", case.id));
    let project = temp_project(case.id);
    for (name, text) in case.files {
        write(&project.join(name), text);
    }
    let (command, output, exit, tool_root) = run_tool_window_in(case.id, case.key, &root, &project);
    row.init = Outcome::Pass;
    row.completion = Outcome::Unsupported;
    row.hover = Outcome::Unsupported;
    row.navigation = Outcome::Unsupported;
    row.symbols = Outcome::Unsupported;
    row.formatting = Outcome::Unsupported;
    row.shutdown = Outcome::Unsupported;
    let mut matched = output.to_lowercase().contains(&case.expect.to_lowercase());
    row.details.push(format!("command: {command}"));
    row.details.push(format!("exit: {exit:?}"));
    if let Some((file, marker)) = case.expect_file {
        let path = project.join(file);
        let created = std::fs::read_to_string(&path)
            .map(|text| text.contains(marker))
            .unwrap_or(false);
        matched &= created;
        let full_path = project.join(file);
        row.details.push(format!(
            "file {}: {}",
            full_path.display(),
            if created { "created" } else { "missing" }
        ));
    }
    row.diagnostics = if matched {
        row.details
            .push(format!("output matched '{}'", case.expect));
        Outcome::Pass
    } else {
        row.details.push(format!(
            "expected '{}'; output: {}",
            case.expect,
            truncate(&output, 300)
        ));
        Outcome::Failed
    };
    row.overall = row.diagnostics;
    println!(
        "   version: {} | exit: {exit:?} | overall: {}",
        row.version,
        row.overall.text()
    );
    if !matched {
        println!("   FAILED: output: {}", truncate(&output, 400));
    }
    let _ = std::fs::remove_dir_all(&tool_root);
    let _ = std::fs::remove_dir_all(&project);
    results[index] = row;
}

/// Run one catalog tool-window command through `Studio::open_tool_window`
/// and return its expanded command, output and exit code.
fn run_tool_window_in(
    entry_id: &str,
    key: &str,
    root: &Path,
    project: &Path,
) -> (String, String, Option<i32>, PathBuf) {
    let mut studio = load_catalog_studio(entry_id, root, project);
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
    (command, output, exit_code, root.to_path_buf())
}

#[ignore = "needs the scratch tools under target/acceptance/tools; set RUSTUDIO_CATALOG_TOOLS=1"]
#[test]
fn catalog_real_acceptance_writes_report() {
    if std::env::var_os("RUSTUDIO_CATALOG_TOOLS").is_none() {
        eprintln!("RUSTUDIO_CATALOG_TOOLS is not set; skipping the catalog real-tool acceptance");
        return;
    }
    let _guard = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    ensure_tools_on_path();
    let mut results = base_results();
    for case in REAL_LSP_CASES {
        run_lsp_case(case, &mut results);
    }
    for case in REAL_TOOL_CASES {
        run_tool_case(case, &mut results);
    }
    finalize_availability(&mut results);
    let dir = acceptance_dir();
    write_acceptance_report(&dir, &results, "Rust Studio catalog acceptance report");

    let count = |outcome: Outcome| results.iter().filter(|row| row.overall == outcome).count();
    println!(
        "\n== acceptance report: {} entries | tested {} | pass {} | partial {} | failed {} | blocked {} | untested {}",
        results.len(),
        results.iter().filter(|row| row.overall.was_run()).count(),
        count(Outcome::Pass),
        count(Outcome::Partial),
        count(Outcome::Failed),
        count(Outcome::Blocked),
        count(Outcome::Untested),
    );
    println!("== report: {}", dir.join("catalog-acceptance.md").display());
    println!(
        "== report: {}",
        dir.join("catalog-acceptance.json").display()
    );
    let failed_tools: Vec<&str> = REAL_TOOL_CASES
        .iter()
        .filter(|case| {
            results
                .iter()
                .find(|row| row.id == case.id)
                .is_some_and(|row| row.overall == Outcome::Failed)
        })
        .map(|case| case.id)
        .collect();
    let failed_lsp: Vec<&str> = results
        .iter()
        .filter(|row| row.kind == "language-server" && row.overall == Outcome::Failed)
        .map(|row| row.id.as_str())
        .collect();
    if !failed_lsp.is_empty() {
        println!("== language servers that failed: {failed_lsp:?}");
    }
    assert!(
        failed_tools.is_empty(),
        "tool-window cases failed: {failed_tools:?} (see catalog-acceptance report)"
    );
    // A real server may initialize and answer requests yet still be Partial
    // (an empty hover/symbol result, or diagnostics that do not clear after the
    // fix). The gate requires real initialization; Failed servers stay in the
    // report and are listed above, never hidden.
    let lsp_initialized = results
        .iter()
        .filter(|row| row.kind == "language-server" && row.init == Outcome::Pass)
        .count();
    assert!(
        lsp_initialized >= 8,
        "only {lsp_initialized} language servers initialized (see report)"
    );
    assert!(
        count(Outcome::Pass) >= 20,
        "only {} integrations passed (see report)",
        count(Outcome::Pass)
    );
}
