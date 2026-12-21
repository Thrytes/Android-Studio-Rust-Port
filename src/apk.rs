//! Resolves the APK and application ID of a variant from AGP build metadata.
//!
//! Selection is driven by `output-metadata.json`, which AGP writes next to the
//! APKs and which names the variant and the final application ID. Nothing here
//! looks at file timestamps, and no module is assumed to be called `app`.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct ApkInfo {
    pub module: String,
    pub variant: String,
    pub apk: PathBuf,
    pub application_id: String,
}

/// A Gradle task reduced to the module that owns it and the variant it builds.
#[derive(Debug)]
pub struct TaskRef {
    module: Option<String>,
    variant_key: String,
    variant_display: String,
}

/// Validate the task string on its own, before any Gradle process exists.
///
/// This runs first so an unsupported task (for example `clean`) is rejected
/// without the wrapper ever starting; a wrapper invocation can have side
/// effects such as deleting build outputs.
pub fn validate_task(task: &str) -> Result<TaskRef, String> {
    let trimmed = task.trim().trim_start_matches(':');
    let parts: Vec<&str> = trimmed.split(':').filter(|p| !p.is_empty()).collect();
    let (module, leaf) = match parts.len() {
        0 => return Err(format!("task `{task}` is empty")),
        1 => (None, parts[0]),
        _ => (
            Some(parts[..parts.len() - 1].join(":")),
            parts[parts.len() - 1],
        ),
    };

    let lower = leaf.to_lowercase();
    if !lower.starts_with("assemble") || lower.len() == "assemble".len() {
        return Err(format!(
            "task `{leaf}` is not an assemble<Variant> task; expected something like \
             `:app:assembleFreeDebug`"
        ));
    }
    let variant_display = leaf["assemble".len()..].to_string();
    Ok(TaskRef {
        module,
        variant_key: variant_display.to_lowercase(),
        variant_display,
    })
}

/// Modules are directories containing `build/outputs/apk`. With no module given
/// in the task, every module in the project is a candidate.
fn candidate_modules(project: &Path, module: Option<&str>) -> Vec<PathBuf> {
    if let Some(module) = module {
        let dir = project.join(module.replace(':', "/"));
        return if dir.is_dir() { vec![dir] } else { Vec::new() };
    }
    let mut found = Vec::new();
    collect_modules(project, project, 0, &mut found);
    found
}

fn collect_modules(root: &Path, dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > 3 {
        return;
    }
    if dir.join("build").join("outputs").join("apk").is_dir() {
        found.push(dir.to_path_buf());
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if matches!(
            name.as_str(),
            "build" | ".gradle" | ".git" | ".idea" | "src" | "node_modules" | "target"
        ) {
            continue;
        }
        if path.parent() == Some(root) || depth < 2 {
            collect_modules(root, &path, depth + 1, found);
        }
    }
}

fn find_metadata(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            find_metadata(&path, found);
        } else if path.file_name().and_then(|n| n.to_str()) == Some("output-metadata.json") {
            found.push(path);
        }
    }
}

fn read_metadata(path: &Path) -> Result<serde_json::Value, String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("invalid JSON in {}: {e}", path.display()))
}

/// Pick the APK for `task` from build metadata.
#[cfg(test)]
fn resolve(project: &Path, task: &str) -> Result<ApkInfo, String> {
    let task_ref = validate_task(task)?;
    resolve_validated(project, &task_ref)
}

/// Resolve using an already validated task and the task's module path.
pub fn resolve_validated(project: &Path, task_ref: &TaskRef) -> Result<ApkInfo, String> {
    resolve_with(project, task_ref, None)
}

