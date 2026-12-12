//! Compose recomposition inspection: attribute recompositions and skips to
//! composables from the live tree's log lines.
//!
//! Compose's `Recomposer` reports what each composable did during a frame:
//! how many times it recomposed and how many times it was skipped (its inputs
//! were unchanged). The counts arrive as free-form log text, so parsing is a
//! line walk: find the `recomposed` / `skipped` keywords, take everything
//! before them as the composable name, and default a missing count to one.
//! Names may carry nested parentheses (`Item(1)`), and the same composable is
//! reported over many frames, so repeats accumulate under one entry.

use std::collections::BTreeMap;

/// Recomposition counters for one composable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recomposition {
    /// Composable name as it appears in the log (`MainScreen`, `Item(1)`).
    pub name: String,
    /// Times the composable actually recomposed.
    pub recompositions: u32,
    /// Times the composable was skipped because nothing changed.
    pub skips: u32,
}

/// Parse recomposition log lines, accumulating repeated names.
///
/// Accepted lines (a `Recomposer:` log tag is stripped from the name):
///
/// ```text
/// MainScreen recomposed 3 times, skipped 2
/// Recomposer: Header recomposed
/// Row skipped 5
/// Item(1) recomposed 2 times
/// ```
///
/// A missing count means one. Lines without a `recomposed` or `skipped`
/// keyword are ignored. The result is sorted by name.
pub fn parse(text: &str) -> Vec<Recomposition> {
    let mut by_name: BTreeMap<String, Recomposition> = BTreeMap::new();
    for line in text.lines() {
        let Some((name, recompositions, skips)) = parse_line(line) else {
            continue;
        };
        // One composable is reported once per frame: sum the frames.
        let entry = by_name.entry(name.clone()).or_insert_with(|| Recomposition {
            name,
            recompositions: 0,
            skips: 0,
        });
        entry.recompositions = entry.recompositions.saturating_add(recompositions);
        entry.skips = entry.skips.saturating_add(skips);
    }
    by_name.into_values().collect()
}

/// Share of observations that were skips, in `0.0..=1.0`.
///
/// Returns `0.0` for a composable with no observations at all, so callers
/// never divide by zero.
pub fn ratio(item: &Recomposition) -> f32 {
    let total = item.recompositions + item.skips;
    if total == 0 {
        0.0
    } else {
        item.skips as f32 / total as f32
    }
}

/// The `limit` busiest composables, most recompositions first.
///
/// Ties break by name so the order is stable between runs.
pub fn hottest(items: &[Recomposition], limit: usize) -> Vec<&Recomposition> {
    let mut sorted: Vec<&Recomposition> = items.iter().collect();
    sorted.sort_by(|a, b| {
        b.recompositions
            .cmp(&a.recompositions)
            .then_with(|| a.name.cmp(&b.name))
    });
    sorted.truncate(limit);
    sorted
}

/// One-line overview: `3 composables: 9 recompositions, 4 skips`.
pub fn summary(items: &[Recomposition]) -> String {
    let recompositions: u32 = items.iter().map(|item| item.recompositions).sum();
    let skips: u32 = items.iter().map(|item| item.skips).sum();
    format!(
        "{} composables: {} recompositions, {} skips",
        items.len(),
        recompositions,
        skips
    )
}

/// True when the composable ever skipped, i.e. its inputs were stable at
/// least once and Compose could reuse it.
pub fn is_skippable(item: &Recomposition) -> bool {
    item.skips > 0
}

