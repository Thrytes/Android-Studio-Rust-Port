//! Annotation filtering for instrumentation runs (catalog RS-631).
//!
//! AndroidJUnitRunner can run a subset of the discovered tests by annotation.
//! The `am instrument` command carries two extra arguments:
//!
//! ```text
//! adb shell am instrument -w -r \
//!   -e annotation com.example.Slow,com.example.Integration \
//!   -e notAnnotation com.example.Flaky \
//!   com.example.notes.test/androidx.test.runner.AndroidJUnitRunner
//! ```
//!
//! - `annotation` is a comma-separated list of fully qualified annotation
//!   names; when present, only tests carrying at least one of them run.
//! - `notAnnotation` is the same list for exclusion and always wins, even
//!   when the test also carries an included annotation.
//! - A test "carries" an annotation when it appears on the method or on the
//!   enclosing class - the runner merges both - so callers build an
//!   [`AnnotatedTest`] from the whole effective set.
//!
//! # Matching
//!
//! Names are compared exactly after normalization ([`annotation_name`]: a
//! leading `@` and an argument list are dropped). Source code usually writes
//! the simple name (`@Slow`) while the runner needs the qualified one, so a
//! simple name matches any entry with the same last segment. Two same-named
//! annotations in different packages are therefore indistinguishable when
//! only the simple name is known; the qualified name is always unambiguous.
//!
//! # Run-configuration spec
//!
//! [`AnnotationFilter::parse_spec`] reads the small text form a run
//! configuration stores:
//!
//! ```text
//! # only the slow integration tests
//! annotation = com.example.Slow, com.example.Integration
//! notAnnotation = com.example.Flaky
//! ```
//!
//! Blank lines and `#` comments are ignored, keys match in any case
//! (`not_annotation` is accepted as an alias), unknown keys and lines without
//! `=` are skipped.
//!
//! Everything here is std only and the file has no crate references, so it
//! compiles and tests on its own:
//! `rustc --edition 2021 --test src/annotationfilter.rs`.

use std::collections::BTreeMap;

/// Normalize one annotation spelling to its bare name.
///
/// `@com.example.Slow(timeout = 5)` becomes `com.example.Slow`: the leading
/// `@` and everything from the first `(` on are dropped, and surrounding
/// whitespace is trimmed. An empty or `@`-only spelling returns `""`.
pub fn annotation_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_at = trimmed.strip_prefix('@').unwrap_or(trimmed).trim();
    match without_at.find('(') {
        Some(open) => without_at[..open].trim().to_string(),
        None => without_at.to_string(),
    }
}

