//! Rust Studio Plugin Developer SDK helpers.
//!
//! Provides plugin scaffolding, manifest generation, static validation,
//! API compatibility reporting, and self-test checks without compiling or
//! running untrusted plugin code inside the IDE process.

use std::fs;
use std::path::{Path, PathBuf};

use crate::plugininstall;
use crate::pluginlifecycle::HOST_PLUGIN_API;
use crate::pluginmanifest::{self, Manifest};
use crate::pluginpackage;
use crate::pluginrun;

/// Available starter templates for `rstudio plugin new`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginTemplate {
    /// Tool window + command starter.
    BasicTool,
    /// Language server + filetype + formatter starter.
    LanguageServer,
    /// Theme + icon pack + settings starter.
    ThemePack,
    /// Rust CLI companion plugin with `Cargo.toml`, `src/main.rs`, and `plugin.toml`.
    RustCli,
}

impl PluginTemplate {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "tool" | "basic" | "basic-tool" | "command" => Some(Self::BasicTool),
            "lsp" | "language" | "language-server" => Some(Self::LanguageServer),
            "theme" | "theme-pack" | "icons" => Some(Self::ThemePack),
            "rust" | "rust-cli" | "cli" => Some(Self::RustCli),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::BasicTool => "basic-tool",
            Self::LanguageServer => "lsp",
            Self::ThemePack => "theme-pack",
            Self::RustCli => "rust-cli",
        }
    }
}

/// Validation result for a plugin directory or `.rstudio-plugin` package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationReport {
    pub valid: bool,
    pub id: String,
    pub version: String,
    pub api: u32,
    pub compatible: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub summary: String,
}

/// Generate a canonical `plugin.toml` starter manifest.
pub fn generate_manifest(id: &str, name: &str, version: &str, template: PluginTemplate) -> String {
    match template {
        PluginTemplate::BasicTool => format!(
            "id = \"{id}\"\n\
             name = \"{name}\"\n\
             version = \"{version}\"\n\
             api = {HOST_PLUGIN_API}\n\
             description = \"Custom tool window and command plugin for Rust Studio.\"\n\
             author = \"Plugin Author\"\n\
             license = \"MIT\"\n\
             category = \"Build & Productivity\"\n\
             platforms = [\"windows\", \"linux\", \"macos\"]\n\
             capabilities = [\"spawn\", \"project-read\"]\n\
             tags = [\"custom\", \"tool\"]\n\n\
             [contributes.toolwindows.{key}]\n\
             label = \"{name}\"\n\
             command = \"echo Running {name} on {{project}}\"\n\
             requires = [\"project\"]\n\n\
             [contributes.commands.{key}_run]\n\
             label = \"Run {name}\"\n\
             command = \"echo {name} ready\"\n",
            key = safe_key(id)
        ),
        PluginTemplate::LanguageServer => format!(
            "id = \"{id}\"\n\
             name = \"{name}\"\n\
             version = \"{version}\"\n\
             api = {HOST_PLUGIN_API}\n\
             description = \"Custom language server and formatter plugin.\"\n\
             author = \"Plugin Author\"\n\
             license = \"MIT\"\n\
             category = \"Backend & Languages\"\n\
             platforms = [\"windows\", \"linux\", \"macos\"]\n\
             capabilities = [\"spawn\", \"project-read\", \"project-write\"]\n\
             tags = [\"lsp\", \"formatter\"]\n\n\
             [contributes.lsp.{key}]\n\
             command = \"{id}-lsp\"\n\
             args = [\"--stdio\"]\n\n\
             [contributes.formatters.{key}]\n\
             label = \"{name} Formatter\"\n\
             command = \"{id}-fmt\"\n\
             args = [\"--stdin\"]\n\
             extensions = [\"{key}\"]\n\n\
             [contributes.filetypes]\n\
             {key} = \"{key}\"\n",
            key = safe_key(id)
        ),
        PluginTemplate::ThemePack => format!(
            "id = \"{id}\"\n\
             name = \"{name}\"\n\
             version = \"{version}\"\n\
             api = {HOST_PLUGIN_API}\n\
             description = \"Custom color theme and icon pack for Rust Studio.\"\n\
             author = \"Plugin Author\"\n\
             license = \"MIT\"\n\
             category = \"Themes & Customization\"\n\
             platforms = [\"windows\", \"linux\", \"macos\"]\n\
             capabilities = []\n\
             tags = [\"theme\", \"icons\"]\n\n\
             [contributes.themes.{key}]\n\
             label = \"{name}\"\n\
             mode = \"dark\"\n\
             file = \"theme.json\"\n\
             accent = \"#4C8DFF\"\n\
             background = \"#181A20\"\n\
             panel = \"#20232B\"\n\
             text = \"#D4D8E1\"\n\n\
             [contributes.icons.{key}_icons]\n\
             label = \"{name} Icons\"\n\
             style = \"outline\"\n\
             path = \"icons/\"\n\n\
             [contributes.settings.density]\n\
             label = \"Icon Density\"\n\
             type = \"choice\"\n\
             default = \"comfortable\"\n\
             options = [\"compact\", \"comfortable\"]\n",
            key = safe_key(id)
        ),
        PluginTemplate::RustCli => format!(
            "id = \"{id}\"\n\
             name = \"{name}\"\n\
             version = \"{version}\"\n\
             api = {HOST_PLUGIN_API}\n\
             description = \"Native Rust companion CLI plugin for Rust Studio.\"\n\
             author = \"Plugin Author\"\n\
             license = \"MIT OR Apache-2.0\"\n\
             category = \"Build & Productivity\"\n\
             platforms = [\"windows\", \"linux\", \"macos\"]\n\
             capabilities = [\"spawn\", \"project-read\"]\n\
             tags = [\"rust\", \"cli\"]\n\n\
             [contributes.run.{key}]\n\
             label = \"{name}\"\n\
             command = \"{id} --project {{project}}\"\n\n\
             [contributes.toolwindows.{key}]\n\
             label = \"{name} Report\"\n\
             command = \"{id} --project {{project}}\"\n\
             requires = [\"project\"]\n",
            key = safe_key(id)
        ),
    }
}

