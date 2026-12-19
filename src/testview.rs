//! Test Results view model: filtering and ordering the cases of one run.
//!
//! This covers the three view controls of the Test Results tool window
//! (parity items RS-234 "Show ignored tests", RS-235 "Sort tests by
//! duration" and RS-236 "Hide passing tests").
//!
//! A JUnit report arrives as classes with their cases in document order.
//! The view then narrows and reorders that list:
//!
//! - **Hide passing tests** drops green cases while leaving failures - and
//!   unresolved cases - visible, so a long run can be read for problems.
//! - **Show ignored tests** decides whether skipped cases appear at all.
//! - **Sort by duration** puts the slowest case first so the expensive test
//!   is found without scrolling.
//!
//! [`View::build`] applies the options once and returns flat rows plus the
//! counters the toolbar and the summary line display. Cases are grouped by
//! class, a class keeps its first-appearance order, and every sort is stable:
//! cases with the same key keep their report order. Rows carry display-ready
//! labels, but nothing here depends on a GUI - the same view can feed the
//! tree widget, an export, or a test.

use std::collections::HashMap;

/// Outcome of one test method, as a JUnit report spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    /// The case finished without an assertion error.
    Passed,
    /// A `<failure>` or `<error>` was reported.
    Failed,
    /// `<skipped>`: ignored, disabled or an assumption failure.
    Skipped,
    /// A label the report used that is none of the above.
    Unknown,
}

impl Outcome {
    /// Map a free-form report label to an outcome.
    ///
    /// Comparison ignores case and surrounding whitespace. `ignored` and
    /// `disabled` are treated as skipped because that is how JUnit and
    /// Android's instrumentation runner report them.
    pub fn from_label(label: &str) -> Outcome {
        match label.trim().to_ascii_lowercase().as_str() {
            "passed" | "pass" | "ok" | "success" | "successful" => Outcome::Passed,
            "failed" | "fail" | "failure" | "error" | "broken" => Outcome::Failed,
            "skipped" | "skip" | "ignored" | "disabled" | "assumption_failure" => {
                Outcome::Skipped
            }
            _ => Outcome::Unknown,
        }
    }

    /// The word shown in a row label.
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::Skipped => "skipped",
            Outcome::Unknown => "unknown",
        }
    }

    /// True only for a green case.
    pub fn is_passing(self) -> bool {
        self == Outcome::Passed
    }

    /// True for an ignored/skipped case.
    pub fn is_ignored(self) -> bool {
        self == Outcome::Skipped
    }
}

/// One executed test method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCase {
    /// Fully qualified test class, e.g. `com.app.LoginTest`.
    pub class: String,
    /// Method name, e.g. `testWrongPassword`.
    pub method: String,
    pub outcome: Outcome,
    /// Wall-clock duration in milliseconds; zero when the report omitted it.
    pub duration_ms: u64,
}

impl TestCase {
    /// Build a case from anything string-like.
    pub fn new(
        class: impl Into<String>,
        method: impl Into<String>,
        outcome: Outcome,
        duration_ms: u64,
    ) -> Self {
        Self {
            class: class.into(),
            method: method.into(),
            outcome,
            duration_ms,
        }
    }

    /// True for a green case.
    pub fn is_passing(&self) -> bool {
        self.outcome.is_passing()
    }

    /// True for an ignored/skipped case.
    pub fn is_ignored(&self) -> bool {
        self.outcome.is_ignored()
    }
}

/// Which outcomes the tree shows.
///
/// [`Filter::all`] is the default. Hiding passing cases is RS-236; turning
/// skipped cases off is RS-234. [`Outcome::Unknown`] cases are always shown:
/// hiding an unresolved result would hide a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filter {
    pub show_passed: bool,
    pub show_failed: bool,
    pub show_skipped: bool,
}

impl Filter {
    /// Everything visible.
    pub fn all() -> Self {
        Self {
            show_passed: true,
            show_failed: true,
            show_skipped: true,
        }
    }