/// Parse a comma-separated annotation list as used by `-e annotation`.
///
/// Entries are normalized with [`annotation_name`]; empty entries and
/// duplicates are dropped, and first-seen order is kept.
pub fn parse_annotation_list(value: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for entry in value.split(',') {
        let name = annotation_name(entry);
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// One discovered test together with the annotations that apply to it.
///
/// `annotations` is the effective set: method annotations plus the ones
/// inherited from the enclosing class and its supertypes, in any spelling
/// accepted by [`annotation_name`] (`@Slow`, `Slow`, `com.example.Slow`,
/// `@Slow(...)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotatedTest {
    /// Fully qualified test class, e.g. `com.example.NotesTest`.
    pub class: String,
    /// Method name, e.g. `rejectsBlankTitle`.
    pub method: String,
    /// Effective annotation names.
    pub annotations: Vec<String>,
}

impl AnnotatedTest {
    /// Build a test, normalizing and de-duplicating its annotations.
    pub fn new(
        class: impl Into<String>,
        method: impl Into<String>,
        annotations: &[&str],
    ) -> Self {
        let mut names: Vec<String> = Vec::new();
        for annotation in annotations {
            let name = annotation_name(annotation);
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
        Self {
            class: class.into(),
            method: method.into(),
            annotations: names,
        }
    }

    /// Stable identity used by reports: `class#method`.
    pub fn identity(&self) -> String {
        format!("{}#{}", self.class, self.method)
    }

    /// Whether the test carries `wanted`, using the matching rule from the
    /// module documentation.
    pub fn has(&self, wanted: &str) -> bool {
        !annotation_name(wanted).is_empty()
            && self
                .annotations
                .iter()
                .any(|name| matches(wanted, name))
    }
}

/// Include/exclude annotation sets for one run.
///
/// An empty include list means "every test"; a non-empty one requires at
/// least one matching annotation. Exclusions always win.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnnotationFilter {
    include: Vec<String>,
    exclude: Vec<String>,
}

impl AnnotationFilter {
    /// An unrestricted filter.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an include annotation; normalized, duplicates ignored.
    pub fn include(&mut self, name: &str) {
        push_unique(&mut self.include, name);
    }

    /// Add an exclude annotation; normalized, duplicates ignored.
    pub fn exclude(&mut self, name: &str) {
        push_unique(&mut self.exclude, name);
    }

    /// The include annotations, in the order they were added.
    pub fn includes(&self) -> &[String] {
        &self.include
    }

    /// The exclude annotations, in the order they were added.
    pub fn excludes(&self) -> &[String] {
        &self.exclude
    }

    /// True when neither list restricts the run.
    pub fn is_empty(&self) -> bool {
        self.include.is_empty() && self.exclude.is_empty()
    }

    /// Whether the test runs under this filter.
    pub fn accepts(&self, test: &AnnotatedTest) -> bool {
        self.accepts_annotations(&test.annotations)
    }

    /// Whether a raw annotation set is accepted.
    ///
    /// Each name is normalized during matching, so callers may pass the
    /// source spellings directly. Exclusions are checked first: a test that
    /// is both included and excluded must not run.
    pub fn accepts_annotations(&self, annotations: &[String]) -> bool {
        for excluded in &self.exclude {
            if annotations.iter().any(|name| matches(excluded, name)) {
                return false;
            }
        }
        if self.include.is_empty() {
            return true;
        }
        self.include
            .iter()
            .any(|included| annotations.iter().any(|name| matches(included, name)))
    }

    /// `am instrument` arguments for this filter.
    ///
    /// `-e` pairs are emitted include first, then exclude; an empty list is
    /// omitted, so an unrestricted filter produces no arguments at all.
    pub fn instrument_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if !self.include.is_empty() {
            args.push("-e".to_string());
            args.push("annotation".to_string());
            args.push(self.include.join(","));
        }
        if !self.exclude.is_empty() {
            args.push("-e".to_string());
            args.push("notAnnotation".to_string());
            args.push(self.exclude.join(","));
        }
        args
    }

    /// Read a filter back from an `am instrument` argument list.
    ///
    /// Both `-e` and `--es` are recognized. Keys match `annotation` and
    /// `notAnnotation` case-insensitively, and a repeated key adds to the
    /// list instead of replacing it. A key without a value, an unknown key
    /// and a dangling `-e` are ignored.
    pub fn from_args(args: &[String]) -> AnnotationFilter {
        let mut filter = AnnotationFilter::new();
        let mut index = 0;
        while index < args.len() {
            let is_extra = args[index] == "-e" || args[index] == "--es";
            if !is_extra || index + 2 >= args.len() {
                index += 1;
                continue;
            }

            let key = args[index + 1].to_ascii_lowercase();
            for name in parse_annotation_list(&args[index + 2]) {
                match key.as_str() {
                    "annotation" => filter.include(&name),
                    "notannotation" => filter.exclude(&name),
                    _ => {}
                }
            }
            index += 3;
        }
        filter
    }

    /// Parse the run-configuration text form described in the module docs.
    ///
    /// Malformed lines are skipped, never rejected: a run configuration that
    /// is half-edited still yields the annotations it does contain.
    pub fn parse_spec(text: &str) -> AnnotationFilter {
        let mut filter = AnnotationFilter::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            for name in parse_annotation_list(value) {
                match key.as_str() {
                    "annotation" => filter.include(&name),
                    "notannotation" | "not_annotation" => filter.exclude(&name),
                    _ => {}
                }
            }
        }
        filter
    }

    /// Render the filter in the run-configuration text form.
    ///
    /// The output round-trips through [`AnnotationFilter::parse_spec`]. An
    /// unrestricted filter renders as the empty string.
    pub fn spec(&self) -> String {
        let mut lines = Vec::new();
        if !self.include.is_empty() {
            lines.push(format!("annotation={}", self.include.join(",")));
        }
        if !self.exclude.is_empty() {
            lines.push(format!("notAnnotation={}", self.exclude.join(",")));
        }
        lines.join("\n")
    }
}

