//! Local JVM test runner selectors (parity item RS-221).
//!
//! A run configuration in the IDE is written as one compact line, e.g.
//! `app:debug com.app.FooTest#testBar`. Gradle needs that same intent split
//! into a task path, a `--tests` filter and an output directory; keeping the
//! translation here means the run button, rerun and the results view agree.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/testrunner.rs`).

/// One local JVM test target: module, variant, class and optional method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestSelector {
    pub module: String,
    pub variant: String,
    pub class: String,
    pub method: Option<String>,
}

/// Parse a run configuration line.
///
/// Accepted forms:
/// - `app:debug com.app.FooTest#testBar`
/// - `app:debug com.app.FooTest`
/// - `:app:debug com.app.FooTest`
/// - `app com.app.FooTest` (variant defaults to `debug`)
pub fn parse_selector(text: &str) -> Option<TestSelector> {
    let mut parts = text.split_whitespace();
    let target = parts.next()?;
    let test = parts.next()?;
    // Exactly one module/variant part and one test identity; anything else is
    // a half-edited run configuration, not a selector.
    if parts.next().is_some() {
        return None;
    }

    // The leading colon is Gradle's project-path marker, not part of the
    // module name; `:app:debug` and `app:debug` name the same module.
    let target = target.strip_prefix(':').unwrap_or(target);
    let (module, variant) = match target.split_once(':') {
        Some((module, variant)) => (module, variant),
        // The IDE omits the variant when the run configuration uses the
        // project default, which is the debug variant for local tests.
        None => (target, "debug"),
    };
    if module.is_empty()
        || variant.is_empty()
        || module.contains(':')
        || variant.contains(':')
    {
        return None;
    }

    let (class, method) = match test.split_once('#') {
        Some((class, method)) => (class, Some(method)),
        None => (test, None),
    };
    if class.is_empty() {
        return None;
    }
    // `FooTest#` and `FooTest#bar#baz` are typos, not method names.
    if matches!(method, Some(method) if method.is_empty() || method.contains('#')) {
        return None;
    }

    Some(TestSelector {
        module: module.to_string(),
        variant: variant.to_string(),
        class: class.to_string(),
        method: method.map(str::to_string),
    })
}

/// Module name without Gradle's leading colon.
///
/// Parsing normally strips it already; trimming here keeps hand-built
/// selectors (`TestSelector { module: ":app", .. }`) working too.
fn module_name(selector: &TestSelector) -> &str {
    selector.module.trim_start_matches(':')
}

