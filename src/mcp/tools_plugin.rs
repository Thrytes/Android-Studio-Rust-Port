//! Plugin management MCP tools. Text output for the six original tools is kept
//! byte-compatible with the previous server implementation.

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use super::state::*;

pub fn dispatch(
    state: &mut McpState,
    name: &str,
    args: &Value,
    cancel: &AtomicBool,
) -> Option<ToolOut> {
    let result = match name {
        "list_plugins" => list_plugins(args),
        "plugin_catalog" => plugin_catalog(args),
        "search_plugins" => search_plugins(args),
        "install_plugin" => install_plugin(args),
        "set_plugin_enabled" => set_plugin_enabled(args),
        "plugin_get_status" => plugin_get_status(state, args),
        "plugin_verify" => plugin_verify(args),
        "plugin_reload" => plugin_reload(args, cancel),
        "plugin_list_commands" => plugin_list_commands(args),
        "run_plugin" => run_plugin(state, args, cancel),
        "uninstall_plugin" => uninstall_plugin(args),
        "install_plugin_package" => install_plugin_package(args),
        "install_plugin_dir" => install_plugin_dir(args),
        "plugin_validate" => plugin_validate(args),
        "plugin_repos_list" => plugin_repos_list(args),
        "plugin_install_from_repo" => plugin_install_from_repo(args),
        _ => return None,
    };
    Some(result)
}

fn quote(part: &str) -> String {
    if part.is_empty() || part.chars().any(char::is_whitespace) {
        format!("\"{}\"", part.replace('"', "\\\""))
    } else {
        part.to_string()
    }
}

fn command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .map(quote)
        .collect::<Vec<_>>()
        .join(" ")
}