/// What a filter did to one discovered test list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// Tests that will run, in discovery order.
    pub selected: Vec<AnnotatedTest>,
    /// Tests the filter removed, in discovery order.
    pub rejected: Vec<AnnotatedTest>,
    /// Included annotations and how many selected tests carry each,
    /// sorted by name.
    pub matched: Vec<(String, usize)>,
    /// Excluded annotations and how many rejected tests carry each,
    /// sorted by name.
    pub blocked: Vec<(String, usize)>,
}

impl Selection {
    /// Number of tests that will run.
    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }

    /// Number of tests the filter removed.
    pub fn rejected_count(&self) -> usize {
        self.rejected.len()
    }

    /// Number of tests the filter was applied to.
    pub fn total(&self) -> usize {
        self.selected.len() + self.rejected.len()
    }
}

/// Apply `filter` to `tests`, keeping discovery order.
pub fn select(filter: &AnnotationFilter, tests: &[AnnotatedTest]) -> Selection {
    let mut selection = Selection {
        selected: Vec::new(),
        rejected: Vec::new(),
        matched: Vec::new(),
        blocked: Vec::new(),
    };
    let mut matched: BTreeMap<String, usize> = BTreeMap::new();
    let mut blocked: BTreeMap<String, usize> = BTreeMap::new();

    for test in tests {
        if filter.accepts(test) {
            for included in filter.includes() {
                if test.has(included) {
                    *matched.entry(included.clone()).or_insert(0) += 1;
                }
            }
            selection.selected.push(test.clone());
        } else {
            for excluded in filter.excludes() {
                if test.has(excluded) {
                    *blocked.entry(excluded.clone()).or_insert(0) += 1;
                }
            }
            selection.rejected.push(test.clone());
        }
    }

    selection.matched = matched.into_iter().collect();
    selection.blocked = blocked.into_iter().collect();
    selection
}

/// One-line description of a selection for the toolbar or the run log.
///
/// Examples: `8 test(s): no annotation filter` and
/// `8 test(s): 3 selected, 5 filtered out; matched com.example.Slow (2)`.
pub fn summary(filter: &AnnotationFilter, selection: &Selection) -> String {
    if filter.is_empty() {
        return format!("{} test(s): no annotation filter", selection.total());
    }
    let mut text = format!(
        "{} test(s): {} selected, {} filtered out",
        selection.total(),
        selection.selected_count(),
        selection.rejected_count()
    );
    if !selection.matched.is_empty() {
        text.push_str("; matched ");
        text.push_str(&join_counts(&selection.matched));
    }
    if !selection.blocked.is_empty() {
        text.push_str("; excluded ");
        text.push_str(&join_counts(&selection.blocked));
    }
    text
}

