//! DEX method counts, the numbers behind the 64K method limit.
//!
//! Android counts method references per DEX file, and a single DEX cannot hold
//! more than 65,536 of them; past that an app has to split into multiple DEX
//! files (multidex). This module parses `dexcount`-style output
//! (`classes.dex 1200 4500`), aggregates defined and referenced totals, and
//! answers the two questions the IDE asks: how much room is left, and does the
//! app need multidex. Everything is std only and saturates instead of panicking
//! on absurd inputs.

/// Per-DEX method reference limit enforced by the Android toolchain.
pub const DEFAULT_LIMIT: u32 = 65_536;

/// Method totals for one DEX file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DexCount {
    /// DEX file name, e.g. `classes.dex`.
    pub dex: String,
    /// Methods defined in this DEX.
    pub defined: u32,
    /// Methods referenced from this DEX.
    pub referenced: u32,
}

/// Parse one `name defined referenced` line, or `None` when it is not that shape.
fn parse_line(line: &str) -> Option<DexCount> {
    let mut fields = line.split_whitespace();
    let dex = fields.next()?;
    let defined = parse_number(fields.next()?)?;
    let referenced = parse_number(fields.next()?)?;
    // A fourth field means this is not a count line; skip it rather than guess.
    if fields.next().is_some() {
        return None;
    }
    Some(DexCount {
        dex: dex.to_string(),
        defined,
        referenced,
    })
}

/// Parse a decimal with optional thousands separators (`1,200`).
fn parse_number(token: &str) -> Option<u32> {
    // Commas are grouping only; strip them and let `u32` reject anything else.
    let digits: String = token.chars().filter(|c| *c != ',').collect();
    digits.parse().ok()
}

/// Parse all valid count lines from `text`, sorted by DEX name.
///
/// Malformed lines are skipped so a partially understood report still yields
/// the counts it did contain.
pub fn parse(text: &str) -> Vec<DexCount> {
    let mut counts: Vec<DexCount> = text.lines().filter_map(parse_line).collect();
    // Stable sort keeps repeated names in their original order.
    counts.sort_by(|a, b| a.dex.cmp(&b.dex));
    counts
}

/// Defined plus referenced methods for one DEX, saturating at `u32::MAX`.
pub fn count_of(count: &DexCount) -> u32 {
    count.defined.saturating_add(count.referenced)
}

/// Whether this DEX is over `limit` methods.
pub fn exceeds_limit(count: &DexCount, limit: u32) -> bool {
    count_of(count) > limit
}

/// Methods left before `limit` is reached; zero once it is exceeded.
pub fn headroom(count: &DexCount, limit: u32) -> u32 {
    limit.saturating_sub(count_of(count))
}

/// Sum of defined and referenced methods across all DEX files.
pub fn total(counts: &[DexCount]) -> (u32, u32) {
    counts.iter().fold((0, 0), |(defined, referenced), count| {
        (
            defined.saturating_add(count.defined),
            referenced.saturating_add(count.referenced),
        )
    })
}

/// Whether any DEX is over `limit`, i.e. the app must be multidex.
pub fn needs_multidex(counts: &[DexCount], limit: u32) -> bool {
    counts.iter().any(|count| exceeds_limit(count, limit))
}

/// One DEX as shown in the inspector table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub dex: String,
    pub defined: u32,
    pub referenced: u32,
    /// Defined plus referenced, what the 64K limit constrains.
    pub combined: u32,
    /// Room left before `limit`; zero once it is exceeded.
    pub headroom: u32,
    pub over_limit: bool,
}

/// Everything the DEX inspector shows for one parsed report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub rows: Vec<Row>,
    pub defined: u32,
    pub referenced: u32,
    pub needs_multidex: bool,
    pub summary: String,
}

/// Build the inspector report for `counts` against `limit`.
pub fn report(counts: &[DexCount], limit: u32) -> Report {
    let (defined, referenced) = total(counts);
    Report {
        rows: counts
            .iter()
            .map(|count| Row {
                dex: count.dex.clone(),
                defined: count.defined,
                referenced: count.referenced,
                combined: count_of(count),
                headroom: headroom(count, limit),
                over_limit: exceeds_limit(count, limit),
            })
            .collect(),
        defined,
        referenced,
        needs_multidex: needs_multidex(counts, limit),
        summary: summary(counts),
    }
}