/// Scaffold a working plugin project directory with manifest, docs, and assets.
///
/// Refuses to overwrite existing destination files so a developer cannot lose
/// an existing `plugin.toml` or `README.md` by accident. Use
/// [`scaffold_plugin_with_overwrite`] with `overwrite = true` (CLI `--force`)
/// to replace existing files explicitly.
pub fn scaffold_plugin(
    target_dir: &Path,
    id: &str,
    name: &str,
    template: PluginTemplate,
) -> Result<Vec<PathBuf>, String> {
    scaffold_plugin_with_overwrite(target_dir, id, name, template, false)
}

/// Scaffold a plugin project directory, optionally overwriting existing files.
pub fn scaffold_plugin_with_overwrite(
    target_dir: &Path,
    id: &str,
    name: &str,
    template: PluginTemplate,
    overwrite: bool,
) -> Result<Vec<PathBuf>, String> {
    plugininstall::check_id(id)?;
    if name.trim().is_empty() {
        return Err("plugin name must not be empty".to_string());
    }
    if !overwrite {
        let mut candidates = vec![target_dir.join("plugin.toml"), target_dir.join("README.md")];
        match template {
            PluginTemplate::ThemePack => {
                candidates.push(target_dir.join("theme.json"));
                candidates.push(target_dir.join("icons").join("icons.json"));
            }
            PluginTemplate::RustCli => {
                candidates.push(target_dir.join("Cargo.toml"));
                candidates.push(target_dir.join("src").join("main.rs"));
            }
            PluginTemplate::BasicTool | PluginTemplate::LanguageServer => {}
        }
        let existing: Vec<String> = candidates
            .iter()
            .filter(|p| p.exists())
            .map(|p| p.display().to_string())
            .collect();
        if !existing.is_empty() {
            return Err(format!(
                "refusing to overwrite existing file(s): {} (pass --force to overwrite or choose a new folder)",
                existing.join(", ")
            ));
        }
    }
    fs::create_dir_all(target_dir)
        .map_err(|error| format!("cannot create {}: {error}", target_dir.display()))?;

    let mut written = Vec::new();
    let manifest_path = target_dir.join("plugin.toml");
    fs::write(&manifest_path, generate_manifest(id, name, "0.1.0", template))
        .map_err(|error| format!("cannot write {}: {error}", manifest_path.display()))?;
    written.push(manifest_path);

    let readme_path = target_dir.join("README.md");
    let readme = format!(
        "# {name}\n\n\
         Rust Studio plugin (`{id}`, template `{}`).\n\n\
         ## Validate\n\n\
         ```powershell\n\
         rstudio plugin validate \"{}\" \n\
         ```\n\n\
         ## Package\n\n\
         ```powershell\n\
         rstudio plugin pack \"{}\" \"{id}-0.1.0.rstudio-plugin\"\n\
         ```\n",
        template.name(),
        target_dir.display(),
        target_dir.display()
    );
    fs::write(&readme_path, readme)
        .map_err(|error| format!("cannot write {}: {error}", readme_path.display()))?;
    written.push(readme_path);

    match template {
        PluginTemplate::ThemePack => {
            let theme_path = target_dir.join("theme.json");
            let theme_json = format!(
                "{{\n  \"name\": \"{name}\",\n  \"mode\": \"dark\",\n  \"accent\": \"#4C8DFF\",\n  \"background\": \"#181A20\",\n  \"panel\": \"#20232B\",\n  \"text\": \"#D4D8E1\"\n}}\n"
            );
            fs::write(&theme_path, theme_json)
                .map_err(|error| format!("cannot write {}: {error}", theme_path.display()))?;
            written.push(theme_path);
            let icons_dir = target_dir.join("icons");
            fs::create_dir_all(&icons_dir)
                .map_err(|error| format!("cannot create {}: {error}", icons_dir.display()))?;
            let icons_note = icons_dir.join("icons.json");
            fs::write(&icons_note, "{\n  \"style\": \"outline\",\n  \"icons\": {}\n}\n")
                .map_err(|error| format!("cannot write {}: {error}", icons_note.display()))?;
            written.push(icons_note);
        }
        PluginTemplate::RustCli => {
            let crate_name = id.replace('_', "-");
            let cargo_path = target_dir.join("Cargo.toml");
            let cargo_toml = format!(
                "[package]\nname = \"{crate_name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n"
            );
            fs::write(&cargo_path, cargo_toml)
                .map_err(|error| format!("cannot write {}: {error}", cargo_path.display()))?;
            written.push(cargo_path);
            let src_dir = target_dir.join("src");
            fs::create_dir_all(&src_dir)
                .map_err(|error| format!("cannot create {}: {error}", src_dir.display()))?;
            let main_rs = src_dir.join("main.rs");
            fs::write(
                &main_rs,
                format!(
                    "fn main() {{\n    let args: Vec<String> = std::env::args().skip(1).collect();\n    println!(\"{name} args: {{args:?}}\");\n}}\n"
                ),
            )
            .map_err(|error| format!("cannot write {}: {error}", main_rs.display()))?;
            written.push(main_rs);
        }
        PluginTemplate::BasicTool | PluginTemplate::LanguageServer => {}
    }

    Ok(written)
}

