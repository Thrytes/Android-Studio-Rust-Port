//! Workspace, file, editor and inspection MCP tools.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::state::*;

pub fn dispatch(
    state: &mut McpState,
    name: &str,
    args: &Value,
    cancel: &AtomicBool,
) -> Option<ToolOut> {
    let result = match name {
        "workspace_open" => workspace_open(state, args),
        "workspace_close" => workspace_close(state, args),
        "workspace_status" => workspace_status(state, args),
        "workspace_sync" => workspace_sync(state, args),
        "workspace_list_modules" => workspace_list_modules(state, args),
        "workspace_list_files" => workspace_list_files(state, args),
        "workspace_refresh" => workspace_refresh(state, args),
        "workspace_get_configuration" => workspace_get_configuration(state, args),
        "inspect_problems" => inspect_problems(state, args),
        "read_source" => read_source(state, args),
        "write_source" => write_source(state, args),
        "create_file" => create_file(state, args),
        "apply_text_edits" => apply_text_edits(state, args),
        "rename_file" => rename_file(state, args),
        "delete_file" => delete_file(state, args),
        "search_files" => search_files(state, args),
        "find_in_files" => find_in_files(state, args),
        "editor_list_documents" => editor_list_documents(state, args),
        "editor_open_document" => editor_open_document(state, args),
        "editor_get_document" => editor_get_document(state, args),
        "editor_save_document" => editor_save_document(state, args),
        "editor_close_document" => editor_close_document(state, args),
        "editor_get_selection" => editor_get_selection(state, args),
        "editor_apply_edit" => editor_apply_edit(state, args),
        "run_command" => run_command(state, args, cancel),
        _ => return None,
    };
    Some(result)
}

fn existing_workspace(state: &McpState, args: &Value) -> Result<usize, ToolErr> {
    if let Some(workspace) = arg_str(args, "workspace") {
        return state
            .workspaces
            .iter()
            .position(|ws| ws.id == workspace)
            .ok_or((-32602, format!("unknown workspace: {workspace}")));
    }
    let project = project_from_args(args)?;
    let key = normalize_key(&project);
    state
        .workspaces
        .iter()
        .position(|ws| normalize_key(&ws.root) == key)
        .ok_or((
            -32602,
            format!("workspace is not open: {}", display_path(&project)),
        ))
}

fn doc_info_json(root: &Path, entry: &DocEntry) -> Value {
    json!({
        "document_id": entry.id,
        "path": relative_display(root, &entry.doc.path),
        "absolute_path": display_path(&entry.doc.path),
        "version": entry.doc.version,
        "dirty": entry.doc.dirty(),
        "live": entry.live,
        "language": entry.language,
        "encoding": crate::encoding::label(entry.doc.encoding),
        "line_count": entry.doc.text.lines().count(),
    })
}

fn find_doc_index(ws: &Workspace, args: &Value) -> Result<Option<usize>, ToolErr> {
    if let Some(id) = arg_str(args, "document_id").or_else(|| arg_str(args, "document")) {
        let index = ws
            .doc_by_id(&id)
            .ok_or((-32602, format!("unknown document: {id}")))?;
        return Ok(Some(index));
    }
    let requested = req_str(args, "path")?;
    let path = resolve_in_project(&ws.root, &requested)?;
    Ok(ws.doc_by_path(&path))
}

fn require_doc_index(ws: &Workspace, args: &Value) -> Result<usize, ToolErr> {
    match find_doc_index(ws, args)? {
        Some(index) => Ok(index),
        None => {
            let requested = arg_str(args, "path").unwrap_or_default();
            Err((
                -32602,
                format!("document is not open: {requested}; call editor_open_document first"),
            ))
        }
    }
}

fn severity_name(severity: crate::inspections::Severity) -> &'static str {
    use crate::inspections::Severity;
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::WeakWarning => "weak",
        Severity::Hint => "hint",
    }
}

pub(super) fn model_summary(project: &Path, model: &crate::sync::ProjectModel) -> String {
    let mut out = String::new();
    out.push_str(&format!("project: {}\n", project.display()));
    out.push_str(&format!("gradle : {}\n", model.gradle));
    if let Some(agp) = &model.agp {
        out.push_str(&format!("agp    : {agp}\n"));
    }
    out.push_str(&format!("variants: {}\n", model.variants.len()));
    for variant in &model.variants {
        out.push_str(&format!(
            "  {} -> {}  [{}]\n",
            variant.label(),
            variant.application_id,
            variant.task()
        ));
    }
    if !model.library_modules.is_empty() {
        out.push_str(&format!(
            "libraries: {}\n",
            model.library_modules.join(", ")
        ));
    }
    out
}

// ------------------------------------------------------------- workspace

fn workspace_open(state: &mut McpState, args: &Value) -> ToolOut {
    let project = project_from_args(args)?;
    let existed = state
        .workspaces
        .iter()
        .any(|ws| normalize_key(&ws.root) == normalize_key(&project));
    let index = state.ensure_workspace_at(&project)?;
    state.load_live_docs(index)?;
    let workspace = &state.workspaces[index];
    let kind = detect_project_kind(&workspace.root);
    let live_session = state.live_snapshot(&workspace.root)?.is_some();
    let documents: Vec<Value> = workspace
        .docs
        .iter()
        .map(|entry| doc_info_json(&workspace.root, entry))
        .collect();
    let structured = json!({
        "workspace": workspace.id,
        "project": display_path(&workspace.root),
        "root": display_path(&workspace.root),
        "kind": kind,
        "created": !existed,
        "live_session": live_session,
        "documents": documents,
        "document_count": workspace.docs.len(),
    });
    let mut text = format!(
        "workspace {} opened: {} ({})\n",
        workspace.id,
        display_path(&workspace.root),
        kind
    );
    if live_session {
        text.push_str("live IDE session connected\n");
    }
    if !workspace.docs.is_empty() {
        text.push_str(&format!(
            "{} live document(s) loaded\n",
            workspace.docs.len()
        ));
    }
    Ok(Outcome::ok(text, structured))
}