fn list_plugins(args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    let installed = crate::plugininstall::list(&dir);
    let mut out = String::new();
    out.push_str(&format!("plugin directory: {}\n", dir.display()));
    out.push_str(&format!(
        "installed: {}\n",
        crate::plugininstall::summary(&installed)
    ));
    for item in &installed {
        out.push_str(&format!(
            "{} {} {}\n",
            item.id,
            item.version,
            if item.enabled { "enabled" } else { "disabled" }
        ));
    }
    let mut structured_installed: Vec<Value> = installed
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "version": item.version,
                "enabled": item.enabled,
                "dir": display_path(&item.dir),
            })
        })
        .collect();
    let mut registry_errors: Vec<String> = Vec::new();
    let mut registry_summary: Option<String> = None;
    if !dir.is_dir() {
        out.push_str("registry: not loaded (plugin directory does not exist)\n");
    } else {
        let mut registry = crate::pluginregistry::Registry::new();
        registry.load_dir(&dir);
        let summary = registry.summary();
        out.push_str(&format!("registry: {summary}\n"));
        for error in registry.errors() {
            out.push_str(&format!("error: {error}\n"));
            registry_errors.push(error.clone());
        }
        registry_summary = Some(summary);
        for (index, item) in installed.iter().enumerate() {
            let Ok(text) = std::fs::read_to_string(item.dir.join("plugin.toml")) else {
                continue;
            };
            let Ok(manifest) = crate::pluginmanifest::parse(&text) else {
                continue;
            };
            out.push_str(&format!(
                "plugin {} - {} {} ({}):\n",
                manifest.id,
                manifest.name,
                manifest.version,
                if item.enabled { "enabled" } else { "disabled" }
            ));
            for lsp in &manifest.lsp {
                out.push_str(&format!(
                    "  lsp {}: {}\n",
                    lsp.language,
                    command_line(&lsp.command, &lsp.args)
                ));
            }
            for dap in &manifest.dap {
                out.push_str(&format!(
                    "  dap {}: {}\n",
                    dap.language,
                    command_line(&dap.command, &dap.args)
                ));
            }
            for run in &manifest.runs {
                let requires = if run.requires.is_empty() {
                    String::new()
                } else {
                    format!(" requires [{}]", run.requires.join(", "))
                };
                out.push_str(&format!(
                    "  run {} (\"{}\"){}: {}\n",
                    run.key, run.label, requires, run.command
                ));
            }
            for template in &manifest.templates {
                out.push_str(&format!(
                    "  template {} (\"{}\"): {}\n",
                    template.key, template.label, template.command
                ));
            }
            for window in &manifest.toolwindows {
                let requires = if window.requires.is_empty() {
                    String::new()
                } else {
                    format!(" requires [{}]", window.requires.join(", "))
                };
                out.push_str(&format!(
                    "  toolwindow {} (\"{}\"){}: {}\n",
                    window.key, window.label, requires, window.command
                ));
            }
            for command in &manifest.commands {
                out.push_str(&format!(
                    "  command {} (\"{}\"): {}\n",
                    command.key, command.label, command.command
                ));
            }
            for (extension, language) in &manifest.filetypes {
                out.push_str(&format!("  filetype .{extension} -> {language}\n"));
            }
            for setting in &manifest.settings {
                out.push_str(&format!(
                    "  setting {} ({}): default \"{}\"\n",
                    setting.key,
                    setting.kind.name(),
                    setting.default
                ));
            }
            for grammar in &manifest.grammars {
                out.push_str(&format!(
                    "  grammar {} (comment {}): {} keyword(s)\n",
                    grammar.language,
                    grammar.comment.name(),
                    grammar.keywords.len()
                ));
            }
            if let Some(slot) = structured_installed.get_mut(index) {
                if let Some(object) = slot.as_object_mut() {
                    object.insert("name".to_string(), json!(manifest.name));
                    object.insert("api".to_string(), json!(manifest.api));
                    object.insert(
                        "capabilities".to_string(),
                        json!(manifest.capabilities),
                    );
                    object.insert(
                        "contributions".to_string(),
                        json!({
                            "lsp": manifest.lsp.iter().map(|lsp| json!({"language": lsp.language, "command": command_line(&lsp.command, &lsp.args)})).collect::<Vec<_>>(),
                            "dap": manifest.dap.iter().map(|dap| json!({"language": dap.language, "command": command_line(&dap.command, &dap.args)})).collect::<Vec<_>>(),
                            "runs": manifest.runs.iter().map(|run| json!({"key": run.key, "label": run.label, "command": run.command, "requires": run.requires})).collect::<Vec<_>>(),
                            "templates": manifest.templates.len(),
                            "toolwindows": manifest.toolwindows.len(),
                            "commands": manifest.commands.len(),
                            "filetypes": manifest.filetypes.len(),
                        }),
                    );
                }
            }
        }
    }
    Ok(Outcome::ok(
        out,
        json!({
            "plugins_dir": display_path(&dir),
            "installed_count": installed.len(),
            "installed": structured_installed,
            "registry": registry_summary,
            "registry_errors": registry_errors,
        }),
    ))
}

fn search_plugins(args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    let installed: Vec<String> = crate::plugininstall::list(&dir)
        .into_iter()
        .map(|item| item.id)
        .collect();
    let query = arg_str(args, "query").unwrap_or_default();
    let entries = crate::marketplace::load_default();
    let hits = crate::marketplace::search(&entries, &query);
    let mut out = String::new();
    out.push_str(&format!("{} match(es) for \"{query}\"\n", hits.len()));
    let mut structured = Vec::new();
    for entry in &hits {
        let is_installed = installed.iter().any(|id| id == &entry.id);
        let state = if is_installed {
            "installed"
        } else {
            "not installed"
        };
        out.push_str(&format!(
            "{} - {} ({} {}) [{}]: {}\n",
            entry.id, entry.name, entry.publisher, entry.version, state, entry.description
        ));
        if !entry.tags.is_empty() {
            out.push_str(&format!("  tags: {}\n", entry.tags.join(", ")));
        }
        structured.push(json!({
            "id": entry.id,
            "name": entry.name,
            "publisher": entry.publisher,
            "version": entry.version,
            "installed": is_installed,
            "description": entry.description,
            "tags": entry.tags,
            "category": entry.category,
            "required_tool": entry.required_tool,
            "verified": entry.verified,
        }));
    }
    Ok(Outcome::ok(
        out,
        json!({
            "query": query,
            "count": hits.len(),
            "matches": structured,
            "plugins_dir": display_path(&dir),
        }),
    ))
}

