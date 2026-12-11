//! Gradle/Maven dependency version ranges.
//!
//! A dependency declaration is not always one version: Gradle also accepts
//! Maven-style intervals (`[1.0,2.0)`), prefixes (`1.+`) and dynamic selectors
//! (`latest.release`). This module parses those forms and decides whether a
//! concrete version fits. Versions are compared numerically, segment by
//! segment, because build tools treat missing components as zero
//! (`1.2 == 1.2.0`).

use std::cmp::Ordering;

/// One dependency version constraint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Range {
    /// A single version, or the original text when range syntax was invalid.
    Exact(String),
    /// A Maven-style interval. `None` means that bound is open-ended.
    Interval {
        min: Option<String>,
        max: Option<String>,
        include_min: bool,
        include_max: bool,
    },
    /// A `1.+` style prefix. The stored text keeps its trailing dot.
    Prefix(String),
    /// `latest.release` or `latest.integration`; the repository resolves it.
    Dynamic(String),
}

/// Parse a Gradle/Maven version range.
///
/// Plain versions are exact, brackets form intervals, a trailing `.+` is a
/// prefix and the two `latest.*` selectors stay dynamic. Invalid range syntax
/// is deliberately kept as an exact string: the build tool reports it against
/// the original declaration, so preserving the text makes diagnostics useful.
pub fn parse(text: &str) -> Range {
    let text = text.trim();

    if text == "latest.release" || text == "latest.integration" {
        return Range::Dynamic(text.to_string());
    }

    if let Some(prefix) = text.strip_suffix(".+") {
        if !prefix.is_empty() {
            // Keep the dot so accepts() can use a plain starts_with check.
            return Range::Prefix(format!("{prefix}."));
        }
    }

    if let Some(range) = parse_interval(text) {
        return range;
    }

    Range::Exact(text.to_string())
}

/// Parse the bracketed interval form, or return `None` for malformed syntax.
fn parse_interval(text: &str) -> Option<Range> {
    let mut chars = text.chars();
    let open = chars.next()?;
    let close = chars.next_back()?;
    if !matches!(open, '[' | '(') || !matches!(close, ']' | ')') {
        return None;
    }

    // Both delimiters are ASCII, so these byte offsets are character boundaries.
    let inner = &text[1..text.len() - 1];
    let (min, max) = inner.split_once(',')?;
    // More than one comma is not a Maven interval.
    if max.contains(',') {
        return None;
    }

    Some(Range::Interval {
        min: nonempty(min),
        max: nonempty(max),
        include_min: open == '[',
        include_max: close == ']',
    })
}

