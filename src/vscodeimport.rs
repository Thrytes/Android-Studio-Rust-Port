//! Import VS Code user settings into Rust Studio portable settings.
//!
//! VS Code's `settings.json` is JSONC: comments and trailing commas are
//! accepted. This module preprocesses those away (string-aware, so `//` inside
//! a value survives), parses the object and maps only the keys whose meaning
//! is identical in Rust Studio. Rust Studio's portable key set is the one
//! `Studio::apply_portable_setting` accepts (see `studio.rs`); the portable
//! `key=value` file format itself lives in `settingsexport.rs`.
//!
//! Exact mappings (VS Code -> Rust Studio):
//!
//! | VS Code               | Rust Studio key        |
//! |-----------------------|------------------------|
//! | `editor.fontSize`     | `editor.fontSize`      |
//! | `editor.tabSize`      | `editor.tabSize`       |
//! | `editor.formatOnSave` | `editor.formatOnSave`  |
//!
//! Near misses are skipped rather than guessed:
//!
//! - `editor.wordWrap` is an enum (`off`/`on`/`wordWrapColumn`/`bounded`)
//!   while `editor.softWrap` is a boolean.
//! - `editor.lineNumbers` is an enum (`off`/`on`/`relative`/`interval`)
//!   while `editor.showLineNumbers` is a boolean.
//! - `workbench.colorTheme` names a theme while `theme.light` is a boolean.
//! - `search.exclude` is an object of globs while `search.excludes` is a
//!   semicolon-separated list of folder names.
//!
//! Values that are not strings, numbers or booleans (objects, arrays, null)
//! are not convertible and land in [`Mapped::skipped`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::plugincatalog;

/// VS Code key -> Rust Studio portable key, for keys with identical meaning.
const KEY_MAP: &[(&str, &str)] = &[
    ("editor.fontSize", "editor.fontSize"),
    ("editor.tabSize", "editor.tabSize"),
    ("editor.formatOnSave", "editor.formatOnSave"),
];

/// Outcome of mapping one VS Code settings file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mapped {
    /// Rust Studio portable key -> stringified value, sorted by key.
    pub applied: BTreeMap<String, String>,
    /// Keys present in the VS Code file that were not applied: unknown keys
    /// and keys whose value was an object, array or null. Sorted by key.
    pub skipped: Vec<String>,
}

/// Map a VS Code `settings.json` document to Rust Studio portable settings.
///
/// The document must be a JSON object; JSONC comments, trailing commas and a
/// leading byte-order mark are tolerated. Invalid JSON, or a top-level value
/// that is not an object, is an error.
pub fn map_settings(json: &str) -> Result<Mapped, String> {
    let text = json.strip_prefix('\u{feff}').unwrap_or(json);
    let cleaned = strip_trailing_commas(&strip_comments(text));
    let value: serde_json::Value = serde_json::from_str(&cleaned)
        .map_err(|error| format!("invalid VS Code settings JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "VS Code settings must be a JSON object.".to_string())?;

    let mut mapped = Mapped::default();
    for (key, value) in object {
        let target = KEY_MAP
            .iter()
            .find(|(vscode, _)| vscode == key)
            .map(|(_, rust_studio)| *rust_studio);
        match (target, scalar(value)) {
            (Some(rust_studio), Some(text)) => {
                mapped.applied.insert(rust_studio.to_string(), text);
            }
            _ => mapped.skipped.push(key.clone()),
        }
    }
    mapped.skipped.sort();
    Ok(mapped)
}

/// Stringify a scalar JSON value; `None` for null and containers.
fn scalar(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        serde_json::Value::Bool(flag) => Some(flag.to_string()),
        serde_json::Value::Null | serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            None
        }
    }
}

/// Remove `//` line comments and `/* ... */` block comments.
///
/// Comment markers inside JSON strings are left alone. Newlines inside a
/// removed comment are kept so parse errors still point at the right line.
fn strip_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < chars.len() {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
                i += 1;
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                i += 2;
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i < chars.len() {
                    if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                        i += 2;
                        break;
                    }
                    if chars[i] == '\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
            _ => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

/// Drop a comma that is followed only by whitespace and a closing bracket.
///
/// Runs after [`strip_comments`], so `{ "a": 1, // note\n }` loses the comma.
/// Commas inside strings are never touched.
fn strip_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < chars.len() {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
            }
            ',' => {
                let mut next = i + 1;
                while next < chars.len() && chars[next].is_whitespace() {
                    next += 1;
                }
                if !matches!(chars.get(next).copied(), Some('}') | Some(']')) {
                    out.push(ch);
                }
            }
            _ => out.push(ch),
        }
        i += 1;
    }
    out
}

