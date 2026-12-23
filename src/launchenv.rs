//! LLDB launch environment settings for native debugging sessions.
//!
//! A native launch configuration is a list of environment variables handed to
//! LLDB before the debugger starts. Android Studio keeps one settings scope per
//! launch configuration, so nothing is inherited from another launch unless it
//! is declared again - this module models that list, renders the
//! `settings set target.env-vars` command, and compares two configurations.
//! Everything is std only and never panics on bad input.

/// One environment variable in a launch configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvEntry {
    pub key: String,
    pub value: String,
}

/// The LLDB command prefix that replaces the launch environment.
const SETTINGS_PREFIX: &str = "settings set target.env-vars";

/// The shorter LLDB form users type in the debugger console.
const ENV_PREFIX: &str = "env";

/// Parse environment assignments out of an LLDB snippet.
///
/// Reads both `settings set target.env-vars KEY=VALUE` and `env KEY=VALUE`
/// lines (several assignments per line are fine, quotes group values with
/// spaces). The result is sorted by key and a repeated key keeps its last
/// value, matching how the debugger applies settings in order.
pub fn parse(text: &str) -> Vec<EnvEntry> {
    let mut entries: Vec<EnvEntry> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        // Comments and blank lines are noise in copied LLDB snippets.
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let rest = match assignments(line) {
            Some(rest) => rest,
            None => continue,
        };
        for token in tokens(rest) {
            // A token without '=' is not an assignment; skip it instead of
            // failing the whole snippet, the way LLDB does.
            let (key, value) = match token.split_once('=') {
                Some(pair) => pair,
                None => continue,
            };
            if key.is_empty() {
                continue;
            }
            // Last assignment wins: later settings overwrite earlier ones for
            // the same variable.
            if let Some(pos) = entries.iter().position(|e| e.key == key) {
                entries.remove(pos);
            }
            entries.push(EnvEntry {
                key: key.to_string(),
                value: value.to_string(),
            });
        }
    }
    entries.sort_by(|a, b| a.key.cmp(&b.key));
    entries
}

/// The part of `line` after a known LLDB environment prefix, if any.
fn assignments(line: &str) -> Option<&str> {
    for prefix in [SETTINGS_PREFIX, ENV_PREFIX] {
        if let Some(rest) = line.strip_prefix(prefix) {
            // Require a word boundary so `environment` is not read as `env`.
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                return Some(rest);
            }
        }
    }
    None
}

/// Split a command tail into words, grouping double-quoted text.
///
/// Inside quotes only `\"` and `\\` are escapes; a Windows path such as
/// `C:\Users` keeps its backslashes.
fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => match chars.next() {
                Some('"') => {
                    current.push('"');
                    started = true;
                }
                Some('\\') => {
                    current.push('\\');
                    started = true;
                }
                Some(other) => {
                    current.push('\\');
                    current.push(other);
                    started = true;
                }
                None => {
                    current.push('\\');
                    started = true;
                }
            },
            c if c.is_whitespace() && !quoted => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// Render the entries as one LLDB command that replaces the launch environment.
///
/// Keeps the given order; `parse` already returns entries sorted by key.
pub fn command(entries: &[EnvEntry]) -> String {
    let mut line = String::from(SETTINGS_PREFIX);
    for entry in entries {
        line.push(' ');
        line.push_str(&quote(&format!("{}={}", entry.key, entry.value)));
    }
    line
}

/// Wrap `text` in double quotes, escaping what the LLDB command parser treats
/// specially.
fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Check one entry before it is handed to the debugger.
///
/// Keys must be identifiers (letter or underscore first, then letters, digits
/// or underscores); values must stay on one line because an LLDB command is
/// line-oriented.
pub fn validate(entry: &EnvEntry) -> Result<(), String> {
    let mut chars = entry.key.chars();
    let valid = match chars.next() {
        Some(first) if first == '_' || first.is_ascii_alphabetic() => {
            chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
        }
        _ => false,
    };
    if !valid {
        return Err(format!("invalid variable name `{}`", entry.key));
    }
    if entry.value.contains('\n') || entry.value.contains('\r') {
        return Err(format!("value for `{}` contains a line break", entry.key));
    }
    Ok(())
}

/// Compare two launch environments, one line per difference.
///
/// `+ KEY` is only in `b`, `- KEY` is only in `a`, and `~ KEY old -> new` is
/// declared by both with a different value. Lines are sorted so the output is
/// stable regardless of input order.
pub fn diff(a: &[EnvEntry], b: &[EnvEntry]) -> Vec<String> {
    let mut lines = Vec::new();
    for entry in a {
        match b.iter().find(|e| e.key == entry.key) {
            None => lines.push(format!("- {}", entry.key)),
            Some(other) if other.value != entry.value => {
                lines.push(format!(
                    "~ {} {} -> {}",
                    entry.key, entry.value, other.value
                ));
            }
            Some(_) => {}
        }
    }
    for entry in b {
        if !a.iter().any(|e| e.key == entry.key) {
            lines.push(format!("+ {}", entry.key));
        }
    }
    lines.sort();
    lines
}

