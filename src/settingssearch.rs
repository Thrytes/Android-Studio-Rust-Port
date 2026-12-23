//! Settings search with direct navigation (parity item RS-764).
//!
//! Settings are stored as flat `key = value | label | section` rows. Search
//! ranks rows by where the query matched - the label is what a user reads, so
//! it outranks a key or section hit - and `navigate` turns the best hit into
//! the `(section, key)` pair the settings UI focuses. Everything here is plain
//! data handling so it stays usable without the GUI.

use std::collections::BTreeSet;

/// One settings row: what it is called, what it is set to, and where it lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Option {
    /// Dotted identifier, e.g. `editor.fontSize`.
    pub key: String,
    /// Human-readable name shown in the settings list.
    pub label: String,
    /// Current value as written in the settings file.
    pub value: String,
    /// Settings page that owns the control.
    pub section: String,
}

/// Parse `key = value | label | section` lines into options sorted by key.
///
/// Blank lines, comments and malformed rows are skipped instead of failing the
/// whole file: a settings file may contain entries this view does not own.
pub fn parse(text: &str) -> Vec<Option> {
    let mut options: Vec<Option> = text.lines().filter_map(parse_line).collect();
    // Callers look options up and diff them by key, so key order is part of
    // the contract rather than a presentation detail.
    options.sort_by(|a, b| a.key.cmp(&b.key));
    options
}

/// Parse a single settings row, returning `None` for anything that is not one.
fn parse_line(line: &str) -> std::option::Option<Option> {
    let line = line.trim();
    // A comment may still contain `=` and `|`, so drop it before splitting.
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let mut fields = line.split('|').map(str::trim);
    let assignment = fields.next()?;
    let label = fields.next()?;
    let section = fields.next()?;
    // A fourth field means the row is not in the documented shape; keeping it
    // would silently attach the wrong label to the control.
    if fields.next().is_some() {
        return None;
    }
    // The value may itself contain `=`, so only the first one separates it
    // from the key.
    let (key, value) = assignment.split_once('=')?;
    let key = key.trim();
    let label = label.trim();
    let section = section.trim();
    if key.is_empty() || label.is_empty() || section.is_empty() {
        return None;
    }
    Some(Option {
        key: key.to_string(),
        label: label.to_string(),
        value: value.trim().to_string(),
        section: section.to_string(),
    })
}

/// Score one option against a lowercased query, `0` when it does not match.
///
/// The weights encode reading order: an exact label match is the setting the
/// user meant, then label prefix, label substring, a key hit, and finally a
/// section prefix that only narrows the page.
fn score(option: &Option, query: &str) -> u32 {
    let label = option.label.to_lowercase();
    let key = option.key.to_lowercase();
    let section = option.section.to_lowercase();
    if label == query {
        300
    } else if label.starts_with(query) {
        200
    } else if label.contains(query) {
        100
    } else if key.contains(query) {
        50
    } else if section.starts_with(query) {
        25
    } else {
        0
    }
}

/// Return matching options, best match first.
///
/// Matching is case-insensitive. An empty (or whitespace-only) query returns
/// every option sorted by label. Ties on score are ordered by label, then key,
/// so the list is deterministic.
pub fn search<'a>(options: &'a [Option], query: &str) -> Vec<&'a Option> {
    // Surrounding spaces are a typing habit, not part of the setting name.
    let needle = query.trim().to_lowercase();
    let mut hits: Vec<(u32, &'a Option)> = options
        .iter()
        .filter_map(|option| {
            // Every row is a hit for an empty query; the label sort below
            // provides the ordering.
            let score = if needle.is_empty() {
                1
            } else {
                score(option, &needle)
            };
            (score > 0).then_some((score, option))
        })
        .collect();
    hits.sort_by(|(score_a, a), (score_b, b)| {
        score_b
            .cmp(score_a)
            .then_with(|| a.label.cmp(&b.label))
            .then_with(|| a.key.cmp(&b.key))
    });
    hits.into_iter().map(|(_, option)| option).collect()
}

/// Return the `(section, key)` of the best match, or `None` when nothing matches.
///
/// This is what direct navigation needs: the section picks the page and the
/// key picks the control on it.
pub fn navigate(options: &[Option], query: &str) -> std::option::Option<(String, String)> {
    search(options, query)
        .first()
        .map(|option| (option.section.clone(), option.key.clone()))
}

/// Render an option's label together with its current value.
pub fn current(option: &Option) -> String {
    format!("{}: {}", option.label, option.value)
}

/// Count settings and distinct sections, e.g. `3 setting(s) in 2 section(s)`.
pub fn summary(options: &[Option]) -> String {
    // A set keeps the section count correct even when rows for one page are
    // not adjacent in the input.
    let sections: BTreeSet<&str> = options.iter().map(|o| o.section.as_str()).collect();
    format!(
        "{} setting(s) in {} section(s)",
        options.len(),
        sections.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three settings across two sections, deliberately out of key order.
    fn sample() -> Vec<Option> {
        parse(
            "editor.wordWrap = off | Word wrap | Editor\n\
             files.autoSave = afterDelay | Auto save | Files\n\
             editor.fontSize = 14 | Font size | Editor\n",
        )
    }

    #[test]
    fn parse_sorts_by_key() {
        let options = sample();
        let keys: Vec<&str> = options.iter().map(|o| o.key.as_str()).collect();
        assert_eq!(
            keys,
            ["editor.fontSize", "editor.wordWrap", "files.autoSave"]
        );
        assert_eq!(options[0].value, "14");
    }

    #[test]
    fn parse_value_with_spaces() {
        let options = parse("editor.fontFamily = JetBrains Mono | Font family | Editor");
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].key, "editor.fontFamily");
        assert_eq!(options[0].value, "JetBrains Mono");
    }

    #[test]
    fn search_by_label_prefix() {
        let options = sample();
        let hits = search(&options, "font");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].key, "editor.fontSize");
    }

    #[test]
    fn search_by_key() {
        let options = sample();
        let hits = search(&options, "wordwrap");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "Word wrap");
    }

    #[test]
    fn search_by_section() {
        let options = sample();
        let hits = search(&options, "fil");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].key, "files.autoSave");
    }

    #[test]
    fn empty_query_returns_all_sorted_by_label() {
        let options = sample();
        let hits = search(&options, "");
        let labels: Vec<&str> = hits.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels, ["Auto save", "Font size", "Word wrap"]);
    }

    #[test]
    fn navigate_returns_top_result() {
        let options = sample();
        assert_eq!(
            navigate(&options, "font"),
            Some(("Editor".to_string(), "editor.fontSize".to_string()))
        );
    }

    #[test]
    fn navigate_returns_none_without_match() {
        let options = sample();
        assert_eq!(navigate(&options, "zoom"), None);
    }

    #[test]
    fn current_shows_label_and_value() {
        let options = sample();
        assert_eq!(current(&options[0]), "Font size: 14");
    }

    #[test]
    fn summary_counts_settings_and_sections() {
        assert_eq!(summary(&sample()), "3 setting(s) in 2 section(s)");
    }

    #[test]
    fn empty_text_yields_nothing() {
        let options = parse("");
        assert!(options.is_empty());
        assert!(search(&options, "").is_empty());
        assert_eq!(navigate(&options, "font"), None);
        assert_eq!(summary(&options), "0 setting(s) in 0 section(s)");
    }
}