/// Strip a BOM, comments and trailing commas from a JSONC document.
pub fn clean_jsonc(json: &str) -> String {
    let text = json.strip_prefix('\u{feff}').unwrap_or(json);
    strip_trailing_commas(&strip_comments(text))
}

fn parse_jsonc(json: &str, what: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(&clean_jsonc(json))
        .map_err(|error| format!("invalid VS Code {what} JSON: {error}"))
}

/// VS Code command -> Rust Studio keymap action (actions in `src/keymap.rs`).
const COMMAND_MAP: &[(&str, &str)] = &[
    ("workbench.action.files.save", "save"),
    ("actions.find", "find"),
    ("editor.action.startFindReplaceAction", "replace"),
    ("workbench.action.findInFiles", "find-in-files"),
    ("workbench.action.quickOpen", "go-to-file"),
    ("workbench.action.gotoSymbol", "go-to-symbol"),
    ("workbench.action.gotoLine", "go-to-line"),
    ("editor.action.formatDocument", "format"),
    ("editor.action.organizeImports", "optimize-imports"),
    ("source.organizeImports", "optimize-imports"),
    ("workbench.action.openSettings", "settings"),
    ("workbench.action.terminal.toggleTerminal", "terminal"),
    ("workbench.action.reopenClosedEditor", "reopen-tab"),
    ("workbench.action.debug.start", "debug"),
    ("workbench.action.debug.run", "run"),
];

/// One VS Code keybinding mapped to a Rust Studio action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedKeybinding {
    pub key: String,
    pub command: String,
    pub action: String,
    /// Canonical chord, e.g. `Ctrl+Alt+L`.
    pub chord: String,
}

/// One VS Code keybinding that was not imported, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedKeybinding {
    pub key: String,
    pub command: String,
    pub reason: String,
}

/// Result of mapping `keybindings.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MappedKeybindings {
    pub mapped: Vec<MappedKeybinding>,
    pub skipped: Vec<SkippedKeybinding>,
}

/// Map a VS Code `keybindings.json` array to Rust Studio actions.
///
/// JSONC comments and trailing commas are accepted. Multi-chord sequences
/// (`ctrl+k ctrl+s`), removal entries (`-command`) and commands without an
/// equivalent are skipped with a reason instead of being guessed.
pub fn map_keybindings(json: &str) -> Result<MappedKeybindings, String> {
    let value = parse_jsonc(json, "keybindings")?;
    let entries = value
        .as_array()
        .ok_or_else(|| "VS Code keybindings must be a JSON array.".to_string())?;
    let mut mapped = MappedKeybindings::default();
    for (index, item) in entries.iter().enumerate() {
        let Some(object) = item.as_object() else {
            mapped.skipped.push(SkippedKeybinding {
                key: format!("entry {}", index + 1),
                command: String::new(),
                reason: "not a JSON object".to_string(),
            });
            continue;
        };
        let key = object
            .get("key")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let command = object
            .get("command")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let mut skip = |reason: &str| {
            mapped.skipped.push(SkippedKeybinding {
                key: key.clone(),
                command: command.clone(),
                reason: reason.to_string(),
            });
        };
        if command.starts_with('-') {
            skip("removal entries are not imported");
            continue;
        }
        if key.is_empty() || command.is_empty() {
            skip("missing key or command");
            continue;
        }
        if key.split_whitespace().count() > 1 {
            skip("multi-chord keybindings are not supported");
            continue;
        }
        let Some(action) = COMMAND_MAP
            .iter()
            .find(|(vscode, _)| *vscode == command)
            .map(|(_, action)| *action)
        else {
            skip("no Rust Studio action for this VS Code command");
            continue;
        };
        let Some(chord) = crate::keymap::parse_chord(&key) else {
            skip("unsupported key chord");
            continue;
        };
        mapped.mapped.push(MappedKeybinding {
            key,
            command,
            action: action.to_string(),
            chord: crate::keymap::format_chord(&chord),
        });
    }
    Ok(mapped)
}

