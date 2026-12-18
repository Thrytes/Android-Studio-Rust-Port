//! Launcher for the IntelliJ-based Kotlin language server (`Kotlin/kotlin-lsp`).
//!
//! The server is the IntelliJ Kotlin engine packaged as a headless LSP process:
//! real language intelligence without the Android Studio IDE shell. It is
//! opt-in through `RUSTUDIO_KOTLIN_LSP` so tests and CLI runs never spawn a JVM.
//!
//! Analysis follows the active Android variant: the source roots and the
//! variant's compiled classpath are handed to the server, and a variant switch
//! re-sends them (`workspace/didChangeConfiguration`) instead of leaving the
//! first flavor's index in place.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ENV_VAR: &str = "RUSTUDIO_KOTLIN_LSP";

/// Cap for the variant-output scan so a huge build directory stays cheap.
const MAX_OUTPUT_ENTRIES: usize = 512;
const MAX_OUTPUT_DEPTH: usize = 8;
/// `build/intermediates/<kind>/<variant>` is two levels below the root.
const MAX_VARIANT_DEPTH: usize = 3;

/// Whether the integration was requested. Without the environment variable the
/// editor behaves exactly as before: local highlighting and local navigation.
pub fn enabled() -> bool {
    std::env::var_os(ENV_VAR).is_some()
}

