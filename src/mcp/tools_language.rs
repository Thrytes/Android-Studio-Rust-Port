//! Language intelligence MCP tools: native symbol analysis, diagnostics and
//! optional LSP-backed semantic features.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use super::state::*;

pub fn dispatch(
    state: &mut McpState,
    name: &str,
    args: &Value,
    _cancel: &AtomicBool,
) -> Option<ToolOut> {
    let result = match name {
        "find_symbol" => find_symbol(state, args),
        "document_symbols" => document_symbols(state, args),
        "workspace_symbols" => workspace_symbols(state, args),
        "get_diagnostics" => get_diagnostics(state, args),
        "get_hover" => get_hover(state, args),
        "go_to_definition" => go_to_definition(state, args),
        "find_references" => find_references(state, args),
        "get_completions" => get_completions(state, args),
        "get_code_actions" => get_code_actions(state, args),
        "apply_code_action" => apply_code_action(state, args),
        "rename_symbol" => rename_symbol(state, args),
        "format_document" => format_document(state, args),
        "type_hierarchy" => type_hierarchy(state, args),
        "change_impact" => change_impact(state, args),
        _ => return None,
    };
    Some(result)
}

fn lsp_unavailable(tool: &str, reason: &str, mut extra: Value) -> Outcome {
    if let Some(object) = extra.as_object_mut() {
        object.insert("available".to_string(), json!(false));
        object.insert("tool".to_string(), json!(tool));
        object.insert("reason".to_string(), json!(reason));
    }
    Outcome::ok(
        format!("{tool} unavailable: {reason}\n"),
        extra,
    )
}

fn lsp_severity_name(severity: crate::lsp::Severity) -> &'static str {
    use crate::lsp::Severity;
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Hint => "hint",
    }
}

/// 1-based `line` and `column` (alias `character`) arguments -> 0-based LSP
/// position. Columns count UTF-16 code units, as in LSP.
fn position_args(args: &Value) -> Result<(usize, usize), ToolErr> {
    let line = req_u64(args, "line")?;
    if line == 0 {
        return Err((-32602, "line must be 1 or greater".to_string()));
    }
    let column = match args.get("column").or_else(|| args.get("character")) {
        None | Some(Value::Null) => 1,
        Some(value) => value
            .as_u64()
            .ok_or((-32602, "column must be a non-negative integer".to_string()))?,
    };
    if column == 0 {
        return Err((-32602, "column must be 1 or greater".to_string()));
    }
    let line = usize::try_from(line - 1).map_err(|_| (-32602, "line is too large".to_string()))?;
    let column =
        usize::try_from(column - 1).map_err(|_| (-32602, "column is too large".to_string()))?;
    Ok((line, column))
}

/// Source text for `path`: open buffer, live IDE buffer, then disk.
fn source_text_for(
    state: &McpState,
    index: usize,
    root: &Path,
    path: &Path,
    requested: &str,
) -> Result<String, ToolErr> {
    let workspace = &state.workspaces[index];
    let key = normalize_key(path);
    if let Some(entry) = workspace
        .docs
        .iter()
        .find(|entry| normalize_key(&entry.doc.path) == key)
    {
        return Ok(entry.doc.text.clone());
    }
    if let Some(live) = state.live_text_for(root, path)? {
        return Ok(live);
    }
    if path.is_file() {
        return read_text_file(path).map_err(|error| {
            (
                -32603,
                format!("could not read {requested}: {error}"),
            )
        });
    }
    Err((-32603, format!("could not read {requested}")))
}

fn path_prefers_kotlin(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase())
            .as_deref(),
        Some("kt" | "kts" | "java")
    )
}

/// Installed plugin server that serves `path`, if its executable resolves.
fn plugin_candidate(
    root: &Path,
    path: &Path,
) -> Option<(crate::pluginregistry::ServerSpec, String)> {
    let dir = plugins_dir(&json!({})).ok()?;
    let registry = plugin_registry(&dir)?;
    let spec = registry.servers.iter().find(|server| {
        crate::pluginlsp::language_matches_with_filetypes(server, path, &registry.filetypes)
    })?;
    if crate::pluginlsp::resolve(&spec.command).is_none() {
        return None;
    }
    let language = spec.language.clone();
    let _ = root;
    Some((spec.clone(), language))
}

fn start_plugin_lsp(
    root: &Path,
    spec: &crate::pluginregistry::ServerSpec,
) -> Result<(LspHandle, String), String> {
    let mut command = crate::pluginlsp::command(spec);
    crate::processext::hide_window(&mut command);
    let client = crate::lsp::LspClient::start(command, root).map_err(|error| {
        format!(
            "plugin server {} ({}) failed: {error}",
            spec.plugin, spec.command
        )
    })?;
    let provider = format!("plugin:{}", spec.plugin);
    Ok((
        LspHandle {
            language: spec.language.clone(),
            provider: provider.clone(),
            root: root.to_path_buf(),
            client,
            sent: HashMap::new(),
        },
        provider,
    ))
}

fn start_lsp(
    state: &McpState,
    index: usize,
    path: Option<&Path>,
) -> Result<(LspHandle, String), String> {
    let workspace = &state.workspaces[index];
    let root = workspace.root.clone();
    let try_kotlin = path.map(path_prefers_kotlin).unwrap_or(true);
    let mut kotlin_error = String::from("this file type is served by a file plugin, not Kotlin LSP");
    if try_kotlin {
        let analysis = workspace
            .sync
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .and_then(|report| report.model.variants.first().cloned())
            .map(|variant| crate::kotlin_lsp::AnalysisConfig::from_variant(&variant));
        match crate::kotlin_lsp::start(&root, analysis.as_ref()) {
            Ok(client) => {
                return Ok((
                    LspHandle {
                        language: "kotlin".to_string(),
                        provider: "kotlin-lsp".to_string(),
                        root: root.clone(),
                        client,
                        sent: HashMap::new(),
                    },
                    "kotlin-lsp".to_string(),
                ))
            }
            Err(error) => kotlin_error = error,
        }
    }
    // A plugin server that matches the file's type comes before the generic
    // Kotlin/Java fallback, so native file languages start the right server.
    if let Some(path) = path {
        if let Some((spec, _language)) = plugin_candidate(&root, path) {
            return start_plugin_lsp(&root, &spec);
        }
    }
    if let Some(registry) = plugins_dir(&json!({})).ok().and_then(|dir| plugin_registry(&dir)) {
        let candidate = if try_kotlin {
            registry
                .servers
                .iter()
                .find(|server| matches!(server.language.as_str(), "kotlin" | "java"))
                .or_else(|| if path.is_none() { registry.servers.first() } else { None })
        } else {
            None
        };
        if let Some(spec) = candidate {
            return start_plugin_lsp(&root, spec).map_err(|error| {
                format!("{kotlin_error}; {error}")
            });
        }
    }
    Err(kotlin_error)
}