/// One imported user snippet, stored in Rust Studio settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub name: String,
    pub prefix: String,
    pub description: String,
    /// Template body with `$SLOTn$` markers and `$END$`.
    pub body: String,
    /// Source file name in the VS Code user folder, e.g. `snippets/kotlin.json`.
    pub source: String,
}

/// Result of parsing one VS Code snippet file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedSnippets {
    pub snippets: Vec<Snippet>,
    pub skipped: Vec<String>,
}

/// Parse one VS Code snippet JSON file (JSONC accepted).
///
/// Each entry needs a non-empty `prefix` (string or first array item) and a
/// `body` (string or array of lines). VS Code tabstops become live-template
/// markers: `$0`/`${0}` becomes `$END$`, `$1`/`${1}` becomes `$SLOT1$`, and
/// `${1:default}` inserts `default`. Variables such as `$TM_FILENAME$` are kept
/// as literal text because Rust Studio does not expand them.
pub fn parse_snippets(json: &str, source: &str) -> Result<ParsedSnippets, String> {
    let value = parse_jsonc(json, "snippets")?;
    let object = value
        .as_object()
        .ok_or_else(|| "VS Code snippets must be a JSON object.".to_string())?;
    let mut parsed = ParsedSnippets::default();
    for (name, item) in object {
        let Some(entry) = item.as_object() else {
            parsed
                .skipped
                .push(format!("{source}:{name}: not an object"));
            continue;
        };
        let prefix = match entry.get("prefix") {
            Some(serde_json::Value::String(text)) => text.trim().to_string(),
            Some(serde_json::Value::Array(items)) => items
                .iter()
                .find_map(|value| value.as_str().map(str::trim))
                .unwrap_or("")
                .to_string(),
            _ => String::new(),
        };
        let body_text = match entry.get("body") {
            Some(serde_json::Value::String(text)) => text.clone(),
            Some(serde_json::Value::Array(lines)) => lines
                .iter()
                .filter_map(|value| value.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        if prefix.is_empty() || body_text.trim().is_empty() {
            parsed
                .skipped
                .push(format!("{source}:{name}: missing prefix or body"));
            continue;
        }
        let description = entry
            .get("description")
            .and_then(|value| value.as_str())
            .unwrap_or(name)
            .to_string();
        parsed.snippets.push(Snippet {
            name: name.clone(),
            prefix,
            description,
            body: convert_snippet_body(&body_text),
            source: source.to_string(),
        });
    }
    Ok(parsed)
}

/// Convert VS Code snippet syntax to Rust Studio live-template markers.
pub fn convert_snippet_body(body: &str) -> String {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::with_capacity(body.len());
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\\' && index + 1 < chars.len() && matches!(chars[index + 1], '$' | '}' | '\\') {
            out.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if ch != '$' {
            out.push(ch);
            index += 1;
            continue;
        }
        if chars.get(index + 1) == Some(&'{') {
            if let Some(close) = chars[index + 2..].iter().position(|c| *c == '}') {
                let inner: String = chars[index + 2..index + 2 + close].iter().collect();
                let number_part = inner.split([':', '|']).next().unwrap_or("");
                if let Ok(number) = number_part.trim().parse::<usize>() {
                    if number == 0 {
                        out.push_str("$END$");
                    } else if let Some((_, default)) = inner.split_once(':') {
                        out.push_str(&convert_snippet_body(default));
                    } else {
                        out.push_str(&format!("$SLOT{number}$"));
                    }
                    index = index + 2 + close + 1;
                    continue;
                }
            }
            out.push(ch);
            index += 1;
            continue;
        }
        if chars.get(index + 1).is_some_and(|c| c.is_ascii_digit()) {
            let mut end = index + 1;
            while end < chars.len() && chars[end].is_ascii_digit() {
                end += 1;
            }
            let digits: String = chars[index + 1..end].iter().collect();
            if digits == "0" {
                out.push_str("$END$");
            } else {
                out.push_str(&format!("$SLOT{digits}$"));
            }
            index = end;
            continue;
        }
        out.push(ch);
        index += 1;
    }
    out
}

/// One installed VS Code extension mapped to a catalog plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionMatch {
    pub vscode_id: String,
    pub version: String,
    pub plugin_id: String,
    pub plugin_name: String,
}

/// One VS Code extension with no catalog equivalent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedExtension {
    pub vscode_id: String,
    pub version: String,
    pub reason: String,
}

