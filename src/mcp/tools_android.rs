//! Android-specific MCP intelligence tools reusing existing IDE services:
//! `crate::resources`, `crate::composepreview`, and `crate::sync`.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use serde_json::{json, Value};

use crate::mcp::state::{self, McpState, Outcome, ToolOut};

pub fn dispatch(
    _state: &mut McpState,
    name: &str,
    args: &Value,
    _cancel: &AtomicBool,
) -> Option<ToolOut> {
    Some(match name {
        "android_resource_lookup" => resource_lookup(args),
        "android_resource_usages" => resource_usages(args),
        "android_resource_missing" => resource_missing(args),
        "android_compose_previews" => compose_previews(args),
        "android_project_modules" => project_modules(args),
        _ => return None,
    })
}

fn req_project(args: &Value) -> Result<std::path::PathBuf, (i32, String)> {
    let raw = args
        .get("project")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| (-32602, "missing required 'project' path".to_string()))?;
    let p = std::path::PathBuf::from(raw);
    if !p.is_dir() {
        return Err((-32602, format!("project directory does not exist: {raw}")));
    }
    Ok(p)
}

fn resource_lookup(args: &Value) -> ToolOut {
    let root = req_project(args)?;
    let kind = args.get("kind").and_then(Value::as_str).unwrap_or("string");
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| (-32602, "missing required 'name'".to_string()))?;
    let decls = crate::resources::find_resource_declarations(&root, kind, name);
    let items: Vec<Value> = decls
        .iter()
        .map(|d| {
            json!({
                "kind": d.kind,
                "name": d.name,
                "file": state::display_path(&d.file),
                "line": d.line,
                "qualifier": d.qualifier,
                "module": d.module,
                "value": d.value,
            })
        })
        .collect();
    let text = if items.is_empty() {
        format!("No declarations found for {kind}/{name}.")
    } else {
        format!("Found {} declaration(s) for {kind}/{name}.", items.len())
    };
    Ok(Outcome::ok(
        text,
        json!({ "kind": kind, "name": name, "count": items.len(), "declarations": items }),
    ))
}

fn resource_usages(args: &Value) -> ToolOut {
    let root = req_project(args)?;
    let kind = args.get("kind").and_then(Value::as_str).unwrap_or("string");
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| (-32602, "missing required 'name'".to_string()))?;
    let usages = crate::resources::find_resource_usages(&root, kind, name);
    let items: Vec<Value> = usages
        .iter()
        .map(|u| {
            json!({
                "file": state::display_path(&u.file),
                "line": u.line,
                "column": u.column,
                "syntax": u.syntax,
            })
        })
        .collect();
    Ok(Outcome::ok(
        format!("Found {} usage(s) of {kind}/{name}.", items.len()),
        json!({ "kind": kind, "name": name, "count": items.len(), "usages": items }),
    ))
}

fn resource_missing(args: &Value) -> ToolOut {
    let root = req_project(args)?;
    let missing = crate::resources::missing_resource_refs(&root);
    let items: Vec<Value> = missing
        .iter()
        .map(|m| {
            json!({
                "kind": m.kind,
                "name": m.name,
                "file": state::display_path(&m.file),
                "line": m.line,
            })
        })
        .collect();
    Ok(Outcome::ok(
        format!("Found {} missing resource reference(s).", items.len()),
        json!({ "count": items.len(), "missing": items }),
    ))
}

fn walk_kt(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if matches!(name.as_str(), ".git" | ".gradle" | "build" | "target" | "node_modules") {
                continue;
            }
            walk_kt(&p, out);
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("kt")) {
            out.push(p);
        }
    }
}

fn compose_previews(args: &Value) -> ToolOut {
    let root = req_project(args)?;
    let mut files = Vec::new();
    walk_kt(&root, &mut files);
    let mut previews = Vec::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let rel = state::display_path(&file);
        for target in crate::composepreview::targets(&rel, &text) {
            let (w, h) = crate::composepreview::device_spec(&target.annotation);
            let mode = crate::composepreview::ui_mode(&target.annotation);
            let params: Vec<Value> = target
                .annotation
                .params
                .iter()
                .map(|(k, v)| json!({ "key": k, "value": v }))
                .collect();
            previews.push(json!({
                "function": target.function,
                "file": target.path,
                "line": target.line,
                "annotation": target.annotation.name,
                "params": params,
                "device_width": w,
                "device_height": h,
                "ui_mode": mode,
                "render_plan": crate::composepreview::render_plan(&target),
                "rendered": false,
                "source_analysis_only": true,
            }));
        }
    }
    Ok(Outcome::ok(
        format!(
            "Discovered {} @Preview target(s) via source analysis (compiled Compose rendering requires an external Kotlin/Compose host).",
            previews.len()
        ),
        json!({
            "count": previews.len(),
            "rendered": false,
            "source_analysis_only": true,
            "previews": previews,
        }),
    ))
}