/// Trim a bound and turn an empty one into an open end.
fn nonempty(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// True when `version` satisfies `range`.
pub fn accepts(range: &Range, version: &str) -> bool {
    match range {
        Range::Exact(expected) => {
            // The exact declaration fixes how many segments must match; extra
            // version segments are ignored, missing ones are zero.
            let expected = numeric_segments(expected);
            let actual = numeric_segments(version);
            expected.iter().enumerate().all(|(index, segment)| {
                actual.get(index).copied().unwrap_or(0) == *segment
            })
        }
        Range::Interval {
            min,
            max,
            include_min,
            include_max,
        } => {
            let above_min = match min {
                Some(min) => match compare_numeric(version, min) {
                    Ordering::Greater => true,
                    Ordering::Equal => *include_min,
                    Ordering::Less => false,
                },
                None => true,
            };
            let below_max = match max {
                Some(max) => match compare_numeric(version, max) {
                    Ordering::Less => true,
                    Ordering::Equal => *include_max,
                    Ordering::Greater => false,
                },
                None => true,
            };
            above_min && below_max
        }
        Range::Prefix(prefix) => version.trim().starts_with(prefix),
        // A dynamic selector names a repository lookup, not a version shape.
        Range::Dynamic(_) => true,
    }
}

/// Human-readable form of a range, using comparison operators.
pub fn describe(range: &Range) -> String {
    match range {
        Range::Exact(version) => format!("= {version}"),
        Range::Interval {
            min,
            max,
            include_min,
            include_max,
        } => {
            let mut parts = Vec::new();
            if let Some(min) = min {
                parts.push(format!(
                    "{} {min}",
                    if *include_min { ">=" } else { ">" }
                ));
            }
            if let Some(max) = max {
                parts.push(format!(
                    "{} {max}",
                    if *include_max { "<=" } else { "<" }
                ));
            }
            if parts.is_empty() {
                "any version".to_string()
            } else {
                parts.join(", ")
            }
        }
        Range::Prefix(prefix) => format!("{prefix}*"),
        Range::Dynamic(selector) => selector.clone(),
    }
}

/// Split a version into numeric segments. Non-numeric segments count as zero,
/// matching the build tools' treatment of qualifiers for range bounds.
fn numeric_segments(text: &str) -> Vec<u64> {
    text.split(['.', '-'])
        .map(|part| part.trim().parse::<u64>().unwrap_or(0))
        .collect()
}

/// Compare two versions numerically, padding the shorter one with zeroes.
fn compare_numeric(a: &str, b: &str) -> Ordering {
    let a = numeric_segments(a);
    let b = numeric_segments(b);
    let len = a.len().max(b.len());

    for index in 0..len {
        let left = a.get(index).copied().unwrap_or(0);
        let right = b.get(index).copied().unwrap_or(0);
        match left.cmp(&right) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interval(
        min: Option<&str>,
        max: Option<&str>,
        include_min: bool,
        include_max: bool,
    ) -> Range {
        Range::Interval {
            min: min.map(str::to_string),
            max: max.map(str::to_string),
            include_min,
            include_max,
        }
    }

    #[test]
    fn parses_exact_version() {
        assert_eq!(parse("1.2.3"), Range::Exact("1.2.3".to_string()));
        assert_eq!(parse("  1.2.3  "), Range::Exact("1.2.3".to_string()));
    }

    #[test]
    fn parses_all_interval_delimiters() {
        assert_eq!(
            parse("[1.0,2.0)"),
            interval(Some("1.0"), Some("2.0"), true, false)
        );
        assert_eq!(
            parse("(1.0,2.0]"),
            interval(Some("1.0"), Some("2.0"), false, true)
        );
        assert_eq!(
            parse("[1.0,2.0]"),
            interval(Some("1.0"), Some("2.0"), true, true)
        );
        assert_eq!(
            parse("(1.0,2.0)"),
            interval(Some("1.0"), Some("2.0"), false, false)
        );
    }

    #[test]
    fn parses_open_ended_intervals() {
        assert_eq!(parse("[1.0,)"), interval(Some("1.0"), None, true, false));
        assert_eq!(parse("(,2.0]"), interval(None, Some("2.0"), false, true));
        assert_eq!(parse("(,)"), interval(None, None, false, false));
    }

    #[test]
    fn parses_prefix() {
        assert_eq!(parse("1.+"), Range::Prefix("1.".to_string()));
        assert_eq!(parse("1.2.+"), Range::Prefix("1.2.".to_string()));
    }

    #[test]
    fn parses_dynamic_selectors() {
        assert_eq!(
            parse("latest.release"),
            Range::Dynamic("latest.release".to_string())
        );
        assert_eq!(
            parse("latest.integration"),
            Range::Dynamic("latest.integration".to_string())
        );
    }

    #[test]
    fn malformed_ranges_fall_back_to_exact() {
        for text in [
            "[1.0,2.0",
            "1.0,2.0)",
            "[1.0]",
            "[1.0,2.0,3.0)",
            "[]",
        ] {
            assert_eq!(parse(text), Range::Exact(text.to_string()), "{text}");
        }
    }

    #[test]
    fn interval_inclusivity_at_bounds() {
        let closed = parse("[1.0,2.0]");
        assert!(accepts(&closed, "1.0"));
        assert!(accepts(&closed, "2.0"));
        assert!(accepts(&closed, "1.5"));
        assert!(!accepts(&closed, "0.9"));
        assert!(!accepts(&closed, "2.0.1"));

        let max_exclusive = parse("[1.0,2.0)");
        assert!(accepts(&max_exclusive, "1.0"));
        assert!(!accepts(&max_exclusive, "2.0"));
        assert!(!accepts(&max_exclusive, "2.0.1"));

        let min_exclusive = parse("(1.0,2.0]");
        assert!(!accepts(&min_exclusive, "1.0"));
        assert!(accepts(&min_exclusive, "2.0"));

        let open = parse("(1.0,2.0)");
        assert!(!accepts(&open, "1.0"));
        assert!(!accepts(&open, "2.0"));
        assert!(accepts(&open, "1.5"));
    }

    #[test]
    fn open_ended_intervals_only_check_the_present_bound() {
        assert!(accepts(&parse("[1.0,)"), "99.0"));
        assert!(!accepts(&parse("[1.0,)"), "0.9"));
        assert!(accepts(&parse("(,2.0]"), "0.1"));
        assert!(!accepts(&parse("(,2.0]"), "2.1"));
        assert!(accepts(&parse("(,)"), "anything"));
    }

    #[test]
    fn prefix_accepts_dotted_major_and_anything_after_it() {
        let range = parse("1.+");
        assert!(accepts(&range, "1.0"));
        assert!(accepts(&range, "1.9.3"));
        assert!(!accepts(&range, "2.0"));
    }

    #[test]
    fn dynamic_accepts_everything() {
        assert!(accepts(&parse("latest.release"), "1.2.3"));
        assert!(accepts(&parse("latest.integration"), "not-a-version"));
    }

    #[test]
    fn exact_matches_only_the_numeric_prefix_it_names() {
        let range = parse("1.2.3");
        assert!(accepts(&range, "1.2.3"));
        assert!(accepts(&range, "1.2.3.4"));
        assert!(!accepts(&range, "1.2.4"));

        // Missing segments are zero, so 1.2 == 1.2.0.
        let short = parse("1.2");
        assert!(accepts(&short, "1.2"));
        assert!(accepts(&short, "1.2.0"));
        assert!(accepts(&short, "1.2.9"));
        assert!(!accepts(&short, "1.3"));
    }

    #[test]
    fn numeric_segments_compare_by_value_not_text() {
        // 10 > 9 even though "10" sorts before "9" as text.
        assert!(accepts(&parse("[1.9,2.0)"), "1.10"));
        assert!(accepts(&parse("[1.0,1.10]"), "1.9"));
        assert!(!accepts(&parse("[1.0,1.10]"), "1.11"));
        assert!(accepts(&parse("[1.0,2.0]"), "1"));
        assert!(accepts(&parse("[1.0,2.0]"), "2"));
        assert!(!accepts(&parse("[1.0,2.0]"), "2.0.0.1"));
    }

    #[test]
    fn describes_ranges_as_comparisons() {
        assert_eq!(describe(&parse("[1.0,2.0)")), ">= 1.0, < 2.0");
        assert_eq!(describe(&parse("[1.0,2.0]")), ">= 1.0, <= 2.0");
        assert_eq!(describe(&parse("(1.0,2.0)")), "> 1.0, < 2.0");
        assert_eq!(describe(&parse("[1.0,)")), ">= 1.0");
        assert_eq!(describe(&parse("(,2.0]")), "<= 2.0");
        assert_eq!(describe(&parse("(,)")), "any version");
        assert_eq!(describe(&parse("1.+")), "1.*");
        assert_eq!(describe(&parse("latest.release")), "latest.release");
        assert_eq!(describe(&parse("1.2.3")), "= 1.2.3");
    }
}