fn ensure_lsp(state: &mut McpState, index: usize, path: &Path) -> Result<(), String> {
    let root = state.workspaces[index].root.clone();
    let wants_kotlin = path_prefers_kotlin(path);
    let plugin = if wants_kotlin {
        None
    } else {
        plugin_candidate(&root, path)
    };
    if let Some(existing) = state.workspaces[index].lsp.as_ref() {
        let reusable = if wants_kotlin {
            existing.provider == "kotlin-lsp"
                || (existing.provider.starts_with("plugin:")
                    && matches!(existing.language.as_str(), "kotlin" | "java"))
        } else {
            plugin
                .as_ref()
                .is_some_and(|(spec, _)| existing.provider == format!("plugin:{}", spec.plugin))
        };
        if reusable {
            return Ok(());
        }
    }
    state.workspaces[index].lsp = None;
    let (handle, _name) = start_lsp(state, index, Some(path))?;
    state.workspaces[index].lsp = Some(handle);
    Ok(())
}

fn sync_lsp(lsp: &mut LspHandle, docs: &[DocEntry]) {
    for entry in docs {
        let path = &entry.doc.path;
        let Some(language) = entry
            .language
            .as_deref()
            .or_else(|| crate::lsp::language_id(path))
        else {
            continue;
        };
        let key = normalize_key(path);
        match lsp.sent.get(&key) {
            None => {
                if lsp.client.did_open(path, language, &entry.doc.text).is_ok() {
                    lsp.sent
                        .insert(key, (entry.doc.version, entry.doc.text.len()));
                }
            }
            Some((version, len)) => {
                if *version != entry.doc.version || *len != entry.doc.text.len() {
                    if lsp.client.did_change(path, &entry.doc.text).is_ok() {
                        lsp.sent
                            .insert(key, (entry.doc.version, entry.doc.text.len()));
                    }
                }
            }
        }
    }
}

fn ensure_sent(lsp: &mut LspHandle, path: &Path, text: Option<&str>) -> Result<(), String> {
    let key = normalize_key(path);
    if lsp.sent.contains_key(&key) {
        return Ok(());
    }
    // Shared plugin servers (rstudio-files) handle many languages; use the
    // language of this file from the plugin's own filetype table.
    let language = if lsp.provider.starts_with("plugin:") {
        plugin_candidate(&lsp.root, path)
            .map(|(_, lang)| lang)
            .unwrap_or_else(|| lsp.language.clone())
    } else {
        lsp.language.clone()
    };
    let owned;
    let text = match text {
        Some(text) => text,
        None => {
            owned = read_text_file(path)?;
            &owned
        }
    };
    lsp.client
        .did_open(path, &language, text)
        .map_err(|error| format!("could not notify language server: {error}"))?;
    lsp.sent.insert(key, (0, text.len()));
    Ok(())
}

fn prepare_lsp(
    lsp: &mut LspHandle,
    docs: &[DocEntry],
    path: &Path,
    text: Option<&str>,
) -> Result<(), String> {
    sync_lsp(lsp, docs);
    ensure_sent(lsp, path, text)
}

fn inspection_diagnostics(text: &str, extension: &str) -> Vec<crate::lsp::Diagnostic> {
    let lines: Vec<&str> = text.lines().collect();
    crate::inspections::inspect(text, extension)
        .into_iter()
        .map(|finding| crate::lsp::Diagnostic {
            line: finding.line.saturating_sub(1),
            end_line: finding.line.saturating_sub(1),
            start_col: 0,
            end_col: lines
                .get(finding.line.saturating_sub(1))
                .map(|line| line.encode_utf16().count())
                .unwrap_or(0),
            severity: match finding.severity {
                crate::inspections::Severity::Error => crate::lsp::Severity::Error,
                crate::inspections::Severity::Warning => crate::lsp::Severity::Warning,
                crate::inspections::Severity::WeakWarning => crate::lsp::Severity::Info,
                crate::inspections::Severity::Hint => crate::lsp::Severity::Hint,
            },
            message: finding.message,
            source: Some("rstudio-inspection".to_string()),
        })
        .collect()
}

fn local_diagnostics(text: &str, extension: &str) -> Vec<crate::lsp::Diagnostic> {
    let mut diagnostics = crate::lsp::local_diagnostics(text, extension);
    diagnostics.extend(inspection_diagnostics(text, extension));
    diagnostics
}

fn diagnostic_json(file: &str, diagnostic: &crate::lsp::Diagnostic) -> Value {
    json!({
        "file": file,
        "line": diagnostic.line + 1,
        "column": diagnostic.start_col + 1,
        "end_line": diagnostic.end_line + 1,
        "end_column": diagnostic.end_col + 1,
        "severity": lsp_severity_name(diagnostic.severity),
        "message": diagnostic.message,
        "source": diagnostic.source,
    })
}