fn parse_included_modules(root: &Path) -> Vec<String> {
    let mut modules = Vec::new();
    for fname in ["settings.gradle.kts", "settings.gradle"] {
        let p = root.join(fname);
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        for line in text.lines() {
            let code = line.split("//").next().unwrap_or("").trim();
            if !code.contains("include") {
                continue;
            }
            let mut rest = code;
            while let Some(q1) = rest.find(['"', '\'']) {
                let qch = rest[q1..].chars().next().unwrap();
                let after = &rest[q1 + 1..];
                let Some(q2) = after.find(qch) else { break };
                let mod_path = after[..q2].trim();
                if mod_path.starts_with(':') && !modules.iter().any(|m| m == mod_path) {
                    modules.push(mod_path.to_string());
                }
                rest = &after[q2 + 1..];
            }
        }
    }
    if modules.is_empty() && (root.join("app/build.gradle.kts").is_file() || root.join("app/build.gradle").is_file()) {
        modules.push(":app".to_string());
    }
    modules
}

fn project_modules(args: &Value) -> ToolOut {
    let root = req_project(args)?;
    let module_paths = parse_included_modules(&root);
    let mut modules = Vec::new();
    let mut variants = Vec::new();
    for mp in &module_paths {
        let rel = mp.trim_start_matches(':').replace(':', "/");
        let mdir = root.join(&rel);
        let script = [mdir.join("build.gradle.kts"), mdir.join("build.gradle")]
            .into_iter()
            .find(|p| p.is_file());
        if let Some(sp) = script {
            let text = std::fs::read_to_string(&sp).unwrap_or_default();
            let model = crate::gradlestructure::parse(&text);
            let vnames = crate::gradlestructure::variant_names(&model);
            for vn in &vnames {
                variants.push(json!({
                    "module": mp,
                    "name": vn,
                }));
            }
            modules.push(json!({
                "path": mp,
                "dir": state::display_path(&mdir),
                "namespace": model.namespace,
                "application_id": model.application_id,
                "compile_sdk": model.compile_sdk,
                "min_sdk": model.min_sdk,
                "target_sdk": model.target_sdk,
                "plugins": model.plugins,
                "build_types": model.build_types.iter().map(|b| &b.name).collect::<Vec<_>>(),
                "flavors": model.flavors.iter().map(|f| &f.name).collect::<Vec<_>>(),
                "dependency_count": model.dependencies.len(),
                "variants": vnames,
            }));
        } else {
            modules.push(json!({
                "path": mp,
                "dir": state::display_path(&mdir),
                "variants": [],
            }));
        }
    }
    let has_wrapper = root.join("gradlew.bat").is_file() || root.join("gradlew").is_file();
    let has_version_catalog = root.join("gradle").join("libs.versions.toml").is_file();
    Ok(Outcome::ok(
        format!(
            "Found {} module(s), {} variant(s), wrapper={has_wrapper}, version_catalog={has_version_catalog}.",
            modules.len(),
            variants.len()
        ),
        json!({
            "modules": modules,
            "variants": variants,
            "has_gradle_wrapper": has_wrapper,
            "has_version_catalog": has_version_catalog,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_mcp_tools_inspect_resources_compose_and_modules() {
        let dir = std::env::temp_dir().join(format!("rstudio-mcp-android-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app/src/main/res/values")).unwrap();
        std::fs::create_dir_all(dir.join("app/src/main/res/values-night")).unwrap();
        std::fs::create_dir_all(dir.join("app/src/main/java/com/ex")).unwrap();
        std::fs::write(dir.join("settings.gradle.kts"), "include(\":app\")\n").unwrap();
        std::fs::write(dir.join("app/build.gradle.kts"), "android { buildTypes { debug {} release {} } }\n").unwrap();
        std::fs::write(dir.join("app/src/main/res/values/strings.xml"), "<resources><string name=\"app_name\">Demo</string></resources>\n").unwrap();
        std::fs::write(dir.join("app/src/main/res/values-night/colors.xml"), "<resources><color name=\"bg\">#000000</color></resources>\n").unwrap();
        std::fs::write(
            dir.join("app/src/main/java/com/ex/Main.kt"),
            "@Preview(name = \"Dark\")\n@Composable\nfun Home() { val x = R.string.app_name; val y = R.color.missing_c }\n",
        ).unwrap();

        let mut st = McpState::new(crate::mcp::McpConfig::default());
        let p = dir.to_string_lossy().to_string();

        let lk = dispatch(&mut st, "android_resource_lookup", &json!({"project": p, "kind": "string", "name": "app_name"}), &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(lk.structured["count"], 1);

        let us = dispatch(&mut st, "android_resource_usages", &json!({"project": p, "kind": "string", "name": "app_name"}), &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(us.structured["count"], 1);

        let ms = dispatch(&mut st, "android_resource_missing", &json!({"project": p}), &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(ms.structured["count"], 1);

        let cp = dispatch(&mut st, "android_compose_previews", &json!({"project": p}), &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(cp.structured["count"], 1);
        assert_eq!(cp.structured["rendered"], false);
        assert_eq!(cp.structured["source_analysis_only"], true);

        let md = dispatch(&mut st, "android_project_modules", &json!({"project": p}), &AtomicBool::new(false)).unwrap().unwrap();
        assert!(md.structured["modules"].as_array().unwrap().len() >= 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
