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
