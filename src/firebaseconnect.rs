//! Firebase project integration (parity item RS-364).
//!
//! A project is connected by reading the identifiers out of the
//! `google-services.json` downloaded from the Firebase console, checking that
//! the file describes an Android app, and rendering the Gradle lines that add
//! the Google Services plugin and the Firebase BoM. The parser is a small key
//! scanner instead of a full JSON parser: only a few string fields matter and
//! the file is build configuration, so an editor-friendly, dependency-free
//! reader is enough.

use std::collections::HashSet;

/// Google Mobile Services version used when the project does not pin one.
const DEFAULT_GMS_VERSION: &str = "4.4.2";

/// Firebase BoM version applied by [`gradle_apply`] and named in [`summary`].
const FIREBASE_BOM_VERSION: &str = "32.7.0";

/// Coordinate of the Firebase BoM, kept in one place so the Gradle snippet and
/// the summary cannot drift apart.
const FIREBASE_BOM_COORDINATE: &str = "com.google.firebase:firebase-bom:32.7.0";

/// Gradle plugin id for the Google Services plugin.
const GOOGLE_SERVICES_PLUGIN: &str = "com.google.gms.google-services";

/// The subset of `google-services.json` the IDE needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirebaseConfig {
    pub project_id: String,
    pub app_id: String,
    pub api_key: String,
    pub gms_version: String,
}

/// Read a JSON string starting at `start`.
///
/// Returns the decoded value and the byte index just past the closing quote.
/// `None` means the text at `start` is not a complete JSON string; the caller
/// then advances one character, which keeps malformed files from stalling the
/// scanner.
fn json_string(text: &str, start: usize) -> Option<(String, usize)> {
    if text.as_bytes().get(start) != Some(&b'"') {
        return None;
    }

    let mut value = String::new();
    let mut index = start + 1;
    while index < text.len() {
        let ch = text[index..].chars().next()?;
        match ch {
            '"' => return Some((value, index + 1)),
            '\\' => {
                index += 1;
                let escaped = text[index..].chars().next()?;
                index += escaped.len_utf8();
                match escaped {
                    '"' => value.push('"'),
                    '\\' => value.push('\\'),
                    '/' => value.push('/'),
                    'b' => value.push('\u{8}'),
                    'f' => value.push('\u{c}'),
                    'n' => value.push('\n'),
                    'r' => value.push('\r'),
                    't' => value.push('\t'),
                    'u' => {
                        // Decode exactly four hex digits, walking characters so
                        // a malformed escape can never split UTF-8.
                        let mut code = 0u32;
                        for _ in 0..4 {
                            let digit = text[index..].chars().next()?.to_digit(16)?;
                            code = code * 16 + digit;
                            index += text[index..].chars().next()?.len_utf8();
                        }
                        if let Some(decoded) = char::from_u32(code) {
                            value.push(decoded);
                        }
                    }
                    other => value.push(other),
                }
            }
            _ => {
                value.push(ch);
                index += ch.len_utf8();
            }
        }
    }
    None
}

/// Parse the identifiers out of a `google-services.json` subset.
///
/// `project_info.project_id`, `client[].client_info.mobilesdk_app_id` and
/// `client[].api_key[].current_key` are the fields Gradle and Firebase use.
/// Missing or malformed fields stay empty so [`validate`] can report the
/// problem instead of the parser guessing.
pub fn parse_google_services_json(text: &str) -> FirebaseConfig {
    let mut config = FirebaseConfig {
        project_id: String::new(),
        app_id: String::new(),
        api_key: String::new(),
        gms_version: DEFAULT_GMS_VERSION.to_string(),
    };

    let mut index = 0;
    while index < text.len() {
        let Some((key, after_key)) = json_string(text, index) else {
            // Not a string (or not a complete one): move by a whole character
            // so a stray quote inside malformed text cannot trap the scanner.
            index += text[index..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        index = after_key;

        let rest = &text[index..];
        let colon = rest.len() - rest.trim_start().len();
        if !rest[colon..].starts_with(':') {
            continue;
        }

        let after_colon = index + colon + 1;
        let value_rest = &text[after_colon..];
        let whitespace = value_rest.len() - value_rest.trim_start().len();
        let Some((value, after_value)) = json_string(text, after_colon + whitespace) else {
            continue;
        };
        index = after_value;

        // First non-empty occurrence wins: a google-services.json can list
        // several clients, but the connected app is the one selected first.
        match key.as_str() {
            "project_id" if config.project_id.is_empty() => config.project_id = value,
            "mobilesdk_app_id" if config.app_id.is_empty() => config.app_id = value,
            "current_key" if config.api_key.is_empty() => config.api_key = value,
            _ => {}
        }
    }

    config
}

/// Check that a configuration can be applied to an Android app.
pub fn validate(config: &FirebaseConfig) -> Result<(), String> {
    if config.project_id.trim().is_empty() {
        return Err("project id is empty".to_string());
    }
    if config.api_key.trim().is_empty() {
        return Err("API key is empty".to_string());
    }
    if !config.app_id.starts_with("1:") {
        return Err("app id must start with \"1:\"".to_string());
    }
    if !config.app_id.contains("android:") {
        return Err("app id must contain \"android:\"".to_string());
    }
    Ok(())
}

/// Render the Gradle lines that connect Google Services and Firebase.
///
/// `plugins_block` selects the Kotlin DSL `plugins { }` form; without it the
/// Groovy `apply plugin:` form is used. Both forms get the same BoM platform
/// dependency so the Firebase libraries can be declared without versions.
pub fn gradle_apply(plugins_block: bool) -> String {
    let dependency =
        format!("implementation(platform(\"{FIREBASE_BOM_COORDINATE}\"))");
    if plugins_block {
        format!(
            "plugins {{\n    id(\"{GOOGLE_SERVICES_PLUGIN}\")\n}}\ndependencies {{\n    {dependency}\n}}\n"
        )
    } else {
        format!(
            "apply plugin: '{GOOGLE_SERVICES_PLUGIN}'\ndependencies {{\n    {dependency}\n}}\n"
        )
    }
}

/// Append the lines of `snippet` that are not already in `existing`.
///
/// Comparison ignores surrounding indentation because Gradle does not care
/// where a line starts, while the snippet's own text is kept when appended.
/// The trailing newline of `existing` is preserved: a file that ended with one
/// still ends with one, and a file that did not is not given a stray newline.
pub fn merge(existing: &str, snippet: &str) -> String {
    let had_trailing_newline = existing.ends_with('\n');
    let mut seen: HashSet<String> = existing
        .lines()
        .map(|line| line.trim().to_string())
        .collect();
    let mut additions = Vec::new();

    for line in snippet.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_string()) {
            additions.push(line);
        }
    }

    if additions.is_empty() {
        return existing.to_string();
    }

    let mut merged = existing.to_string();
    if !merged.is_empty() && !merged.ends_with('\n') {
        merged.push('\n');
    }
    merged.push_str(&additions.join("\n"));
    if had_trailing_newline {
        merged.push('\n');
    }
    merged
}

