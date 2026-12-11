//! Test runner identities and Gradle test task arguments.
//!
//! The Test Runner speaks two languages: the tree shows short labels
//! (`NoteValidatorTest.rejectsBlankTitle`), while Gradle needs the fully
//! qualified class and the variant-specific task. Keeping the conversions in
//! one place means the tree, the run button and rerun-failed cannot drift.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/testscope.rs`).

use std::collections::HashSet;

/// One test identity: a class (possibly fully qualified) and an optional method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestId {
    pub class: String,
    pub method: Option<String>,
}

/// Parse a test identity.
///
/// Accepted forms:
/// - `NoteValidatorTest`
/// - `NoteValidatorTest.rejectsBlankTitle`
/// - `com.example.NoteValidatorTest.rejectsBlankTitle`
///
/// The class keeps whatever qualification the caller supplied: Gradle's
/// `--tests` filter matches on the exact class name, so stripping the package
/// here would silently widen the filter.
pub fn parse(text: &str) -> Option<TestId> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    // Split on the last dot: before it is the class, after it is the method.
    // A qualified class has many dots, a method at most one.
    let (class, method) = match text.rsplit_once('.') {
        Some((class, method)) => (class, Some(method)),
        None => (text, None),
    };

    // `""` and `.rejectsBlankTitle` have no class to run.
    if class.is_empty() {
        return None;
    }
    // `NoteValidatorTest.` is a typo, not a test without a method.
    if matches!(method, Some(method) if method.is_empty()) {
        return None;
    }

    Some(TestId {
        class: class.to_string(),
        method: method.map(str::to_string),
    })
}

/// Short display label: last class segment plus the method when present.
pub fn label(id: &TestId) -> String {
    // The tree already nests by package elsewhere; repeating `com.example` in
    // every row just pushes the actual test name out of view.
    let class = id.class.rsplit('.').next().unwrap_or(&id.class);
    match &id.method {
        Some(method) => format!("{class}.{method}"),
        None => class.to_string(),
    }
}

/// Where one test run happens: module, build variant and test kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestRunScope {
    pub module: String,
    pub variant: String,
    pub id: TestId,
    pub instrumented: bool,
}

impl TestRunScope {
    /// Gradle task path, e.g. `:app:testDebugUnitTest` or
    /// `:app:connectedDebugAndroidTest`.
    pub fn task(&self) -> String {
        let variant = capitalize(&self.variant);
        if self.instrumented {
            // Instrumented tests run on a device through the connected task.
            format!(":{}:connected{}AndroidTest", self.module, variant)
        } else {
            // Local (JVM) tests use the unit test task.
            format!(":{}:test{}UnitTest", self.module, variant)
        }
    }