/// One-line status for a details pane or status bar.
pub fn summary(counts: &[DexCount]) -> String {
    let (defined, referenced) = total(counts);
    // The combined figure is what the per-DEX limit actually constrains.
    let combined = defined.saturating_add(referenced);
    format!(
        "{} dex, {} defined, {} referenced ({} / {} per dex limit)",
        counts.len(),
        defined,
        referenced,
        combined,
        DEFAULT_LIMIT
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dex(name: &str, defined: u32, referenced: u32) -> DexCount {
        DexCount {
            dex: name.to_string(),
            defined,
            referenced,
        }
    }

    #[test]
    fn parses_two_lines() {
        let counts = parse("classes.dex 1200 4500\nclasses2.dex 800 2300");
        assert_eq!(
            counts,
            vec![
                dex("classes.dex", 1200, 4500),
                dex("classes2.dex", 800, 2300)
            ]
        );
    }

    #[test]
    fn accepts_comma_grouping() {
        let counts = parse("classes.dex 1,200 4,500");
        assert_eq!(counts, vec![dex("classes.dex", 1200, 4500)]);
    }

    #[test]
    fn skips_malformed_lines() {
        let counts = parse(
            "classes.dex 1200 4500\n\
             classes2.dex 1200\n\
             classes3.dex nope 4500\n\
             classes4.dex 1200 4500 extra\n\
             \n\
               ",
        );
        assert_eq!(counts, vec![dex("classes.dex", 1200, 4500)]);
    }

    #[test]
    fn sorts_by_dex_name() {
        let counts = parse("classes3.dex 3 3\nclasses.dex 1 1\nclasses2.dex 2 2");
        let names: Vec<&str> = counts.iter().map(|c| c.dex.as_str()).collect();
        assert_eq!(names, ["classes.dex", "classes2.dex", "classes3.dex"]);
    }

    #[test]
    fn count_of_adds_defined_and_referenced() {
        assert_eq!(count_of(&dex("classes.dex", 1000, 2000)), 3000);
        // Saturation instead of overflow.
        assert_eq!(count_of(&dex("classes.dex", u32::MAX, 1)), u32::MAX);
    }

    #[test]
    fn exceeds_limit_is_strictly_over() {
        assert!(exceeds_limit(
            &dex("classes.dex", 60_000, 6_000),
            DEFAULT_LIMIT
        ));
        assert!(!exceeds_limit(
            &dex("classes.dex", 60_000, 5_536),
            DEFAULT_LIMIT
        ));
    }

    #[test]
    fn headroom_counts_down_to_zero() {
        assert_eq!(
            headroom(&dex("classes.dex", 1000, 4536), DEFAULT_LIMIT),
            60_000
        );
        assert_eq!(headroom(&dex("classes.dex", 65_536, 0), DEFAULT_LIMIT), 0);
        // Over the limit clamps at zero rather than wrapping.
        assert_eq!(headroom(&dex("classes.dex", 65_536, 1), DEFAULT_LIMIT), 0);
    }

    #[test]
    fn total_sums_each_column_with_saturation() {
        let counts = [
            dex("classes.dex", 1000, 2000),
            dex("classes2.dex", 500, 700),
        ];
        assert_eq!(total(&counts), (1500, 2700));
        let huge = [dex("a.dex", u32::MAX, 1), dex("b.dex", 5, u32::MAX)];
        assert_eq!(total(&huge), (u32::MAX, u32::MAX));
    }

    #[test]
    fn needs_multidex_when_any_dex_exceeds() {
        let over = [
            dex("classes.dex", 1000, 1000),
            dex("classes2.dex", 60_000, 6_000),
        ];
        assert!(needs_multidex(&over, DEFAULT_LIMIT));
    }

    #[test]
    fn needs_multidex_false_when_all_fit() {
        let fits = [
            dex("classes.dex", 1000, 1000),
            dex("classes2.dex", 60_000, 5_536),
        ];
        assert!(!needs_multidex(&fits, DEFAULT_LIMIT));
    }

    #[test]
    fn summary_shows_totals_and_limit() {
        let counts = [
            dex("classes.dex", 5000, 20_000),
            dex("classes2.dex", 10_000, 40_000),
        ];
        assert_eq!(
            summary(&counts),
            "2 dex, 15000 defined, 60000 referenced (75000 / 65536 per dex limit)"
        );
    }

    #[test]
    fn empty_input_is_empty() {
        assert!(parse("").is_empty());
        assert_eq!(total(&[]), (0, 0));
        assert!(!needs_multidex(&[], DEFAULT_LIMIT));
        assert_eq!(
            summary(&[]),
            "0 dex, 0 defined, 0 referenced (0 / 65536 per dex limit)"
        );
    }

    #[test]
    fn report_fills_each_row_and_the_totals() {
        let counts = [
            dex("classes.dex", 1000, 2000),
            dex("classes2.dex", 40_000, 30_000),
        ];
        let report = report(&counts, DEFAULT_LIMIT);
        assert_eq!(report.rows.len(), 2);
        assert_eq!(report.rows[0].combined, 3000);
        assert_eq!(report.rows[0].headroom, DEFAULT_LIMIT - 3000);
        assert!(!report.rows[0].over_limit);
        assert_eq!(report.rows[1].combined, 70_000);
        assert_eq!(report.rows[1].headroom, 0);
        assert!(report.rows[1].over_limit);
        assert_eq!(report.defined, 41_000);
        assert_eq!(report.referenced, 32_000);
        assert!(report.needs_multidex);
        assert_eq!(report.summary, summary(&counts));
    }

    #[test]
    fn report_with_a_custom_limit_and_empty_input() {
        let counts = [dex("classes.dex", 80, 20)];
        assert!(!report(&counts, 100).needs_multidex);
        assert!(report(&counts, 99).needs_multidex);
        let empty = report(&[], DEFAULT_LIMIT);
        assert!(empty.rows.is_empty());
        assert!(!empty.needs_multidex);
        assert_eq!(empty.defined, 0);
    }
}
