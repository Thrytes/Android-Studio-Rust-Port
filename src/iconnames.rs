//! Human-readable names for icon-only toolbar actions.
//!
//! A toolbar button that draws only an icon is invisible to screen readers
//! unless it carries a name. This module reads two dump formats - short
//! `icon run.png name="Run"` lines and Windows UI Automation lines such as
//! `ControlType.Image Name="Run" AutomatableId="run.png"` - and reports
//! duplicate, missing and fallback names. Everything is std only.

/// Parse icon and UI Automation lines into `(file, name)` pairs, sorted by file.
///
/// A line without a name still yields a pair with an empty name: the caller
/// needs to know the icon exists before it can report or repair the gap.
/// Unknown lines are ignored so a mixed log can be pasted in as-is.
pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("icon") {
            // Require a separator so a file called "iconfoo.png" is not
            // mistaken for an icon line.
            if !rest.starts_with(char::is_whitespace) {
                continue;
            }
            let rest = rest.trim();
            let file = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches('"');
            if file.is_empty() {
                continue;
            }
            // The name attribute is optional: an unnamed action is exactly
            // what this module is meant to surface.
            let name = attr_value(rest, "name").unwrap_or_default();
            pairs.push((file.to_string(), name));
        } else if is_uia(line) {
            // UIA dumps spell the automation id both ways depending on the
            // tool that produced them, so accept either.
            let file = attr_value(line, "AutomatableId")
                .or_else(|| attr_value(line, "AutomationId"))
                .unwrap_or_default();
            if file.is_empty() {
                continue;
            }
            let name = attr_value(line, "Name").unwrap_or_default();
            pairs.push((file, name));
        }
    }
    // Stable sort keeps dump order for two entries of the same file.
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    pairs
}

/// True when every non-empty name is unique.
///
/// Empty names are missing, not duplicates; they are reported by
/// [`missing_names`] instead.
pub fn distinct(pairs: &[(String, String)]) -> bool {
    let mut seen = std::collections::HashSet::new();
    for (_, name) in pairs {
        if name.is_empty() {
            continue;
        }
        if !seen.insert(name.as_str()) {
            return false;
        }
    }
    true
}

/// Name derived from a file name: `run.png` becomes `Run`.
///
/// Underscores and hyphens become word breaks because icon files are often
/// named `debug_attached.png` or `stop-icon.png`.
pub fn fallback(file: &str) -> String {
    let stem = match file.rfind('.') {
        // A leading dot marks a hidden file, not an extension.
        Some(0) | None => file,
        Some(dot) => &file[..dot],
    };
    // Drop leading punctuation from hidden files like ".run.png".
    let stem = stem.trim_start_matches(|ch: char| !ch.is_alphanumeric());
    stem.split(|ch: char| ch == '_' || ch == '-' || ch.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(title_word)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Files that have an empty name, sorted.
pub fn missing_names(pairs: &[(String, String)]) -> Vec<String> {
    let mut files: Vec<String> = pairs
        .iter()
        .filter(|(_, name)| name.is_empty())
        .map(|(file, _)| file.clone())
        .collect();
    files.sort();
    files
}

/// Names used by more than one file, as `(name, files)`, sorted by name.
///
/// Empty names are excluded: they are missing, not shared. The files of a
/// group are sorted so two dumps of the same toolbar compare equal.
pub fn duplicate_names(pairs: &[(String, String)]) -> Vec<(String, Vec<String>)> {
    let mut groups: std::collections::BTreeMap<&str, Vec<&str>> = std::collections::BTreeMap::new();
    for (file, name) in pairs {
        if name.is_empty() {
            continue;
        }
        groups.entry(name.as_str()).or_default().push(file.as_str());
    }
    groups
        .into_iter()
        .filter(|(_, files)| files.len() > 1)
        .map(|(name, files)| {
            let mut files: Vec<String> = files.into_iter().map(str::to_string).collect();
            files.sort();
            (name.to_string(), files)
        })
        .collect()
}

/// Pairs with the fallback name applied wherever the name is empty.
pub fn resolved(pairs: &[(String, String)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(file, name)| {
            let name = if name.is_empty() {
                fallback(file)
            } else {
                name.clone()
            };
            (file.clone(), name)
        })
        .collect()
}

/// One-line count for logs and status bars: `3 icon(s), 1 missing name(s)`.
pub fn summary(pairs: &[(String, String)]) -> String {
    format!(
        "{} icon(s), {} missing name(s)",
        pairs.len(),
        missing_names(pairs).len()
    )
}

/// Capitalize the first letter of a word, leaving the rest untouched.
///
/// Keeping the rest means camelCase stems stay readable:
/// `runButton.png` gives `RunButton`, not `Runbutton`.
fn title_word(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let mut out: String = first.to_uppercase().collect();
            out.push_str(chars.as_str());
            out
        }
    }
}

/// Whether a line looks like a UI Automation dump.
fn is_uia(line: &str) -> bool {
    line.starts_with("ControlType")
        || line.contains("AutomatableId")
        || line.contains("AutomationId")
}