    /// Only problem cases: failures and unresolved results (RS-236).
    pub fn failures_only() -> Self {
        Self {
            show_passed: false,
            show_failed: true,
            show_skipped: false,
        }
    }

    /// True when `case` passes this filter.
    pub fn visible(&self, case: &TestCase) -> bool {
        match case.outcome {
            Outcome::Passed => self.show_passed,
            Outcome::Failed => self.show_failed,
            Outcome::Skipped => self.show_skipped,
            Outcome::Unknown => true,
        }
    }

    /// Hide green cases (RS-236), keeping the other toggles as they are.
    pub fn hide_passing(&mut self) {
        self.show_passed = false;
    }

    /// Include or exclude skipped cases (RS-234).
    pub fn show_ignored(&mut self, show: bool) {
        self.show_skipped = show;
    }
}

impl Default for Filter {
    fn default() -> Self {
        Filter::all()
    }
}

/// Order of the cases inside each class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// Report order, the default.
    DocumentOrder,
    /// Slowest first (RS-235).
    DurationDescending,
    /// Fastest first.
    DurationAscending,
    /// Method name, alphabetically.
    Name,
}

impl Sort {
    /// Menu label for the sort control.
    pub fn label(self) -> &'static str {
        match self {
            Sort::DocumentOrder => "Report order",
            Sort::DurationDescending => "Duration (slowest first)",
            Sort::DurationAscending => "Duration (fastest first)",
            Sort::Name => "Name",
        }
    }

    /// Stable sort of one class's cases; equal keys keep report order.
    pub fn apply(self, cases: &mut [TestCase]) {
        match self {
            Sort::DocumentOrder => {}
            Sort::DurationDescending => {
                cases.sort_by(|left, right| right.duration_ms.cmp(&left.duration_ms))
            }
            Sort::DurationAscending => {
                cases.sort_by(|left, right| left.duration_ms.cmp(&right.duration_ms))
            }
            Sort::Name => cases.sort_by(|left, right| left.method.cmp(&right.method)),
        }
    }
}

impl Default for Sort {
    fn default() -> Self {
        Sort::DocumentOrder
    }
}

/// The view controls together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewOptions {
    pub filter: Filter,
    pub sort: Sort,
}

impl ViewOptions {
    /// Defaults: everything visible, report order.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the filter.
    pub fn filtered(mut self, filter: Filter) -> Self {
        self.filter = filter;
        self
    }

    /// Replace the sort order.
    pub fn sorted(mut self, sort: Sort) -> Self {
        self.sort = sort;
        self
    }
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            filter: Filter::all(),
            sort: Sort::DocumentOrder,
        }
    }
}

/// What a row represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// A test class header at depth 0.
    Class,
    /// One case at depth 1.
    Case,
}

/// One flattened line of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// 0 for a class header, 1 for a case.
    pub depth: usize,
    pub kind: RowKind,
    /// Display-ready text.
    pub label: String,
    /// Class this row belongs to (the header itself for a class row).
    pub class: String,
    /// Method name, only on case rows.
    pub method: Option<String>,
    /// Outcome, only on case rows.
    pub outcome: Option<Outcome>,
    /// Duration, only on case rows.
    pub duration_ms: Option<u64>,
}

impl Row {
    fn class(class: &str) -> Row {
        Row {
            depth: 0,
            kind: RowKind::Class,
            label: class_label(class),
            class: class.to_string(),
            method: None,
            outcome: None,
            duration_ms: None,
        }
    }

    fn case(case: &TestCase) -> Row {
        Row {
            depth: 1,
            kind: RowKind::Case,
            label: case_label(case),
            class: case.class.clone(),
            method: Some(case.method.clone()),
            outcome: Some(case.outcome),
            duration_ms: Some(case.duration_ms),
        }
    }
}