    /// Short label including the kind of run, e.g.
    /// `NoteValidatorTest.rejectsBlankTitle (local)`.
    pub fn label(&self) -> String {
        let kind = if self.instrumented {
            "instrumented"
        } else {
            "local"
        };
        format!("{} ({kind})", label(&self.id))
    }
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

/// Full identity Gradle's `--tests` filter expects: class plus method.
fn identity(id: &TestId) -> String {
    match &id.method {
        Some(method) => format!("{}.{}", id.class, method),
        None => id.class.clone(),
    }
}

/// Arguments for running one test through Gradle.
///
/// `task` is the fully qualified task path (see [`TestRunScope::task`]); it is
/// passed through unchanged so the caller decides which module and variant run.
pub fn gradle_test_args(id: &TestId, task: &str) -> Vec<String> {
    vec![task.to_string(), "--tests".to_string(), identity(id)]
}

/// Arguments that rerun every failed identity once.
///
/// Failures arrive per test case and the same test can fail in more than one
/// module; duplicates would only make Gradle run it twice. First-seen order is
/// kept so the rerun follows the report the user is looking at.
pub fn rerun_args(failed: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut args = Vec::new();
    for failed_identity in failed {
        if seen.insert(failed_identity.as_str()) {
            args.push("--tests".to_string());
            args.push(failed_identity.clone());
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_id(class: &str, method: Option<&str>) -> TestId {
        TestId {
            class: class.to_string(),
            method: method.map(str::to_string),
        }
    }

    #[test]
    fn parse_class_only() {
        assert_eq!(
            parse("NoteValidatorTest"),
            Some(test_id("NoteValidatorTest", None))
        );
    }

    #[test]
    fn parse_class_and_method() {
        assert_eq!(
            parse("NoteValidatorTest.rejectsBlankTitle"),
            Some(test_id("NoteValidatorTest", Some("rejectsBlankTitle")))
        );
    }

    #[test]
    fn parse_qualified_class() {
        assert_eq!(
            parse("com.example.NoteValidatorTest.rejectsBlankTitle"),
            Some(test_id(
                "com.example.NoteValidatorTest",
                Some("rejectsBlankTitle")
            ))
        );
    }

    #[test]
    fn parse_rejects_empty_class() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("   "), None);
        assert_eq!(parse(".rejectsBlankTitle"), None);
    }

    #[test]
    fn parse_rejects_empty_method() {
        // A trailing dot is a typo, not "the whole class".
        assert_eq!(parse("NoteValidatorTest."), None);
    }

    #[test]
    fn label_drops_package_but_keeps_method() {
        let id = test_id("com.example.NoteValidatorTest", Some("rejectsBlankTitle"));
        assert_eq!(label(&id), "NoteValidatorTest.rejectsBlankTitle");
    }

    #[test]
    fn label_without_method() {
        let id = test_id("com.example.NoteValidatorTest", None);
        assert_eq!(label(&id), "NoteValidatorTest");
    }

    #[test]
    fn local_task_uses_unit_test_task() {
        let scope = TestRunScope {
            module: "app".to_string(),
            variant: "debug".to_string(),
            id: test_id("NoteValidatorTest", Some("rejectsBlankTitle")),
            instrumented: false,
        };
        assert_eq!(scope.task(), ":app:testDebugUnitTest");
        assert_eq!(scope.label(), "NoteValidatorTest.rejectsBlankTitle (local)");
    }

    #[test]
    fn instrumented_task_uses_connected_task() {
        let scope = TestRunScope {
            module: "app".to_string(),
            variant: "release".to_string(),
            id: test_id("NoteValidatorTest", None),
            instrumented: true,
        };
        assert_eq!(scope.task(), ":app:connectedReleaseAndroidTest");
        assert_eq!(scope.label(), "NoteValidatorTest (instrumented)");
    }

    #[test]
    fn task_capitalises_only_first_letter() {
        let scope = TestRunScope {
            module: "feature".to_string(),
            variant: "freeDebug".to_string(),
            id: test_id("NoteValidatorTest", None),
            instrumented: false,
        };
        assert_eq!(scope.task(), ":feature:testFreeDebugUnitTest");
    }

    #[test]
    fn gradle_args_keep_given_class() {
        let id = test_id("com.example.NoteValidatorTest", Some("rejectsBlankTitle"));
        assert_eq!(
            gradle_test_args(&id, ":app:testDebugUnitTest"),
            vec![
                ":app:testDebugUnitTest",
                "--tests",
                "com.example.NoteValidatorTest.rejectsBlankTitle",
            ]
        );
    }

    #[test]
    fn gradle_args_class_without_method() {
        let id = test_id("NoteValidatorTest", None);
        assert_eq!(
            gradle_test_args(&id, ":app:testDebugUnitTest"),
            vec![":app:testDebugUnitTest", "--tests", "NoteValidatorTest"]
        );
    }

    #[test]
    fn rerun_args_dedupe_and_keep_order() {
        let failed = vec![
            "com.example.NoteValidatorTest.rejectsBlankTitle".to_string(),
            "com.example.NoteValidatorTest.acceptsTitle".to_string(),
            "com.example.NoteValidatorTest.rejectsBlankTitle".to_string(),
        ];
        assert_eq!(
            rerun_args(&failed),
            vec![
                "--tests",
                "com.example.NoteValidatorTest.rejectsBlankTitle",
                "--tests",
                "com.example.NoteValidatorTest.acceptsTitle",
            ]
        );
    }

    #[test]
    fn rerun_args_empty() {
        assert!(rerun_args(&[]).is_empty());
    }
}