/// A visibly fake configuration used before a real `google-services.json` is
/// selected. It intentionally fails [`validate`].
pub fn placeholder_config() -> FirebaseConfig {
    FirebaseConfig {
        project_id: "your-project-id".to_string(),
        app_id: "0:000000000000:android:0000000000000000".to_string(),
        api_key: "your-api-key".to_string(),
        gms_version: DEFAULT_GMS_VERSION.to_string(),
    }
}

/// One-line description of the connected app and the Firebase BoM in use.
pub fn summary(config: &FirebaseConfig) -> String {
    format!(
        "{} (app {}), BOM {}",
        config.project_id, config.app_id, FIREBASE_BOM_VERSION
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_config() -> FirebaseConfig {
        FirebaseConfig {
            project_id: "demo-project".to_string(),
            app_id: "1:123456789:android:abcdef".to_string(),
            api_key: "AIzaDemoKey".to_string(),
            gms_version: DEFAULT_GMS_VERSION.to_string(),
        }
    }

    #[test]
    fn parses_google_services_fields() {
        let text = r#"{
  "project_info": {
    "project_id": "demo-project"
  },
  "client": [
    {
      "client_info": {
        "mobilesdk_app_id": "1:123456789:android:abcdef"
      },
      "api_key": [
        { "current_key": "AIzaDemoKey" }
      ]
    }
  ]
}"#;
        let config = parse_google_services_json(text);
        assert_eq!(config.project_id, "demo-project");
        assert_eq!(config.app_id, "1:123456789:android:abcdef");
        assert_eq!(config.api_key, "AIzaDemoKey");
    }

    #[test]
    fn gms_version_defaults() {
        let config = parse_google_services_json(r#"{"project_id":"demo-project"}"#);
        assert_eq!(config.gms_version, "4.4.2");
    }

    #[test]
    fn empty_json_keeps_empty_fields_and_default_gms() {
        let config = parse_google_services_json("{}");
        assert!(config.project_id.is_empty());
        assert!(config.app_id.is_empty());
        assert!(config.api_key.is_empty());
        assert_eq!(config.gms_version, "4.4.2");
    }

    #[test]
    fn validates_a_complete_config() {
        assert_eq!(validate(&sample_config()), Ok(()));
    }

    #[test]
    fn rejects_bad_app_id() {
        let mut config = sample_config();
        config.app_id = "2:123456789:android:abcdef".to_string();
        assert!(validate(&config).is_err());

        config.app_id = "1:123456789:ios:abcdef".to_string();
        assert!(validate(&config).is_err());
    }

    #[test]
    fn gradle_kts_uses_plugins_block() {
        let text = gradle_apply(true);
        assert!(text.contains("plugins {"));
        assert!(text.contains("id(\"com.google.gms.google-services\")"));
        assert!(text.contains(
            "implementation(platform(\"com.google.firebase:firebase-bom:32.7.0\"))"
        ));
        assert!(!text.contains("apply plugin:"));
    }

    #[test]
    fn gradle_groovy_uses_apply_plugin() {
        let text = gradle_apply(false);
        assert!(text.contains("apply plugin:"));
        assert!(text.contains("com.google.gms.google-services"));
        assert!(text.contains(
            "implementation(platform(\"com.google.firebase:firebase-bom:32.7.0\"))"
        ));
        assert!(!text.contains("plugins {"));
    }

    #[test]
    fn merge_dedupes_and_preserves_trailing_newline() {
        let existing = "plugins {\n    id(\"com.android.application\")\n}\n";
        let snippet = "    id(\"com.android.application\")\n    id(\"com.google.gms.google-services\")\n";
        let merged = merge(existing, snippet);

        assert_eq!(merged.matches("com.android.application").count(), 1);
        assert_eq!(merged.matches("com.google.gms.google-services").count(), 1);
        assert!(merged.ends_with('\n'));
        assert_eq!(merge(&merged, snippet), merged);
    }

    #[test]
    fn placeholder_is_invalid() {
        assert!(validate(&placeholder_config()).is_err());
    }

    #[test]
    fn summary_names_app_and_bom() {
        let config = FirebaseConfig {
            project_id: "com.example".to_string(),
            app_id: "1:123:android:abc".to_string(),
            api_key: "key".to_string(),
            gms_version: DEFAULT_GMS_VERSION.to_string(),
        };
        assert_eq!(
            summary(&config),
            "com.example (app 1:123:android:abc), BOM 32.7.0"
        );
    }
}