/// Class header text; an empty class name still gets a readable row.
fn class_label(class: &str) -> String {
    if class.trim().is_empty() {
        "(unnamed class)".to_string()
    } else {
        class.to_string()
    }
}

/// Case text in the same shape the results tree uses.
fn case_label(case: &TestCase) -> String {
    let method = if case.method.trim().is_empty() {
        "(unnamed test)"
    } else {
        case.method.as_str()
    };
    format!("{method} - {} ({} ms)", case.outcome.label(), case.duration_ms)
}

/// The flattened tree plus the counters shown around it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    /// Class headers and visible cases, in display order.
    pub rows: Vec<Row>,
    /// Number of classes that kept at least one visible case.
    pub classes: usize,
    /// Visible cases.
    pub visible: usize,
    /// Cases removed by the filter.
    pub hidden: usize,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub unknown: usize,
    /// Sum of the visible durations, saturating at `u64::MAX`.
    pub duration_ms: u64,
}

impl View {
    /// Apply `options` to `cases` and flatten the result into rows.
    ///
    /// Classes keep first-appearance order; cases inside a class are filtered,
    /// then sorted. A class whose cases are all filtered out produces no rows.
    pub fn build(cases: &[TestCase], options: ViewOptions) -> View {
        let mut view = View::default();
        let mut groups: Vec<(String, Vec<TestCase>)> = Vec::new();
        let mut index: HashMap<&str, usize> = HashMap::new();

        for case in cases {
            let slot = match index.get(case.class.as_str()) {
                Some(&slot) => slot,
                None => {
                    let slot = groups.len();
                    groups.push((case.class.clone(), Vec::new()));
                    index.insert(case.class.as_str(), slot);
                    slot
                }
            };
            groups[slot].1.push(case.clone());
        }

        for (class, mut members) in groups {
            let before = members.len();
            members.retain(|case| options.filter.visible(case));
            view.hidden += before - members.len();
            if members.is_empty() {
                continue;
            }

            options.sort.apply(&mut members);
            view.classes += 1;
            view.rows.push(Row::class(&class));
            for case in members {
                view.visible += 1;
                view.duration_ms = view.duration_ms.saturating_add(case.duration_ms);
                match case.outcome {
                    Outcome::Passed => view.passed += 1,
                    Outcome::Failed => view.failed += 1,
                    Outcome::Skipped => view.skipped += 1,
                    Outcome::Unknown => view.unknown += 1,
                }
                view.rows.push(Row::case(&case));
            }
        }

        view
    }

    /// True when no row is shown.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// One-line outcome count for the toolbar.
    ///
    /// With filtered cases it reads `3 of 5 tests shown: ...`; otherwise the
    /// total is enough. Counts are ordered problems first.
    pub fn summary(&self) -> String {
        let total = self.visible + self.hidden;
        if total == 0 {
            return "No tests.".to_string();
        }

        let mut parts: Vec<String> = Vec::new();
        if self.failed > 0 {
            parts.push(format!("{} failed", self.failed));
        }
        if self.skipped > 0 {
            parts.push(format!("{} skipped", self.skipped));
        }
        if self.unknown > 0 {
            parts.push(format!("{} unknown", self.unknown));
        }
        if self.passed > 0 {
            parts.push(format!("{} passed", self.passed));
        }
        let counts = if parts.is_empty() {
            "no cases".to_string()
        } else {
            parts.join(", ")
        };

        let shown = if self.hidden > 0 {
            format!("{} of {} tests shown", self.visible, total)
        } else {
            format!("{} tests", total)
        };
        format!("{shown}: {counts} in {} ms", self.duration_ms)
    }

    /// The visible case with the largest duration; first one wins a tie.
    pub fn slowest(&self) -> Option<&Row> {
        self.case_rows()
            .into_iter()
            .max_by_key(|row| row.duration_ms.unwrap_or(0))
    }