fn workspace_close(state: &mut McpState, args: &Value) -> ToolOut {
    let index = existing_workspace(state, args)?;
    let force = opt_bool(args, "force", false)?;
    let workspace = &state.workspaces[index];
    let dirty: Vec<String> = workspace
        .docs
        .iter()
        .filter(|entry| !entry.live && entry.doc.dirty())
        .map(|entry| format!("{} ({})", entry.id, workspace.display(&entry.doc.path)))
        .collect();
    if !dirty.is_empty() && !force {
        return Err((
            -32602,
            format!(
                "workspace {} has unsaved documents: {}; save them or pass force: true to discard",
                workspace.id,
                dirty.join(", ")
            ),
        ));
    }
    let id = workspace.id.clone();
    let cancelled: Vec<String> = state
        .jobs
        .list(Some(&id), None)
        .into_iter()
        .filter(|job| job.status_value()["done"].as_bool() == Some(false))
        .map(|job| {
            job.cancel();
            job.id.clone()
        })
        .collect();
    if let Some(mut lsp) = state.workspaces[index].lsp.take() {
        let _ = lsp.client.shutdown();
    }
    let closed = state.workspaces.remove(index);
    let text = format!(
        "closed workspace {} ({} document(s) released{})\n",
        id,
        closed.docs.len(),
        if cancelled.is_empty() {
            String::new()
        } else {
            format!(", cancelled job(s): {}", cancelled.join(", "))
        }
    );
    Ok(Outcome::ok(
        text,
        json!({
            "workspace": id,
            "closed": true,
            "documents": closed.docs.len(),
            "cancelled_jobs": cancelled,
        }),
    ))
}

fn workspace_status(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let workspace = &state.workspaces[index];
    let live = state.live_snapshot(&workspace.root)?;
    let kind = detect_project_kind(&workspace.root);
    let dirty = workspace
        .docs
        .iter()
        .filter(|entry| !entry.live && entry.doc.dirty())
        .count();
    let jobs: Vec<Value> = state
        .jobs
        .list(Some(&workspace.id), None)
        .iter()
        .map(|job| job.status_value())
        .collect();
    let running_jobs = jobs
        .iter()
        .filter(|job| job["done"].as_bool() == Some(false))
        .count();
    let sync_report = workspace.sync.lock().ok().and_then(|slot| slot.clone());
    let live_info = live.as_ref().map(|snapshot| {
        json!({
            "pid": snapshot.info.pid,
            "project_root": snapshot.info.project_root,
            "heartbeat_ms": snapshot.info.heartbeat_ms,
            "documents": snapshot.documents.len(),
        })
    });
    let structured = json!({
        "workspace": workspace.id,
        "project": display_path(&workspace.root),
        "root": display_path(&workspace.root),
        "kind": kind,
        "opened_ms": workspace.opened_ms,
        "documents": workspace.docs.iter().map(|entry| doc_info_json(&workspace.root, entry)).collect::<Vec<_>>(),
        "document_count": workspace.docs.len(),
        "dirty_documents": dirty,
        "synced": sync_report.is_some(),
        "variants": sync_report.as_ref().map(|report| sync_model_json(&workspace.root, &report.model)["variants"].clone()).unwrap_or(Value::Null),
        "sync_ms": workspace.sync_ms,
        "jobs": jobs,
        "running_jobs": running_jobs,
        "live_session": live_info,
        "file_cache_entries": workspace.file_cache.as_ref().map(|(files, _)| files.len()),
    });
    let mut text = format!(
        "workspace {}: {} ({})\n",
        workspace.id,
        display_path(&workspace.root),
        kind
    );
    text.push_str(&format!(
        "documents: {} open, {dirty} unsaved, {} live\n",
        workspace.docs.len(),
        workspace.docs.iter().filter(|d| d.live).count()
    ));
    text.push_str(&format!(
        "gradle model: {}\n",
        if sync_report.is_some() {
            "synced"
        } else {
            "not synced"
        }
    ));
    text.push_str(&format!(
        "jobs: {} listed, {running_jobs} running\n",
        jobs.len()
    ));
    if let Some(snapshot) = &live {
        text.push_str(&format!(
            "live session: pid {} ({} document(s))\n",
            snapshot.info.pid,
            snapshot.documents.len()
        ));
    }
    Ok(Outcome::ok(text, structured))
}

fn workspace_sync(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, project) = state.root_for_args(args)?;
    if let Some(snapshot) = state.live_snapshot(&project)? {
        let mut text = format!(
            "session {} ({} open document(s)):\n{}",
            snapshot.info.pid,
            snapshot.documents.len(),
            snapshot
                .documents
                .iter()
                .map(|(path, _)| path.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
        if snapshot.documents.is_empty() {
            text = format!("session {} (0 open document(s)):", snapshot.info.pid);
        }
        let structured = json!({
            "mode": "live-session",
            "session": {
                "pid": snapshot.info.pid,
                "project_root": snapshot.info.project_root,
                "heartbeat_ms": snapshot.info.heartbeat_ms,
                "documents": snapshot.documents.iter().map(|(path, _)| path.clone()).collect::<Vec<_>>(),
            }
        });
        return Ok(Outcome::ok(text, structured));
    }
    let report = crate::sync::sync_project_report(&project)
        .map_err(|message| (-32603, format!("sync failed: {message}")))?;
    let model = report.model.clone();
    let structured = sync_report_json(&project, &report);
    if let Some(workspace) = state.workspaces.get_mut(index) {
        if let Ok(mut slot) = workspace.sync.lock() {
            *slot = Some(report);
        }
        workspace.sync_ms = Some(now_ms());
    }
    let text = model_summary(&project, &model);
    Ok(Outcome::ok(text, structured))
}

fn workspace_list_modules(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let report = state.workspaces[index]
        .sync
        .lock()
        .ok()
        .and_then(|slot| slot.clone());
    let mut modules: Vec<Value> = Vec::new();
    let mut text = String::new();
    if let Some(report) = report {
        let mut seen: Vec<String> = Vec::new();
        for variant in &report.model.variants {
            if seen.contains(&variant.module_path) {
                continue;
            }
            seen.push(variant.module_path.clone());
            modules.push(json!({
                "modulePath": variant.module_path,
                "name": variant.module_name,
                "dir": relative_display(&root, &variant.module_dir),
                "kind": "application",
                "applicationId": variant.application_id,
                "variants": report.model.variants.iter()
                    .filter(|other| other.module_path == variant.module_path)
                    .map(|other| json!({"name": other.name, "task": other.task(), "applicationId": other.application_id}))
                    .collect::<Vec<_>>(),
            }));
        }
        for library in &report.model.library_modules {
            modules.push(json!({
                "modulePath": library,
                "name": library.rsplit(':').next().unwrap_or(library),
                "kind": "library",
            }));
        }
        for module in &modules {
            let path = module["modulePath"].as_str().unwrap_or_default();
            let name = module["name"].as_str().unwrap_or_default();
            let dir = module["dir"].as_str().unwrap_or("");
            text.push_str(&format!("{path} ({name}) {dir}\n"));
        }
        if modules.is_empty() {
            text.push_str("no Gradle modules found\n");
        }
    } else {
        let mut found = Vec::new();
        scan_module_dirs(&root, &root, 0, &mut found);
        for dir in found {
            let relative = relative_display(&root, &dir);
            let base = if relative.is_empty() {
                root.file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| "root".to_string())
            } else {
                relative.rsplit('/').next().unwrap_or(&relative).to_string()
            };
            let module_path = if relative.is_empty() {
                ":".to_string()
            } else {
                format!(":{}", relative.replace('/', ":"))
            };
            modules.push(json!({
                "modulePath": module_path,
                "name": base,
                "dir": if relative.is_empty() { ".".to_string() } else { relative.clone() },
                "kind": "unknown",
            }));
            text.push_str(&format!("{module_path} ({base}) {relative}\n"));
        }
        if modules.is_empty() {
            text.push_str("no Gradle modules found\n");
        }
    }
    let source = if state.workspaces[index].sync.lock().ok().and_then(|s| s.clone()).is_some() {
        "sync"
    } else {
        "filesystem"
    };
    Ok(Outcome::ok(
        text,
        json!({
            "workspace": state.workspaces[index].id,
            "source": source,
            "modules": modules,
        }),
    ))
}