/// Cached executable readiness probes shared by `plugin_catalog`.
///
/// Keyed by `(path_env, tools_root, server_name)` so repeated `plugin_catalog`
/// calls never re-run PATH/PATHEXT filesystem probes for all 302 entries.
/// Invalidated automatically whenever `PATH` or the managed tools folder
/// changes, on explicit `refresh: true`, or after plugin install/uninstall/reload.
struct CatalogProbeCache {
    path_env: Option<std::ffi::OsString>,
    tools_root: Option<PathBuf>,
    servers: std::collections::HashMap<String, bool>,
}

fn catalog_probe_cache() -> &'static std::sync::Mutex<Option<CatalogProbeCache>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<CatalogProbeCache>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

fn invalidate_catalog_cache() {
    if let Ok(mut guard) = catalog_probe_cache().lock() {
        *guard = None;
    }
}

fn cached_server_available(server: &str, force_refresh: bool) -> bool {
    let path_env = std::env::var_os("PATH");
    let tools_root = crate::plugincatalog::managed_tools_root();
    if let Ok(mut guard) = catalog_probe_cache().lock() {
        let stale = force_refresh
            || guard
                .as_ref()
                .is_none_or(|c| c.path_env != path_env || c.tools_root != tools_root);
        if stale {
            *guard = Some(CatalogProbeCache {
                path_env,
                tools_root,
                servers: std::collections::HashMap::new(),
            });
        }
        let cache = guard.as_mut().expect("cache initialized");
        if let Some(&avail) = cache.servers.get(server) {
            return avail;
        }
        let avail = crate::pluginlsp::resolve(server).is_some();
        cache.servers.insert(server.to_string(), avail);
        return avail;
    }
    crate::pluginlsp::resolve(server).is_some()
}

fn plugin_catalog(args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    let force_refresh = args
        .get("refresh")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if force_refresh {
        invalidate_catalog_cache();
    }
    let installed: std::collections::HashSet<String> = crate::plugininstall::list(&dir)
        .into_iter()
        .map(|item| item.id)
        .collect();
    let mut out = String::new();
    let mut structured = Vec::new();
    for entry in crate::plugincatalog::entries() {
        let is_installed = installed.contains(entry.id);
        let state = if is_installed {
            "installed"
        } else {
            "not installed"
        };
        let available = cached_server_available(entry.server, false);
        let server = if available {
            format!("{} on PATH", entry.server)
        } else {
            format!("{} missing - {}", entry.server, entry.hint)
        };
        out.push_str(&format!(
            "{} - {} ({}) [{}]: {}\n",
            entry.id, entry.name, entry.language, state, server
        ));
        structured.push(json!({
            "id": entry.id,
            "name": entry.name,
            "language": entry.language,
            "installed": is_installed,
            "server": entry.server,
            "server_available": available,
            "hint": entry.hint,
            "ready": is_installed && available,
        }));
    }
    Ok(Outcome::ok(
        out,
        json!({
            "plugins_dir": display_path(&dir),
            "catalog": structured,
            "count": structured.len(),
        }),
    ))
}