fn wait_for_diagnostics(
    client: &crate::lsp::LspClient,
    path: &Path,
    wait: Duration,
) -> (Vec<crate::lsp::Diagnostic>, bool) {
    let start = Instant::now();
    loop {
        let diagnostics = client.diagnostics_for(path);
        if !diagnostics.is_empty() {
            return (diagnostics, true);
        }
        if start.elapsed() >= wait {
            return (diagnostics, false);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

// ------------------------------------------------------- native analysis

fn find_symbol(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let query = req_str(args, "query")?;
    let sources = {
        let workspace = &state.workspaces[index];
        state.merged_sources(workspace)?
    };
    let borrowed: Vec<(String, &str)> = sources
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();
    let project_index = crate::project_index::ProjectIndex::build(&borrowed);
    let matches = project_index.query(&query);
    let shown: Vec<&crate::project_index::Entry> = matches.iter().take(50).copied().collect();
    let mut out = String::new();
    for entry in &shown {
        out.push_str(&format!(
            "{} [{}] {}:{}\n",
            entry.name, entry.suffix, entry.path, entry.line
        ));
    }
    if matches.is_empty() {
        out.push_str(&format!("no symbol matching {query}\n"));
    } else if matches.len() > 50 {
        out.push_str(&format!("... {} more\n", matches.len() - 50));
    }
    Ok(Outcome::ok(
        out,
        json!({
            "available": true,
            "approximate": true,
            "source": "project_index",
            "query": query,
            "matches": shown.iter().map(|entry| json!({
                "name": entry.name,
                "kind": entry.suffix,
                "path": entry.path,
                "line": entry.line,
            })).collect::<Vec<_>>(),
            "total": matches.len(),
            "truncated": matches.len() > 50,
        }),
    ))
}

fn structure_kind_name(kind: crate::structure::ItemKind) -> &'static str {
    use crate::structure::ItemKind;
    match kind {
        ItemKind::Class => "class",
        ItemKind::Interface => "interface",
        ItemKind::Enum => "enum",
        ItemKind::Method => "method",
        ItemKind::Field => "field",
        ItemKind::Element => "element",
    }
}

fn document_symbols(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let path = resolve_in_project(&root, &requested)?;
    let text = source_text_for(state, index, &root, &path, &requested)?;
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let mut items = crate::structure::parse(&text, extension);
    let mut source = "structure";
    let mut approximate = true;
    let mut language: Option<String> = None;
    // A plugin language server owns files the small local outline does not
    // parse (for example Python, Nim, Go). Use the real documentSymbol
    // response when one is installed and running; otherwise keep the local
    // structure result (possibly empty) exactly as before.
    if items.is_empty() {
        if ensure_lsp(state, index, &path).is_ok() {
            let workspace = &mut state.workspaces[index];
            let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
            let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
            if prepare_lsp(lsp, docs, &path, Some(&text)).is_ok() {
                if let Ok(found) = lsp.client.document_symbols(&path) {
                    let converted = crate::structure::from_lsp_symbols(&found);
                    if !converted.is_empty() {
                        items = converted;
                        source = "lsp";
                        approximate = false;
                        language = Some(lsp.language.clone());
                    }
                }
            }
        }
    }
    let symbols: Vec<Value> = items
        .iter()
        .map(|item| {
            json!({
                "name": item.label,
                "kind": structure_kind_name(item.kind),
                "line": item.line,
                "depth": item.depth,
            })
        })
        .collect();
    let shown = relative_display(&root, &path);
    let mut out = String::new();
    for item in &items {
        out.push_str(&format!(
            "{}{} {} (line {})\n",
            "  ".repeat(item.depth),
            item.kind.badge(),
            item.label,
            item.line
        ));
    }
    if items.is_empty() {
        out.push_str(&format!("no symbols found in {shown}\n"));
    }
    Ok(Outcome::ok(
        out,
        json!({
            "available": true,
            "approximate": approximate,
            "source": source,
            "language": language,
            "path": shown,
            "symbols": symbols,
            "count": symbols.len(),
        }),
    ))
}

fn workspace_symbols(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let query = arg_str(args, "query").unwrap_or_default();
    let max = opt_u64(args, "max", 100)?.min(500) as usize;
    let sources = {
        let workspace = &state.workspaces[index];
        state.merged_sources(workspace)?
    };
    let borrowed: Vec<(String, &str)> = sources
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();
    let project_index = crate::project_index::ProjectIndex::build(&borrowed);
    let matches = project_index.query(&query);
    let shown: Vec<&crate::project_index::Entry> = matches.iter().take(max).copied().collect();
    let mut out = String::new();
    for entry in &shown {
        out.push_str(&format!(
            "{} [{}] {}:{}\n",
            entry.name, entry.suffix, entry.path, entry.line
        ));
    }
    if matches.is_empty() {
        out.push_str(&format!("no symbol matching {query}\n"));
    } else if matches.len() > max {
        out.push_str(&format!("... {} more\n", matches.len() - max));
    }
    Ok(Outcome::ok(
        out,
        json!({
            "available": true,
            "approximate": true,
            "source": "project_index",
            "query": query,
            "symbols": shown.iter().map(|entry| json!({
                "name": entry.name,
                "kind": entry.suffix,
                "path": entry.path,
                "line": entry.line,
            })).collect::<Vec<_>>(),
            "total": matches.len(),
            "truncated": matches.len() > max,
        }),
    ))
}

fn type_hierarchy(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let wanted = req_str(args, "type")?;
    let sources = {
        let workspace = &state.workspaces[index];
        state.merged_sources(workspace)?
    };
    let mut declarations = Vec::new();
    for (path, text) in &sources {
        declarations.extend(crate::typehierarchy::parse_declarations(path, text));
    }
    let summary = crate::typehierarchy::summary(&declarations, &wanted);
    let nodes = crate::typehierarchy::tree(&declarations, &wanted);
    let supertypes: Vec<String> = crate::typehierarchy::supertypes(&declarations, &wanted)
        .into_iter()
        .map(str::to_string)
        .collect();
    let subtypes: Vec<String> = crate::typehierarchy::subtypes(&declarations, &wanted)
        .into_iter()
        .map(str::to_string)
        .collect();
    let mut out = summary.clone();
    for node in &nodes {
        out.push('\n');
        out.push_str(&"  ".repeat(node.depth));
        out.push_str(&node.name);
        if let Some(parent) = &node.parent {
            out.push_str(&format!(" <- {parent}"));
        }
    }
    out.push('\n');
    Ok(Outcome::ok(
        out,
        json!({
            "available": true,
            "approximate": true,
            "source": "typehierarchy",
            "type": wanted,
            "summary": summary,
            "supertypes": supertypes,
            "subtypes": subtypes,
            "nodes": nodes.iter().map(|node| json!({
                "name": node.name,
                "depth": node.depth,
                "parent": node.parent,
            })).collect::<Vec<_>>(),
        }),
    ))
}

fn change_impact(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let symbol = req_str(args, "symbol")?;
    let sources = {
        let workspace = &state.workspaces[index];
        state.merged_sources(workspace)?
    };
    let files: Vec<(String, &str)> = sources
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();
    let impact = crate::impact::analyze(&files, &symbol, None);
    let mut out = impact.summary();
    for reference in &impact.references {
        out.push_str(&format!(
            "\n{}:{} [{}] {}",
            reference.path, reference.line, reference.kind, reference.text
        ));
    }
    if !impact.tests.is_empty() {
        out.push_str(&format!("\ntests: {}", impact.tests.join(", ")));
    }
    out.push('\n');
    Ok(Outcome::ok(
        out,
        json!({
            "available": true,
            "approximate": true,
            "source": "impact",
            "symbol": symbol,
            "summary": impact.summary(),
            "confidence": impact.confidence.label(),
            "modules": impact.modules,
            "tests": impact.tests,
            "references": impact.references.iter().map(|reference| json!({
                "path": reference.path,
                "line": reference.line,
                "kind": reference.kind,
                "text": reference.text,
            })).collect::<Vec<_>>(),
        }),
    ))
}

// ------------------------------------------------------------ diagnostics

fn get_diagnostics(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let wait_ms = opt_u64(args, "timeout_ms", 1000)?.min(10_000);
    let wait = Duration::from_millis(wait_ms);
    let Some(requested) = arg_str(args, "path") else {
        let sources = {
            let workspace = &state.workspaces[index];
            state.merged_sources(workspace)?
        };
        let mut diagnostics_json = Vec::new();
        let mut text = String::new();
        for (path, source) in &sources {
            let extension = Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("");
            let relative = relative_display(&root, Path::new(path));
            for diagnostic in local_diagnostics(source, extension) {
                text.push_str(&format!(
                    "{relative}:{}:{}: {} [{}] {}\n",
                    diagnostic.line + 1,
                    diagnostic.start_col + 1,
                    lsp_severity_name(diagnostic.severity),
                    diagnostic.source.as_deref().unwrap_or("local"),
                    diagnostic.message
                ));
                diagnostics_json.push(diagnostic_json(&relative, &diagnostic));
            }
        }
        text.push_str(&format!("{} diagnostic(s)\n", diagnostics_json.len()));
        return Ok(Outcome::ok(
            text,
            json!({
                "available": true,
                "scope": "workspace",
                "approximate": true,
                "source": "local-inspections",
                "diagnostics": diagnostics_json,
                "count": diagnostics_json.len(),
            }),
        ));
    };
    let path = resolve_in_project(&root, &requested)?;
    let text = source_text_for(state, index, &root, &path, &requested)?;
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let local = local_diagnostics(&text, extension);

    let mut lsp_reason: Option<String> = None;
    let mut server: Vec<crate::lsp::Diagnostic> = Vec::new();
    let mut lsp_reported = false;
    let mut lsp_language: Option<String> = None;
    match ensure_lsp(state, index, &path) {
        Err(reason) => lsp_reason = Some(reason),
        Ok(()) => {
            let workspace = &mut state.workspaces[index];
            let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
            let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
            match prepare_lsp(lsp, docs, &path, Some(&text)) {
                Ok(()) => {
                    lsp_language = Some(lsp.language.clone());
                    let (found, reported) = wait_for_diagnostics(&lsp.client, &path, wait);
                    server = found;
                    lsp_reported = reported;
                }
                Err(reason) => lsp_reason = Some(reason),
            }
        }
    }
    let merged = crate::lsp::merged_diagnostics(&server, &local);
    let shown = relative_display(&root, &path);
    let diagnostics_json: Vec<Value> = merged
        .iter()
        .map(|diagnostic| diagnostic_json(&shown, diagnostic))
        .collect();
    let mut out = String::new();
    for diagnostic in &merged {
        out.push_str(&format!(
            "{shown}:{}:{}: {} [{}] {}\n",
            diagnostic.line + 1,
            diagnostic.start_col + 1,
            lsp_severity_name(diagnostic.severity),
            diagnostic.source.as_deref().unwrap_or("local"),
            diagnostic.message
        ));
    }
    out.push_str(&format!("{} diagnostic(s)\n", merged.len()));
    let lsp_available = lsp_reason.is_none();
    Ok(Outcome::ok(
        out,
        json!({
            "available": true,
            "path": shown,
            "lsp": {
                "available": lsp_available,
                "language": lsp_language,
                "diagnostic_count": server.len(),
                "published": lsp_reported,
                "reason": lsp_reason,
            },
            "approximate": !lsp_available,
            "diagnostics": diagnostics_json,
            "count": diagnostics_json.len(),
        }),
    ))
}

// ------------------------------------------------------------- LSP tools

fn get_hover(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let (line, character) = position_args(args)?;
    let path = resolve_in_project(&root, &requested)?;
    let text = match source_text_for(state, index, &root, &path, &requested) {
        Ok(text) => text,
        Err(error) => return Err(error),
    };
    if let Err(reason) = ensure_lsp(state, index, &path) {
        return Ok(lsp_unavailable(
            "get_hover",
            &reason,
            json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
        ));
    }
    let workspace = &mut state.workspaces[index];
    let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
    let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
    if let Err(reason) = prepare_lsp(lsp, docs, &path, Some(&text)) {
        return Ok(lsp_unavailable(
            "get_hover",
            &reason,
            json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
        ));
    }
    match lsp.client.hover(&path, line, character) {
        Ok(hover) => {
            let shown = relative_display(&root, &path);
            let out = match &hover {
                Some(text) => format!("{text}\n"),
                None => format!("no hover information at {shown}:{}:{}\n", line + 1, character + 1),
            };
            Ok(Outcome::ok(
                out,
                json!({
                    "available": true,
                    "approximate": false,
                    "source": "lsp",
                    "language": lsp.language,
                    "path": shown,
                    "line": line + 1,
                    "column": character + 1,
                    "hover": hover,
                }),
            ))
        }
        Err(error) => Err((-32603, format!("hover failed: {error}"))),
    }
}

fn definition_locations_json(root: &Path, locations: &[crate::lsp::Location]) -> Vec<Value> {
    locations
        .iter()
        .map(|location| {
            json!({
                "path": relative_display(root, &location.path),
                "line": location.line + 1,
                "column": location.character + 1,
            })
        })
        .collect()
}

fn go_to_definition(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let (line, character) = position_args(args)?;
    let path = resolve_in_project(&root, &requested)?;
    let text = source_text_for(state, index, &root, &path, &requested)?;
    if let Err(reason) = ensure_lsp(state, index, &path) {
        return Ok(lsp_unavailable(
            "go_to_definition",
            &reason,
            json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
        ));
    }
    let workspace = &mut state.workspaces[index];
    let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
    let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
    if let Err(reason) = prepare_lsp(lsp, docs, &path, Some(&text)) {
        return Ok(lsp_unavailable(
            "go_to_definition",
            &reason,
            json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
        ));
    }
    match lsp.client.definition(&path, line, character) {
        Ok(locations) => {
            let locations_json = definition_locations_json(&root, &locations);
            let mut out = String::new();
            for location in &locations {
                out.push_str(&format!(
                    "{}:{}:{}\n",
                    relative_display(&root, &location.path),
                    location.line + 1,
                    location.character + 1
                ));
            }
            if locations.is_empty() {
                out.push_str("no definition found\n");
            }
            Ok(Outcome::ok(
                out,
                json!({
                    "available": true,
                    "approximate": false,
                    "source": "lsp",
                    "language": lsp.language,
                    "locations": locations_json,
                }),
            ))
        }
        Err(error) => Err((-32603, format!("go_to_definition failed: {error}"))),
    }
}

fn word_at(text: &str, offset: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut offset = offset.min(chars.len());
    if offset == chars.len() {
        offset = offset.saturating_sub(1);
    }
    if !(chars[offset].is_alphanumeric() || chars[offset] == '_') {
        if offset > 0 && (chars[offset - 1].is_alphanumeric() || chars[offset - 1] == '_') {
            offset -= 1;
        } else {
            return None;
        }
    }
    let mut start = offset;
    while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
        start -= 1;
    }
    let mut end = offset + 1;
    while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_') {
        end += 1;
    }
    Some(chars[start..end].iter().collect())
}