fn scan_module_dirs(root: &Path, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 2 {
        return;
    }
    if dir.join("build.gradle").is_file() || dir.join("build.gradle.kts").is_file() {
        out.push(dir.to_path_buf());
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(
            name.as_str(),
            "build" | ".gradle" | ".git" | ".idea" | "node_modules" | "target" | ".kotlin"
        ) {
            continue;
        }
        scan_module_dirs(root, &path, depth + 1, out);
    }
}

fn workspace_list_files(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let max = opt_u64(args, "max", 2000)?.min(20_000) as usize;
    let mask = arg_str(args, "mask");
    let query = arg_str(args, "query");
    let workspace = &mut state.workspaces[index];
    let (all, walk_truncated) = workspace.list_files(100_000);
    let masks = mask.as_deref().map(crate::filemask::parse);
    let query_lower = query.as_deref().map(str::to_ascii_lowercase);
    let mut files: Vec<String> = Vec::new();
    let mut filtered_truncated = false;
    for file in all {
        if let Some(masks) = &masks {
            if !crate::filemask::accepts(masks, &file) {
                continue;
            }
        }
        if let Some(query) = &query_lower {
            if !file.to_ascii_lowercase().contains(query) {
                continue;
            }
        }
        if files.len() >= max {
            filtered_truncated = true;
            break;
        }
        files.push(file);
    }
    let truncated = walk_truncated || filtered_truncated;
    let count = files.len();
    let mut text = String::new();
    for file in &files {
        text.push_str(file);
        text.push('\n');
    }
    text.push_str(&format!("{count} file(s){}\n", if truncated { " (truncated)" } else { "" }));
    let structured = json!({
        "workspace": state.workspaces[index].id,
        "root": display_path(&state.workspaces[index].root),
        "files": files,
        "count": count,
        "truncated": truncated,
    });
    Ok(Outcome::ok(text, structured))
}

fn workspace_refresh(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let workspace = &mut state.workspaces[index];
    workspace.invalidate_file_cache();
    let mut reloaded = 0usize;
    let mut changed = Vec::new();
    let mut warnings = Vec::new();
    for entry in &mut workspace.docs {
        if entry.live || entry.doc.dirty() {
            continue;
        }
        let before = entry.doc.text.clone();
        match entry.doc.reload_from_disk() {
            Ok(()) => {
                reloaded += 1;
                if entry.doc.text != before {
                    changed.push(relative_display(&workspace.root, &entry.doc.path));
                }
            }
            Err(error) => warnings.push(format!(
                "{}: {error}",
                relative_display(&workspace.root, &entry.doc.path)
            )),
        }
    }
    let (files, truncated) = workspace.list_files(100_000);
    let dirty = workspace
        .docs
        .iter()
        .filter(|entry| !entry.live && entry.doc.dirty())
        .count();
    let structured = json!({
        "workspace": workspace.id,
        "files": files.len(),
        "file_list_truncated": truncated,
        "reloaded_documents": reloaded,
        "changed_documents": changed,
        "dirty_documents": dirty,
        "warnings": warnings,
    });
    let mut text = format!(
        "refreshed workspace {}: {} file(s), {reloaded} clean document(s) reloaded, {dirty} unsaved kept\n",
        workspace.id,
        files.len()
    );
    for warning in &warnings {
        text.push_str(&format!("warning: {warning}\n"));
    }
    Ok(Outcome::ok(text, structured))
}

fn workspace_get_configuration(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let workspace = &state.workspaces[index];
    let root = workspace.root.clone();
    let kind = detect_project_kind(&root);
    let wrapper = ["gradlew.bat", "gradlew"]
        .iter()
        .map(|name| root.join(name))
        .find(|path| path.is_file())
        .map(|path| display_path(&path));
    let gradle_files: Vec<String> = [
        "settings.gradle",
        "settings.gradle.kts",
        "build.gradle",
        "build.gradle.kts",
        "gradle.properties",
        "gradle/libs.versions.toml",
        "gradlew",
        "gradlew.bat",
    ]
    .iter()
    .filter(|name| root.join(name).is_file())
    .map(|name| name.to_string())
    .collect();
    let report = workspace.sync.lock().ok().and_then(|slot| slot.clone());
    let sdk = match crate::sdk::discover(None) {
        Ok(location) => json!({
            "root": display_path(&location.root),
            "adb": location.adb.as_ref().map(|p| display_path(p)),
            "emulator": location.emulator.as_ref().map(|p| display_path(p)),
            "avdmanager": location.avdmanager.as_ref().map(|p| display_path(p)),
            "sdkmanager": location.sdkmanager.as_ref().map(|p| display_path(p)),
        }),
        Err(message) => json!({ "error": message }),
    };
    let live = state.live_snapshot(&root)?;
    let structured = json!({
        "workspace": workspace.id,
        "project": display_path(&root),
        "root": display_path(&root),
        "kind": kind,
        "gradle_wrapper": wrapper,
        "gradle_files": gradle_files,
        "gradle_synced": report.is_some(),
        "model": report.as_ref().map(|report| sync_report_json(&root, report)).unwrap_or(Value::Null),
        "sdk": sdk,
        "live_session": live.as_ref().map(|snapshot| json!({
            "pid": snapshot.info.pid,
            "project_root": snapshot.info.project_root,
            "documents": snapshot.documents.len(),
        })),
        "protocol_version": state.protocol_version,
    });
    let mut text = format!(
        "workspace {} configuration: {} ({})\n",
        workspace.id,
        display_path(&root),
        kind
    );
    text.push_str(&format!(
        "gradle wrapper: {}\n",
        wrapper.as_deref().unwrap_or("(none)")
    ));
    text.push_str(&format!(
        "gradle synced: {}\n",
        if report.is_some() { "yes" } else { "no" }
    ));
    if let Some(report) = &report {
        text.push_str(&format!(
            "gradle: {} variants: {} libraries: {}\n",
            report.model.gradle,
            report.model.variants.len(),
            report.model.library_modules.len()
        ));
    }
    text.push_str(&format!(
        "sdk: {}\n",
        if sdk.get("error").is_some() {
            "not found"
        } else {
            "found"
        }
    ));
    Ok(Outcome::ok(text, structured))
}

