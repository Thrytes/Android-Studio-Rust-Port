//! Per-test durations from a finished run.
//!
//! A test report prints one case per line as `<name> <duration>`, where the
//! duration is milliseconds, for example `testBar 1234`. The Test Results view
//! needs the cases ordered by duration so the slowest ones can be inspected
//! first, plus the total time of the run. Lines whose last token is not a
//! number are skipped instead of failing the whole report.
//!
//! Only the standard library is used, so the module compiles standalone.

/// One test case and how long it took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub name: String,
    pub duration_ms: u64,
}

/// Parse `name duration_ms` lines.
///
/// The name may contain spaces; only the last token must be a millisecond
/// count. Blank lines and `#` comments are ignored.
pub fn parse(text: &str) -> Vec<Case> {
    let mut cases = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some((last, name_tokens)) = tokens.split_last() else {
            continue;
        };
        // A bare number has no case name and is not a case.
        if name_tokens.is_empty() {
            continue;
        }
        let Ok(duration_ms) = last.parse::<u64>() else {
            continue;
        };

        cases.push(Case {
            name: name_tokens.join(" "),
            duration_ms,
        });
    }

    cases
}

/// Cases ordered slowest first.
///
/// Equal durations are ordered by name so the listing is stable between runs
/// instead of depending on the report order.
pub fn sorted(cases: &[Case]) -> Vec<&Case> {
    let mut ordered: Vec<&Case> = cases.iter().collect();
    ordered.sort_by(|a, b| {
        b.duration_ms
            .cmp(&a.duration_ms)
            .then_with(|| a.name.cmp(&b.name))
    });
    ordered
}

/// The `limit` slowest cases; a zero limit returns nothing.
pub fn slowest(cases: &[Case], limit: usize) -> Vec<&Case> {
    sorted(cases).into_iter().take(limit).collect()
}

/// Sum of all case durations, saturating instead of overflowing.
pub fn total(cases: &[Case]) -> u64 {
    cases
        .iter()
        .fold(0u64, |sum, case| sum.saturating_add(case.duration_ms))
}

/// Header line: case count, total time and the slowest case.
pub fn summary(cases: &[Case]) -> String {
    let total = total(cases);
    match sorted(cases).first() {
        Some(slowest) => format!(
            "{} case(s), {} ms total, slowest {} ({} ms)",
            cases.len(),
            total,
            slowest.name,
            slowest.duration_ms
        ),
        None => "0 case(s), 0 ms total".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "\
# durations in ms
testFast 12
testSlow 3000
testMid 500
testSlow 3000
";

    #[test]
    fn parses_name_and_duration() {
        let cases = parse("testBar 1234");

        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].name, "testBar");
        assert_eq!(cases[0].duration_ms, 1234);
    }

    #[test]
    fn keeps_spaces_in_name() {
        let cases = parse("renders large list 42");

        assert_eq!(cases[0].name, "renders large list");
        assert_eq!(cases[0].duration_ms, 42);
    }

    #[test]
    fn skips_malformed_lines() {
        let cases = parse("testA 10\nnot a duration\ntestB\n999\n");

        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].name, "testA");
    }

    #[test]
    fn sorted_is_descending() {
        let cases = parse(REPORT);
        let names: Vec<&str> = sorted(&cases)
            .iter()
            .map(|case| case.name.as_str())
            .collect();

        assert_eq!(names, vec!["testSlow", "testSlow", "testMid", "testFast"]);
    }

    #[test]
    fn slowest_takes_a_prefix() {
        let cases = parse(REPORT);
        let picked = slowest(&cases, 2);

        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].duration_ms, 3000);
        assert_eq!(picked[1].duration_ms, 3000);
        assert!(slowest(&cases, 0).is_empty());
    }

    #[test]
    fn total_sums_all_cases() {
        let cases = parse(REPORT);

        assert_eq!(total(&cases), 6512);
        assert_eq!(total(&[]), 0);
    }

    #[test]
    fn summary_reports_slowest() {
        let cases = parse(REPORT);

        assert_eq!(
            summary(&cases),
            "4 case(s), 6512 ms total, slowest testSlow (3000 ms)"
        );
        assert_eq!(summary(&[]), "0 case(s), 0 ms total");
    }
}