/// Composables that never skipped despite recomposing, sorted by name.
///
/// These are the optimisation targets: each one is work Compose could not
/// avoid because something it reads changed (or it is not stable).
pub fn unskippable(items: &[Recomposition]) -> Vec<&Recomposition> {
    let mut found: Vec<&Recomposition> = items
        .iter()
        .filter(|item| item.skips == 0 && item.recompositions > 0)
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Parse one line into a name and its counters, or `None` when it is not a
/// recomposition report.
fn parse_line(line: &str) -> Option<(String, u32, u32)> {
    let line = line.trim();
    // The name is whatever precedes the first counter keyword.
    let keyword = [" recomposed", " skipped"]
        .iter()
        .filter_map(|keyword| line.find(keyword))
        .min()?;
    let name = clean_name(&line[..keyword]);
    if name.is_empty() {
        return None;
    }

    let mut recompositions = 0u32;
    let mut skips = 0u32;
    let mut tokens = line[keyword..].split_whitespace().peekable();
    while let Some(token) = tokens.next() {
        match token {
            "recomposed" => recompositions += next_count(&mut tokens),
            "skipped" => skips += next_count(&mut tokens),
            // `times`, commas and any trailing text carry no count.
            _ => {}
        }
    }

    if recompositions == 0 && skips == 0 {
        return None;
    }
    Some((name, recompositions, skips))
}

/// Drop a logcat-style `.../Recomposer:` tag from the name prefix.
fn clean_name(prefix: &str) -> String {
    let prefix = prefix.trim();
    // A tag can follow a timestamp and a level (`I/Recomposer: Header`), so
    // take everything after the last tag occurrence.
    match prefix.rfind("Recomposer:") {
        Some(tag) => prefix[tag + "Recomposer:".len()..].trim().to_string(),
        None => prefix.to_string(),
    }
}

/// Count after a keyword, defaulting to one when the log omitted it.
fn next_count<'a>(tokens: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>) -> u32 {
    let Some(token) = tokens.peek() else {
        return 1;
    };
    // Take the leading digits so a trailing comma (`3,`) still parses.
    let digits: String = token.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return 1;
    }
    tokens.next();
    digits.parse().unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, recompositions: u32, skips: u32) -> Recomposition {
        Recomposition {
            name: name.to_string(),
            recompositions,
            skips,
        }
    }

    #[test]
    fn parses_full_form() {
        assert_eq!(
            parse("MainScreen recomposed 3 times, skipped 2"),
            vec![item("MainScreen", 3, 2)]
        );
    }

    #[test]
    fn parses_short_form_and_strips_log_tag() {
        assert_eq!(
            parse("Recomposer: Header recomposed"),
            vec![item("Header", 1, 0)]
        );
    }

    #[test]
    fn parses_skipped_only() {
        assert_eq!(parse("Row skipped 5"), vec![item("Row", 0, 5)]);
    }

    #[test]
    fn keeps_nested_parens_in_name() {
        assert_eq!(
            parse("Item(1) recomposed 2 times"),
            vec![item("Item(1)", 2, 0)]
        );
        assert_eq!(
            parse("List(Item(1)) recomposed"),
            vec![item("List(Item(1))", 1, 0)]
        );
    }

    #[test]
    fn accumulates_repeated_names() {
        let text = "Card recomposed 1 times\nCard recomposed 2 times, skipped 1\nOther skipped 1";
        assert_eq!(
            parse(text),
            vec![item("Card", 3, 1), item("Other", 0, 1)]
        );
    }

    #[test]
    fn ratio_is_skip_share() {
        assert_eq!(ratio(&item("A", 2, 2)), 0.5);
        assert_eq!(ratio(&item("B", 3, 1)), 0.25);
    }

    #[test]
    fn ratio_is_zero_without_observations() {
        assert_eq!(ratio(&item("A", 0, 0)), 0.0);
        // No skips at all is also zero, not NaN.
        assert_eq!(ratio(&item("B", 4, 0)), 0.0);
    }

    #[test]
    fn hottest_orders_by_count_then_name_and_caps() {
        let items = vec![
            item("Beta", 2, 0),
            item("Alpha", 2, 0),
            item("Gamma", 5, 0),
        ];
        let names: Vec<&str> = hottest(&items, 2).iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Gamma", "Alpha"]);
        assert_eq!(hottest(&items, 10).len(), 3);
    }

    #[test]
    fn summary_totals_everything() {
        let items = vec![item("A", 3, 2), item("B", 1, 0), item("C", 5, 2)];
        assert_eq!(summary(&items), "3 composables: 9 recompositions, 4 skips");
        assert_eq!(summary(&[]), "0 composables: 0 recompositions, 0 skips");
    }

    #[test]
    fn is_skippable_requires_a_skip() {
        assert!(is_skippable(&item("A", 1, 1)));
        assert!(!is_skippable(&item("B", 3, 0)));
    }

    #[test]
    fn unskippable_is_zero_skips_with_work_sorted_by_name() {
        let items = vec![
            item("Zed", 1, 0),
            item("Alpha", 2, 0),
            item("Skipped", 1, 1),
            item("Idle", 0, 0),
        ];
        let names: Vec<&str> = unskippable(&items).iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "Zed"]);
    }

    #[test]
    fn unrelated_lines_are_ignored() {
        let text = "I/ActivityManager: Start proc\n\nRecomposer started\nplain text";
        assert!(parse(text).is_empty());
    }
}