/// Result of mapping `extensions.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MappedExtensions {
    pub mapped: Vec<ExtensionMatch>,
    pub unsupported: Vec<UnsupportedExtension>,
}

const UNSUPPORTED_EXTENSION_REASON: &str = "No Rust Studio catalog plugin maps this VS Code extension. Rust Studio does not run VS Code extension packages (Node.js/DOM extension host APIs).";

/// Map installed VS Code extension ids to catalog plugins.
///
/// No extension package is read or executed: the ids from `extensions.json`
/// are only matched against catalog metadata.
pub fn map_extensions(json: &str) -> Result<MappedExtensions, String> {
    let value = parse_jsonc(json, "extensions")?;
    let entries = value
        .as_array()
        .ok_or_else(|| "VS Code extensions.json must be a JSON array.".to_string())?;
    let mut mapped = MappedExtensions::default();
    let mut seen = std::collections::BTreeSet::new();
    for item in entries {
        let object = item.as_object();
        let vscode_id = match object {
            Some(object) => object
                .get("identifier")
                .and_then(|identifier| identifier.get("id"))
                .or_else(|| object.get("id"))
                .and_then(|value| value.as_str())
                .map(str::trim)
                .unwrap_or("")
                .to_string(),
            None => item.as_str().map(str::trim).unwrap_or("").to_string(),
        };
        if vscode_id.is_empty() {
            mapped.unsupported.push(UnsupportedExtension {
                vscode_id: "(unknown)".to_string(),
                version: String::new(),
                reason: "extension entry has no identifier.id".to_string(),
            });
            continue;
        }
        if !seen.insert(vscode_id.to_ascii_lowercase()) {
            continue;
        }
        let version = object
            .and_then(|object| object.get("version"))
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        match plugincatalog::plugin_for_vscode_extension(&vscode_id) {
            Some(entry) => mapped.mapped.push(ExtensionMatch {
                vscode_id,
                version,
                plugin_id: entry.id.to_string(),
                plugin_name: entry.name.to_string(),
            }),
            None => mapped.unsupported.push(UnsupportedExtension {
                vscode_id,
                version,
                reason: UNSUPPORTED_EXTENSION_REASON.to_string(),
            }),
        }
    }
    Ok(mapped)
}

/// VS Code user folders under `%APPDATA%`, in preference order.
pub fn user_dir_candidates() -> Vec<PathBuf> {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let base = PathBuf::from(appdata);
    ["Code", "Code - Insiders", "VSCodium"]
        .iter()
        .map(|product| base.join(product).join("User"))
        .collect()
}

/// First existing VS Code user folder under `%APPDATA%`.
pub fn default_user_dir() -> Option<PathBuf> {
    user_dir_candidates()
        .into_iter()
        .find(|candidate| candidate.is_dir())
}

/// Which parts of a preview the user wants to apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VscodeImportSelection {
    pub settings: bool,
    pub keybindings: bool,
    pub snippets: bool,
    pub extensions: bool,
}

impl Default for VscodeImportSelection {
    fn default() -> Self {
        Self {
            settings: true,
            keybindings: true,
            snippets: true,
            extensions: true,
        }
    }
}

/// Preview of everything found in a VS Code user folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VscodeImportPlan {
    pub user_dir: PathBuf,
    pub settings: Mapped,
    pub keybindings: MappedKeybindings,
    pub snippets: Vec<Snippet>,
    pub skipped_snippets: Vec<String>,
    pub extensions: MappedExtensions,
    pub warnings: Vec<String>,
    /// Files found and read, relative to the user folder.
    pub found_files: Vec<String>,
}