/// Find the server: an explicit path, the environment variable (binary or
/// install directory), then `kotlin-lsp` on `PATH`.
pub fn locate(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Some(path.to_path_buf());
        }
    }
    if let Some(value) = std::env::var_os(ENV_VAR) {
        let configured = PathBuf::from(value);
        if configured.is_file() {
            return Some(configured);
        }
        let binary = if cfg!(windows) {
            "intellij-server.exe"
        } else {
            "intellij-server"
        };
        let candidate = configured.join("bin").join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    which("kotlin-lsp")
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let extensions: &[&str] = if cfg!(windows) {
        &["exe", "cmd", "bat", ""]
    } else {
        &[""]
    };
    for directory in std::env::split_paths(&path) {
        for extension in extensions {
            let candidate = if extension.is_empty() {
                directory.join(name)
            } else {
                directory.join(format!("{name}.{extension}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Everything the Kotlin server needs to analyse one Android variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnalysisConfig {
    /// Variant name, e.g. `freeDebug`.
    pub variant: String,
    /// Gradle module path, e.g. `:mobile`.
    pub module: String,
    /// The variant's Java/Kotlin source roots, highest priority first.
    pub source_roots: Vec<PathBuf>,
    /// Source roots plus the variant's compiled outputs, for resolution.
    pub classpath: Vec<PathBuf>,
}

impl AnalysisConfig {
    /// Analysis inputs for `variant`. Source roots come from the synced source
    /// set; the classpath adds the variant-specific compiled classes and R
    /// jars that the build already wrote, so switching flavors cannot leave
    /// the other variant on the path.
    pub fn from_variant(variant: &crate::sync::Variant) -> Self {
        let mut source_roots = variant.java_dirs.clone();
        source_roots.sort();
        source_roots.dedup();
        let mut classpath = source_roots.clone();
        classpath.extend(variant_classpath(&variant.module_dir, &variant.name));
        classpath.sort();
        classpath.dedup();
        Self {
            variant: variant.name.clone(),
            module: variant.module_path.clone(),
            source_roots,
            classpath,
        }
    }

    /// `workspace/didChangeConfiguration` settings for the Kotlin server.
    /// Paths are LSP file URIs, and the variant/module names let the server
    /// keep one index per variant instead of merging both flavors.
    pub fn settings(&self) -> serde_json::Value {
        let uris = |paths: &[PathBuf]| -> Vec<String> {
            paths
                .iter()
                .map(|path| crate::lsp::path_to_uri(path))
                .collect()
        };
        serde_json::json!({
            "kotlin": {
                "variant": self.variant,
                "module": self.module,
                "sourceRoots": uris(&self.source_roots),
                "classpath": uris(&self.classpath),
            }
        })
    }
}

/// Compiled outputs of one variant under the module's build directory.
///
/// AGP writes variant intermediates as `build/intermediates/<kind>/<variant>/`
/// (compiled classes, generated R jars). Matching the variant directory by
/// name keeps another flavor's classes off the path. Dex archives are skipped:
/// they are not JVM classpath entries.
fn variant_classpath(module_dir: &Path, variant: &str) -> Vec<PathBuf> {
    let root = module_dir.join("build").join("intermediates");
    let mut out = Vec::new();
    collect_variant_dirs(&root, variant, 0, &mut out);
    out.sort();
    out.dedup();
    out
}

fn collect_variant_dirs(dir: &Path, variant: &str, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_VARIANT_DEPTH || out.len() >= MAX_OUTPUT_ENTRIES {
        return;
    }
    let mut paths = sorted_entries(dir);
    for path in paths.drain(..) {
        if !path.is_dir() {
            continue;
        }
        let name = file_name(&path);
        if name.eq_ignore_ascii_case(variant) {
            collect_outputs(&path, 0, out);
        } else {
            collect_variant_dirs(&path, variant, depth + 1, out);
        }
    }
}

fn collect_outputs(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_OUTPUT_DEPTH || out.len() >= MAX_OUTPUT_ENTRIES {
        return;
    }
    let mut paths = sorted_entries(dir);
    for path in paths.drain(..) {
        let name = file_name(&path);
        let lower = name.to_ascii_lowercase();
        if path.is_dir() {
            if name == "classes" || name == "kotlin-classes" {
                out.push(path);
            } else if !lower.contains("dex") {
                collect_outputs(&path, depth + 1, out);
            }
        } else if lower.ends_with(".jar") && !lower.contains("dex") {
            out.push(path);
        }
    }
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Start the Kotlin server for `project`, or explain why it could not start.
/// `analysis` is sent as initialization options so the first index already
/// belongs to the active variant.
pub fn start(
    project: &Path,
    analysis: Option<&AnalysisConfig>,
) -> Result<crate::lsp::LspClient, String> {
    let binary = locate(None).ok_or_else(|| {
        format!("kotlin-lsp not found; set {ENV_VAR} to the server binary or install directory")
    })?;
    let command = Command::new(&binary);
    let options = analysis
        .map(AnalysisConfig::settings)
        .unwrap_or(serde_json::Value::Null);
    crate::lsp::LspClient::start_with_options(command, project, options)
        .map_err(|e| format!("kotlin-lsp ({}) failed: {e}", binary.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant(name: &str, module_dir: PathBuf, java_dirs: Vec<PathBuf>) -> crate::sync::Variant {
        crate::sync::Variant {
            module_path: ":app".to_string(),
            module_name: "app".to_string(),
            module_dir,
            name: name.to_string(),
            build_type: "debug".to_string(),
            flavors: Vec::new(),
            application_id: "com.example.app".to_string(),
            resource_dirs: Vec::new(),
            java_dirs,
            manifests: Vec::new(),
        }
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rstudio-kotlin-lsp-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_missing_build_directory_leaves_only_source_roots() {
        let root = scratch("missing");
        let source = root.join("src/main/java");
        let config = AnalysisConfig::from_variant(&variant(
            "debug",
            root.join("no-such-module"),
            vec![source.clone()],
        ));
        assert_eq!(config.source_roots, vec![source.clone()]);
        assert_eq!(config.classpath, vec![source]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_active_variants_outputs_are_on_the_classpath() {
        let root = scratch("variant");
        let debug_classes = root.join("build/intermediates/javac/freeDebug/classes");
        let release_classes = root.join("build/intermediates/javac/freeRelease/classes");
        let dex_dir = root.join("build/intermediates/dex/freeDebug");
        fs::create_dir_all(&debug_classes).unwrap();
        fs::create_dir_all(&release_classes).unwrap();
        fs::create_dir_all(&dex_dir).unwrap();
        fs::write(dex_dir.join("classes.dex"), b"dex").unwrap();
        assert_eq!(variant_classpath(&root, "freeDebug"), vec![debug_classes]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_carry_the_variant_and_file_uris() {
        let config = AnalysisConfig {
            variant: "freeDebug".to_string(),
            module: ":app".to_string(),
            source_roots: vec![PathBuf::from("C:/project/app/src/main/java")],
            classpath: vec![PathBuf::from("C:/project/app/build/classes")],
        };
        let settings = config.settings();
        assert_eq!(settings["kotlin"]["variant"], "freeDebug");
        assert_eq!(settings["kotlin"]["module"], ":app");
        let roots = settings["kotlin"]["sourceRoots"].as_array().unwrap();
        assert!(roots[0].as_str().unwrap().starts_with("file://"));
        assert!(roots[0].as_str().unwrap().ends_with("/src/main/java"));
        let classpath = settings["kotlin"]["classpath"].as_array().unwrap();
        assert!(classpath[0].as_str().unwrap().ends_with("/build/classes"));
    }
}