    /// Class header rows, in display order.
    pub fn class_rows(&self) -> Vec<&Row> {
        self.rows
            .iter()
            .filter(|row| row.kind == RowKind::Class)
            .collect()
    }

    /// Case rows, in display order.
    pub fn case_rows(&self) -> Vec<&Row> {
        self.rows
            .iter()
            .filter(|row| row.kind == RowKind::Case)
            .collect()
    }

    /// Labels of every row, handy for assertions and exports.
    pub fn labels(&self) -> Vec<String> {
        self.rows.iter().map(|row| row.label.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small realistic run: one class green, red and ignored, one mixed.
    fn sample() -> Vec<TestCase> {
        vec![
            TestCase::new("com.app.LoginTest", "testValidUser", Outcome::Passed, 120),
            TestCase::new(
                "com.app.LoginTest",
                "testWrongPassword",
                Outcome::Failed,
                640,
            ),
            TestCase::new("com.app.LoginTest", "testBiometric", Outcome::Skipped, 0),
            TestCase::new("com.app.CartTest", "testAddItem", Outcome::Passed, 35),
            TestCase::new("com.app.CartTest", "testCheckout", Outcome::Failed, 1200),
        ]
    }

    #[test]
    fn default_options_keep_everything_in_document_order() {
        let view = View::build(&sample(), ViewOptions::default());

        assert_eq!(view.classes, 2);
        assert_eq!(view.visible, 5);
        assert_eq!(view.hidden, 0);
        assert_eq!(view.passed, 2);
        assert_eq!(view.failed, 2);
        assert_eq!(view.skipped, 1);
        assert_eq!(view.unknown, 0);
        assert_eq!(view.duration_ms, 1995);
        assert_eq!(
            view.labels(),
            vec![
                "com.app.LoginTest",
                "testValidUser - passed (120 ms)",
                "testWrongPassword - failed (640 ms)",
                "testBiometric - skipped (0 ms)",
                "com.app.CartTest",
                "testAddItem - passed (35 ms)",
                "testCheckout - failed (1200 ms)",
            ]
        );
    }

    #[test]
    fn hiding_passing_drops_only_green_cases() {
        let mut filter = Filter::all();
        filter.hide_passing();
        let view = View::build(&sample(), ViewOptions::new().filtered(filter));

        assert_eq!(view.passed, 0);
        assert_eq!(view.failed, 2);
        assert_eq!(view.skipped, 1);
        assert_eq!(view.visible, 3);
        assert_eq!(view.hidden, 2);
        assert!(view.case_rows().iter().all(|row| row.outcome != Some(Outcome::Passed)));
    }

    #[test]
    fn hiding_passing_can_still_hide_ignored_cases() {
        let filter = Filter::failures_only();
        let view = View::build(&sample(), ViewOptions::new().filtered(filter));

        assert_eq!(view.visible, 2);
        assert_eq!(view.skipped, 0);
        assert_eq!(view.hidden, 3);
    }

    #[test]
    fn ignored_cases_follow_the_show_ignored_toggle() {
        let mut filter = Filter::all();
        filter.show_ignored(false);
        let view = View::build(&sample(), ViewOptions::new().filtered(filter));

        assert_eq!(view.skipped, 0);
        assert_eq!(view.visible, 4);
        assert_eq!(view.hidden, 1);
        assert!(view.case_rows().iter().all(|row| row.outcome != Some(Outcome::Skipped)));
    }

    #[test]
    fn sorting_by_duration_lists_slowest_first_within_each_class() {
        let view = View::build(
            &sample(),
            ViewOptions::new().sorted(Sort::DurationDescending),
        );

        let methods: Vec<&str> = view
            .case_rows()
            .iter()
            .map(|row| row.method.as_deref().unwrap())
            .collect();
        assert_eq!(
            methods,
            vec![
                "testWrongPassword",
                "testValidUser",
                "testBiometric",
                "testCheckout",
                "testAddItem",
            ]
        );
        // Class order is untouched by the case sort.
        let classes: Vec<&str> = view
            .class_rows()
            .iter()
            .map(|row| row.class.as_str())
            .collect();
        assert_eq!(classes, vec!["com.app.LoginTest", "com.app.CartTest"]);
    }

    #[test]
    fn sorting_is_stable_for_equal_durations() {
        let cases = vec![
            TestCase::new("S", "first", Outcome::Passed, 100),
            TestCase::new("S", "second", Outcome::Passed, 100),
            TestCase::new("S", "third", Outcome::Passed, 100),
        ];

        let view = View::build(&cases, ViewOptions::new().sorted(Sort::DurationDescending));

        let methods: Vec<&str> = view
            .case_rows()
            .iter()
            .map(|row| row.method.as_deref().unwrap())
            .collect();
        assert_eq!(methods, vec!["first", "second", "third"]);
    }

    #[test]
    fn ascending_and_name_sorts_reorder_cases() {
        let fastest = View::build(
            &sample(),
            ViewOptions::new().sorted(Sort::DurationAscending),
        );
        assert_eq!(
            fastest.case_rows()[0].method.as_deref(),
            Some("testBiometric")
        );

        let by_name = View::build(&sample(), ViewOptions::new().sorted(Sort::Name));
        let methods: Vec<&str> = by_name
            .case_rows()
            .iter()
            .map(|row| row.method.as_deref().unwrap())
            .collect();
        assert_eq!(
            methods,
            vec![
                "testBiometric",
                "testValidUser",
                "testWrongPassword",
                "testAddItem",
                "testCheckout",
            ]
        );
    }

    #[test]
    fn classes_with_no_visible_case_disappear() {
        let cases = vec![
            TestCase::new("GreenTest", "a", Outcome::Passed, 10),
            TestCase::new("RedTest", "b", Outcome::Failed, 20),
        ];
        let mut filter = Filter::all();
        filter.show_passed = false;

        let view = View::build(&cases, ViewOptions::new().filtered(filter));

        assert_eq!(view.classes, 1);
        assert_eq!(view.class_rows()[0].label, "RedTest");
    }

    #[test]
    fn summary_reports_shown_against_total_when_filtered() {
        let mut filter = Filter::all();
        filter.hide_passing();
        let view = View::build(&sample(), ViewOptions::new().filtered(filter));

        assert_eq!(
            view.summary(),
            "3 of 5 tests shown: 2 failed, 1 skipped in 1840 ms"
        );
    }

    #[test]
    fn summary_without_a_filter_uses_the_total() {
        let view = View::build(&sample(), ViewOptions::default());

        assert_eq!(
            view.summary(),
            "5 tests: 2 failed, 1 skipped, 2 passed in 1995 ms"
        );
    }

    #[test]
    fn empty_input_has_no_rows_and_a_plain_summary() {
        let view = View::build(&[], ViewOptions::default());

        assert!(view.is_empty());
        assert_eq!(view.summary(), "No tests.");
        assert_eq!(view.duration_ms, 0);
        assert_eq!(view.slowest(), None);
    }

    #[test]
    fn unknown_outcomes_stay_visible_and_are_counted() {
        let cases = vec![
            TestCase::new("OddTest", "mystery", Outcome::Unknown, 7),
            TestCase::new("OddTest", "green", Outcome::Passed, 3),
        ];

        let view = View::build(&cases, ViewOptions::new().filtered(Filter::failures_only()));

        assert_eq!(view.unknown, 1);
        assert_eq!(view.visible, 1);
        assert_eq!(view.passed, 0);
    }

    #[test]
    fn outcome_labels_map_junit_spellings() {
        assert_eq!(Outcome::from_label("passed"), Outcome::Passed);
        assert_eq!(Outcome::from_label(" OK "), Outcome::Passed);
        assert_eq!(Outcome::from_label("failure"), Outcome::Failed);
        assert_eq!(Outcome::from_label("ERROR"), Outcome::Failed);
        assert_eq!(Outcome::from_label("ignored"), Outcome::Skipped);
        assert_eq!(Outcome::from_label("disabled"), Outcome::Skipped);
        assert_eq!(Outcome::from_label("assumption_failure"), Outcome::Skipped);
        assert_eq!(Outcome::from_label("something else"), Outcome::Unknown);
        assert_eq!(Outcome::from_label(""), Outcome::Unknown);
    }

    #[test]
    fn duplicated_methods_stay_separate_rows() {
        // Parameterized cases and retries repeat a method name.
        let cases = vec![
            TestCase::new("P", "test[0]", Outcome::Failed, 5),
            TestCase::new("P", "test[0]", Outcome::Passed, 6),
        ];

        let view = View::build(&cases, ViewOptions::default());

        assert_eq!(view.visible, 2);
        assert_eq!(view.case_rows().len(), 2);
    }

    #[test]
    fn class_names_group_case_sensitively() {
        let cases = vec![
            TestCase::new("com.app.Foo", "a", Outcome::Passed, 1),
            TestCase::new("com.app.foo", "b", Outcome::Passed, 2),
        ];

        let view = View::build(&cases, ViewOptions::default());

        assert_eq!(view.classes, 2);
    }

    #[test]
    fn slowest_ignores_class_rows() {
        let view = View::build(&sample(), ViewOptions::default());

        let slowest = view.slowest().expect("one case");
        assert_eq!(slowest.method.as_deref(), Some("testCheckout"));
        assert_eq!(slowest.duration_ms, Some(1200));
        assert_eq!(slowest.depth, 1);
    }

    #[test]
    fn duration_sums_saturate_instead_of_overflowing() {
        let cases = vec![
            TestCase::new("S", "a", Outcome::Passed, u64::MAX),
            TestCase::new("S", "b", Outcome::Passed, u64::MAX),
        ];

        let view = View::build(&cases, ViewOptions::default());

        assert_eq!(view.duration_ms, u64::MAX);
    }

    #[test]
    fn unnamed_class_and_method_get_placeholders() {
        let cases = vec![TestCase::new("", "", Outcome::Passed, 1)];

        let view = View::build(&cases, ViewOptions::default());

        assert_eq!(view.rows[0].label, "(unnamed class)");
        assert_eq!(view.rows[1].label, "(unnamed test) - passed (1 ms)");
    }

    #[test]
    fn class_rows_carry_no_case_fields() {
        let view = View::build(&sample(), ViewOptions::default());
        let class = view.class_rows()[0];

        assert_eq!(class.depth, 0);
        assert_eq!(class.kind, RowKind::Class);
        assert_eq!(class.method, None);
        assert_eq!(class.outcome, None);
        assert_eq!(class.duration_ms, None);
    }

    #[test]
    fn filter_and_sort_defaults_match_their_constructors() {
        assert_eq!(Filter::default(), Filter::all());
        assert_eq!(Sort::default(), Sort::DocumentOrder);
        assert_eq!(ViewOptions::default(), ViewOptions::new());
        assert_eq!(Sort::DurationDescending.label(), "Duration (slowest first)");
    }

    #[test]
    fn odd_input_never_panics() {
        let cases = vec![
            TestCase::new("", "", Outcome::Unknown, 0),
            TestCase::new("Ünïcode.Тест", "tést ✨", Outcome::Skipped, u64::MAX),
            TestCase::new("A", "b", Outcome::Failed, 1),
        ];

        for sort in [
            Sort::DocumentOrder,
            Sort::DurationDescending,
            Sort::DurationAscending,
            Sort::Name,
        ] {
            for filter in [Filter::all(), Filter::failures_only()] {
                let view = View::build(&cases, ViewOptions::new().filtered(filter).sorted(sort));
                let _ = view.summary();
                let _ = view.slowest();
            }
        }
    }
}