/// Build a preview from the files in `user_dir`.
///
/// A missing optional file is not an error; a file that exists but fails to
/// parse adds a warning and leaves that category empty so the rest can still
/// be previewed and applied.
pub fn build_plan(user_dir: &Path) -> Result<VscodeImportPlan, String> {
    if !user_dir.is_dir() {
        return Err(format!(
            "VS Code user folder not found: {}",
            user_dir.display()
        ));
    }
    let mut plan = VscodeImportPlan {
        user_dir: user_dir.to_path_buf(),
        ..VscodeImportPlan::default()
    };
    let settings_path = user_dir.join("settings.json");
    if settings_path.is_file() {
        plan.found_files.push("settings.json".to_string());
        match std::fs::read_to_string(&settings_path) {
            Ok(text) => match map_settings(&text) {
                Ok(mapped) => plan.settings = mapped,
                Err(error) => plan.warnings.push(format!("settings.json: {error}")),
            },
            Err(error) => plan
                .warnings
                .push(format!("settings.json: cannot read: {error}")),
        }
    } else {
        plan.warnings
            .push("settings.json not found in the VS Code user folder".to_string());
    }
    let keybindings_path = user_dir.join("keybindings.json");
    if keybindings_path.is_file() {
        plan.found_files.push("keybindings.json".to_string());
        match std::fs::read_to_string(&keybindings_path) {
            Ok(text) => match map_keybindings(&text) {
                Ok(mapped) => plan.keybindings = mapped,
                Err(error) => plan.warnings.push(format!("keybindings.json: {error}")),
            },
            Err(error) => plan
                .warnings
                .push(format!("keybindings.json: cannot read: {error}")),
        }
    }
    let snippets_dir = user_dir.join("snippets");
    if snippets_dir.is_dir() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&snippets_dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.is_file())
                    .filter(|path| {
                        path.extension()
                            .and_then(|extension| extension.to_str())
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        for path in files {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("snippets.json");
            let source = format!("snippets/{name}");
            plan.found_files.push(source.clone());
            match std::fs::read_to_string(&path) {
                Ok(text) => match parse_snippets(&text, &source) {
                    Ok(parsed) => {
                        plan.snippets.extend(parsed.snippets);
                        plan.skipped_snippets.extend(parsed.skipped);
                    }
                    Err(error) => plan.warnings.push(format!("{source}: {error}")),
                },
                Err(error) => plan
                    .warnings
                    .push(format!("{source}: cannot read: {error}")),
            }
        }
    }
    let extensions_path = user_dir.join("extensions.json");
    if extensions_path.is_file() {
        plan.found_files.push("extensions.json".to_string());
        match std::fs::read_to_string(&extensions_path) {
            Ok(text) => match map_extensions(&text) {
                Ok(mapped) => plan.extensions = mapped,
                Err(error) => plan.warnings.push(format!("extensions.json: {error}")),
            },
            Err(error) => plan
                .warnings
                .push(format!("extensions.json: cannot read: {error}")),
        }
    }
    Ok(plan)
}

/// What applying one selection actually changed and skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VscodeImportReport {
    pub settings_applied: Vec<String>,
    pub keybindings_applied: Vec<String>,
    pub snippets_imported: Vec<String>,
    pub plugins_installed: Vec<String>,
    pub plugins_already_installed: Vec<String>,
    pub skipped_settings: usize,
    pub skipped_keybindings: usize,
    pub skipped_snippets: usize,
    pub unsupported_extensions: usize,
    pub errors: Vec<String>,
}

