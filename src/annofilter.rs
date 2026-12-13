//! Keep instrumentation cases that carry a fixture annotation.
//!
//! Android's instrumentation runner accepts an `annotation` argument that
//! restricts a run to tests marked with one annotation. This module reads a
//! case list where each line is `testName @Annotation, @Other`, and can filter
//! the list, count matches, build the runner argument, and summarize which
//! annotations the fixture uses.
//!
//! Standalone by design: it uses only `std` and no crate-level helpers, so it
//! can be compiled as its own crate root (`rustc --test src/annofilter.rs`).

/// Parse `testA @SmallTest, @Fast` lines into `(test, annotations)` pairs.
///
/// Annotation names are stored without their leading `@`, sorted, and
/// deduplicated so later comparisons do not depend on fixture spelling order.
pub fn parse(text: &str) -> Vec<(String, Vec<String>)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                // Blank lines are layout, not cases.
                return None;
            }
            let mut parts = line.split_whitespace();
            let name = parts.next()?.to_string();
            let mut annotations: Vec<String> = parts
                .flat_map(|part| part.split(','))
                .map(|annotation| annotation.trim().trim_start_matches('@'))
                .filter(|annotation| !annotation.is_empty())
                .map(str::to_string)
                .collect();
            annotations.sort();
            annotations.dedup();
            Some((name, annotations))
        })
        .collect()
}

/// Test names that carry `annotation`, sorted.
pub fn filter(cases: &[(String, Vec<String>)], annotation: &str) -> Vec<String> {
    // Fixture lists drop the `@`, but callers may still pass it; accept both.
    let wanted = annotation.trim_start_matches('@');
    let mut names: Vec<String> = cases
        .iter()
        .filter(|(_, annotations)| annotations.iter().any(|a| a == wanted))
        .map(|(name, _)| name.clone())
        .collect();
    names.sort();
    names
}

/// Instrumentation runner argument selecting `annotation`.
pub fn command(annotation: &str) -> String {
    // The runner expects the bare annotation name, so strip any fixture `@`.
    format!(
        "-P android.testInstrumentationRunnerArguments.annotation={}",
        annotation.trim_start_matches('@')
    )
}

/// Number of cases carrying `annotation`.
pub fn count(cases: &[(String, Vec<String>)], annotation: &str) -> usize {
    filter(cases, annotation).len()
}

/// Human summary of annotation usage, most common annotation first.
pub fn summary(cases: &[(String, Vec<String>)]) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (_, annotations) in cases {
        for annotation in annotations {
            match counts.iter_mut().find(|(name, _)| name == annotation) {
                Some((_, count)) => *count += 1,
                None => counts.push((annotation.clone(), 1)),
            }
        }
    }
    // Count descending; name ascending keeps equal counts stable.
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let total = cases.len();
    if counts.is_empty() {
        return format!("{total} case(s)");
    }
    let detail = counts
        .iter()
        .map(|(name, count)| format!("{name} {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{total} case(s): {detail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cases() -> Vec<(String, Vec<String>)> {
        parse("testA @SmallTest, @Fast\ntestB @SmallTest\ntestC\n")
    }

    #[test]
    fn parses_two_cases() {
        let parsed = parse("testA @SmallTest, @Fast\ntestB @SmallTest\n");
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            parsed[0],
            (
                "testA".to_string(),
                vec!["Fast".to_string(), "SmallTest".to_string()]
            )
        );
        assert_eq!(
            parsed[1],
            ("testB".to_string(), vec!["SmallTest".to_string()])
        );
    }

    #[test]
    fn filters_by_annotation() {
        assert_eq!(
            filter(&cases(), "SmallTest"),
            vec!["testA".to_string(), "testB".to_string()]
        );
        assert_eq!(filter(&cases(), "Fast"), vec!["testA".to_string()]);
        assert!(filter(&cases(), "Missing").is_empty());
    }

    #[test]
    fn counts_matches() {
        assert_eq!(count(&cases(), "SmallTest"), 2);
        assert_eq!(count(&cases(), "Fast"), 1);
        assert_eq!(count(&cases(), "Missing"), 0);
    }

    #[test]
    fn builds_runner_command() {
        assert_eq!(
            command("SmallTest"),
            "-P android.testInstrumentationRunnerArguments.annotation=SmallTest"
        );
    }

    #[test]
    fn summarizes_by_count_desc() {
        assert_eq!(summary(&cases()), "3 case(s): SmallTest 2, Fast 1");

        // Alphabetical order must not win over a higher count.
        let skewed = parse("t1 @Zeta\nt2 @Alpha\nt3 @Alpha\n");
        assert_eq!(summary(&skewed), "3 case(s): Alpha 2, Zeta 1");
    }

    #[test]
    fn handles_empty_input() {
        assert!(parse("").is_empty());

        let empty: Vec<(String, Vec<String>)> = Vec::new();
        assert!(filter(&empty, "SmallTest").is_empty());
        assert_eq!(count(&empty, "SmallTest"), 0);
        assert_eq!(summary(&empty), "0 case(s)");
    }

    #[test]
    fn dedupes_annotations() {
        let parsed = parse("testD @Fast, @Fast, @SmallTest, @Fast\n");
        assert_eq!(
            parsed[0].1,
            vec!["Fast".to_string(), "SmallTest".to_string()]
        );
    }
}