fn find_references(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let (line, character) = position_args(args)?;
    let include_declaration = opt_bool(args, "include_declaration", true)?;
    let allow_approximate = opt_bool(args, "allow_approximate", false)?;
    let path = resolve_in_project(&root, &requested)?;
    let text = source_text_for(state, index, &root, &path, &requested)?;
    let mut reason = None;
    if let Err(error) = ensure_lsp(state, index, &path) {
        reason = Some(error);
    } else {
        let workspace = &mut state.workspaces[index];
        let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
        let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
        match prepare_lsp(lsp, docs, &path, Some(&text)) {
            Ok(()) => match lsp.client.references(&path, line, character, include_declaration) {
                Ok(locations) => {
                    let locations_json = definition_locations_json(&root, &locations);
                    let mut out = String::new();
                    for location in &locations {
                        out.push_str(&format!(
                            "{}:{}:{}\n",
                            relative_display(&root, &location.path),
                            location.line + 1,
                            location.character + 1
                        ));
                    }
                    if locations.is_empty() {
                        out.push_str("no references found\n");
                    }
                    return Ok(Outcome::ok(
                        out,
                        json!({
                            "available": true,
                            "approximate": false,
                            "source": "lsp",
                            "language": lsp.language,
                            "locations": locations_json,
                            "count": locations_json.len(),
                        }),
                    ));
                }
                Err(error) => return Err((-32603, format!("find_references failed: {error}"))),
            },
            Err(error) => reason = Some(error),
        }
    }
    let reason = reason.unwrap_or_else(|| "language server unavailable".to_string());
    if !allow_approximate {
        return Ok(lsp_unavailable(
            "find_references",
            &reason,
            json!({
                "path": relative_display(&root, &path),
                "line": line + 1,
                "column": character + 1,
                "hint": "pass allow_approximate: true to use the text scanner",
            }),
        ));
    }
    let symbol = arg_str(args, "symbol").or_else(|| {
        let offset = crate::lsp::offset_at(&text, line, character);
        word_at(&text, offset)
    });
    let Some(symbol) = symbol else {
        return Err((-32602, "could not determine the symbol at the position; pass symbol".to_string()));
    };
    let sources = {
        let workspace = &state.workspaces[index];
        state.merged_sources(workspace)?
    };
    let files: Vec<(String, &str)> = sources
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();
    let occurrences = crate::renamesites::find(&files, &symbol);
    let mut out = String::new();
    for occurrence in &occurrences {
        out.push_str(&format!(
            "{}:{} (offset {})\n",
            occurrence.path,
            occurrence.line,
            // renamesites start is a character offset; approximate column is
            // computed from the line text when available.
            occurrence.start
        ));
    }
    out.push_str(&format!(
        "{} approximate reference(s) for {symbol} (text scanner)\n",
        occurrences.len()
    ));
    Ok(Outcome::ok(
        out,
        json!({
            "available": true,
            "approximate": true,
            "source": "text-scanner",
            "reason": reason,
            "symbol": symbol,
            "references": occurrences.iter().map(|occurrence| json!({
                "path": occurrence.path,
                "line": occurrence.line,
                "start_offset": occurrence.start,
                "end_offset": occurrence.end,
            })).collect::<Vec<_>>(),
            "count": occurrences.len(),
        }),
    ))
}

