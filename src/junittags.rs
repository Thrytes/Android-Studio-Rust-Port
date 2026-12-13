//! JUnit tag filtering for instrumentation runs.
//!
//! JUnit Platform selects tests with `@Tag` annotations, and Gradle forwards
//! that selection through `junit.platform.includeTags`. This module parses a
//! fixture listing of `test @Tag("...")` lines, filters matching cases, builds
//! the Gradle argument, and reports which tests of a selected class stay out
//! because they carry a different tag.
//!
//! Standalone by design: it uses only `std` and no crate-level helpers, so it
//! can be compiled as its own crate root (`rustc --test src/junittags.rs`).

/// Parse `testA @Tag("slow") @Tag("network")` lines into `(test, tags)` pairs.
///
/// Tag values are stored without the annotation wrapper, sorted, and
/// deduplicated so later comparisons do not depend on fixture spelling order.
pub fn parse_tags(text: &str) -> Vec<(String, Vec<String>)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                // Blank lines are layout, not cases.
                return None;
            }
            // The method name is the first token; tags follow it.
            let name_end = line.find(char::is_whitespace).unwrap_or(line.len());
            let name = line[..name_end].to_string();
            let mut rest = &line[name_end..];
            let mut tags: Vec<String> = Vec::new();
            while let Some(start) = rest.find("@Tag(") {
                rest = &rest[start + "@Tag(".len()..];
                // The value is the first quoted string after `@Tag(`.
                let Some(open) = rest.find('"') else { break };
                rest = &rest[open + 1..];
                let Some(close) = rest.find('"') else { break };
                let tag = rest[..close].trim();
                if !tag.is_empty() {
                    tags.push(tag.to_string());
                }
                rest = &rest[close + 1..];
            }
            tags.sort();
            tags.dedup();
            Some((name, tags))
        })
        .collect()
}

/// Test names that carry `tag`, sorted.
pub fn filter(cases: &[(String, Vec<String>)], tag: &str) -> Vec<String> {
    let wanted = bare(tag);
    let mut names: Vec<String> = cases
        .iter()
        .filter(|(_, tags)| tags.iter().any(|t| t == wanted))
        .map(|(name, _)| name.clone())
        .collect();
    names.sort();
    names
}

/// Gradle arguments selecting `tag` for the JUnit Platform.
pub fn gradle_args(tag: &str) -> Vec<String> {
    vec![
        "-P".to_string(),
        format!("junit.platform.includeTags={}", bare(tag)),
    ]
}

/// Tests of a tagged class that stay OUT of the run because they lack `tag`.
///
/// A class is in scope when any of its methods carries `tag`; its remaining
/// methods are listed so the caller can show what the filter excluded.
pub fn class_scope(cases: &[(String, Vec<String>)], tag: &str) -> Vec<String> {
    let wanted = bare(tag);
    let selected: Vec<&str> = cases
        .iter()
        .filter(|(_, tags)| tags.iter().any(|t| t == wanted))
        .map(|(name, _)| class_of(name))
        .collect();
    let mut out: Vec<String> = cases
        .iter()
        .filter(|(name, tags)| {
            selected.contains(&class_of(name)) && !tags.iter().any(|t| t == wanted)
        })
        .map(|(name, _)| name.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Human summary of tag usage, most common tag first.
pub fn summary(cases: &[(String, Vec<String>)]) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (_, tags) in cases {
        for tag in tags {
            match counts.iter_mut().find(|(name, _)| name == tag) {
                Some((_, count)) => *count += 1,
                None => counts.push((tag.clone(), 1)),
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

/// Class part of `pkg.Class.method`, or `""` when the name has no dot.
fn class_of(name: &str) -> &str {
    name.rsplit_once('.').map(|(class, _)| class).unwrap_or("")
}

/// Fixtures may keep the annotation's quotes; callers may pass either form.
fn bare(tag: &str) -> &str {
    tag.trim_matches('"')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cases() -> Vec<(String, Vec<String>)> {
        parse_tags(
            "com.example.FooTest.testA @Tag(\"slow\") @Tag(\"network\")\n\
             com.example.FooTest.testB @Tag(\"network\")\n\
             com.example.BarTest.testC @Tag(\"slow\")\n",
        )
    }

    #[test]
    fn parses_two_cases() {
        let parsed = parse_tags("testA @Tag(\"slow\") @Tag(\"network\")\ntestB @Tag(\"slow\")\n");
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            parsed[0],
            (
                "testA".to_string(),
                vec!["network".to_string(), "slow".to_string()]
            )
        );
        assert_eq!(
            parsed[1],
            ("testB".to_string(), vec!["slow".to_string()])
        );
    }

    #[test]
    fn filters_by_tag() {
        assert_eq!(
            filter(&cases(), "network"),
            vec![
                "com.example.FooTest.testA".to_string(),
                "com.example.FooTest.testB".to_string()
            ]
        );
    }

    #[test]
    fn builds_gradle_args() {
        assert_eq!(
            gradle_args("slow"),
            vec![
                "-P".to_string(),
                "junit.platform.includeTags=slow".to_string()
            ]
        );
    }

    #[test]
    fn class_scope_lists_tests_left_out() {
        // FooTest is in scope through testA; testB carries a different tag.
        assert_eq!(
            class_scope(&cases(), "slow"),
            vec!["com.example.FooTest.testB".to_string()]
        );
    }

    #[test]
    fn class_scope_empty_when_all_same_tag() {
        let all_slow = parse_tags("FooTest.testA @Tag(\"slow\")\nFooTest.testB @Tag(\"slow\")\n");
        assert!(class_scope(&all_slow, "slow").is_empty());
    }

    #[test]
    fn summary_is_sorted_by_count() {
        let mixed = parse_tags(
            "testA @Tag(\"slow\")\ntestB @Tag(\"slow\")\ntestC @Tag(\"network\")\n",
        );
        assert_eq!(summary(&mixed), "3 case(s): slow 2, network 1");
    }

    #[test]
    fn empty_input() {
        assert!(parse_tags("").is_empty());
        assert!(filter(&[], "slow").is_empty());
        assert_eq!(summary(&[]), "0 case(s)");
        assert!(class_scope(&[], "slow").is_empty());
    }
}