/// Whether configuration `b` carries `key` from configuration `a`.
///
/// Each LLDB launch has its own settings scope, so a variable is inherited
/// only when `b` declares it too - nothing is copied implicitly from `a`.
/// A redeclaration with a different value still counts as declared (the
/// launch overrides it). Returns false when `a` does not define `key`.
pub fn inherited(a: &[EnvEntry], b: &[EnvEntry], key: &str) -> bool {
    a.iter().any(|e| e.key == key) && b.iter().any(|e| e.key == key)
}

/// One-line description: `3 variable(s): API_URL, DEBUG, TIMEOUT`.
pub fn summary(entries: &[EnvEntry]) -> String {
    if entries.is_empty() {
        return "0 variable(s)".to_string();
    }
    let mut keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();
    keys.sort_unstable();
    format!("{} variable(s): {}", entries.len(), keys.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, value: &str) -> EnvEntry {
        EnvEntry {
            key: key.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn parse_reads_settings_form() {
        let entries =
            parse(r#"settings set target.env-vars "API_URL=https://example.test" "DEBUG=1""#);
        assert_eq!(
            entries,
            vec![
                entry("API_URL", "https://example.test"),
                entry("DEBUG", "1")
            ]
        );
    }

    #[test]
    fn parse_reads_env_form() {
        let entries = parse("env FIXTURE=native\nenv TIMEOUT=30");
        assert_eq!(
            entries,
            vec![entry("FIXTURE", "native"), entry("TIMEOUT", "30")]
        );
    }

    #[test]
    fn parse_ignores_unrelated_lines() {
        let entries = parse("# comment\nplatform select remote-android\nenv A=1");
        assert_eq!(entries, vec![entry("A", "1")]);
    }

    #[test]
    fn parse_dedupes_with_last_value_winning() {
        let entries = parse("env API_URL=one\nenv API_URL=two");
        assert_eq!(entries, vec![entry("API_URL", "two")]);
    }

    #[test]
    fn parse_sorts_by_key() {
        let keys: Vec<String> = parse("env ZED=1\nenv ALPHA=2\nenv MID=3")
            .into_iter()
            .map(|e| e.key)
            .collect();
        assert_eq!(keys, ["ALPHA", "MID", "ZED"]);
    }

    #[test]
    fn command_renders_one_lldb_line() {
        let entries = vec![
            entry("API_URL", "https://example.test"),
            entry("DEBUG", "1"),
        ];
        assert_eq!(
            command(&entries),
            r#"settings set target.env-vars "API_URL=https://example.test" "DEBUG=1""#
        );
    }

    #[test]
    fn validate_accepts_identifier_and_single_line_value() {
        assert_eq!(validate(&entry("API_URL", "https://example.test")), Ok(()));
        assert_eq!(validate(&entry("_private1", "")), Ok(()));
    }

    #[test]
    fn validate_rejects_bad_key_and_multiline_value() {
        assert!(validate(&entry("1BAD", "x")).is_err());
        assert!(validate(&entry("BAD KEY", "x")).is_err());
        assert!(validate(&entry("", "x")).is_err());
        assert!(validate(&entry("GOOD", "line\nbreak")).is_err());
        assert!(validate(&entry("GOOD", "line\rbreak")).is_err());
    }

    #[test]
    fn diff_reports_added_removed_and_changed() {
        let a = parse("env KEEP=1\nenv CHANGE=old\nenv GONE=1");
        let b = parse("env KEEP=1\nenv CHANGE=new\nenv ADDED=1");
        assert_eq!(diff(&a, &b), ["+ ADDED", "- GONE", "~ CHANGE old -> new"]);
    }

    #[test]
    fn inherited_requires_both_launches_to_declare_the_key() {
        let a = parse("env FIXTURE=native");
        let b = parse("env FIXTURE=native\nenv EXTRA=1");
        let c = parse("env EXTRA=1");
        // Each launch has its own settings scope: b only inherits what it declares.
        assert!(inherited(&a, &b, "FIXTURE"));
        assert!(!inherited(&a, &c, "FIXTURE"));
        assert!(!inherited(&a, &b, "EXTRA"));
    }

    #[test]
    fn summary_lists_count_and_sorted_keys() {
        let entries = parse("env TIMEOUT=30\nenv API_URL=x\nenv DEBUG=1");
        assert_eq!(summary(&entries), "3 variable(s): API_URL, DEBUG, TIMEOUT");
    }

    #[test]
    fn empty_input_yields_empty_outputs() {
        assert!(parse("").is_empty());
        assert_eq!(command(&[]), "settings set target.env-vars");
        assert_eq!(summary(&[]), "0 variable(s)");
        assert!(diff(&[], &[]).is_empty());
        assert!(!inherited(&[], &[], "ANY"));
    }
}