impl VscodeImportReport {
    /// One-line summary with accurate imported and skipped counts.
    pub fn summary(&self) -> String {
        let mut text = format!(
            "Imported {} setting(s), {} keybinding(s), {} snippet(s), {} new plugin manifest(s) ({} already installed). ",
            self.settings_applied.len(),
            self.keybindings_applied.len(),
            self.snippets_imported.len(),
            self.plugins_installed.len(),
            self.plugins_already_installed.len(),
        );
        text.push_str(&format!(
            "Skipped {} setting(s), {} keybinding(s), {} snippet item(s), {} unsupported extension(s).",
            self.skipped_settings,
            self.skipped_keybindings,
            self.skipped_snippets,
            self.unsupported_extensions,
        ));
        if !self.errors.is_empty() {
            text.push_str(&format!(
                " {} error(s): {}",
                self.errors.len(),
                self.errors.join("; ")
            ));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Collect the applied entries as `(key, value)` pairs in sorted order.
    fn applied(mapped: &Mapped) -> Vec<(&str, &str)> {
        mapped
            .applied
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect()
    }

    #[test]
    fn maps_a_real_vscode_settings_file() {
        let json = r##"{
    // Editor
    "editor.fontSize": 15,
    "editor.tabSize": 2,
    "editor.formatOnSave": true,
    "editor.wordWrap": "on",
    "editor.lineNumbers": "relative",
    "editor.rulers": [80, 120],
    "editor.tokenColorCustomizations": {
        "comments": "#ff0000"
    },
    "files.autoSave": "afterDelay",
    "workbench.colorTheme": "Default Dark+",
    "search.exclude": {
        "**/node_modules": true
    },
}"##;
        let mapped = map_settings(json).unwrap();
        assert_eq!(
            applied(&mapped),
            vec![
                ("editor.fontSize", "15"),
                ("editor.formatOnSave", "true"),
                ("editor.tabSize", "2"),
            ]
        );
        assert_eq!(
            mapped.skipped,
            vec![
                "editor.lineNumbers",
                "editor.rulers",
                "editor.tokenColorCustomizations",
                "editor.wordWrap",
                "files.autoSave",
                "search.exclude",
                "workbench.colorTheme",
            ]
        );
    }

    #[test]
    fn stringifies_scalars_and_skips_containers_and_null() {
        let json = r#"{
            "editor.fontSize": 13.5,
            "editor.tabSize": "4",
            "editor.formatOnSave": false,
            "editor.fontFamily": "JetBrains Mono",
            "editor.codeActionsOnSave": {"source.fixAll": true},
            "editor.rulers": [],
            "editor.lineHeight": null
        }"#;
        let mapped = map_settings(json).unwrap();
        assert_eq!(
            applied(&mapped),
            vec![
                ("editor.fontSize", "13.5"),
                ("editor.formatOnSave", "false"),
                ("editor.tabSize", "4"),
            ]
        );
        assert_eq!(
            mapped.skipped,
            vec![
                "editor.codeActionsOnSave",
                "editor.fontFamily",
                "editor.lineHeight",
                "editor.rulers",
            ]
        );
    }

    #[test]
    fn mapped_key_with_a_container_value_is_skipped() {
        let mapped = map_settings(r#"{"editor.fontSize": {"value": 14}}"#).unwrap();
        assert!(mapped.applied.is_empty());
        assert_eq!(mapped.skipped, vec!["editor.fontSize"]);
    }

    #[test]
    fn tolerates_jsonc_comments_and_trailing_commas() {
        let json = r#"{
            // line comment
            "editor.fontSize": 14, /* block
            comment */
            "editor.tabSize": 4,
        }"#;
        let mapped = map_settings(json).unwrap();
        assert_eq!(
            applied(&mapped),
            vec![("editor.fontSize", "14"), ("editor.tabSize", "4")]
        );
        assert!(mapped.skipped.is_empty());
    }

    #[test]
    fn trailing_comma_after_a_comment_is_tolerated() {
        let json = "{\n  \"editor.fontSize\": 12, // note\n}";
        let mapped = map_settings(json).unwrap();
        assert_eq!(applied(&mapped), vec![("editor.fontSize", "12")]);
    }

    #[test]
    fn comment_markers_inside_strings_survive() {
        let text = "{\"a\": \"http://x /* y */ // z\", // gone\n \"b\": 1}";
        assert_eq!(
            strip_comments(text),
            "{\"a\": \"http://x /* y */ // z\", \n \"b\": 1}"
        );
    }

    #[test]
    fn leading_bom_is_tolerated() {
        let mapped = map_settings("\u{feff}{\"editor.fontSize\": 13}").unwrap();
        assert_eq!(applied(&mapped), vec![("editor.fontSize", "13")]);
    }

    #[test]
    fn near_miss_keys_are_skipped_not_guessed() {
        let json = r#"{
            "editor.wordWrap": "on",
            "editor.lineNumbers": "on",
            "workbench.colorTheme": "Default Light+",
            "search.exclude": {"**/build": true}
        }"#;
        let mapped = map_settings(json).unwrap();
        assert!(mapped.applied.is_empty());
        assert_eq!(
            mapped.skipped,
            vec![
                "editor.lineNumbers",
                "editor.wordWrap",
                "search.exclude",
                "workbench.colorTheme",
            ]
        );
    }

    #[test]
    fn empty_object_maps_to_nothing() {
        let mapped = map_settings("{}").unwrap();
        assert!(mapped.applied.is_empty());
        assert!(mapped.skipped.is_empty());
    }

    #[test]
    fn invalid_json_is_an_error() {
        for text in [
            "",
            "{",
            r#"{"editor.fontSize": }"#,
            r#"{"a": 1} extra"#,
            "{'a': 1}",
            "[]",
            "null",
        ] {
            assert!(map_settings(text).is_err(), "expected error for {text:?}");
        }
    }
}