// ------------------------------------------------------------- inspection

fn inspect_problems(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let sources = {
        let workspace = &state.workspaces[index];
        state.merged_sources(workspace)?
    };
    let mut text = String::new();
    let mut findings_json: Vec<Value> = Vec::new();
    for (path, source) in &sources {
        let extension = Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("");
        for finding in crate::inspections::inspect(source, extension) {
            text.push_str(&format!(
                "{}:{}: {} [{}] {}\n",
                path,
                finding.line,
                severity_name(finding.severity),
                finding.rule,
                finding.message
            ));
            findings_json.push(json!({
                "file": path,
                "line": finding.line,
                "severity": severity_name(finding.severity),
                "rule": finding.rule,
                "message": finding.message,
            }));
        }
    }
    text.push_str(&format!("{} finding(s)\n", findings_json.len()));
    let structured = json!({
        "workspace": state.workspaces[index].id,
        "findings": findings_json,
        "count": findings_json.len(),
    });
    Ok(Outcome::ok(text, structured))
}

// --------------------------------------------------------------- reading

fn read_source(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, project) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let line = req_u64(args, "line")?;
    let line = usize::try_from(line).map_err(|_| (-32602, "line is too large".to_string()))?;
    if line == 0 {
        return Err((-32602, "line must be 1 or greater".to_string()));
    }
    let context = args
        .get("context")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .min(1000) as usize;
    let candidate = resolve_in_project(&project, &requested)?;
    let key = normalize_key(&candidate);
    let open_text = state.workspaces[index]
        .docs
        .iter()
        .find(|entry| normalize_key(&entry.doc.path) == key)
        .map(|entry| entry.doc.text.clone());
    let live_text = state.live_text_for(&project, &candidate)?;
    let text = if let Some(text) = open_text.or(live_text) {
        text
    } else if candidate.is_file() {
        read_text_file(&candidate).map_err(|error| {
            (
                -32603,
                format!("could not read {requested}: {error}"),
            )
        })?
    } else {
        return Err((-32603, format!("could not read {requested}")));
    };
    let lines: Vec<&str> = text.lines().collect();
    if line > lines.len() {
        return Err((
            -32602,
            format!(
                "line {line} is past the end of {requested} ({} lines)",
                lines.len()
            ),
        ));
    }
    let start = line.saturating_sub(context).max(1);
    let end = line.saturating_add(context).min(lines.len());
    let shown = relative_display(&project, &candidate);
    let mut out = format!("{shown}:{line} (lines {start}-{end} of {})\n", lines.len());
    for (offset, content) in lines
        .iter()
        .enumerate()
        .skip(start - 1)
        .take(end - start + 1)
    {
        out.push_str(&format!("{}: {content}\n", offset + 1));
    }
    let structured = json!({
        "path": shown,
        "line": line,
        "start_line": start,
        "end_line": end,
        "total_lines": lines.len(),
        "lines": lines[start - 1..end].iter().enumerate().map(|(offset, content)| json!({
            "line": start + offset,
            "text": content,
        })).collect::<Vec<_>>(),
        "source": if state.live_snapshot(&project)?.is_some() { "live-or-buffer" } else { "disk-or-buffer" },
    });
    Ok(Outcome::ok(out, structured))
}

// --------------------------------------------------------------- writing

fn write_source(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    if requested.trim().is_empty() {
        return Err((-32602, "path must not be empty".to_string()));
    }
    let content = req_str(args, "content")?;
    let force = opt_bool(args, "force", false)?;
    let target = resolve_in_project(&root, &requested)?;
    if target.is_dir() {
        return Err((-32602, format!("path is a directory: {requested}")));
    }
    let shown = relative_display(&root, &target);
    let live_text = state.live_text_for(&root, &target)?;
    let disk_text = target
        .is_file()
        .then(|| read_text_file(&target).ok())
        .flatten();
    if let Some(live) = &live_text {
        if live != &content && disk_text.as_deref() != Some(content.as_str()) && !force {
            return Err((
                -32602,
                format!(
                    "conflict: a live IDE buffer has unsaved changes for {shown}; save or discard it in the IDE, or pass force: true"
                ),
            ));
        }
    }
    let open_index = state.workspaces[index].doc_by_path(&target);
    if let Some(doc_index) = open_index {
        let entry = &state.workspaces[index].docs[doc_index];
        if entry.live && entry.doc.text != content && !force {
            return Err((
                -32602,
                format!(
                    "conflict: live document {} has unsaved changes; pass force: true to overwrite the disk copy",
                    entry.id
                ),
            ));
        }
        if !entry.live && entry.doc.dirty() && entry.doc.text != content && !force {
            return Err((
                -32602,
                format!(
                    "conflict: document {} has unsaved changes; save it first or pass force: true",
                    entry.id
                ),
            ));
        }
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            (
                -32603,
                format!("could not create {}: {error}", parent.display()),
            )
        })?;
    }
    fs::write(&target, content.as_bytes()).map_err(|error| {
        (
            -32603,
            format!("could not write {}: {error}", target.display()),
        )
    })?;
    state.workspaces[index].invalidate_file_cache();
    let mut updated_document = false;
    if let Some(doc_index) = open_index {
        let entry = &mut state.workspaces[index].docs[doc_index];
        if !entry.live {
            let doc = &mut entry.doc;
            if doc.text != content {
                doc.text = content.clone();
                doc.version += 1;
            }
            let _ = doc.overwrite_disk();
            updated_document = true;
        } else if entry.doc.text != content {
            entry.doc.text = content.clone();
            entry.doc.version += 1;
        }
    }
    let text = format!("wrote {} byte(s) to {shown}\n", content.len());
    Ok(Outcome::ok(
        text,
        json!({
            "workspace": state.workspaces[index].id,
            "path": shown,
            "bytes": content.len(),
            "updated_open_document": updated_document,
        }),
    ))
}

