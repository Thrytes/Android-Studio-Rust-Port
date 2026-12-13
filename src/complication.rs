//! Wear complication data sources for watch faces.
//!
//! A watch face pulls complication values from named data sources (time,
//! heart rate, battery, ...) and the Wear emulator can be told over adb to
//! push a fresh value. This module parses a fixture catalog, validates the
//! entries, builds the adb broadcast, renders the complication text, and flags
//! values that have gone stale. Everything is std only and never panics on
//! bad input.

/// One complication data source as configured by a watch face fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataSource {
    pub name: String,
    pub kind: String,
    pub update_ms: u32,
}

/// Complication data types a watch face knows how to render.
const KNOWN_KINDS: [&str; 4] = ["short-text", "long-text", "ranged", "icon"];

/// Broadcast action the Wear emulator listens for when a complication updates.
const UPDATE_ACTION: &str = "androidx.wear.watchface.complications.DATA_UPDATE";

fn is_known_kind(kind: &str) -> bool {
    KNOWN_KINDS.contains(&kind)
}

/// Parse a fixture catalog of `NAME kind update_ms` lines.
///
/// Blank and incomplete lines are skipped: the catalog is hand-edited, so a
/// stray blank line should not poison the rest. Unknown kinds are kept on
/// purpose, and a non-numeric interval becomes 0, because `validate` is the
/// single gate that reports bad rows - dropping them here would hide the
/// problem from the UI instead of showing it.
pub fn parse(text: &str) -> Vec<DataSource> {
    let mut sources = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let (Some(name), Some(kind), Some(update)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        sources.push(DataSource {
            name: name.to_string(),
            kind: kind.to_string(),
            update_ms: update.parse().unwrap_or(0),
        });
    }
    // Sort by name so catalogs and UI lists stay stable regardless of the
    // order the fixture happens to list sources in.
    sources.sort_by(|a, b| a.name.cmp(&b.name));
    sources
}

/// adb broadcast that tells the watch face to refresh one data source.
pub fn command(serial: &str, name: &str) -> String {
    format!("adb -s {serial} shell am broadcast -a {UPDATE_ACTION} --es source {name}")
}

/// Complication text as the watch face draws it: `[TIME] 12:30`.
pub fn render(source: &DataSource, value: &str) -> String {
    format!("[{}] {}", source.name, value)
}

/// Whether the last value is older than the source's update interval.
///
/// Saturating subtraction keeps a clock that moved backwards (`last_update`
/// in the future) from wrapping into a huge age and flagging a fresh value.
pub fn stale(source: &DataSource, last_update: u64, now: u64) -> bool {
    now.saturating_sub(last_update) > u64::from(source.update_ms)
}

/// Check that a source is something the watch face can actually use.
pub fn validate(source: &DataSource) -> Result<(), String> {
    if !is_known_kind(&source.kind) {
        return Err(format!(
            "unknown complication kind {:?} for {}; expected one of {}",
            source.kind,
            source.name,
            KNOWN_KINDS.join(", ")
        ));
    }
    if source.update_ms == 0 {
        return Err(format!(
            "{} has a zero update interval; it would go stale immediately",
            source.name
        ));
    }
    Ok(())
}

/// One-line UI summary: `2 data source(s): HEART_RATE, TIME`.
pub fn summary(sources: &[DataSource]) -> String {
    let names: Vec<&str> = sources
        .iter()
        .map(|source| source.name.as_str())
        .collect();
    if names.is_empty() {
        // No dangling ": " when there is nothing to list.
        return "0 data source(s):".to_string();
    }
    format!("{} data source(s): {}", names.len(), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str, kind: &str, update_ms: u32) -> DataSource {
        DataSource {
            name: name.to_string(),
            kind: kind.to_string(),
            update_ms,
        }
    }

    #[test]
    fn parse_reads_two_sources_sorted_by_name() {
        let parsed = parse("TIME short-text 60000\nHEART_RATE ranged 1000\n");
        assert_eq!(
            parsed,
            vec![
                source("HEART_RATE", "ranged", 1000),
                source("TIME", "short-text", 60000),
            ]
        );
    }

    #[test]
    fn parse_keeps_unknown_kind_for_validation() {
        let parsed = parse("BATTERY widget 5000");
        assert_eq!(parsed, vec![source("BATTERY", "widget", 5000)]);
        assert!(validate(&parsed[0]).is_err());
    }

    #[test]
    fn parse_skips_blank_and_incomplete_lines() {
        assert!(parse("").is_empty());
        assert!(parse("TIME short-text\n\n").is_empty());
    }

    #[test]
    fn render_prefixes_source_name() {
        assert_eq!(
            render(&source("TIME", "short-text", 60000), "12:30"),
            "[TIME] 12:30"
        );
    }

    #[test]
    fn stale_when_age_exceeds_interval() {
        let time = source("TIME", "short-text", 60_000);
        assert!(stale(&time, 0, 60_001));
    }

    #[test]
    fn not_stale_within_interval_or_clock_skew() {
        let time = source("TIME", "short-text", 60_000);
        assert!(!stale(&time, 0, 60_000));
        // A last_update in the future is clock skew, not an ancient value.
        assert!(!stale(&time, 90_000, 60_000));
    }

    #[test]
    fn validate_accepts_known_kind_and_positive_interval() {
        for kind in KNOWN_KINDS {
            assert!(validate(&source("TIME", kind, 1)).is_ok(), "{kind}");
        }
    }

    #[test]
    fn validate_rejects_unknown_kind() {
        let error = validate(&source("BATTERY", "widget", 1000)).unwrap_err();
        assert!(error.contains("widget"));
        assert!(error.contains("BATTERY"));
    }

    #[test]
    fn validate_rejects_zero_interval() {
        let error = validate(&source("TIME", "short-text", 0)).unwrap_err();
        assert!(error.contains("TIME"));
    }

    #[test]
    fn command_broadcasts_source_update() {
        assert_eq!(
            command("emulator-5554", "TIME"),
            "adb -s emulator-5554 shell am broadcast -a androidx.wear.watchface.complications.DATA_UPDATE --es source TIME"
        );
    }

    #[test]
    fn summary_lists_names() {
        let sources = vec![
            source("HEART_RATE", "ranged", 1000),
            source("TIME", "short-text", 60000),
        ];
        assert_eq!(summary(&sources), "2 data source(s): HEART_RATE, TIME");
    }

    #[test]
    fn summary_of_empty_catalog_has_no_dangling_separator() {
        assert_eq!(summary(&[]), "0 data source(s):");
    }
}