/// `[(name, count)]` as `name (count), name (count)`.
fn join_counts(counts: &[(String, usize)]) -> String {
    counts
        .iter()
        .map(|(name, count)| format!("{name} ({count})"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Push a normalized annotation unless it is empty or already present.
fn push_unique(list: &mut Vec<String>, raw: &str) {
    let name = annotation_name(raw);
    if !name.is_empty() && !list.contains(&name) {
        list.push(name);
    }
}

/// Whether a test annotation satisfies a filter entry.
///
/// Both spellings are normalized first. A name matches itself, and a simple
/// name matches a qualified name with the same last segment.
fn matches(wanted: &str, annotation: &str) -> bool {
    let wanted = annotation_name(wanted);
    let annotation = annotation_name(annotation);
    if wanted.is_empty() || annotation.is_empty() {
        return false;
    }
    if wanted == annotation {
        return true;
    }
    (is_simple(&wanted) || is_simple(&annotation))
        && last_segment(&wanted) == last_segment(&annotation)
}

/// True when the name has no package qualifier.
fn is_simple(name: &str) -> bool {
    !name.contains('.')
}

/// Last dot-separated segment of a non-empty name.
fn last_segment(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test(class: &str, method: &str, annotations: &[&str]) -> AnnotatedTest {
        AnnotatedTest::new(class, method, annotations)
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn annotation_name_strips_at_and_arguments() {
        assert_eq!(annotation_name("@com.example.Slow"), "com.example.Slow");
        assert_eq!(
            annotation_name("@Slow(timeout = 5, name = \"a(b\")"),
            "Slow"
        );
        assert_eq!(annotation_name("  com.example.Slow  "), "com.example.Slow");
        assert_eq!(annotation_name("@@Slow"), "@Slow");
    }

    #[test]
    fn annotation_name_handles_empty_spellings() {
        assert_eq!(annotation_name(""), "");
        assert_eq!(annotation_name("   "), "");
        assert_eq!(annotation_name("@"), "");
        assert_eq!(annotation_name("@()"), "");
    }

    #[test]
    fn annotation_list_trims_dedupes_and_keeps_order() {
        assert_eq!(
            parse_annotation_list(" @b , a,,@b, a(x = 1) "),
            vec!["b".to_string(), "a".to_string()]
        );
        assert!(parse_annotation_list("").is_empty());
        assert!(parse_annotation_list(" , , ").is_empty());
    }

    #[test]
    fn annotated_test_normalizes_and_identifies() {
        let case = test(
            "com.example.NotesTest",
            "rejectsBlankTitle",
            &["@Slow", "com.example.Flaky", "@Slow(x = 1)"],
        );
        assert_eq!(case.annotations, vec!["Slow", "com.example.Flaky"]);
        assert_eq!(case.identity(), "com.example.NotesTest#rejectsBlankTitle");
    }

    #[test]
    fn has_matches_qualified_and_simple_names() {
        let case = test("C", "m", &["@com.example.Slow"]);
        assert!(case.has("com.example.Slow"));
        assert!(case.has("@Slow"));
        assert!(case.has("Slow"));
        assert!(!case.has("com.other.Slow"));

        let simple = test("C", "m", &["@Slow"]);
        assert!(simple.has("com.example.Slow"));
        assert!(simple.has("Slow"));
        assert!(!simple.has(""));
    }

    #[test]
    fn empty_filter_accepts_everything() {
        let filter = AnnotationFilter::new();
        assert!(filter.is_empty());
        assert!(filter.accepts(&test("C", "m", &[])));
        assert!(filter.accepts(&test("C", "m", &["@Slow"])));
        assert!(filter.instrument_args().is_empty());
    }

    #[test]
    fn include_requires_at_least_one_match() {
        let mut filter = AnnotationFilter::new();
        filter.include("@com.example.Slow");
        filter.include("com.example.Integration");

        assert!(filter.accepts(&test("C", "m", &["com.example.Slow"])));
        assert!(filter.accepts(&test("C", "m", &["@Integration"])));
        assert!(!filter.accepts(&test("C", "m", &["com.example.Fast"])));
        assert!(!filter.accepts(&test("C", "m", &[])));
    }

    #[test]
    fn exclude_wins_over_include() {
        let mut filter = AnnotationFilter::new();
        filter.include("com.example.Slow");
        filter.exclude("com.example.Flaky");

        assert!(filter.accepts(&test("C", "m", &["com.example.Slow"])));
        assert!(!filter.accepts(&test(
            "C",
            "m",
            &["com.example.Slow", "com.example.Flaky"]
        )));
        assert!(!filter.accepts(&test("C", "m", &["@Flaky"])));

        // An exclude-only filter removes its matches and keeps the rest.
        let mut exclude_only = AnnotationFilter::new();
        exclude_only.exclude("com.example.Flaky");
        assert!(exclude_only.accepts(&test("C", "m", &[])));
        assert!(exclude_only.accepts(&test("C", "m", &["@Slow"])));
        assert!(!exclude_only.accepts(&test("C", "m", &["@Flaky"])));
    }

    #[test]
    fn accepts_annotations_normalizes_raw_spellings() {
        let mut filter = AnnotationFilter::new();
        filter.include("com.example.Slow");
        let raw = vec!["@com.example.Slow".to_string()];
        assert!(filter.accepts_annotations(&raw));
    }

    #[test]
    fn instrument_args_emit_include_then_exclude() {
        let mut filter = AnnotationFilter::new();
        filter.include("@com.example.Slow");
        filter.include("com.example.Integration");
        filter.exclude("com.example.Flaky");

        assert_eq!(
            filter.instrument_args(),
            args(&[
                "-e",
                "annotation",
                "com.example.Slow,com.example.Integration",
                "-e",
                "notAnnotation",
                "com.example.Flaky",
            ])
        );
    }

    #[test]
    fn from_args_reads_back_instrument_args() {
        let mut filter = AnnotationFilter::new();
        filter.include("com.example.Slow");
        filter.exclude("com.example.Flaky");

        let round_trip = AnnotationFilter::from_args(&filter.instrument_args());
        assert_eq!(round_trip, filter);
        assert_eq!(round_trip.spec(), filter.spec());

        let command = args(&[
            "-s",
            "emulator-5554",
            "shell",
            "am",
            "instrument",
            "-w",
            "-r",
            "-e",
            "annotation",
            "com.example.Slow",
            "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner",
        ]);
        let parsed = AnnotationFilter::from_args(&command);
        assert_eq!(parsed.includes(), ["com.example.Slow"]);
        assert!(parsed.excludes().is_empty());
    }

    #[test]
    fn from_args_handles_repeats_unknowns_and_missing_values() {
        let filter = AnnotationFilter::from_args(&args(&[
            "--es",
            "annotation",
            "A",
            "-e",
            "notAnnotation",
            "B",
            "-e",
            "annotation",
            "C",
            "-e",
            "class",
            "com.example.NotesTest",
            "-e",
            "annotation",
        ]));
        assert_eq!(filter.includes(), ["A", "C"]);
        assert_eq!(filter.excludes(), ["B"]);

        assert!(AnnotationFilter::from_args(&[]).is_empty());
        assert!(AnnotationFilter::from_args(&args(&["-e"])).is_empty());
        assert!(AnnotationFilter::from_args(&args(&["-e", "annotation"])).is_empty());
    }

    #[test]
    fn parse_spec_reads_configuration_text() {
        let filter = AnnotationFilter::parse_spec(
            "# instrumented run\n\
             \n\
             annotation = @com.example.Slow, com.example.Integration\n\
             notAnnotation = com.example.Flaky\n\
             unknown = com.example.X\n\
             broken line without equals\n",
        );
        assert_eq!(
            filter.includes(),
            ["com.example.Slow", "com.example.Integration"]
        );
        assert_eq!(filter.excludes(), ["com.example.Flaky"]);
    }

    #[test]
    fn parse_spec_is_case_insensitive_and_accepts_alias() {
        let filter = AnnotationFilter::parse_spec(
            "ANNOTATION=A\nNot_Annotation=B\nNOTANNOTATION=C\n",
        );
        assert_eq!(filter.includes(), ["A"]);
        assert_eq!(filter.excludes(), ["B", "C"]);
    }

    #[test]
    fn spec_round_trips_through_parse_spec() {
        let mut filter = AnnotationFilter::new();
        filter.include("A");
        filter.include("com.example.B");
        filter.exclude("C");

        assert_eq!(AnnotationFilter::parse_spec(&filter.spec()), filter);
        assert_eq!(AnnotationFilter::new().spec(), "");
    }

    #[test]
    fn select_partitions_and_counts() {
        let tests = vec![
            test("C1", "fast", &["@Fast"]),
            test("C1", "slow", &["@Slow", "@Flaky"]),
            test("C2", "slower", &["@Slow"]),
            test("C2", "plain", &[]),
        ];
        let mut filter = AnnotationFilter::new();
        filter.include("com.example.Slow");
        filter.exclude("com.example.Flaky");

        let selection = select(&filter, &tests);
        assert_eq!(selection.total(), 4);
        assert_eq!(selection.selected_count(), 1);
        assert_eq!(selection.rejected_count(), 3);
        let selected: Vec<&str> = selection
            .selected
            .iter()
            .map(|case| case.method.as_str())
            .collect();
        assert_eq!(selected, ["slower"]);
        let rejected: Vec<&str> = selection
            .rejected
            .iter()
            .map(|case| case.method.as_str())
            .collect();
        assert_eq!(rejected, ["fast", "slow", "plain"]);
    }

    #[test]
    fn select_without_filter_keeps_everything() {
        let tests = vec![test("C", "a", &[]), test("C", "b", &["@Slow"])];
        let selection = select(&AnnotationFilter::new(), &tests);
        assert_eq!(selection.selected, tests);
        assert!(selection.rejected.is_empty());
        assert!(selection.matched.is_empty());
        assert!(selection.blocked.is_empty());
    }

    #[test]
    fn select_counts_each_matching_annotation() {
        let tests = vec![
            test("C", "a", &["@Slow", "@Integration"]),
            test("C", "b", &["@Slow"]),
            test("C", "c", &["@Flaky", "@Slow"]),
        ];
        let mut filter = AnnotationFilter::new();
        filter.include("Slow");
        filter.include("Integration");
        filter.exclude("Flaky");

        let selection = select(&filter, &tests);
        assert_eq!(selection.selected_count(), 2);
        assert_eq!(selection.rejected_count(), 1);
        assert_eq!(
            selection.matched,
            vec![
                ("Integration".to_string(), 1),
                ("Slow".to_string(), 2)
            ]
        );
        assert_eq!(selection.blocked, vec![("Flaky".to_string(), 1)]);
    }

    #[test]
    fn summary_reports_counts() {
        let tests = vec![
            test("C", "a", &["@Slow"]),
            test("C", "b", &["@Fast"]),
        ];
        let mut filter = AnnotationFilter::new();

        let plain = select(&filter, &tests);
        assert_eq!(summary(&filter, &plain), "2 test(s): no annotation filter");

        filter.include("Slow");
        let selection = select(&filter, &tests);
        assert_eq!(
            summary(&filter, &selection),
            "2 test(s): 1 selected, 1 filtered out; matched Slow (1)"
        );
    }

    #[test]
    fn malformed_input_never_panics() {
        let odd = [
            "",
            "@",
            "@@",
            "((((",
            "a,,,b",
            "com.example.",
            "日本語のテスト",
            "@Slow((((",
            "a(b(c",
            "\u{0}\u{1}\u{2}",
        ];
        let mut filter = AnnotationFilter::new();
        for value in odd {
            filter.include(value);
            filter.exclude(value);
            let _ = parse_annotation_list(value);
            let case = test("C", "m", &[value]);
            let _ = filter.accepts(&case);
            let _ = select(&filter, &[case]);
        }
        let giant = "a,".repeat(10_000);
        assert!(parse_annotation_list(&giant).len() == 1);
        assert!(AnnotationFilter::parse_spec(&giant).is_empty());
        assert!(AnnotationFilter::from_args(&args(&["-e", "", ""])).is_empty());
    }
}