fn create_file(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let content = arg_str(args, "content").unwrap_or_default();
    let force = opt_bool(args, "force", false)?;
    let relative = relative_arg(&root, &requested)?;
    let target = resolve_in_project(&root, &requested)?;
    if let Some(live) = state.live_text_for(&root, &target)? {
        if live != content && !force {
            return Err((
                -32602,
                format!(
                    "conflict: a live IDE buffer has unsaved changes for {requested}; save it in the IDE or pass force: true"
                ),
            ));
        }
    }
    let created = crate::fileops::create_file(&root, &relative, &content).map_err(|message| {
        if message.contains("already exists") {
            (-32602, format!("file already exists: {requested}"))
        } else if message.contains("outside") || message.contains("empty") || message.contains("..") {
            (-32602, message)
        } else {
            (-32603, message)
        }
    })?;
    state.workspaces[index].invalidate_file_cache();
    let shown = relative_display(&root, &created);
    let text = format!("created {shown} ({} byte(s))\n", content.len());
    Ok(Outcome::ok(
        text,
        json!({
            "workspace": state.workspaces[index].id,
            "path": shown,
            "bytes": content.len(),
            "created": true,
        }),
    ))
}

fn parse_edits(args: &Value) -> Result<Vec<crate::lsp::TextEdit>, ToolErr> {
    let items = args
        .get("edits")
        .and_then(Value::as_array)
        .ok_or((-32602, "missing edits array".to_string()))?;
    if items.is_empty() {
        return Err((-32602, "edits must not be empty".to_string()));
    }
    let mut edits = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let field = |key: &str| -> Result<usize, ToolErr> {
            item.get(key)
                .and_then(Value::as_u64)
                .map(|value| value as usize)
                .ok_or((
                    -32602,
                    format!("edits[{index}].{key} must be a non-negative integer"),
                ))
        };
        let new_text = item
            .get("new_text")
            .or_else(|| item.get("text"))
            .and_then(Value::as_str)
            .ok_or((
                -32602,
                format!("edits[{index}].new_text must be a string"),
            ))?
            .to_string();
        edits.push(crate::lsp::TextEdit {
            start_line: field("start_line")?,
            start_col: field("start_col")?,
            end_line: field("end_line")?,
            end_col: field("end_col")?,
            new_text,
        });
    }
    Ok(edits)
}

/// 0-based LSP-style positions; columns count UTF-16 code units.
fn edits_within(text: &str, edits: &[crate::lsp::TextEdit]) -> bool {
    let line_count = if text.is_empty() {
        0
    } else {
        text.split_inclusive('\n').count()
    };
    edits
        .iter()
        .all(|edit| edit.start_line <= line_count && edit.end_line <= line_count)
}

/// Optional `selection` argument: 0-based `{start:{line,character}, end:{...}}`.
fn selection_offsets(args: &Value, text: &str) -> Result<Option<(usize, usize)>, ToolErr> {
    let Some(selection) = args.get("selection").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let position = |key: &str| -> Result<(usize, usize), ToolErr> {
        let point = selection.get(key).ok_or((
            -32602,
            format!("selection.{key} must be an object with line and character"),
        ))?;
        let line = point
            .get("line")
            .and_then(Value::as_u64)
            .ok_or((-32602, format!("selection.{key}.line must be a non-negative integer")))?
            as usize;
        let character = point
            .get("character")
            .and_then(Value::as_u64)
            .ok_or((-32602, format!("selection.{key}.character must be a non-negative integer")))?
            as usize;
        Ok((line, character))
    };
    let (start_line, start_col) = position("start")?;
    let (end_line, end_col) = position("end")?;
    Ok(Some((
        crate::lsp::offset_at(text, start_line, start_col),
        crate::lsp::offset_at(text, end_line, end_col),
    )))
}

fn expected_version(args: &Value) -> Result<Option<u64>, ToolErr> {
    match args.get("expected_version") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => Ok(Some(value.as_u64().ok_or((
            -32602,
            "expected_version must be a non-negative integer".to_string(),
        ))?)),
    }
}