/// Value of `key="..."` (or a bare `key=value`) in a dump line.
///
/// The scan is case-insensitive because the icon format spells the key
/// lowercase while UI Automation uses the property name as-is. A key only
/// matches at a token boundary, so `filename=` never answers a `name` query.
fn attr_value(line: &str, key: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let needle = key.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut start = 0;
    while let Some(pos) = lower[start..].find(&needle) {
        let at = start + pos;
        let boundary = at == 0
            || (!bytes[at - 1].is_ascii_alphanumeric() && bytes[at - 1] != b'_');
        let mut cursor = at + needle.len();
        while cursor < bytes.len() && (bytes[cursor] == b' ' || bytes[cursor] == b'\t') {
            cursor += 1;
        }
        if boundary && cursor < bytes.len() && bytes[cursor] == b'=' {
            let mut value_at = cursor + 1;
            while value_at < bytes.len()
                && (bytes[value_at] == b' ' || bytes[value_at] == b'\t')
            {
                value_at += 1;
            }
            let value = &line[value_at..];
            if let Some(quoted) = value.strip_prefix('"') {
                if let Some(end) = quoted.find('"') {
                    return Some(quoted[..end].to_string());
                }
            }
            let end = value
                .find(char::is_whitespace)
                .unwrap_or(value.len());
            return Some(value[..end].to_string());
        }
        start = at + needle.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(file: &str, name: &str) -> (String, String) {
        (file.to_string(), name.to_string())
    }

    #[test]
    fn parses_icon_lines() {
        let text = "icon run.png name=\"Run\"\nicon stop.png\n";
        assert_eq!(
            parse(text),
            vec![pair("run.png", "Run"), pair("stop.png", "")]
        );
    }

    #[test]
    fn parses_uia_lines() {
        let text = concat!(
            "ControlType.Image Name=\"Run\" AutomatableId=\"run.png\"\n",
            "ControlType.Image AutomatableId=\"stop.png\"\n",
            "ControlType.Image Name=\"Run all\" AutomationId=\"all.png\"\n",
        );
        assert_eq!(
            parse(text),
            vec![
                pair("all.png", "Run all"),
                pair("run.png", "Run"),
                pair("stop.png", ""),
            ]
        );
    }

    #[test]
    fn parse_sorts_by_file() {
        let text = "icon zoom.png name=\"Zoom\"\nicon build.png name=\"Build\"\nicon attach.png name=\"Attach\"";
        let parsed = parse(text);
        let files: Vec<&str> = parsed.iter().map(|(file, _)| file.as_str()).collect();
        assert_eq!(files, vec!["attach.png", "build.png", "zoom.png"]);
    }

    #[test]
    fn distinct_names_are_unique() {
        assert!(distinct(&[pair("a.png", "A"), pair("b.png", "B")]));
        // Empty names are missing, not duplicates.
        assert!(distinct(&[pair("a.png", ""), pair("b.png", "")]));
    }

    #[test]
    fn duplicate_names_are_not_distinct() {
        assert!(!distinct(&[pair("a.png", "Run"), pair("b.png", "Run")]));
    }

    #[test]
    fn fallback_from_file_stem() {
        assert_eq!(fallback("run.png"), "Run");
        assert_eq!(fallback("stop-icon.png"), "Stop Icon");
        assert_eq!(fallback("debug_attached.png"), "Debug Attached");
        assert_eq!(fallback("run"), "Run");
        assert_eq!(fallback(""), "");
    }

    #[test]
    fn missing_names_lists_files_sorted() {
        let pairs = [
            pair("stop.png", ""),
            pair("run.png", "Run"),
            pair("attach.png", ""),
        ];
        assert_eq!(
            missing_names(&pairs),
            vec!["attach.png".to_string(), "stop.png".to_string()]
        );
    }

    #[test]
    fn resolved_applies_fallback() {
        let pairs = [pair("run.png", "Run"), pair("stop-icon.png", "")];
        assert_eq!(
            resolved(&pairs),
            vec![pair("run.png", "Run"), pair("stop-icon.png", "Stop Icon")]
        );
    }

    #[test]
    fn duplicate_names_groups_files() {
        let pairs = [
            pair("a.png", "Run"),
            pair("b.png", "Run"),
            pair("c.png", "Stop"),
            pair("d.png", ""),
            pair("e.png", ""),
        ];
        assert_eq!(
            duplicate_names(&pairs),
            vec![(
                "Run".to_string(),
                vec!["a.png".to_string(), "b.png".to_string()]
            )]
        );
        assert!(duplicate_names(&[]).is_empty());
    }

    #[test]
    fn summary_counts_icons_and_missing() {
        let pairs = [pair("a.png", "A"), pair("b.png", ""), pair("c.png", "")];
        assert_eq!(summary(&pairs), "3 icon(s), 2 missing name(s)");
        assert_eq!(summary(&[]), "0 icon(s), 0 missing name(s)");
    }

    #[test]
    fn empty_text_has_no_pairs() {
        assert!(parse("").is_empty());
        assert!(parse("  \n\n ").is_empty());
    }
}
