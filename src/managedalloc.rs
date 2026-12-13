//! Managed allocation recording: allocation sites in, comparison and hot
//! lists out.
//!
//! A managed allocation recorder aggregates live objects per class, one line
//! per site: `com.app.Foo 12 4096` means 12 objects of `com.app.Foo` costing
//! 4096 bytes. The same dump taken before and after a workload is compared per
//! class, so a growing site stands out from noise; [`hot`] ranks one dump and
//! [`summary`] totals it.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

use std::collections::{BTreeMap, BTreeSet};

/// One allocation site: a class and what its live instances cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocationSite {
    /// Fully qualified class name, e.g. `com.app.Foo`.
    pub class: String,
    /// Live object count.
    pub count: u64,
    /// Live bytes retained by those objects.
    pub bytes: u64,
}

/// Parse `class count bytes` lines, merging repeated classes.
///
/// Malformed lines are skipped instead of aborting the whole dump, and the
/// result is sorted by class so two dumps printed in different order still
/// compare line by line.
pub fn parse(text: &str) -> Vec<AllocationSite> {
    let mut totals: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(class), Some(count), Some(bytes)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        // A fourth token means this is not a plain site row; dropping it is
        // safer than guessing which number is which.
        if fields.next().is_some() {
            continue;
        }
        let (Ok(count), Ok(bytes)) = (count.parse::<u64>(), bytes.parse::<u64>()) else {
            continue;
        };
        let slot = totals.entry(class.to_string()).or_insert((0, 0));
        // Recorders can print one class twice; saturate because a corrupt dump
        // must not panic a debug build.
        slot.0 = slot.0.saturating_add(count);
        slot.1 = slot.1.saturating_add(bytes);
    }
    totals
        .into_iter()
        .map(|(class, (count, bytes))| AllocationSite {
            class,
            count,
            bytes,
        })
        .collect()
}

/// Per-class `(count, bytes)` totals for one side of a comparison.
fn totals(sites: &[AllocationSite]) -> BTreeMap<String, (u64, u64)> {
    let mut map: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for site in sites {
        let slot = map.entry(site.class.clone()).or_insert((0, 0));
        slot.0 = slot.0.saturating_add(site.count);
        slot.1 = slot.1.saturating_add(site.bytes);
    }
    map
}

/// `after - before` as a signed number, clamped instead of wrapping.
///
/// Counts are unsigned and a corrupt dump can exceed `i64::MAX`; clamping
/// keeps the sign meaningful where a plain cast would flip it.
fn delta(after: u64, before: u64) -> i64 {
    let diff = i128::from(after) - i128::from(before);
    diff.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

/// Compare two dumps per class: `(class, count delta, bytes delta)`.
///
/// The union of both sides is reported, so a class that vanished shows as a
/// full shrink and a new class as a full growth. Rows are sorted by class.
pub fn compare(before: &[AllocationSite], after: &[AllocationSite]) -> Vec<(String, i64, i64)> {
    let before = totals(before);
    let after = totals(after);
    let mut classes: BTreeSet<&str> = BTreeSet::new();
    classes.extend(before.keys().map(String::as_str));
    classes.extend(after.keys().map(String::as_str));
    classes
        .into_iter()
        .map(|class| {
            let (before_count, before_bytes) = before.get(class).copied().unwrap_or((0, 0));
            let (after_count, after_bytes) = after.get(class).copied().unwrap_or((0, 0));
            (
                class.to_string(),
                delta(after_count, before_count),
                delta(after_bytes, before_bytes),
            )
        })
        .collect()
}

/// The `limit` heaviest sites: bytes descending, then count, then class.
///
/// Bytes rank first because one large object usually costs more than many
/// small ones; the remaining keys only break ties deterministically.
pub fn hot(groups: &[AllocationSite], limit: usize) -> Vec<&AllocationSite> {
    let mut ranked: Vec<&AllocationSite> = groups.iter().collect();
    ranked.sort_by(|a, b| {
        b.bytes
            .cmp(&a.bytes)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.class.cmp(&b.class))
    });
    ranked.truncate(limit);
    ranked
}

/// One line totalling the dump: sites, objects and bytes.
pub fn summary(groups: &[AllocationSite]) -> String {
    let count = groups
        .iter()
        .fold(0u64, |sum, site| sum.saturating_add(site.count));
    let bytes = groups
        .iter()
        .fold(0u64, |sum, site| sum.saturating_add(site.bytes));
    format!(
        "{} site(s), {} object(s), {} byte(s)",
        groups.len(),
        count,
        bytes
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(class: &str, count: u64, bytes: u64) -> AllocationSite {
        AllocationSite {
            class: class.to_string(),
            count,
            bytes,
        }
    }

    #[test]
    fn parses_sites_in_class_order() {
        let sites = parse("com.app.Z 2 100\ncom.app.A 1 50\n");
        assert_eq!(
            sites,
            vec![site("com.app.A", 1, 50), site("com.app.Z", 2, 100)]
        );
    }

    #[test]
    fn repeated_classes_are_merged() {
        assert_eq!(
            parse("com.app.Foo 2 100\ncom.app.Foo 3 200\n"),
            vec![site("com.app.Foo", 5, 300)]
        );
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let text = "com.app.Foo 12 4096\n\nnot a site\ncom.app.Bar x 10\ncom.app.Baz 1 2 3\n";
        assert_eq!(parse(text), vec![site("com.app.Foo", 12, 4096)]);
    }

    #[test]
    fn empty_input_yields_no_sites() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n").is_empty());
    }

    #[test]
    fn compare_reports_growth_shrink_and_removal() {
        let before = vec![site("a", 10, 100), site("b", 5, 50), site("gone", 1, 1)];
        let after = vec![site("a", 12, 140), site("b", 3, 30), site("new", 4, 400)];
        assert_eq!(
            compare(&before, &after),
            vec![
                ("a".to_string(), 2, 40),
                ("b".to_string(), -2, -20),
                ("gone".to_string(), -1, -1),
                ("new".to_string(), 4, 400),
            ]
        );
    }

    #[test]
    fn compare_clamps_huge_deltas_instead_of_wrapping() {
        let before = vec![site("a", u64::MAX, u64::MAX)];
        let after = vec![site("a", 0, 0)];
        assert_eq!(
            compare(&before, &after),
            vec![("a".to_string(), i64::MIN, i64::MIN)]
        );
    }

    #[test]
    fn hot_ranks_by_bytes_then_count_then_class() {
        let groups = vec![
            site("small", 9, 10),
            site("big", 1, 100),
            site("tie", 5, 100),
        ];
        // `big` and `tie` share bytes; more objects ranks `tie` first.
        let hot = hot(&groups, 2);
        assert_eq!(hot, vec![&groups[2], &groups[1]]);
    }

    #[test]
    fn hot_limit_is_honoured() {
        let groups = vec![site("a", 1, 3), site("b", 1, 2), site("c", 1, 1)];
        assert_eq!(hot(&groups, 2).len(), 2);
        assert!(hot(&groups, 0).is_empty());
    }

    #[test]
    fn summary_totals_sites_objects_and_bytes() {
        let groups = vec![site("a", 3, 30), site("b", 2, 20)];
        assert_eq!(summary(&groups), "2 site(s), 5 object(s), 50 byte(s)");
        assert_eq!(summary(&[]), "0 site(s), 0 object(s), 0 byte(s)");
    }
}