fn check_version(entry: &DocEntry, expected: Option<u64>) -> Result<(), ToolErr> {
    if let Some(expected) = expected {
        if entry.doc.version != expected {
            return Err((
                -32602,
                format!(
                    "version conflict: document {} is at version {}, expected {expected}; re-read the document first",
                    entry.id, entry.doc.version
                ),
            ));
        }
    }
    Ok(())
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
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
    fs::write(&temp, bytes)?;
    match fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

fn apply_text_edits(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let edits = parse_edits(args)?;
    let expected = expected_version(args)?;
    let force = opt_bool(args, "force", false)?;
    let target = resolve_in_project(&root, &requested)?;
    let open_index = state.workspaces[index].doc_by_path(&target);
    if let Some(doc_index) = open_index {
        let root_snapshot = state.workspaces[index].root.clone();
        let entry = &mut state.workspaces[index].docs[doc_index];
        if entry.live {
            return Err((
                -32602,
                format!(
                    "document {} is a read-only live session snapshot; edit it in the IDE",
                    entry.id
                ),
            ));
        }
        check_version(entry, expected)?;
        let old = entry.doc.text.clone();
        if !edits_within(&old, &edits) {
            return Err((-32602, "edit range is outside the document".to_string()));
        }
        let new_text = crate::lsp::apply_text_edits(&old, &edits)
            .ok_or((-32602, "edit range is outside the document".to_string()))?;
        if new_text == old {
            let info = doc_info_json(&root_snapshot, entry);
            return Ok(Outcome::ok(
                format!("no change to document {}\n", entry.id),
                json!({"document": info, "changed": false, "written": false, "edits": edits.len()}),
            ));
        }
        let before = entry.doc.caret_state();
        let selection = selection_offsets(args, &new_text)?;
        entry.doc.text = new_text;
        if let Some((start, end)) = selection {
            entry.doc.set_caret(end, start);
        } else {
            let (caret, anchor) = (entry.doc.caret, entry.doc.anchor);
            entry.doc.set_caret(caret, anchor);
        }
        let after = entry.doc.caret_state();
        entry.doc.record_command(&old, before, after);
        let info = doc_info_json(&root_snapshot, entry);
        let text = format!(
            "updated document {} to version {}\n",
            entry.id, entry.doc.version
        );
        return Ok(Outcome::ok(
            text,
            json!({"document": info, "changed": true, "written": false, "edits": edits.len()}),
        ));
    }
    if !target.is_file() {
        return Err((-32603, format!("could not read {requested}")));
    }
    let live_text = state.live_text_for(&root, &target)?;
    let bytes = fs::read(&target).map_err(|error| {
        (
            -32603,
            format!("could not read {requested}: {error}"),
        )
    })?;
    let decoded = crate::encoding::decode(&bytes);
    let disk_text = decoded.text;
    if let Some(live) = &live_text {
        if live != &disk_text && !force {
            return Err((
                -32602,
                format!(
                    "conflict: a live IDE buffer has unsaved changes for {requested}; save it in the IDE or pass force: true"
                ),
            ));
        }
    }
    if !edits_within(&disk_text, &edits) {
        return Err((-32602, "edit range is outside the document".to_string()));
    }
    let new_text = crate::lsp::apply_text_edits(&disk_text, &edits)
        .ok_or((-32602, "edit range is outside the document".to_string()))?;
    let changed = new_text != disk_text;
    if changed {
        let encoded = crate::encoding::encode(&new_text, decoded.encoding);
        write_bytes_atomic(&target, &encoded).map_err(|error| {
            (
                -32603,
                format!("could not write {}: {error}", target.display()),
            )
        })?;
    }
    let shown = relative_display(&root, &target);
    let structured = json!({
        "workspace": state.workspaces[index].id,
        "path": shown,
        "changed": changed,
        "written": changed,
        "edits": edits.len(),
        "bytes": new_text.len(),
        "encoding": crate::encoding::label(decoded.encoding),
    });
    let text = if changed {
        format!("applied {} edit(s) to {shown}\n", edits.len())
    } else {
        format!("no change to {shown}\n")
    };
    Ok(Outcome::ok(text, structured))
}

fn rename_file(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let from = req_str(args, "from").or_else(|_| req_str(args, "from_path"))?;
    let to = req_str(args, "to").or_else(|_| req_str(args, "to_path"))?;
    let force = opt_bool(args, "force", false)?;
    let source = resolve_in_project(&root, &from)?;
    let target = resolve_in_project(&root, &to)?;
    for (requested, path) in [(&from, &source), (&to, &target)] {
        if let Some(live) = state.live_text_for(&root, path)? {
            let disk = path.is_file().then(|| read_text_file(path).ok()).flatten();
            if disk.as_deref() != Some(live.as_str()) && !force {
                return Err((
                    -32602,
                    format!(
                        "conflict: a live IDE buffer has unsaved changes for {requested}; save it in the IDE or pass force: true"
                    ),
                ));
            }
        }
    }
    if let Some(doc_index) = state.workspaces[index].doc_by_path(&source) {
        let entry = &state.workspaces[index].docs[doc_index];
        if !entry.live && entry.doc.dirty() && !force {
            return Err((
                -32602,
                format!(
                    "conflict: document {} has unsaved changes; save it before renaming",
                    entry.id
                ),
            ));
        }
    }
    let relative_to = relative_arg(&root, &to)?;
    let renamed = crate::fileops::rename_file(&root, &source, &relative_to).map_err(|message| {
        if message.contains("already exists") || message.contains("outside") {
            (-32602, message)
        } else {
            (-32603, message)
        }
    })?;
    state.workspaces[index].invalidate_file_cache();
    if let Some(doc_index) = state.workspaces[index].doc_by_path(&source) {
        let entry = &mut state.workspaces[index].docs[doc_index];
        entry.doc.path = renamed.clone();
        entry.language = crate::lsp::language_id(&renamed).map(str::to_string);
    }
    let from_shown = relative_display(&root, &source);
    let to_shown = relative_display(&root, &renamed);
    Ok(Outcome::ok(
        format!("renamed {from_shown} to {to_shown}\n"),
        json!({
            "workspace": state.workspaces[index].id,
            "from": from_shown,
            "to": to_shown,
            "renamed": true,
        }),
    ))
}

fn delete_file(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let requested = req_str(args, "path")?;
    let force = opt_bool(args, "force", false)?;
    let target = resolve_in_project(&root, &requested)?;
    if let Some(live) = state.live_text_for(&root, &target)? {
        let disk = target.is_file().then(|| read_text_file(&target).ok()).flatten();
        if disk.as_deref() != Some(live.as_str()) && !force {
            return Err((
                -32602,
                format!(
                    "conflict: a live IDE buffer has unsaved changes for {requested}; save it in the IDE or pass force: true"
                ),
            ));
        }
    }
    if let Some(doc_index) = state.workspaces[index].doc_by_path(&target) {
        let entry = &state.workspaces[index].docs[doc_index];
        if !entry.live && entry.doc.dirty() && !force {
            return Err((
                -32602,
                format!(
                    "conflict: document {} has unsaved changes; save it before deleting",
                    entry.id
                ),
            ));
        }
    }
    let path_arg = Path::new(&requested);
    crate::fileops::delete_file(&root, path_arg).map_err(|message| {
        if message.contains("outside") || message.contains("directory") {
            (-32602, message)
        } else {
            (-32603, message)
        }
    })?;
    state.workspaces[index].invalidate_file_cache();
    if let Some(doc_index) = state.workspaces[index].doc_by_path(&target) {
        state.workspaces[index].docs.remove(doc_index);
    }
    let shown = relative_display(&root, &target);
    Ok(Outcome::ok(
        format!("deleted {shown}\n"),
        json!({
            "workspace": state.workspaces[index].id,
            "path": shown,
            "deleted": true,
        }),
    ))
}

// --------------------------------------------------------------- search

fn search_files(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let max = opt_u64(args, "max", 500)?.min(5000) as usize;
    let mask = arg_str(args, "mask");
    let query = arg_str(args, "query");
    let workspace = &mut state.workspaces[index];
    let (all, walk_truncated) = workspace.list_files(100_000);
    let masks = mask.as_deref().map(crate::filemask::parse);
    let query_lower = query.as_deref().map(str::to_ascii_lowercase);
    let mut files = Vec::new();
    let mut more = false;
    for file in all {
        if let Some(masks) = &masks {
            if !crate::filemask::accepts(masks, &file) {
                continue;
            }
        }
        if let Some(query) = &query_lower {
            if !file.to_ascii_lowercase().contains(query) {
                continue;
            }
        }
        if files.len() >= max {
            more = true;
            break;
        }
        files.push(file);
    }
    let truncated = walk_truncated || more;
    let mut text = files.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(&format!(
        "{} file(s){}\n",
        files.len(),
        if truncated { " (truncated)" } else { "" }
    ));
    Ok(Outcome::ok(
        text,
        json!({
            "workspace": state.workspaces[index].id,
            "files": files,
            "count": files.len(),
            "truncated": truncated,
        }),
    ))
}

fn find_in_files(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let query = req_str(args, "query")?;
    if query.is_empty() {
        return Err((-32602, "query must not be empty".to_string()));
    }
    let case_sensitive = opt_bool(args, "case_sensitive", false)?;
    let mask = arg_str(args, "mask");
    let max_results = opt_u64(args, "max_results", 200)?.min(1000) as usize;
    let root = state.workspaces[index].root.clone();
    let buffers: Vec<(PathBuf, String)> = state.workspaces[index]
        .docs
        .iter()
        .map(|entry| (entry.doc.path.clone(), entry.doc.text.clone()))
        .collect();
    let (files, search_truncated) =
        crate::findinfiles::search_project(&root, &buffers, &query, case_sensitive);
    let masks = mask.as_deref().map(crate::filemask::parse);
    let mut text = String::new();
    let mut files_json: Vec<Value> = Vec::new();
    let mut total = 0usize;
    let mut truncated = search_truncated;
    'outer: for file in files {
        if let Some(masks) = &masks {
            if !crate::filemask::accepts(masks, &file.relative) {
                continue;
            }
        }
        let mut matches_json = Vec::new();
        for hit in &file.matches {
            if total >= max_results {
                truncated = true;
                break 'outer;
            }
            total += 1;
            text.push_str(&format!(
                "{}:{}:{}: {}\n",
                file.relative, hit.line, hit.column, hit.preview
            ));
            matches_json.push(json!({
                "line": hit.line,
                "column": hit.column,
                "length": hit.length,
                "preview": hit.preview,
            }));
        }
        files_json.push(json!({
            "path": file.relative,
            "matches": matches_json,
        }));
    }
    if total == 0 {
        text.push_str(&format!("no matches for {query}\n"));
    } else {
        text.push_str(&format!(
            "{total} match(es) in {} file(s){}\n",
            files_json.len(),
            if truncated { " (truncated)" } else { "" }
        ));
    }
    Ok(Outcome::ok(
        text,
        json!({
            "workspace": state.workspaces[index].id,
            "query": query,
            "case_sensitive": case_sensitive,
            "files": files_json,
            "total_matches": total,
            "truncated": truncated,
        }),
    ))
}