fn install_plugin(args: &Value) -> ToolOut {
    let id = req_str(args, "id")?;
    let dir = plugins_dir(args)?;
    let entry = crate::plugincatalog::entry(&id)
        .ok_or((-32602, format!("unknown catalog plugin: {id}")))?;
    let target = dir.join(entry.id);
    let manifest_path = target.join("plugin.toml");
    if manifest_path.exists() {
        return Err((-32603, format!("{} is already installed.", entry.name)));
    }
    std::fs::create_dir_all(&target).map_err(|error| {
        (
            -32603,
            format!("could not create {}: {error}", target.display()),
        )
    })?;
    // A native install replaces an existing external manifest; keep the
    // original as `plugin.external.toml` so uninstall can restore it.
    if let Some(external) = crate::plugincatalog::external_manifest(entry.id) {
        if external != entry.manifest {
            let backup = target.join("plugin.external.toml");
            if let Err(error) = std::fs::write(&backup, external) {
                let _ = std::fs::remove_dir_all(&target);
                return Err((
                    -32603,
                    format!("could not write {}: {error}", backup.display()),
                ));
            }
        }
    }
    std::fs::write(&manifest_path, entry.manifest).map_err(|error| {
        let _ = std::fs::remove_dir_all(&target);
        (
            -32603,
            format!("could not write {}: {error}", manifest_path.display()),
        )
    })?;
    // A catalog entry that ships a native executable writes it into the
    // managed tools folder after checking its SHA-256 (same as Studio).
    let mut binary_installed: Option<String> = None;
    if let Some(binary) = crate::plugincatalog::native_binary(entry.id) {
        let actual = crate::sha256::hex(binary.executable);
        if !actual.eq_ignore_ascii_case(binary.sha256) {
            let _ = std::fs::remove_dir_all(&target);
            return Err((
                -32603,
                format!(
                    "bundled {} executable failed checksum verification: expected {}, got {actual}",
                    entry.name, binary.sha256
                ),
            ));
        }
        let tools_root = crate::plugincatalog::managed_tools_root()
            .or_else(|| dir.parent().map(|root| root.join("tools")))
            .ok_or((
                -32603,
                "APPDATA is not set, so there is no managed tools folder".to_string(),
            ))?;
        let binary_target = tools_root.join("bin").join(binary.file_name);
        if let Some(parent) = binary_target.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                let _ = std::fs::remove_dir_all(&target);
                return Err((
                    -32603,
                    format!("could not create {}: {error}", parent.display()),
                ));
            }
        }
        if let Err(error) = std::fs::write(&binary_target, binary.executable) {
            let _ = std::fs::remove_dir_all(&target);
            return Err((
                -32603,
                format!("could not write {}: {error}", binary_target.display()),
            ));
        }
        binary_installed = Some(display_path(&binary_target));
    }
    let server_available = crate::plugincatalog::server_available(entry);
    let text = format!("Installed {} ({}).\n", entry.name, entry.id);
    invalidate_catalog_cache();
    Ok(Outcome::ok(
        text,
        json!({
            "installed": true,
            "id": entry.id,
            "name": entry.name,
            "version": "0.1.0",
            "plugins_dir": display_path(&dir),
            "manifest": display_path(&manifest_path),
            "server": entry.server,
            "native_binary": binary_installed,
            "server_available": server_available,
            "ready": server_available,
            "note": if server_available {
                "manifest installed and server resolves from PATH or the managed tools folder; run plugin_verify to confirm it initializes"
            } else {
                "manifest installed, but the server is missing from PATH and the managed tools folder"
            },
        }),
    ))
}

fn set_plugin_enabled(args: &Value) -> ToolOut {
    let id = req_str(args, "id")?;
    let enabled = req_bool(args, "enabled")?;
    let dir = plugins_dir(args)?;
    crate::plugininstall::set_enabled(&dir, &id, enabled).map_err(|message| (-32603, message))?;
    invalidate_catalog_cache();
    let text = format!(
        "{} plugin '{}'.\n",
        if enabled { "Enabled" } else { "Disabled" },
        id
    );
    Ok(Outcome::ok(
        text,
        json!({"id": id, "enabled": enabled, "plugins_dir": display_path(&dir)}),
    ))
}

// ------------------------------------------------------------- new tools