fn get_completions(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let (line, character) = position_args(args)?;
    let max = opt_u64(args, "max", 100)?.min(1000) as usize;
    let path = resolve_in_project(&root, &requested)?;
    let text = source_text_for(state, index, &root, &path, &requested)?;
    if let Err(reason) = ensure_lsp(state, index, &path) {
        return Ok(lsp_unavailable(
            "get_completions",
            &reason,
            json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
        ));
    }
    let workspace = &mut state.workspaces[index];
    let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
    let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
    if let Err(reason) = prepare_lsp(lsp, docs, &path, Some(&text)) {
        return Ok(lsp_unavailable(
            "get_completions",
            &reason,
            json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
        ));
    }
    match lsp.client.completion(&path, line, character) {
        Ok(items) => {
            let total = items.len();
            let shown: Vec<&crate::lsp::CompletionItem> = items.iter().take(max).collect();
            let items_json: Vec<Value> = shown
                .iter()
                .map(|item| {
                    json!({
                        "label": item.label,
                        "detail": item.detail,
                        "insert_text": item.insert_text,
                        "has_text_edit": item.text_edit.is_some(),
                    })
                })
                .collect();
            let mut out = String::new();
            for item in &shown {
                match &item.detail {
                    Some(detail) if !detail.is_empty() => {
                        out.push_str(&format!("{} — {detail}\n", item.label))
                    }
                    _ => out.push_str(&format!("{}\n", item.label)),
                }
            }
            if items.is_empty() {
                out.push_str("no completions at this position\n");
            } else if total > max {
                out.push_str(&format!("... {} more\n", total - max));
            }
            Ok(Outcome::ok(
                out,
                json!({
                    "available": true,
                    "approximate": false,
                    "source": "lsp",
                    "language": lsp.language,
                    "items": items_json,
                    "total": total,
                    "truncated": total > max,
                }),
            ))
        }
        Err(error) => Err((-32603, format!("get_completions failed: {error}"))),
    }
}

fn code_action_json(index: usize, action: &crate::lsp::CodeAction) -> Value {
    json!({
        "index": index,
        "title": action.title,
        "kind": action.kind,
        "has_edit": action.edit.is_some(),
        "command": action.command.as_ref().map(|command| command.command.clone()),
    })
}