// --------------------------------------------------------------- editor

fn editor_list_documents(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    state.load_live_docs(index)?;
    let workspace = &state.workspaces[index];
    let docs: Vec<Value> = workspace
        .docs
        .iter()
        .map(|entry| doc_info_json(&workspace.root, entry))
        .collect();
    let mut text = format!("{} open document(s):\n", docs.len());
    for entry in &workspace.docs {
        text.push_str(&format!(
            "{}: {} v{} {}{}\n",
            entry.id,
            workspace.display(&entry.doc.path),
            entry.doc.version,
            if entry.doc.dirty() { "dirty" } else { "clean" },
            if entry.live { " live" } else { "" }
        ));
    }
    Ok(Outcome::ok(
        text,
        json!({
            "workspace": workspace.id,
            "documents": docs,
            "count": docs.len(),
            "document_count": docs.len(),
        }),
    ))
}

fn editor_open_document(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let requested = req_str(args, "path")?;
    let root = state.workspaces[index].root.clone();
    let path = resolve_in_project(&root, &requested)?;
    let live_text = state.live_text_for(&root, &path)?;
    let live = live_text.is_some();
    let workspace = &mut state.workspaces[index];
    let doc_index = workspace.open_doc(&path, live, live_text)?;
    let entry = &workspace.docs[doc_index];
    let info = doc_info_json(&workspace.root, entry);
    let text = format!(
        "opened document {} ({}), version {}, {} line(s)\n",
        entry.id,
        relative_display(&workspace.root, &entry.doc.path),
        entry.doc.version,
        entry.doc.text.lines().count()
    );
    Ok(Outcome::ok(
        text,
        json!({"workspace": workspace.id, "document": info, "created": true}),
    ))
}

fn editor_get_document(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    state.load_live_docs(index)?;
    let workspace = &state.workspaces[index];
    let doc_index = require_doc_index(workspace, args)?;
    let entry = &workspace.docs[doc_index];
    let lines: Vec<&str> = entry.doc.text.lines().collect();
    let total = lines.len();
    let start = opt_u64(args, "start_line", 1)?.max(1) as usize;
    let end = match args.get("end_line").and_then(Value::as_u64) {
        Some(value) => value as usize,
        None => total.max(start),
    };
    if start > total && !(total == 0 && start == 1) {
        return Err((
            -32602,
            format!("start_line {start} is past the end of the document ({total} lines)"),
        ));
    }
    if end < start {
        return Err((-32602, "end_line must not be before start_line".to_string()));
    }
    let end = end.min(total);
    let slice: Vec<Value> = if total == 0 {
        Vec::new()
    } else {
        lines[start - 1..end.max(start - 1)]
            .iter()
            .enumerate()
            .map(|(offset, line)| json!({"line": start + offset, "text": line}))
            .collect()
    };
    let selected = if total == 0 {
        String::new()
    } else {
        lines[start - 1..end.max(start - 1)].join("\n")
    };
    let info = doc_info_json(&workspace.root, entry);
    let mut text = format!(
        "document {} version {} {} ({} line(s)){}\n--- content ---\n",
        entry.id,
        entry.doc.version,
        relative_display(&workspace.root, &entry.doc.path),
        total,
        if entry.live { " [live read-only]" } else { "" }
    );
    text.push_str(&selected);
    if !selected.is_empty() && !entry.doc.text.ends_with('\n') && end == total {
        // keep raw content readable; no trailing newline added
    }
    text.push('\n');
    let structured = json!({
        "workspace": workspace.id,
        "document": info,
        "start_line": start,
        "end_line": if total == 0 { 0 } else { end.max(start - 1) },
        "total_lines": total,
        "lines": slice,
        "text": selected,
        "anchor": entry.doc.anchor,
        "caret": entry.doc.caret,
    });
    Ok(Outcome::ok(text, structured))
}

fn editor_save_document(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    state.load_live_docs(index)?;
    let expected = expected_version(args)?;
    let workspace = &mut state.workspaces[index];
    let doc_index = require_doc_index(workspace, args)?;
    let entry = &mut workspace.docs[doc_index];
    if entry.live {
        return Err((
            -32602,
            format!(
                "document {} is a read-only live session snapshot; save it in the IDE",
                entry.id
            ),
        ));
    }
    check_version(entry, expected)?;
    entry.doc.save().map_err(|error| match error {
        crate::studio::SaveError::Conflict => (
            -32603,
            format!(
                "could not save {}: the file changed on disk since it was opened; reload or overwrite explicitly",
                relative_display(&workspace.root, &entry.doc.path)
            ),
        ),
        crate::studio::SaveError::Io(io) => (
            -32603,
            format!(
                "could not save {}: {io}",
                relative_display(&workspace.root, &entry.doc.path)
            ),
        ),
    })?;
    let shown = relative_display(&workspace.root, &entry.doc.path);
    let info = doc_info_json(&workspace.root, entry);
    Ok(Outcome::ok(
        format!("saved document {} to {shown}\n", entry.id),
        json!({"workspace": workspace.id, "document": info, "saved": true}),
    ))
}

