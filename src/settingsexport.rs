//! IDE settings export and import.
//!
//! A settings listing is line-oriented: `key = value`, with an optional
//! trailing `selected` marker. Only selected settings are exported, so moving
//! preferences into a clean Windows profile transfers exactly the entries the
//! user ticked and leaves every other key at its current value.
//!
//! Everything here is `std`-only and works on plain strings: callers decide
//! where the profile files live on disk.

use std::collections::HashMap;

/// One IDE preference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    /// Stable preference name, e.g. `editor.fontSize`.
    pub key: String,
    /// Current value as text; values stay untyped so any setting round-trips.
    pub value: String,
    /// Whether the user ticked this setting for export.
    pub selected: bool,
}

/// Parse an IDE settings listing.
///
/// Each `key = value` line becomes a setting; a trailing `selected` token
/// marks it for export. Blank lines, comments and lines without `=` are
/// skipped rather than guessed at. The result is sorted by key because a
/// settings file has no meaningful order.
pub fn parse(text: &str) -> Vec<Setting> {
    let mut settings = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let (value, selected) = split_marker(raw);
        settings.push(Setting { key: key.to_string(), value, selected });
    }
    sort_by_key(&mut settings);
    settings
}

/// Serialize the selected settings as `key=value` lines, sorted by key.
///
/// The marker is not written: an exported file only contains ticked entries,
/// so every line in it is meant to be imported.
pub fn export(settings: &[Setting]) -> String {
    let mut selected: Vec<&Setting> =
        settings.iter().filter(|setting| setting.selected).collect();
    selected.sort_by(|a, b| a.key.cmp(&b.key));
    selected
        .iter()
        .map(|setting| format!("{}={}", setting.key, setting.value))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Apply an exported file to a profile's settings.
///
/// Only values change: keys missing from `exported` keep their current value,
/// and the `selected` flags stay as they were, so importing never silently
/// marks or unmarks a preference. The result is sorted by key.
pub fn import(settings: &[Setting], exported: &str) -> Vec<Setting> {
    let values = pairs(exported);
    let mut imported: Vec<Setting> = settings
        .iter()
        .map(|setting| Setting {
            key: setting.key.clone(),
            value: values
                .get(&setting.key)
                .cloned()
                .unwrap_or_else(|| setting.value.clone()),
            selected: setting.selected,
        })
        .collect();
    sort_by_key(&mut imported);
    imported
}

/// Keys whose current value matches the exported file, sorted.
///
/// This answers "which settings actually landed in the new profile": a key is
/// reported only when the profile now holds the exported value. `before` is
/// part of the catalog's before/after wording but does not change the answer;
/// the result describes the profile as it is now.
pub fn verify(_before: &[Setting], after: &[Setting], exported: &str) -> Vec<String> {
    let values = pairs(exported);
    let mut transferred: Vec<String> = after
        .iter()
        .filter(|setting| {
            values
                .get(&setting.key)
                .is_some_and(|value| *value == setting.value)
        })
        .map(|setting| setting.key.clone())
        .collect();
    transferred.sort();
    transferred.dedup();
    transferred
}

/// `"3 setting(s): 2 selected"`, for the settings dialog status line.
pub fn summary(settings: &[Setting]) -> String {
    let selected = settings.iter().filter(|setting| setting.selected).count();
    format!("{} setting(s): {} selected", settings.len(), selected)
}

/// Sort in place by key.
///
/// Sorting is stable, so duplicate keys keep the order they had in the file.
fn sort_by_key(settings: &mut [Setting]) {
    settings.sort_by(|a, b| a.key.cmp(&b.key));
}

/// Split a value part into its value and the optional `selected` marker.
///
/// The marker is a separate trailing token, so `editor.fontSize = 14 selected`
/// yields `14`. A value that merely contains the word is left alone.
fn split_marker(raw: &str) -> (String, bool) {
    let trimmed = raw.trim();
    if let Some(index) = trimmed.rfind(char::is_whitespace) {
        let (head, tail) = trimmed.split_at(index);
        if tail.trim() == "selected" && !head.trim_end().is_empty() {
            return (head.trim_end().to_string(), true);
        }
    }
    (trimmed.to_string(), false)
}

/// Parse `key=value` lines from an exported file into a lookup table.
///
/// Later lines win, matching file order; values may contain `=` because only
/// the first separator is split.
fn pairs(text: &str) -> HashMap<String, String> {
    let mut values = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        values.insert(key.to_string(), value.trim().to_string());
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(key: &str, value: &str, selected: bool) -> Setting {
        Setting {
            key: key.to_string(),
            value: value.to_string(),
            selected,
        }
    }

    #[test]
    fn parses_selected_marker() {
        let parsed = parse("editor.fontSize = 14 selected");
        assert_eq!(parsed, vec![setting("editor.fontSize", "14", true)]);
    }

    #[test]
    fn parses_default_unselected() {
        let parsed = parse("editor.fontSize = 14");
        assert_eq!(parsed, vec![setting("editor.fontSize", "14", false)]);
    }

    #[test]
    fn parses_sorted_and_skips_noise() {
        let parsed = parse("theme = dark\n\nbroken line\neditor.fontSize = 14 selected\n# note");
        assert_eq!(
            parsed,
            vec![
                setting("editor.fontSize", "14", true),
                setting("theme", "dark", false),
            ]
        );
    }

    #[test]
    fn empty_text_parses_to_nothing() {
        assert!(parse("").is_empty());
    }

    #[test]
    fn exports_only_selected_sorted() {
        let settings = vec![
            setting("theme", "dark", true),
            setting("editor.fontSize", "14", false),
            setting("editor.tabSize", "4", true),
        ];
        assert_eq!(export(&settings), "editor.tabSize=4\ntheme=dark");
    }

    #[test]
    fn import_updates_exported_values() {
        let profile = vec![setting("editor.fontSize", "12", false)];
        let imported = import(&profile, "editor.fontSize=14");
        assert_eq!(imported, vec![setting("editor.fontSize", "14", false)]);
    }

    #[test]
    fn import_keeps_unexported_settings() {
        let profile = vec![
            setting("editor.fontSize", "12", true),
            setting("theme", "light", false),
        ];
        let imported = import(&profile, "editor.fontSize=14");
        assert_eq!(
            imported,
            vec![
                setting("editor.fontSize", "14", true),
                setting("theme", "light", false),
            ]
        );
    }

    #[test]
    fn verify_reports_transferred_keys() {
        let before = vec![
            setting("editor.fontSize", "12", false),
            setting("theme", "light", false),
        ];
        let after = vec![
            setting("editor.fontSize", "14", false),
            setting("theme", "light", false),
        ];
        assert_eq!(
            verify(&before, &after, "editor.fontSize=14"),
            vec!["editor.fontSize"]
        );
    }

    #[test]
    fn verify_reports_nothing_when_values_differ() {
        let before = vec![setting("editor.fontSize", "12", false)];
        let after = vec![setting("editor.fontSize", "13", false)];
        assert!(verify(&before, &after, "editor.fontSize=14").is_empty());
    }

    #[test]
    fn summary_counts_selected() {
        let settings = vec![
            setting("a", "1", true),
            setting("b", "2", false),
            setting("c", "3", true),
        ];
        assert_eq!(summary(&settings), "3 setting(s): 2 selected");
    }
}