/// Validate a local plugin directory without installing it.
pub fn validate_dir(dir: &Path, host_api: u32) -> ValidationReport {
    let manifest_path = dir.join("plugin.toml");
    let Ok(text) = fs::read_to_string(&manifest_path) else {
        return ValidationReport {
            valid: false,
            id: String::new(),
            version: String::new(),
            api: 0,
            compatible: false,
            errors: vec![format!("missing or unreadable {}", manifest_path.display())],
            warnings: Vec::new(),
            summary: "invalid: missing plugin.toml".to_string(),
        };
    };
    validate_manifest_text(&text, Some(dir), host_api)
}

/// Validate a `.rstudio-plugin` package file without installing it.
pub fn validate_package(pkg: &Path, host_api: u32) -> ValidationReport {
    match pluginpackage::inspect(pkg) {
        Ok(inspected) => {
            let text = pluginmanifest::to_text(&inspected.manifest);
            validate_manifest_text(&text, None, host_api)
        }
        Err(error) => ValidationReport {
            valid: false,
            id: String::new(),
            version: String::new(),
            api: 0,
            compatible: false,
            errors: vec![error],
            warnings: Vec::new(),
            summary: "invalid package".to_string(),
        },
    }
}

/// Human-readable API compatibility explanation.
pub fn compatibility_report(manifest: &Manifest, host_api: u32) -> String {
    if pluginmanifest::compatible(manifest, host_api) {
        format!(
            "compatible: plugin '{}' targets API {}, host supports API {}",
            manifest.id, manifest.api, host_api
        )
    } else {
        format!(
            "incompatible: plugin '{}' targets API {}, host supports API {} (same major line required and plugin API <= host API)",
            manifest.id, manifest.api, host_api
        )
    }
}

/// Run static self-tests on a plugin directory: manifest parse, round-trip,
/// compatibility, asset checks, and command placeholder validation.
pub fn test_plugin_dir(dir: &Path, host_api: u32) -> Result<String, String> {
    let report = validate_dir(dir, host_api);
    if !report.valid {
        return Err(report.errors.join("; "));
    }
    let manifest_text = fs::read_to_string(dir.join("plugin.toml"))
        .map_err(|error| format!("cannot read plugin.toml: {error}"))?;
    let manifest = pluginmanifest::parse(&manifest_text)?;
    let roundtrip = pluginmanifest::parse(&pluginmanifest::to_text(&manifest))
        .map_err(|error| format!("manifest round-trip failed: {error}"))?;
    if roundtrip.id != manifest.id || roundtrip.version != manifest.version {
        return Err("manifest round-trip altered id or version".to_string());
    }
    Ok(format!(
        "PASS {} v{} (api {}): {}{}",
        report.id,
        report.version,
        report.api,
        report.summary,
        if report.warnings.is_empty() {
            String::new()
        } else {
            format!(" [{} warning(s)]", report.warnings.len())
        }
    ))
}