fn get_code_actions(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let (line, character) = position_args(args)?;
    let path = resolve_in_project(&root, &requested)?;
    let text = source_text_for(state, index, &root, &path, &requested)?;
    if let Err(reason) = ensure_lsp(state, index, &path) {
        return Ok(lsp_unavailable(
            "get_code_actions",
            &reason,
            json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
        ));
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let workspace = &mut state.workspaces[index];
    let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
    let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
    if let Err(reason) = prepare_lsp(lsp, docs, &path, Some(&text)) {
        return Ok(lsp_unavailable(
            "get_code_actions",
            &reason,
            json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
        ));
    }
    let mut diagnostics = local_diagnostics(&text, extension);
    diagnostics.extend(lsp.client.diagnostics_for(&path));
    let diagnostics = crate::lsp::merged_diagnostics(&diagnostics, &[]);
    match lsp.client.code_actions(&path, line, character, &diagnostics) {
        Ok(actions) => {
            let actions_json: Vec<Value> = actions
                .iter()
                .enumerate()
                .map(|(index, action)| code_action_json(index, action))
                .collect();
            let mut out = String::new();
            for action in &actions {
                out.push_str(&format!(
                    "{}. {}{}\n",
                    action.title,
                    action
                        .kind
                        .as_deref()
                        .map(|kind| format!(" [{kind}]"))
                        .unwrap_or_default(),
                    if action.edit.is_some() {
                        " (edit)"
                    } else if action.command.is_some() {
                        " (command)"
                    } else {
                        ""
                    }
                ));
            }
            if actions.is_empty() {
                out.push_str("no code actions at this position\n");
            }
            Ok(Outcome::ok(
                out,
                json!({
                    "available": true,
                    "approximate": false,
                    "source": "lsp",
                    "environment": lsp.language,
                    "actions": actions_json,
                    "count": actions_json.len(),
                }),
            ))
        }
        Err(error) => Err((-32603, format!("get_code_actions failed: {error}"))),
    }
}

struct AppliedWorkspaceEdit {
    files: usize,
    changed_files: usize,
    edits: usize,
    updated_documents: Vec<String>,
    written_files: Vec<String>,
}

fn apply_workspace_edit_to_state(
    state: &mut McpState,
    index: usize,
    edit: &crate::lsp::WorkspaceEdit,
) -> Result<AppliedWorkspaceEdit, ToolErr> {
    let root = state.workspaces[index].root.clone();
    let total_edits: usize = edit.changes.iter().map(|(_, edits)| edits.len()).sum();
    let staged = {
        let workspace = &state.workspaces[index];
        crate::lsp::stage_workspace_edit(edit, |path| {
            let absolute = if path.is_absolute() {
                path.to_path_buf()
            } else {
                root.join(path)
            };
            let key = normalize_key(&absolute);
            workspace
                .docs
                .iter()
                .find(|entry| normalize_key(&entry.doc.path) == key)
                .map(|entry| entry.doc.text.clone())
                .or_else(|| read_text_file(&absolute).ok())
        })
        .map_err(|message| (-32603, message))?
    };

    let mut result = AppliedWorkspaceEdit {
        files: edit.changes.len(),
        changed_files: 0,
        edits: total_edits,
        updated_documents: Vec::new(),
        written_files: Vec::new(),
    };
    let mut reopen_lsp: Vec<PathBuf> = Vec::new();
    for (raw_path, after) in staged {
        let absolute = if raw_path.is_absolute() {
            raw_path.clone()
        } else {
            root.join(&raw_path)
        };
        let requested = absolute.display().to_string();
        let absolute = resolve_in_project(&root, &requested)?;
        let shown = relative_display(&root, &absolute);
        let key = normalize_key(&absolute);
        if let Some(doc_index) = state.workspaces[index].doc_by_path(&absolute) {
            let entry = &mut state.workspaces[index].docs[doc_index];
            if entry.live {
                return Err((
                    -32602,
                    format!(
                        "conflict: document {} is a read-only live session snapshot; apply the change in the IDE ({shown})",
                        entry.id
                    ),
                ));
            }
            let old = entry.doc.text.clone();
            let before = entry.doc.caret_state();
            entry.doc.text = after;
            let (caret, anchor) = (entry.doc.caret, entry.doc.anchor);
            entry.doc.set_caret(caret, anchor);
            let after_caret = entry.doc.caret_state();
            entry.doc.record_command(&old, before, after_caret);
            result.updated_documents.push(entry.id.clone());
            result.changed_files += 1;
        } else {
            if let Some(live) = state.live_text_for(&root, &absolute)? {
                let disk = read_text_file(&absolute).unwrap_or_default();
                if live != disk {
                    return Err((
                        -32602,
                        format!(
                            "conflict: a live IDE buffer has unsaved changes for {shown}; save it in the IDE first"
                        ),
                    ));
                }
            }
            let bytes = std::fs::read(&absolute).map_err(|error| {
                (
                    -32603,
                    format!("could not read {}: {error}", absolute.display()),
                )
            })?;
            let decoded = crate::encoding::decode(&bytes);
            let encoded = crate::encoding::encode(&after, decoded.encoding);
            write_file_atomic(&absolute, &encoded).map_err(|error| {
                (
                    -32603,
                    format!("could not write {}: {error}", absolute.display()),
                )
            })?;
            state.workspaces[index].invalidate_file_cache();
            reopen_lsp.push(absolute.clone());
            result.written_files.push(shown);
            result.changed_files += 1;
        }
        let _ = key;
    }
    if let Some(lsp) = state.workspaces[index].lsp.as_mut() {
        for path in &reopen_lsp {
            let _ = lsp.client.did_close(path);
            lsp.sent.remove(&normalize_key(path));
        }
    }
    Ok(result)
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let temp = parent.join(format!(
        ".{name}.mcp-{}-{}.tmp",
        std::process::id(),
        now_ms()
    ));
    std::fs::write(&temp, bytes)?;
    match std::fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

fn apply_code_action(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let (line, character) = position_args(args)?;
    let path = resolve_in_project(&root, &requested)?;
    let text = source_text_for(state, index, &root, &path, &requested)?;
    if let Err(reason) = ensure_lsp(state, index, &path) {
        return Ok(lsp_unavailable(
            "apply_code_action",
            &reason,
            json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
        ));
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let selected_index = opt_u64(args, "index", 0)? as usize;
    let wanted_title = arg_str(args, "title");
    let action = {
        let workspace = &mut state.workspaces[index];
        let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
        let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
        if let Err(reason) = prepare_lsp(lsp, docs, &path, Some(&text)) {
            return Ok(lsp_unavailable(
                "apply_code_action",
                &reason,
                json!({"path": relative_display(&root, &path), "line": line + 1, "column": character + 1}),
            ));
        }
        let mut diagnostics = local_diagnostics(&text, extension);
        diagnostics.extend(lsp.client.diagnostics_for(&path));
        let diagnostics = crate::lsp::merged_diagnostics(&diagnostics, &[]);
        let actions = match lsp.client.code_actions(&path, line, character, &diagnostics) {
            Ok(actions) => actions,
            Err(error) => {
                return Err((-32603, format!("get_code_actions failed: {error}")));
            }
        };
        let chosen = match &wanted_title {
            Some(title) => actions
                .iter()
                .find(|action| &action.title == title)
                .or_else(|| actions.iter().find(|action| action.title.contains(title)))
                .cloned(),
            None => actions.get(selected_index).cloned(),
        };
        let Some(action) = chosen else {
            return Err((
                -32602,
                format!(
                    "no matching code action at {}:{}:{} ({} available)",
                    relative_display(&root, &path),
                    line + 1,
                    character + 1,
                    actions.len()
                ),
            ));
        };
        action
    };
    if let Some(edit) = &action.edit {
        let applied = apply_workspace_edit_to_state(state, index, edit)?;
        let text_out = format!(
            "applied code action \"{}\": changed {} file(s) ({} edit(s))\n",
            action.title, applied.changed_files, applied.edits
        );
        return Ok(Outcome::ok(
            text_out,
            json!({
                "available": true,
                "applied": true,
                "kind": "edit",
                "title": action.title,
                "action_kind": action.kind,
                "files": applied.files,
                "changed_files": applied.changed_files,
                "edits": applied.edits,
                "updated_documents": applied.updated_documents,
                "written_files": applied.written_files,
            }),
        ));
    }
    if let Some(command) = &action.command {
        let executed = {
            let lsp = state.workspaces[index].lsp.as_ref().expect("LSP was just ensured");
            lsp.client
                .execute_command(&command.command, command.arguments.clone())
        };
        match executed {
            Ok(()) => {
                return Ok(Outcome::ok(
                    format!(
                        "applied code action \"{}\" via language-server command {}\n",
                        action.title, command.command
                    ),
                    json!({
                        "available": true,
                        "applied": true,
                        "kind": "command",
                        "title": action.title,
                        "action_kind": action.kind,
                        "command": command.command,
                        "note": "the language server executed the command; any resulting edits are applied by the server",
                    }),
                ));
            }
            Err(error) => return Err((-32603, format!("code action command failed: {error}"))),
        }
    }
    Err((
        -32603,
        format!(
            "code action \"{}\" provides neither an edit nor a command",
            action.title
        ),
    ))
}

fn rename_symbol(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let (line, character) = position_args(args)?;
    let new_name = req_str(args, "new_name")?;
    if new_name.trim().is_empty() {
        return Err((-32602, "new_name must not be empty".to_string()));
    }
    let allow_approximate = opt_bool(args, "allow_approximate", false)?;
    let path = resolve_in_project(&root, &requested)?;
    let text = source_text_for(state, index, &root, &path, &requested)?;
    let mut reason = None;
    if let Err(error) = ensure_lsp(state, index, &path) {
        reason = Some(error);
    } else {
        let workspace = &mut state.workspaces[index];
        let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
        let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
        match prepare_lsp(lsp, docs, &path, Some(&text)) {
            Ok(()) => match lsp.client.rename(&path, line, character, &new_name) {
                Ok(Some(edit)) => {
                    let applied = apply_workspace_edit_to_state(state, index, &edit)?;
                    let text_out = format!(
                        "renamed symbol to {new_name}: {} edit(s) in {} changed file(s)\n",
                        applied.edits, applied.changed_files
                    );
                    return Ok(Outcome::ok(
                        text_out,
                        json!({
                            "available": true,
                            "approximate": false,
                            "source": "lsp",
                            "renamed": applied.changed_files > 0,
                            "new_name": new_name,
                            "files": applied.files,
                            "changed_files": applied.changed_files,
                            "edits": applied.edits,
                            "updated_documents": applied.updated_documents,
                            "written_files": applied.written_files,
                        }),
                    ));
                }
                Ok(None) => {
                    return Err((
                        -32603,
                        format!(
                            "language server declined to rename the symbol at {}:{}:{}",
                            relative_display(&root, &path),
                            line + 1,
                            character + 1
                        ),
                    ));
                }
                Err(error) => return Err((-32603, format!("rename_symbol failed: {error}"))),
            },
            Err(error) => reason = Some(error),
        }
    }
    let reason = reason.unwrap_or_else(|| "language server unavailable".to_string());
    if !allow_approximate {
        return Ok(lsp_unavailable(
            "rename_symbol",
            &reason,
            json!({
                "path": relative_display(&root, &path),
                "line": line + 1,
                "column": character + 1,
                "new_name": new_name,
                "hint": "pass allow_approximate: true to use the comment/string-aware text renamer",
            }),
        ));
    }
    let symbol = arg_str(args, "symbol").or_else(|| {
        let offset = crate::lsp::offset_at(&text, line, character);
        word_at(&text, offset)
    });
    let Some(symbol) = symbol else {
        return Err((
            -32602,
            "could not determine the symbol at the position; pass symbol".to_string(),
        ));
    };
    let sources = {
        let workspace = &state.workspaces[index];
        state.merged_sources(workspace)?
    };
    let mut changes: Vec<Value> = Vec::new();
    let mut total_replacements = 0usize;
    for (path_text, source) in &sources {
        let (after, replaced) = crate::renamesites::rename_in_text(source, &symbol, &new_name);
        if replaced == 0 {
            continue;
        }
        let raw = PathBuf::from(path_text);
        let absolute = resolve_in_project(&root, &raw.display().to_string())?;
        let shown = relative_display(&root, &absolute);
        if let Some(doc_index) = state.workspaces[index].doc_by_path(&absolute) {
            let entry = &mut state.workspaces[index].docs[doc_index];
            if entry.live {
                return Err((
                    -32602,
                    format!(
                        "conflict: document {} is a read-only live session snapshot; rename in the IDE ({shown})",
                        entry.id
                    ),
                ));
            }
            let old = entry.doc.text.clone();
            let before = entry.doc.caret_state();
            entry.doc.text = after;
            let (caret, anchor) = (entry.doc.caret, entry.doc.anchor);
            entry.doc.set_caret(caret, anchor);
            let after_caret = entry.doc.caret_state();
            entry.doc.record_command(&old, before, after_caret);
        } else {
            if let Some(live) = state.live_text_for(&root, &absolute)? {
                let disk = read_text_file(&absolute).unwrap_or_default();
                if live != disk {
                    return Err((
                        -32602,
                        format!(
                            "conflict: a live IDE buffer has unsaved changes for {shown}; save it in the IDE first"
                        ),
                    ));
                }
            }
            let bytes = std::fs::read(&absolute).map_err(|error| {
                (
                    -32603,
                    format!("could not read {}: {error}", absolute.display()),
                )
            })?;
            let decoded = crate::encoding::decode(&bytes);
            let encoded = crate::encoding::encode(&after, decoded.encoding);
            write_file_atomic(&absolute, &encoded).map_err(|error| {
                (
                    -32603,
                    format!("could not write {}: {error}", absolute.display()),
                )
            })?;
            state.workspaces[index].invalidate_file_cache();
        }
        total_replacements += replaced;
        changes.push(json!({"path": shown, "replacements": replaced}));
    }
    let changed_paths: Vec<(PathBuf, bool)> = changes
        .iter()
        .filter_map(|change| change["path"].as_str())
        .map(|path| {
            let absolute = root.join(path);
            let open = state.workspaces[index].doc_by_path(&absolute).is_some();
            (absolute, open)
        })
        .collect();
    if let Some(lsp) = state.workspaces[index].lsp.as_mut() {
        for (absolute, open) in &changed_paths {
            if *open {
                continue;
            }
            let _ = lsp.client.did_close(absolute);
            lsp.sent.remove(&normalize_key(absolute));
        }
    }
    let mut out = format!(
        "{total_replacements} replacement(s) of {symbol} -> {new_name} in {} file(s) (approximate, text scanner)\n",
        changes.len()
    );
    for change in &changes {
        out.push_str(&format!(
            "{} ({} replacement(s))\n",
            change["path"].as_str().unwrap_or_default(),
            change["replacements"].as_u64().unwrap_or_default()
        ));
    }
    Ok(Outcome::ok(
        out,
        json!({
            "available": true,
            "approximate": true,
            "source": "text-scanner",
            "reason": reason,
            "symbol": symbol,
            "new_name": new_name,
            "total_replacements": total_replacements,
            "changed_files": changes,
        }),
    ))
}

fn format_document(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let builtin_only = opt_bool(args, "builtin_only", false)?;
    let path = resolve_in_project(&root, &requested)?;
    let old_text = source_text_for(state, index, &root, &path, &requested)?;
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let open_index = state.workspaces[index].doc_by_path(&path);
    if let Some(doc_index) = open_index {
        let entry = &state.workspaces[index].docs[doc_index];
        if entry.live {
            return Err((
                -32602,
                format!(
                    "document {} is a read-only live session snapshot; format it in the IDE",
                    entry.id
                ),
            ));
        }
    }

    let mut new_text = old_text.clone();
    let mut formatter = String::new();
    let mut source = "builtin";
    let mut lsp_reason: Option<String> = None;
    let plugin_serves_path = plugin_candidate(&root, &path).is_some();
    let try_lsp = (matches!(extension.as_str(), "kt" | "kts") || plugin_serves_path) && !builtin_only;
    let mut used_lsp = false;
    if try_lsp {
        match ensure_lsp(state, index, &path) {
            Err(reason) => lsp_reason = Some(reason),
            Ok(()) => {
                let workspace = &mut state.workspaces[index];
                let (docs, lsp_slot) = (&workspace.docs, &mut workspace.lsp);
                let lsp = lsp_slot.as_mut().expect("LSP was just ensured");
                match prepare_lsp(lsp, docs, &path, Some(&old_text)) {
                    Ok(()) => match lsp.client.formatting(&path) {
                        Ok(edits) => {
                            if let Some(formatted) =
                                crate::lsp::apply_text_edits(&old_text, &edits)
                            {
                                new_text = formatted;
                                formatter = plugin_candidate(&root, &path)
                                    .map(|(_, lang)| lang)
                                    .unwrap_or_else(|| lsp.language.clone());
                                source = "lsp";
                                used_lsp = true;
                            } else {
                                lsp_reason =
                                    Some("language server returned an invalid edit range".to_string());
                            }
                        }
                        Err(error) => lsp_reason = Some(error),
                    },
                    Err(reason) => lsp_reason = Some(reason),
                }
            }
        }
    }
    if !used_lsp {
        let builtin = match extension.as_str() {
            "json" => {
                formatter = "jsonformat".to_string();
                crate::jsonformat::format(&old_text).map_err(|error| {
                    (
                        -32603,
                        format!("could not format {requested}: {error}"),
                    )
                })?
            }
            "xml" => {
                formatter = "xmlformat".to_string();
                crate::xmlformat::format(&old_text)
            }
            "java" => {
                formatter = "javafmt-java".to_string();
                crate::javafmt::format_java(&old_text)
            }
            "kt" | "kts" => {
                formatter = "javafmt-kotlin".to_string();
                crate::javafmt::format_kotlin(&old_text)
            }
            "sql" => {
                formatter = "sqlformat".to_string();
                crate::sqlformat::format(&old_text)
            }
            _ => {
                return Err((
                    -32602,
                    format!(
                        "no formatter for {requested} (supported: kt, kts, java, xml, json, sql)"
                    ),
                ));
            }
        };
        new_text = builtin;
    }

    let changed = new_text != old_text;
    let mut updated_document = None;
    let mut written_file = false;
    if changed {
        if let Some(doc_index) = open_index {
            let entry = &mut state.workspaces[index].docs[doc_index];
            let old = entry.doc.text.clone();
            let before = entry.doc.caret_state();
            entry.doc.text = new_text.clone();
            let (caret, anchor) = (entry.doc.caret, entry.doc.anchor);
            entry.doc.set_caret(caret, anchor);
            let after_caret = entry.doc.caret_state();
            entry.doc.record_command(&old, before, after_caret);
            updated_document = Some(entry.id.clone());
        } else {
            if let Some(live) = state.live_text_for(&root, &path)? {
                let disk = read_text_file(&path).unwrap_or_default();
                if live != disk {
                    return Err((
                        -32602,
                        format!(
                            "conflict: a live IDE buffer has unsaved changes for {requested}; save it in the IDE first"
                        ),
                    ));
                }
            }
            let bytes = std::fs::read(&path).map_err(|error| {
                (
                    -32603,
                    format!("could not read {requested}: {error}"),
                )
            })?;
            let decoded = crate::encoding::decode(&bytes);
            let encoded = crate::encoding::encode(&new_text, decoded.encoding);
            write_file_atomic(&path, &encoded).map_err(|error| {
                (
                    -32603,
                    format!("could not write {}: {error}", path.display()),
                )
            })?;
            state.workspaces[index].invalidate_file_cache();
            written_file = true;
        }
        if let Some(lsp) = state.workspaces[index].lsp.as_mut() {
            let key = normalize_key(&path);
            if updated_document.is_none() {
                let _ = lsp.client.did_close(&path);
                lsp.sent.remove(&key);
            }
        }
    }
    let shown = relative_display(&root, &path);
    let mut out = if changed && updated_document.is_some() {
        format!("formatted {shown} using {formatter} (open buffer updated)\n")
    } else if changed {
        format!("formatted {shown} using {formatter} (written to disk)\n")
    } else {
        format!("{shown} is already formatted ({formatter})\n")
    };
    if let Some(reason) = &lsp_reason {
        out.push_str(&format!("language server note: {reason}\n"));
    }
    Ok(Outcome::ok(
        out,
        json!({
            "available": true,
            "path": shown,
            "changed": changed,
            "source": source,
            "formatter": formatter,
            "lsp_note": lsp_reason,
            "updated_document": updated_document,
            "written_file": written_file,
            "bytes_before": old_text.len(),
            "bytes_after": new_text.len(),
        }),
    ))
}