/// Resolve using an already validated task and an explicit module directory.
/// The directory comes from the synced project model, so a module whose folder
/// does not match its Gradle path (`:mobile` in `products/android-client`) still
/// resolves its own build outputs.
pub fn resolve_with(
    project: &Path,
    task_ref: &TaskRef,
    module_dir: Option<&Path>,
) -> Result<ApkInfo, String> {
    let modules = match module_dir {
        Some(dir) => vec![dir.to_path_buf()],
        None => candidate_modules(project, task_ref.module.as_deref()),
    };
    if modules.is_empty() {
        return Err(match &task_ref.module {
            Some(m) => format!("module `{m}` not found under {}", project.display()),
            None => format!(
                "no built Android module found under {} (looked for build/outputs/apk)",
                project.display()
            ),
        });
    }

    let mut matches: Vec<(String, PathBuf, serde_json::Value)> = Vec::new();
    let mut available: Vec<String> = Vec::new();

    for module_dir in &modules {
        let apk_root = module_dir.join("build").join("outputs").join("apk");
        let mut metadata = Vec::new();
        find_metadata(&apk_root, &mut metadata);
        for path in metadata {
            let value = read_metadata(&path)?;
            let kind = value
                .get("artifactType")
                .and_then(|t| t.get("type"))
                .and_then(|t| t.as_str())
                .unwrap_or("");
            if !kind.eq_ignore_ascii_case("apk") {
                continue;
            }
            let variant = value
                .get("variantName")
                .and_then(|v| v.as_str())
                .unwrap_or("<unnamed>");
            available.push(variant.to_string());
            if variant.to_lowercase() == task_ref.variant_key {
                let module_name = module_dir
                    .strip_prefix(project)
                    .unwrap_or(module_dir)
                    .to_string_lossy()
                    .replace('\\', ":")
                    .trim_matches(':')
                    .to_string();
                matches.push((module_name, path.clone(), value));
            }
        }
    }

    if matches.is_empty() {
        available.sort();
        available.dedup();
        let hint = if available.is_empty() {
            "no APK build metadata was produced".to_string()
        } else {
            format!("variants present on disk: {}", available.join(", "))
        };
        return Err(format!(
            "no APK metadata for variant `{}` ({hint}). Run the matching assemble task first.",
            task_ref.variant_display
        ));
    }
    if matches.len() > 1 {
        let list = matches
            .iter()
            .map(|(m, p, _)| format!("  {m} -> {}", p.display()))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!(
            "ambiguous output: {} modules report variant `{}`:\n{list}\n\
             Use a module-qualified task such as `:{}:assemble{}`.",
            matches.len(),
            task_ref.variant_display,
            matches[0].0,
            task_ref.variant_display
        ));
    }

    let (module_name, metadata_path, value) = matches.remove(0);
    let application_id = value
        .get("applicationId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            format!(
                "build metadata {} has no applicationId",
                metadata_path.display()
            )
        })?
        .to_string();

    let elements = value
        .get("elements")
        .and_then(|e| e.as_array())
        .ok_or_else(|| {
            format!(
                "build metadata {} has no elements array",
                metadata_path.display()
            )
        })?;

    if elements.len() != 1 {
        let files = elements
            .iter()
            .filter_map(|e| e.get("outputFile").and_then(|f| f.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "unsupported output: variant `{}` produced {} APK files [{files}]. \
             Split or multi-APK variants are not supported yet.",
            task_ref.variant_display,
            elements.len()
        ));
    }

    let element = &elements[0];
    let element_type = element.get("type").and_then(|t| t.as_str()).unwrap_or("");
    if !element_type.eq_ignore_ascii_case("single") {
        return Err(format!(
            "unsupported output: variant `{}` element type is `{element_type}`, expected SINGLE. \
             Split APK variants are not supported yet.",
            task_ref.variant_display
        ));
    }
    let output_file = element
        .get("outputFile")
        .and_then(|f| f.as_str())
        .ok_or_else(|| {
            format!(
                "build metadata {} has no outputFile",
                metadata_path.display()
            )
        })?;

    let apk = metadata_path
        .parent()
        .unwrap_or(Path::new("."))
        .join(output_file);
    if !apk.is_file() {
        return Err(format!(
            "metadata points at {} but the APK is missing",
            apk.display()
        ));
    }

    Ok(ApkInfo {
        module: module_name,
        variant: task_ref.variant_display.clone(),
        apk,
        application_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rstudio-test-{}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_variant(
        project: &Path,
        module: &str,
        dir: &str,
        variant: &str,
        app_id: &str,
        elements: usize,
    ) {
        let out = project
            .join(module)
            .join("build")
            .join("outputs")
            .join("apk")
            .join(dir);
        fs::create_dir_all(&out).unwrap();
        let mut entries = Vec::new();
        for i in 0..elements {
            let file = format!("app-{variant}-{i}.apk");
            fs::write(out.join(&file), b"fake-apk").unwrap();
            entries.push(format!(
                "{{\"type\":\"SINGLE\",\"filters\":[],\"outputFile\":\"{file}\"}}"
            ));
        }
        let json = format!(
            "{{\"version\":3,\"artifactType\":{{\"type\":\"APK\",\"kind\":\"Directory\"}},\
              \"applicationId\":\"{app_id}\",\"variantName\":\"{variant}\",\n              \"elements\":[{}]}}",
            entries.join(",")
        );
        fs::write(out.join("output-metadata.json"), json).unwrap();
    }

    #[test]
    fn task_parsing_keeps_module_and_variant() {
        let t = validate_task(":app:assembleFreeDebug").unwrap();
        assert_eq!(t.module.as_deref(), Some("app"));
        assert_eq!(t.variant_key, "freedebug");

        let bare = validate_task("assembleDebug").unwrap();
        assert!(bare.module.is_none());
        assert_eq!(bare.variant_key, "debug");

        assert!(validate_task(":app:lint").is_err());
    }

    #[test]
    fn clean_and_other_non_assemble_tasks_are_rejected_up_front() {
        for task in ["clean", ":app:clean", "assemble", ":app:test"] {
            let err = validate_task(task).unwrap_err();
            assert!(
                err.contains("assemble<Variant>"),
                "{task} gave unexpected error: {err}"
            );
        }
    }

    #[test]
    fn picks_the_requested_variant_not_its_neighbour() {
        let project = scratch("pick");
        write_variant(&project, "app", "free/debug", "freeDebug", "pkg.free", 1);
        write_variant(&project, "app", "pro/debug", "proDebug", "pkg.pro", 1);

        let info = resolve(&project, ":app:assembleProDebug").unwrap();
        assert_eq!(info.application_id, "pkg.pro");
        assert!(
            info.apk.ends_with("app-proDebug-0.apk"),
            "{}",
            info.apk.display()
        );
        assert!(!info.apk.display().to_string().contains("free"));

        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn split_apks_are_rejected() {
        let project = scratch("split");
        write_variant(&project, "app", "free/debug", "freeDebug", "pkg.free", 2);

        let err = resolve(&project, ":app:assembleFreeDebug").unwrap_err();
        assert!(err.contains("not supported"), "unexpected error: {err}");

        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn two_modules_with_the_same_variant_are_ambiguous() {
        let project = scratch("ambiguous");
        write_variant(&project, "app", "pro/debug", "proDebug", "pkg.pro", 1);
        write_variant(&project, "wear", "pro/debug", "proDebug", "pkg.wear", 1);

        let err = resolve(&project, "assembleProDebug").unwrap_err();
        assert!(err.contains("ambiguous"), "unexpected error: {err}");

        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn missing_variant_is_reported_with_what_exists() {
        let project = scratch("missing");
        write_variant(&project, "app", "free/debug", "freeDebug", "pkg.free", 1);

        let err = resolve(&project, ":app:assembleProDebug").unwrap_err();
        assert!(err.contains("freeDebug"), "unexpected error: {err}");

        let _ = fs::remove_dir_all(&project);
    }
}