/// Uppercase the first character of a variant name (`debug` -> `Debug`).
///
/// Only the first character changes: AGP keeps the rest of a flavour name
/// (`freeDebug` -> `FreeDebug`) when it builds the task name.
fn capitalize(variant: &str) -> String {
    let mut chars = variant.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Gradle task path for the selector's variant, e.g. `:app:testDebugUnitTest`.
pub fn gradle_task(selector: &TestSelector) -> String {
    format!(
        ":{}:test{}UnitTest",
        module_name(selector),
        capitalize(&selector.variant)
    )
}

/// Identity Gradle's `--tests` filter expects: class plus method.
fn test_filter(selector: &TestSelector) -> String {
    match &selector.method {
        Some(method) => format!("{}.{}", selector.class, method),
        None => selector.class.clone(),
    }
}

/// Arguments for running the selected test through Gradle.
pub fn gradle_args(selector: &TestSelector) -> Vec<String> {
    vec![
        gradle_task(selector),
        "--tests".to_string(),
        test_filter(selector),
    ]
}

/// Whether a task runs local JVM tests.
///
/// Instrumented tests end in `AndroidTest`; only the local unit test tasks
/// end in `UnitTest`, with a capital `U` from the variant name.
pub fn is_jvm_task(task: &str) -> bool {
    task.ends_with("UnitTest")
}

/// Directory Gradle writes the XML test results to, relative to the project.
pub fn output_dir(selector: &TestSelector) -> String {
    format!(
        "{}/build/test-results/test{}UnitTest",
        module_name(selector),
        capitalize(&selector.variant)
    )
}

/// One-line description of the target, e.g. `com.app.FooTest#testBar on :app:debug`.
pub fn summary(selector: &TestSelector) -> String {
    let target = match &selector.method {
        Some(method) => format!("{}#{}", selector.class, method),
        None => selector.class.clone(),
    };
    format!(
        "{target} on :{}:{}",
        module_name(selector),
        selector.variant
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selector(module: &str, variant: &str, class: &str, method: Option<&str>) -> TestSelector {
        TestSelector {
            module: module.to_string(),
            variant: variant.to_string(),
            class: class.to_string(),
            method: method.map(str::to_string),
        }
    }

    #[test]
    fn parse_with_method() {
        assert_eq!(
            parse_selector("app:debug com.app.FooTest#testBar"),
            Some(selector("app", "debug", "com.app.FooTest", Some("testBar")))
        );
    }

    #[test]
    fn parse_without_method() {
        assert_eq!(
            parse_selector("app:debug com.app.FooTest"),
            Some(selector("app", "debug", "com.app.FooTest", None))
        );
    }

    #[test]
    fn parse_without_variant_defaults_to_debug() {
        assert_eq!(
            parse_selector("app com.app.FooTest"),
            Some(selector("app", "debug", "com.app.FooTest", None))
        );
    }

    #[test]
    fn parse_leading_colon_is_not_part_of_module() {
        assert_eq!(
            parse_selector(":app:debug com.app.FooTest"),
            Some(selector("app", "debug", "com.app.FooTest", None))
        );
        // `:app` alone is still the module, with the default variant.
        assert_eq!(
            parse_selector(":app com.app.FooTest"),
            Some(selector("app", "debug", "com.app.FooTest", None))
        );
    }

    #[test]
    fn parse_invalid_text() {
        assert_eq!(parse_selector(""), None);
        assert_eq!(parse_selector("   "), None);
        assert_eq!(parse_selector("app:debug"), None);
        assert_eq!(parse_selector("app:debug "), None);
        assert_eq!(parse_selector("app:debug com.app.FooTest#"), None);
        assert_eq!(parse_selector("app:debug #testBar"), None);
        assert_eq!(parse_selector("app:debug com.app.FooTest extra"), None);
        assert_eq!(parse_selector("app:debug com.app.FooTest#a#b"), None);
        assert_eq!(parse_selector(":app: com.app.FooTest"), None);
    }

    #[test]
    fn gradle_task_uses_variant_and_module() {
        let target = selector("app", "debug", "com.app.FooTest", None);
        assert_eq!(gradle_task(&target), ":app:testDebugUnitTest");
    }

    #[test]
    fn gradle_task_capitalises_only_first_letter() {
        let target = selector("feature", "freeDebug", "com.app.FooTest", None);
        assert_eq!(gradle_task(&target), ":feature:testFreeDebugUnitTest");
    }

    #[test]
    fn gradle_args_with_method() {
        let target = selector("app", "debug", "com.app.FooTest", Some("testBar"));
        assert_eq!(
            gradle_args(&target),
            vec![
                ":app:testDebugUnitTest",
                "--tests",
                "com.app.FooTest.testBar",
            ]
        );
    }

    #[test]
    fn gradle_args_without_method() {
        let target = selector("app", "debug", "com.app.FooTest", None);
        assert_eq!(
            gradle_args(&target),
            vec![":app:testDebugUnitTest", "--tests", "com.app.FooTest"]
        );
    }

    #[test]
    fn is_jvm_task_true_for_unit_test() {
        assert!(is_jvm_task(":app:testDebugUnitTest"));
        assert!(is_jvm_task("testReleaseUnitTest"));
    }

    #[test]
    fn is_jvm_task_false_for_other_tasks() {
        assert!(!is_jvm_task(":app:connectedDebugAndroidTest"));
        assert!(!is_jvm_task(":app:assembleDebug"));
        // Gradle task names are case-sensitive; a lowercase suffix is not it.
        assert!(!is_jvm_task(":app:testDebugunittest"));
    }

    #[test]
    fn output_dir_is_module_relative() {
        let target = selector("app", "debug", "com.app.FooTest", None);
        assert_eq!(
            output_dir(&target),
            "app/build/test-results/testDebugUnitTest"
        );
    }

    #[test]
    fn output_dir_strips_leading_colon() {
        let target = selector(":app", "debug", "com.app.FooTest", None);
        assert_eq!(
            output_dir(&target),
            "app/build/test-results/testDebugUnitTest"
        );
    }

    #[test]
    fn summary_with_method() {
        let target = selector("app", "debug", "com.app.FooTest", Some("testBar"));
        assert_eq!(summary(&target), "com.app.FooTest#testBar on :app:debug");
    }

    #[test]
    fn summary_without_method() {
        let target = selector("app", "release", "com.app.FooTest", None);
        assert_eq!(summary(&target), "com.app.FooTest on :app:release");
    }
}