fn editor_close_document(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let force = opt_bool(args, "force", false)?;
    let workspace = &mut state.workspaces[index];
    let doc_index = require_doc_index(workspace, args)?;
    let entry = &workspace.docs[doc_index];
    if !entry.live && entry.doc.dirty() && !force {
        return Err((
            -32602,
            format!(
                "document {} has unsaved changes; save it or pass force: true to discard",
                entry.id
            ),
        ));
    }
    let closed = workspace.docs.remove(doc_index);
    Ok(Outcome::ok(
        format!(
            "closed document {} ({})\n",
            closed.id,
            relative_display(&workspace.root, &closed.doc.path)
        ),
        json!({
            "workspace": workspace.id,
            "document_id": closed.id,
            "path": relative_display(&workspace.root, &closed.doc.path),
            "closed": true,
        }),
    ))
}

fn editor_get_selection(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    state.load_live_docs(index)?;
    let workspace = &state.workspaces[index];
    let doc_index = require_doc_index(workspace, args)?;
    let entry = &workspace.docs[doc_index];
    let text = &entry.doc.text;
    let anchor_pos = crate::lsp::position_at(text, entry.doc.anchor);
    let caret_pos = crate::lsp::position_at(text, entry.doc.caret);
    let start = entry.doc.anchor.min(entry.doc.caret);
    let end = entry.doc.anchor.max(entry.doc.caret);
    let selected: String = if start < end {
        text.chars().skip(start).take((end - start).min(4096)).collect()
    } else {
        String::new()
    };
    let structured = json!({
        "workspace": workspace.id,
        "document": doc_info_json(&workspace.root, entry),
        "anchor": {"offset": entry.doc.anchor, "line": anchor_pos.0, "character": anchor_pos.1},
        "caret": {"offset": entry.doc.caret, "line": caret_pos.0, "character": caret_pos.1},
        "start": {"offset": start},
        "end": {"offset": end},
        "selected_text": selected,
        "selected_text_truncated": end.saturating_sub(start) > 4096,
    });
    let text_out = format!(
        "selection {}:{} offset {}..{} (anchor {} caret {}), version {}\n",
        entry.id,
        entry.doc.version,
        start,
        end,
        entry.doc.anchor,
        entry.doc.caret,
        entry.doc.version
    );
    Ok(Outcome::ok(text_out, structured))
}

fn editor_apply_edit(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    state.load_live_docs(index)?;
    let requested_edits = parse_edits(args)?;
    let expected = expected_version(args)?;
    let workspace = &mut state.workspaces[index];
    let doc_index = require_doc_index(workspace, args)?;
    let entry = &mut workspace.docs[doc_index];
    if entry.live {
        return Err((
            -32602,
            format!(
                "document {} is a read-only live session snapshot; edit it in the IDE",
                entry.id
            ),
        ));
    }
    check_version(entry, expected)?;
    let old = entry.doc.text.clone();
    if !edits_within(&old, &requested_edits) {
        return Err((-32602, "edit range is outside the document".to_string()));
    }
    let new_text = crate::lsp::apply_text_edits(&old, &requested_edits)
        .ok_or((-32602, "edit range is outside the document".to_string()))?;
    if new_text == old {
        let info = doc_info_json(&workspace.root, &workspace.docs[doc_index]);
        return Ok(Outcome::ok(
            format!("no change to document {}\n", workspace.docs[doc_index].id),
            json!({"workspace": workspace.id, "document": info, "changed": false}),
        ));
    }
    let entry = &mut workspace.docs[doc_index];
    let before = entry.doc.caret_state();
    let selection = selection_offsets(args, &new_text)?;
    entry.doc.text = new_text;
    if let Some((start, end)) = selection {
        entry.doc.set_caret(end, start);
    } else {
        let (caret, anchor) = (entry.doc.caret, entry.doc.anchor);
        entry.doc.set_caret(caret, anchor);
    }
    let after = entry.doc.caret_state();
    entry.doc.record_command(&old, before, after);
    let info = doc_info_json(&workspace.root, entry);
    let id = entry.id.clone();
    let version = entry.doc.version;
    Ok(Outcome::ok(
        format!("updated document {id} to version {version}\n"),
        json!({
            "workspace": workspace.id,
            "document": info,
            "changed": true,
            "edits": requested_edits.len(),
        }),
    ))
}

// ---------------------------------------------------------- run_command

fn run_command(state: &mut McpState, args: &Value, cancel: &AtomicBool) -> ToolOut {
    let project = project_from_args(args)?;
    let timeout = mcp_timeout(args, 60)?;
    let has_argv = args.get("argv").is_some_and(|value| !value.is_null());
    let command_line = args.get("command").and_then(Value::as_str);
    if has_argv && command_line.is_some() {
        return Err((-32602, "pass either argv or command, not both".to_string()));
    }
    let (mut command, shown) = if has_argv {
        let items = args
            .get("argv")
            .and_then(Value::as_array)
            .ok_or((-32602, "argv must be an array of strings".to_string()))?;
        if items.is_empty() {
            return Err((-32602, "argv must not be empty".to_string()));
        }
        let mut parts = Vec::with_capacity(items.len());
        for item in items {
            parts.push(
                item.as_str()
                    .ok_or((-32602, "argv entries must be strings".to_string()))?
                    .to_string(),
            );
        }
        let command = crate::pluginlsp::command_for(&parts[0], &parts[1..]);
        (command, parts.join(" "))
    } else if let Some(line) = command_line {
        if line.trim().is_empty() {
            return Err((-32602, "command must not be empty".to_string()));
        }
        let command = if cfg!(windows) {
            let mut command = std::process::Command::new("cmd.exe");
            command.arg("/C").arg(line);
            command
        } else {
            let mut command = std::process::Command::new("sh");
            command.arg("-c").arg(line);
            command
        };
        (command, line.to_string())
    } else {
        return Err((-32602, "missing argv or command argument".to_string()));
    };
    let _ = &state;
    let captured = run_captured(&mut command, &project, timeout, Some(cancel))
        .map_err(|message| (-32603, message))?;
    let failed = captured.timed_out || captured.cancelled || captured.code != Some(0);
    let text = format!("command: {shown}\n{}\n", captured.describe(timeout));
    let structured = json!({
        "command": shown,
        "exit_code": captured.code,
        "stdout": captured.stdout,
        "stderr": captured.stderr,
        "timed_out": captured.timed_out,
        "cancelled": captured.cancelled,
        "is_error": failed,
    });
    let outcome = Outcome {
        text,
        structured,
        is_error: failed,
    };
    Ok(outcome)
}
