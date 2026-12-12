//! Rerun failed tests: execute only the identities that failed in a run.
//!
//! A test report lists every case in document order and may repeat an identity
//! (parameterized cases, retries, the same class in several modules). Gradle's
//! `--tests` filter takes one fully qualified method at a time, so this module
//! normalizes every failure set to a sorted, deduplicated list before it is
//! shown in a summary or passed to Gradle.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/rerunfailed.rs`).

/// One failed test identity: class and method, without outcome or message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedTest {
    pub class: String,
    pub method: String,
}

/// Keep failed results only, deduplicated and sorted by class then method.
pub fn from_results(results: &[(String, String, bool)]) -> Vec<FailedTest> {
    let mut failed: Vec<FailedTest> = results
        .iter()
        .filter(|(_, _, passed)| !passed)
        .map(|(class, method, _)| FailedTest {
            class: class.clone(),
            method: method.clone(),
        })
        .collect();
    normalize(&mut failed);
    failed
}

/// Gradle arguments that rerun exactly the given identities.
///
/// The task comes first, then one `--tests <class>.<method>` pair per
/// identity. Gradle reads the filter as two tokens, so they stay separate.
pub fn gradle_args(failed: &[FailedTest], module: &str, variant: &str) -> Vec<String> {
    let mut sorted = failed.to_vec();
    normalize(&mut sorted);

    let mut args = vec![rerun_task(module, variant)];
    for test in &sorted {
        args.push("--tests".to_string());
        args.push(format!("{}.{}", test.class, test.method));
    }
    args
}

/// Union of an earlier failure set and the failures of the latest run.
///
/// Rerunning grows the set: a test that failed before and passes now is still
/// worth listing until the user clears the run, while new failures must join it.
pub fn merge_new_failures(
    previous: &[FailedTest],
    current: &[(String, String, bool)],
) -> Vec<FailedTest> {
    let mut merged = previous.to_vec();
    merged.extend(from_results(current));
    normalize(&mut merged);
    merged
}

/// One-line summary, e.g.
/// `3 failed test(s): com.app.BarTest.testC, com.app.FooTest.testA`.
pub fn summary(failed: &[FailedTest]) -> String {
    let mut sorted = failed.to_vec();
    normalize(&mut sorted);

    let mut text = format!("{} failed test(s):", sorted.len());
    for test in &sorted {
        text.push(' ');
        text.push_str(&test.class);
        text.push('.');
        text.push_str(&test.method);
        // Every entry is followed by a comma except the last one.
        if test != sorted.last().expect("list is non-empty inside the loop") {
            text.push(',');
        }
    }
    text
}

/// Whether there is nothing to rerun.
pub fn is_empty(failed: &[FailedTest]) -> bool {
    failed.is_empty()
}

/// Gradle task for the unit tests of one module and variant, e.g.
/// `:app:testDebugUnitTest`.
pub fn rerun_task(module: &str, variant: &str) -> String {
    // Callers pass both `app` and `:app`; normalize to exactly one colon.
    let module = module.trim().trim_matches(':');
    let module = if module.is_empty() { "app" } else { module };
    // An empty variant would produce `testUnitTest`, which is not a task.
    let variant = if variant.trim().is_empty() {
        "debug".to_string()
    } else {
        capitalize(variant.trim())
    };
    format!(":{module}:test{variant}UnitTest")
}

/// Uppercase the first character of a variant name (`debug` -> `Debug`).
///
/// AGP keeps the rest of a flavour name (`freeDebug` -> `FreeDebug`) when it
/// builds the task name, so only the first character changes.
fn capitalize(variant: &str) -> String {
    let mut chars = variant.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Sort by class then method and drop duplicate identities in place.
fn normalize(failed: &mut Vec<FailedTest>) {
    failed.sort_by(|a, b| (&a.class, &a.method).cmp(&(&b.class, &b.method)));
    failed.dedup();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(class: &str, method: &str, passed: bool) -> (String, String, bool) {
        (class.to_string(), method.to_string(), passed)
    }

    fn failed(class: &str, method: &str) -> FailedTest {
        FailedTest {
            class: class.to_string(),
            method: method.to_string(),
        }
    }

    #[test]
    fn from_results_keeps_failed_dedupes_and_sorts() {
        let results = vec![
            result("com.app.FooTest", "testB", false),
            result("com.app.FooTest", "testA", true),
            result("com.app.BarTest", "testC", false),
            result("com.app.FooTest", "testB", false),
        ];

        assert_eq!(
            from_results(&results),
            vec![
                failed("com.app.BarTest", "testC"),
                failed("com.app.FooTest", "testB"),
            ]
        );
    }

    #[test]
    fn from_results_all_passed_is_empty() {
        let results = vec![
            result("com.app.FooTest", "testA", true),
            result("com.app.BarTest", "testB", true),
        ];

        assert!(from_results(&results).is_empty());
    }

    #[test]
    fn gradle_args_has_task_then_sorted_filters() {
        let failures = vec![
            failed("com.app.FooTest", "testB"),
            failed("com.app.BarTest", "testC"),
            failed("com.app.FooTest", "testB"),
        ];

        assert_eq!(
            gradle_args(&failures, "app", "debug"),
            vec![
                ":app:testDebugUnitTest",
                "--tests",
                "com.app.BarTest.testC",
                "--tests",
                "com.app.FooTest.testB",
            ]
        );
    }

    #[test]
    fn merge_unions_previous_and_current() {
        let previous = vec![failed("com.app.FooTest", "testA")];
        let current = vec![
            result("com.app.FooTest", "testA", false),
            result("com.app.BarTest", "testC", false),
            result("com.app.BarTest", "testC", false),
            result("com.app.BarTest", "testD", true),
        ];

        assert_eq!(
            merge_new_failures(&previous, &current),
            vec![
                failed("com.app.BarTest", "testC"),
                failed("com.app.FooTest", "testA"),
            ]
        );
    }

    #[test]
    fn summary_lists_sorted_identities() {
        let failures = vec![
            failed("com.app.FooTest", "testB"),
            failed("com.app.BarTest", "testC"),
            failed("com.app.FooTest", "testA"),
        ];

        assert_eq!(
            summary(&failures),
            "3 failed test(s): com.app.BarTest.testC, com.app.FooTest.testA, com.app.FooTest.testB"
        );
    }

    #[test]
    fn summary_without_failures_has_no_list() {
        assert_eq!(summary(&[]), "0 failed test(s):");
    }

    #[test]
    fn is_empty_only_when_nothing_failed() {
        assert!(is_empty(&[]));
        assert!(!is_empty(&[failed("com.app.FooTest", "testA")]));
    }

    #[test]
    fn rerun_task_uses_module_and_variant() {
        assert_eq!(rerun_task("app", "debug"), ":app:testDebugUnitTest");
        assert_eq!(
            rerun_task("feature", "freeDebug"),
            ":feature:testFreeDebugUnitTest"
        );
    }

    #[test]
    fn leading_colon_in_module_is_not_doubled() {
        assert_eq!(rerun_task(":app", "debug"), ":app:testDebugUnitTest");
        assert_eq!(
            gradle_args(&[failed("com.app.FooTest", "testA")], ":app", "debug")[0],
            ":app:testDebugUnitTest"
        );
    }
}