fn plugin_statuses(dir: &PathBuf) -> Vec<Value> {
    let installed = crate::plugininstall::list(dir);
    let registry = plugin_registry(dir);
    installed
        .iter()
        .map(|item| {
            let manifest_path = item.dir.join("plugin.toml");
            let manifest = std::fs::read_to_string(&manifest_path)
                .ok()
                .and_then(|text| crate::pluginmanifest::parse(&text).ok());
            let catalog = crate::plugincatalog::entry(&item.id);
            let (server, available, hint) = match catalog {
                Some(entry) => (
                    Some(entry.server.to_string()),
                    crate::plugincatalog::server_available(entry),
                    Some(entry.hint.to_string()),
                ),
                None => (None, false, None),
            };
            let fingerprint = catalog.and_then(crate::pluginverify::server_fingerprint);
            let loaded = registry
                .as_ref()
                .is_some_and(|registry| registry.plugins().iter().any(|id| id == &item.id));
            let errors: Vec<String> = registry
                .as_ref()
                .map(|registry| {
                    registry
                        .errors()
                        .iter()
                        .filter(|error| error.contains(&item.id))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let state = if !item.enabled {
                "disabled"
            } else if manifest.is_none() || !loaded || !errors.is_empty() {
                "error"
            } else if catalog.is_none() {
                "installed"
            } else if available {
                "ready"
            } else {
                "missing_server"
            };
            json!({
                "id": item.id,
                "version": item.version,
                "enabled": item.enabled,
                "dir": display_path(&item.dir),
                "state": state,
                "ready": state == "ready",
                "manifest_valid": manifest.is_some(),
                "loaded_in_registry": loaded,
                "catalog": catalog.is_some(),
                "server": server,
                "server_available": available,
                "server_fingerprint": fingerprint,
                "verification": "not run in this call; call plugin_verify for a live handshake check",
                "hint": hint,
                "errors": errors,
            })
        })
        .collect()
}

fn plugin_get_status(state: &mut McpState, args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    if let Some(id) = arg_str(args, "id") {
        let installed = crate::plugininstall::list(&dir);
        if !installed.iter().any(|item| item.id == id) {
            return Err((-32602, format!("plugin '{id}' is not installed")));
        }
    }
    let entries = plugin_statuses(&dir);
    let entries: Vec<Value> = match arg_str(args, "id") {
        Some(id) => entries
            .into_iter()
            .filter(|entry| entry["id"] == id)
            .collect(),
        None => entries,
    };
    let ready = entries.iter().filter(|entry| entry["ready"] == true).count();
    let mut text = format!(
        "plugin directory: {}\n{} plugin(s): {} ready, {} not ready\n",
        dir.display(),
        entries.len(),
        ready,
        entries.len().saturating_sub(ready)
    );
    for entry in &entries {
        text.push_str(&format!(
            "{} {} {} [{}]\n",
            entry["id"].as_str().unwrap_or_default(),
            entry["version"].as_str().unwrap_or_default(),
            if entry["enabled"] == true { "enabled" } else { "disabled" },
            entry["state"].as_str().unwrap_or_default()
        ));
    }
    let _ = state;
    Ok(Outcome::ok(
        text,
        json!({
            "plugins_dir": display_path(&dir),
            "count": entries.len(),
            "ready_count": ready,
            "plugins": entries,
            "ready_definition": "enabled, valid manifest, loaded in the registry, catalog server present on PATH; use plugin_verify for a live initialize handshake",
        }),
    ))
}

fn plugin_verify(args: &Value) -> ToolOut {
    let id = req_str(args, "id")?;
    let dir = plugins_dir(args)?;
    let entry = crate::plugincatalog::entry(&id)
        .ok_or((-32602, format!("unknown catalog plugin: {id}")))?;
    let installed = crate::plugininstall::list(&dir)
        .into_iter()
        .find(|item| item.id == entry.id);
    let Some(installed) = installed else {
        return Err((
            -32603,
            format!("plugin '{}' is not installed in {}", entry.id, dir.display()),
        ));
    };
    if !installed.enabled {
        return Ok(Outcome::failed(
            format!(
                "plugin '{}' is disabled; verify skipped because it would not load\n",
                entry.id
            ),
            json!({
                "id": entry.id,
                "verified": false,
                "ready": false,
                "state": "error",
                "error": "plugin is disabled",
            }),
        ));
    }
    let server_path = crate::pluginlsp::resolve(entry.server);
    match crate::pluginverify::verify_entry(entry) {
        Ok(verification) => Ok(Outcome::ok(
            format!(
                "verified {}: {}\nserver: {}\nfingerprint: {}\n",
                entry.id,
                verification.evidence,
                server_path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| entry.server.to_string()),
                verification.fingerprint
            ),
            json!({
                "id": entry.id,
                "verified": true,
                "ready": true,
                "state": "ready",
                "evidence": verification.evidence,
                "fingerprint": verification.fingerprint,
                "server": entry.server,
                "server_path": server_path.map(|path| display_path(&path)),
            }),
        )),
        Err(error) => Ok(Outcome::failed(
            format!("verification failed for {}: {error}\n", entry.id),
            json!({
                "id": entry.id,
                "verified": false,
                "ready": false,
                "state": "error",
                "error": error,
                "server": entry.server,
            }),
        )),
    }
}

fn plugin_reload(args: &Value, _cancel: &AtomicBool) -> ToolOut {
    let dir = plugins_dir(args)?;
    invalidate_catalog_cache();
    let Some(registry) = plugin_registry(&dir) else {
        return Err((
            -32603,
            format!("plugin directory does not exist: {}", dir.display()),
        ));
    };
    let errors: Vec<String> = registry.errors().to_vec();
    let plugins: Vec<String> = registry.plugins().to_vec();
    let servers: Vec<Value> = registry
        .servers()
        .iter()
        .map(|server| {
            json!({
                "plugin": server.plugin,
                "language": server.language,
                "command": command_line(&server.command, &server.args),
            })
        })
        .collect();
    let text = format!(
        "reloaded plugin registry from {}\n{}\nplugins: {}\n",
        dir.display(),
        registry.summary(),
        if plugins.is_empty() { "(none)".to_string() } else { plugins.join(", ") }
    );
    let mut out = String::new();
    out.push_str(&text);
    for error in &errors {
        out.push_str(&format!("error: {error}\n"));
    }
    Ok(Outcome::ok(
        out,
        json!({
            "reloaded": true,
            "plugins_dir": display_path(&dir),
            "summary": registry.summary(),
            "plugins": plugins,
            "servers": servers,
            "dap_adapters": registry.dap.len(),
            "runs": registry.runs.len(),
            "commands": registry.commands.len(),
            "errors": errors,
        }),
    ))
}

fn plugin_list_commands(args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    let Some(registry) = plugin_registry(&dir) else {
        return Ok(Outcome::ok(
            format!(
                "plugin directory does not exist: {}\nno plugin commands available\n",
                dir.display()
            ),
            json!({
                "plugins_dir": display_path(&dir),
                "commands": [],
                "runs": [],
                "count": 0,
                "note": "plugin directory does not exist",
            }),
        ));
    };
    let filter = arg_str(args, "plugin");
    let commands: Vec<Value> = registry
        .commands
        .iter()
        .filter(|command| filter.as_deref().is_none_or(|wanted| command.plugin == wanted))
        .map(|command| {
            json!({
                "plugin": command.plugin,
                "key": command.key,
                "label": command.label,
                "command": command.command,
            })
        })
        .collect();
    let runs: Vec<Value> = registry
        .runs
        .iter()
        .filter(|run| filter.as_deref().is_none_or(|wanted| run.plugin == wanted))
        .map(|run| {
            json!({
                "plugin": run.plugin,
                "key": run.key,
                "label": run.label,
                "command": run.command,
                "requires": run.requires,
            })
        })
        .collect();
    let mut text = format!("plugin commands in {}: {}\n", dir.display(), commands.len());
    for command in &commands {
        text.push_str(&format!(
            "command {}:{} (\"{}\"): {}\n",
            command["plugin"].as_str().unwrap_or_default(),
            command["key"].as_str().unwrap_or_default(),
            command["label"].as_str().unwrap_or_default(),
            command["command"].as_str().unwrap_or_default()
        ));
    }
    text.push_str(&format!("run configurations: {}\n", runs.len()));
    for run in &runs {
        text.push_str(&format!(
            "run {}:{} (\"{}\"): {}\n",
            run["plugin"].as_str().unwrap_or_default(),
            run["key"].as_str().unwrap_or_default(),
            run["label"].as_str().unwrap_or_default(),
            run["command"].as_str().unwrap_or_default()
        ));
    }
    Ok(Outcome::ok(
        text,
        json!({
            "plugins_dir": display_path(&dir),
            "commands": commands,
            "runs": runs,
            "count": commands.len() + runs.len(),
            "note": "run configurations are executed with run_plugin; named commands are read-only command templates here (no GUI command palette)",
        }),
    ))
}

fn run_plugin(state: &mut McpState, args: &Value, cancel: &AtomicBool) -> ToolOut {
    let project = project_from_args(args)?;
    let key = req_str(args, "key")?;
    let plugin = arg_str(args, "plugin");
    let dir = plugins_dir(args)?;
    if !dir.is_dir() {
        return Err((
            -32603,
            format!("plugin directory does not exist: {}", dir.display()),
        ));
    }
    let registry = plugin_registry(&dir).ok_or((
        -32603,
        format!("plugin directory does not exist: {}", dir.display()),
    ))?;
    let matches: Vec<_> = registry
        .runs
        .iter()
        .filter(|run| run.key == key && plugin.as_deref().is_none_or(|wanted| run.plugin == wanted))
        .cloned()
        .collect();
    let run = match matches.len() {
        0 => {
            let available = registry
                .runs
                .iter()
                .map(|run| format!("{}:{}", run.plugin, run.key))
                .collect::<Vec<_>>()
                .join(", ");
            return Err((
                -32602,
                format!("no run configuration '{key}'; available: {available}"),
            ));
        }
        1 => matches[0].clone(),
        _ => {
            let available = matches
                .iter()
                .map(|run| format!("{}:{}", run.plugin, run.key))
                .collect::<Vec<_>>()
                .join(", ");
            return Err((
                -32602,
                format!("run configuration '{key}' is ambiguous; pass plugin ({available})"),
            ));
        }
    };
    let mut values: Vec<(String, String)> =
        vec![("project".to_string(), project.display().to_string())];
    if let Some(object) = args.get("values") {
        let map = object
            .as_object()
            .ok_or((-32602, "values must be an object of strings".to_string()))?;
        for (name, value) in map {
            let value = value
                .as_str()
                .ok_or((-32602, format!("values.{name} must be a string")))?;
            if let Some(slot) = values.iter_mut().find(|(known, _)| known == name) {
                slot.1 = value.to_string();
            } else {
                values.push((name.clone(), value.to_string()));
            }
        }
    }
    for requirement in &run.requires {
        let available = values
            .iter()
            .find(|(name, _)| name == requirement)
            .is_some_and(|(_, value)| !value.is_empty());
        if !available {
            let help = match requirement.as_str() {
                "device" => "pass values.device (or select a device in the GUI)",
                "vm_service" => "pass values.vm_service (the Dart VM service URI)",
                _ => "pass it in values",
            };
            return Err((
                -32602,
                format!("{} needs '{}': {help}", run.label, requirement),
            ));
        }
    }
    let borrowed: Vec<(&str, &str)> = values
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let expanded = crate::pluginrun::expand(&run.command, &borrowed).map_err(|message| {
        (
            -32602,
            format!("{}: {message} (pass placeholders in values)", run.label),
        )
    })?;
    let (program, program_args) =
        crate::pluginrun::parts(&run.command, &borrowed).map_err(|message| (-32602, message))?;
    let timeout = mcp_timeout(args, 60)?;
    let mut command = crate::pluginlsp::command_for(&program, &program_args);
    let _ = &state;
    let captured =
        run_captured(&mut command, &project, timeout, Some(cancel)).map_err(|message| (-32603, message))?;
    let failed = captured.timed_out || captured.cancelled || captured.code != Some(0);
    let text = format!(
        "plugin: {}\nrun: {} ({})\ncommand: {expanded}\n{}\n",
        run.plugin,
        run.key,
        run.label,
        captured.describe(timeout)
    );
    let structured = json!({
        "plugin": run.plugin,
        "key": run.key,
        "label": run.label,
        "command": expanded,
        "exit_code": captured.code,
        "timed_out": captured.timed_out,
        "cancelled": captured.cancelled,
        "stdout": captured.stdout,
        "stderr": captured.stderr,
        "ok": !failed,
    });
    if failed {
        Ok(Outcome::failed(text, structured))
    } else {
        Ok(Outcome::ok(text, structured))
    }
}

fn uninstall_plugin(args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    let id = req_str(args, "id")?;
    let message = crate::plugininstall::uninstall(&dir, &id).map_err(|e| (-32603, e))?;
    invalidate_catalog_cache();
    Ok(Outcome::ok(
        format!("{message}\n"),
        json!({ "id": id, "message": message, "plugins_dir": display_path(&dir) }),
    ))
}

fn install_plugin_package(args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    let path = PathBuf::from(req_str(args, "path")?);
    let message = crate::pluginpackage::install_package(&dir, &path).map_err(|e| (-32602, e))?;
    invalidate_catalog_cache();
    Ok(Outcome::ok(
        format!("{message}\n"),
        json!({ "path": display_path(&path), "plugins_dir": display_path(&dir), "message": message }),
    ))
}

fn install_plugin_dir(args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    let source = PathBuf::from(req_str(args, "path")?);
    let id = crate::plugininstall::install_from(&dir, &source).map_err(|e| (-32602, e))?;
    invalidate_catalog_cache();
    Ok(Outcome::ok(
        format!("installed plugin '{id}' from {}\n", source.display()),
        json!({ "id": id, "source": display_path(&source), "plugins_dir": display_path(&dir) }),
    ))
}

fn plugin_validate(args: &Value) -> ToolOut {
    let path = PathBuf::from(req_str(args, "path")?);
    let host_api = crate::pluginlifecycle::HOST_PLUGIN_API;
    let report = if path.is_dir() {
        crate::pluginsdk::validate_dir(&path, host_api)
    } else {
        crate::pluginsdk::validate_package(&path, host_api)
    };
    let text = format!(
        "valid: {}\nid: {}\nversion: {}\napi: {}\ncompatible: {}\nsummary: {}\nerrors: {}\nwarnings: {}\n",
        report.valid,
        report.id,
        report.version,
        report.api,
        report.compatible,
        report.summary,
        report.errors.join("; "),
        report.warnings.join("; "),
    );
    let structured = json!({
        "valid": report.valid,
        "id": report.id,
        "version": report.version,
        "api": report.api,
        "compatible": report.compatible,
        "summary": report.summary,
        "errors": report.errors,
        "warnings": report.warnings,
    });
    if report.valid {
        Ok(Outcome::ok(text, structured))
    } else {
        Ok(Outcome::failed(text, structured))
    }
}

fn plugin_repos_list(args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    let config_path = match args.get("config_path").and_then(Value::as_str) {
        Some(p) if !p.trim().is_empty() => PathBuf::from(p),
        _ => {
            let home = std::env::var_os("APPDATA")
                .or_else(|| std::env::var_os("HOME"))
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            crate::pluginrepo::repos_config_path(&home)
        }
    };
    let repos = crate::pluginrepo::load_repos(&config_path).map_err(|e| (-32603, e))?;
    let (entries, errors) =
        crate::pluginrepo::browse(&repos, &dir, crate::pluginlifecycle::HOST_PLUGIN_API);
    let mut text = format!(
        "config: {}\nrepositories: {}\nplugins: {}\n",
        config_path.display(),
        repos.len(),
        entries.len()
    );
    for e in &entries {
        text.push_str(&format!(
            "  {} {} (repo: {}, compatible: {}, update: {})\n",
            e.plugin.id, e.plugin.version, e.repo_name, e.compatible, e.update_available
        ));
    }
    for err in &errors {
        text.push_str(&format!("error: {err}\n"));
    }
    let repos_json: Vec<Value> = repos
        .iter()
        .map(|r| json!({ "name": r.name, "url": r.url, "enabled": r.enabled }))
        .collect();
    let entries_json: Vec<Value> = entries
        .iter()
        .map(|e| {
            json!({
                "repo": e.repo_name,
                "id": e.plugin.id,
                "name": e.plugin.name,
                "version": e.plugin.version,
                "api": e.plugin.api,
                "compatible": e.compatible,
                "installed_version": e.installed_version,
                "update_available": e.update_available,
            })
        })
        .collect();
    Ok(Outcome::ok(
        text,
        json!({
            "config_path": display_path(&config_path),
            "repositories": repos_json,
            "plugins": entries_json,
            "errors": errors,
        }),
    ))
}

fn plugin_install_from_repo(args: &Value) -> ToolOut {
    let dir = plugins_dir(args)?;
    let repo = req_str(args, "repo")?;
    let id = req_str(args, "id")?;
    let message = crate::pluginrepo::install_from_repo(
        &repo,
        &id,
        &dir,
        crate::pluginlifecycle::HOST_PLUGIN_API,
    )
    .map_err(|e| (-32602, e))?;
    invalidate_catalog_cache();
    Ok(Outcome::ok(
        format!("{message}\n"),
        json!({ "repo": repo, "id": id, "message": message, "plugins_dir": display_path(&dir) }),
    ))
}