fn validate_manifest_text(text: &str, dir: Option<&Path>, host_api: u32) -> ValidationReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let manifest = match pluginmanifest::parse(text) {
        Ok(m) => m,
        Err(error) => {
            return ValidationReport {
                valid: false,
                id: String::new(),
                version: String::new(),
                api: 0,
                compatible: false,
                errors: vec![error],
                warnings,
                summary: "invalid manifest".to_string(),
            };
        }
    };
    if let Err(error) = plugininstall::check_id(&manifest.id) {
        errors.push(error);
    }
    if manifest.version.trim().is_empty() {
        errors.push("version is required for installation".to_string());
    }
    let compatible = pluginmanifest::compatible(&manifest, host_api);
    if !compatible {
        errors.push(compatibility_report(&manifest, host_api));
    }
    let (runs, templates) = pluginrun::from_manifest(&manifest);
    for run in &runs {
        if let Err(err) = pluginrun::expand(&run.command, &[("device", "demo"), ("project", "project")]) {
            if err.contains("unknown placeholder") {
                errors.push(format!("run '{}': {err}", run.key));
            }
        }
    }
    for template in &templates {
        if let Err(err) = pluginrun::expand(
            &template.command,
            &[
                ("org", "com.example"),
                ("name", "app"),
                ("project", "project"),
                ("device", ""),
            ],
        ) {
            if err.contains("unknown placeholder") {
                errors.push(format!("template '{}': {err}", template.key));
            }
        }
    }
    if let Some(root) = dir {
        for theme in &manifest.themes {
            if !theme.file.is_empty() && !root.join(&theme.file).is_file() {
                errors.push(format!(
                    "theme '{}' references missing file '{}'",
                    theme.key, theme.file
                ));
            }
        }
        for icons in &manifest.icons {
            if !icons.path.is_empty() && !root.join(&icons.path).exists() {
                warnings.push(format!(
                    "icon pack '{}' path '{}' does not exist",
                    icons.key, icons.path
                ));
            }
        }
    }
    if manifest.description.trim().is_empty() {
        warnings.push("manifest omits `description`".to_string());
    }
    let valid = errors.is_empty();
    let summary = pluginmanifest::summary(&manifest);
    ValidationReport {
        valid,
        id: manifest.id,
        version: manifest.version,
        api: manifest.api,
        compatible,
        errors,
        warnings,
        summary,
    }
}

fn safe_key(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect();
    cleaned.trim_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "rstudio-pluginsdk-{}-{}-{name}",
                std::process::id(),
                N.fetch_add(1, AtomicOrdering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn all_templates_scaffold_validate_and_pass_self_test() {
        let scratch = Scratch::new("templates");
        for (tpl, id) in [
            (PluginTemplate::BasicTool, "my-tool"),
            (PluginTemplate::LanguageServer, "my-lsp"),
            (PluginTemplate::ThemePack, "my-theme"),
            (PluginTemplate::RustCli, "my-rust-cli"),
        ] {
            let dir = scratch.0.join(id);
            let files = scaffold_plugin(&dir, id, "My Plugin", tpl).unwrap();
            assert!(files.len() >= 2, "{id}: {files:?}");
            let report = validate_dir(&dir, HOST_PLUGIN_API);
            assert!(report.valid, "{id}: {:?}", report.errors);
            let passed = test_plugin_dir(&dir, HOST_PLUGIN_API).unwrap();
            assert!(passed.starts_with("PASS"), "{passed}");
            let pkg = scratch.0.join(format!("{id}.rstudio-plugin"));
            pluginpackage::pack(&dir, &pkg).unwrap();
            let pkg_report = validate_package(&pkg, HOST_PLUGIN_API);
            assert!(pkg_report.valid, "{id}: {:?}", pkg_report.errors);
        }
    }

    #[test]
    fn scaffold_refuses_overwrite_unless_forced() {
        let scratch = Scratch::new("overwrite");
        let dir = scratch.0.join("existing");
        fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("plugin.toml");
        fs::write(&manifest, "OLD CONTENT").unwrap();
        let notes = dir.join("notes.txt");
        fs::write(&notes, "keep me").unwrap();

        let err = scaffold_plugin(&dir, "my-tool", "My Tool", PluginTemplate::BasicTool)
            .unwrap_err();
        assert!(err.contains("refusing to overwrite"), "{err}");
        assert_eq!(fs::read_to_string(&manifest).unwrap(), "OLD CONTENT");
        assert_eq!(fs::read_to_string(&notes).unwrap(), "keep me");

        scaffold_plugin_with_overwrite(&dir, "my-tool", "My Tool", PluginTemplate::BasicTool, true)
            .unwrap();
        assert!(fs::read_to_string(&manifest).unwrap().contains("id = \"my-tool\""));
        assert_eq!(fs::read_to_string(&notes).unwrap(), "keep me");
    }
}
