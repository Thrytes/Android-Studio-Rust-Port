//! Instrumentation sharding: split one instrumented test suite across several
//! devices and merge the per-shard results back into one suite.
//!
//! AndroidJUnitRunner shards a suite with two instrumentation arguments:
//! `-e numShards N` and `-e shardIndex I` (`I` is 0-based). Every shard runs a
//! subset of the tests and writes its own report, so after the run one suite
//! is spread over `N` reports. The Test Results window has to show it once:
//! this module plans the per-shard arguments and merges the reports by test
//! identity.
//!
//! An identity is `class#method` plus the parameter suffix the runner wrote
//! (`[0]`, `[slow]`, `(param=1)`), because parameterized cases are distinct
//! tests. A case reported by several shards is listed once with every shard
//! that ran it, and the worst outcome wins: a failure is never hidden by a
//! later pass. The merge report keeps duplicates and outcome conflicts in
//! separate lists so a retry can be told apart from a real disagreement, and
//! it names shards that are missing from the reports or outside the plan
//! instead of silently dropping them.
//!
//! Input is structured on purpose: JUnit XML is already parsed by the test
//! runner modules, so this module owns only the shard model. It is std-only
//! and self-contained, so it can be compiled and tested on its own:
//!
//! ```text
//! rustc --edition 2021 --test src/testshard.rs -o testshard_tests.exe
//! ```

use std::collections::{BTreeMap, BTreeSet};

/// Instrumentation argument that sets the number of shards.
pub const NUM_SHARDS: &str = "numShards";

/// Instrumentation argument that selects one shard (0-based).
pub const SHARD_INDEX: &str = "shardIndex";

/// Why a shard plan or assignment is not usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShardError {
    /// A plan needs at least one shard.
    ZeroShards,
    /// The shard index is not smaller than the plan's total.
    IndexOutOfRange { index: u32, total: u32 },
}

impl ShardError {
    /// One human-readable sentence, suitable for the run dialog.
    pub fn message(&self) -> String {
        match self {
            Self::ZeroShards => "a shard plan needs at least one shard".to_string(),
            Self::IndexOutOfRange { index, total } => {
                format!("shard index {index} is outside 0..{total}")
            }
        }
    }
}

impl std::fmt::Display for ShardError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message())
    }
}

/// How many shards one instrumented suite is split into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardPlan {
    total: u32,
}

impl ShardPlan {
    /// A plan for `total` shards; zero is rejected.
    pub fn new(total: u32) -> Result<Self, ShardError> {
        if total == 0 {
            Err(ShardError::ZeroShards)
        } else {
            Ok(Self { total })
        }
    }

    /// Number of shards in the plan.
    pub fn total(self) -> u32 {
        self.total
    }

    /// Every valid shard index, in order.
    pub fn indices(self) -> Vec<u32> {
        (0..self.total).collect()
    }

    /// Whether `index` belongs to this plan.
    pub fn contains(self, index: u32) -> bool {
        index < self.total
    }

    /// The assignment for one index, or an error outside the plan.
    pub fn assignment(self, index: u32) -> Result<ShardAssignment, ShardError> {
        if self.contains(index) {
            Ok(ShardAssignment {
                index,
                total: self.total,
            })
        } else {
            Err(ShardError::IndexOutOfRange {
                index,
                total: self.total,
            })
        }
    }

    /// The instrumentation arguments for one shard.
    pub fn args(self, index: u32) -> Result<Vec<String>, ShardError> {
        Ok(self.assignment(index)?.args())
    }

    /// Short label for the run dialog, e.g. `4 shards, indices 0..4`.
    pub fn describe(self) -> String {
        if self.total == 1 {
            "1 shard".to_string()
        } else {
            format!("{} shards, indices 0..{}", self.total, self.total)
        }
    }
}

/// One shard of a plan: `index` out of `total`, as passed to the runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardAssignment {
    pub index: u32,
    pub total: u32,
}

impl ShardAssignment {
    /// The `-e numShards N -e shardIndex I` pair, in that order.
    pub fn args(self) -> Vec<String> {
        vec![
            "-e".to_string(),
            NUM_SHARDS.to_string(),
            self.total.to_string(),
            "-e".to_string(),
            SHARD_INDEX.to_string(),
            self.index.to_string(),
        ]
    }

    /// Read the pair back from an argument list.
    ///
    /// Accepts the `-e`, `--es` and `--ei` spellings `am instrument` uses; the
    /// first value of each key wins. Returns `None` when a key is absent, the
    /// count is zero, a value is not a number, or the index is outside the
    /// count.
    pub fn parse<S: AsRef<str>>(args: &[S]) -> Option<Self> {
        let mut total = None;
        let mut index = None;
        let mut iter = args.iter().map(|arg| arg.as_ref());
        while let Some(arg) = iter.next() {
            if arg != "-e" && arg != "--es" && arg != "--ei" {
                continue;
            }
            let key = iter.next()?;
            let value = iter.next()?;
            match key {
                NUM_SHARDS => total = total.or_else(|| value.trim().parse::<u32>().ok()),
                SHARD_INDEX => index = index.or_else(|| value.trim().parse::<u32>().ok()),
                _ => {}
            }
        }
        let total = total?;
        let index = index?;
        if total == 0 || index >= total {
            return None;
        }
        Some(Self { index, total })
    }

    /// `shard 2/4` (1-based for people, `index` stays 0-based).
    pub fn label(self) -> String {
        format!("shard {}/{}", self.index + 1, self.total)
    }
}

/// One test, independent of the shard that ran it.
///
/// `class` is fully qualified, `method` is the base method name and `params`
/// keeps the parameter suffix exactly as the runner wrote it (`[0]`, `[slow]`,
/// `(param=1)`), so two parameterized cases stay apart.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TestIdentity {
    pub class: String,
    pub method: String,
    pub params: String,
}

impl TestIdentity {
    /// Build an identity from a class and a method name.
    ///
    /// The method may carry a parameter suffix; it is split off. A method
    /// that is empty after trimming is treated as a class-level entry and the
    /// suffix is dropped.
    pub fn new(class: &str, method: &str) -> Self {
        let (method, params) = split_params(method.trim());
        let method = method.trim();
        Self {
            class: class.trim().to_string(),
            method: method.to_string(),
            params: if method.is_empty() {
                String::new()
            } else {
                params.to_string()
            },
        }
    }

    /// Parse a runner display name.
    ///
    /// Accepted forms:
    /// - `com.app.NoteValidatorTest#rejectsBlankTitle[0]` (am instrument)
    /// - `com.app.NoteValidatorTest > rejectsBlankTitle` (JUnit 5 display)
    /// - `com.app.NoteValidatorTest.rejectsBlankTitle` (Gradle)
    /// - `com.app.NoteValidatorTest` (a class-level entry)
    ///
    /// The dotted form is ambiguous: a name with no separator is read as a
    /// class when its last segment starts upper-case (the class convention)
    /// and as a method otherwise. Empty text returns `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        if let Some((class, method)) = text.split_once('#') {
            return Self::from_parts(class, method);
        }
        if let Some((class, method)) = text.split_once('>') {
            return Self::from_parts(class, method);
        }
        let Some((head, tail)) = text.rsplit_once('.') else {
            // A bare name is a class only when it is one token: `not a test`
            // is prose from a log line, not an identity.
            if text.split_whitespace().count() > 1 {
                return None;
            }
            return Some(Self {
                class: text.to_string(),
                method: String::new(),
                params: String::new(),
            });
        };
        if head.trim().is_empty() {
            return None;
        }
        if tail.chars().next().is_some_and(char::is_uppercase) {
            return Some(Self {
                class: text.to_string(),
                method: String::new(),
                params: String::new(),
            });
        }
        Some(Self::new(head, tail))
    }

    fn from_parts(class: &str, method: &str) -> Option<Self> {
        if class.trim().is_empty() {
            return None;
        }
        Some(Self::new(class, method))
    }

    /// Stable merge key: `class#method[params]`, or just the class for a
    /// class-level entry.
    pub fn key(&self) -> String {
        if self.method.is_empty() {
            return self.class.clone();
        }
        format!("{}#{}{}", self.class, self.method, self.params)
    }

    /// Name shown in the results tree, `class.method[params]`.
    pub fn display(&self) -> String {
        if self.method.is_empty() {
            return self.class.clone();
        }
        format!("{}.{}{}", self.class, self.method, self.params)
    }

    /// Whether the runner reported a parameter suffix.
    pub fn is_parameterized(&self) -> bool {
        !self.params.is_empty()
    }

    /// The class part, for grouping by test class.
    pub fn class_key(&self) -> &str {
        &self.class
    }
}

/// Split a method name into its base name and its parameter suffix.
fn split_params(method: &str) -> (&str, &str) {
    match method.find(|character| character == '[' || character == '(') {
        Some(position) => (&method[..position], &method[position..]),
        None => (method, ""),
    }
}

/// Outcome of one case in one shard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShardOutcome {
    /// The case ran and every assertion passed.
    Passed,
    /// An assertion failed or the test errored.
    Failed,
    /// Ignored, disabled or an assumption failed.
    Skipped,
    /// The report did not say (for example a crashed worker).
    Unknown,
}

impl ShardOutcome {
    /// Normalize the spellings JUnit XML, Gradle and `am instrument` use.
    ///
    /// Unknown words map to [`Unknown`](Self::Unknown) instead of being
    /// guessed, so a malformed report is never counted as a pass.
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "passed" | "pass" | "success" | "successful" | "ok" | "green" => Self::Passed,
            "failed" | "failure" | "fail" | "error" | "errored" | "crash" | "crashed" | "red" => {
                Self::Failed
            }
            "skipped" | "skip" | "ignored" | "ignore" | "disabled" | "assumption failure"
            | "assumption failed" => Self::Skipped,
            _ => Self::Unknown,
        }
    }

    /// Short label for a results row.
    pub fn label(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Unknown => "unknown",
        }
    }

    /// Whether this outcome is a failure.
    pub fn is_failure(self) -> bool {
        matches!(self, Self::Failed)
    }

    /// Whether the report stated something definite.
    pub fn is_finished(self) -> bool {
        !matches!(self, Self::Unknown)
    }

    /// Merge weight: a failure is never hidden by a later pass.
    fn severity(self) -> u8 {
        match self {
            Self::Failed => 3,
            Self::Passed => 2,
            Self::Skipped => 1,
            Self::Unknown => 0,
        }
    }
}

/// One case as reported by one shard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseResult {
    pub identity: TestIdentity,
    pub outcome: ShardOutcome,
    /// Wall-clock duration in milliseconds as reported by the runner.
    pub duration_ms: u64,
}

impl CaseResult {
    pub fn new(identity: TestIdentity, outcome: ShardOutcome, duration_ms: u64) -> Self {
        Self {
            identity,
            outcome,
            duration_ms,
        }
    }
}

/// Everything one shard reported: its index, the device it ran on and the
/// cases in report order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardReport {
    pub index: u32,
    pub device: Option<String>,
    pub cases: Vec<CaseResult>,
}

impl ShardReport {
    /// An empty report for `index`, with no device recorded.
    pub fn new(index: u32) -> Self {
        Self {
            index,
            device: None,
            cases: Vec::new(),
        }
    }

    /// An empty report for `index` that ran on `device`.
    pub fn on_device(index: u32, device: &str) -> Self {
        Self {
            index,
            device: Some(device.to_string()),
            cases: Vec::new(),
        }
    }

    /// Append one already-typed case.
    pub fn push(&mut self, case: CaseResult) {
        self.cases.push(case);
    }

    /// Parse `name` and append the case.
    ///
    /// Returns `false` (and changes nothing) when the name is not a test
    /// identity, so a garbage line from a runner log cannot poison the merge.
    pub fn record(&mut self, name: &str, outcome: ShardOutcome, duration_ms: u64) -> bool {
        match TestIdentity::parse(name) {
            Some(identity) => {
                self.push(CaseResult::new(identity, outcome, duration_ms));
                true
            }
            None => false,
        }
    }

    /// Failed cases in report order.
    pub fn failures(&self) -> Vec<&CaseResult> {
        self.cases
            .iter()
            .filter(|case| case.outcome.is_failure())
            .collect()
    }

    /// Whether the report has no cases at all.
    pub fn is_empty(&self) -> bool {
        self.cases.is_empty()
    }

    /// Device name, or `unknown device` when the runner did not report one.
    pub fn device_label(&self) -> &str {
        self.device.as_deref().unwrap_or("unknown device")
    }
}

/// One test after all shards were merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedCase {
    pub identity: TestIdentity,
    /// Worst outcome across the shards that ran it.
    pub outcome: ShardOutcome,
    /// Longest duration reported for it (a retry may be faster or slower).
    pub duration_ms: u64,
    /// Shard indices that reported it, sorted and deduplicated.
    pub shards: Vec<u32>,
    /// How many result entries were merged (retries included).
    pub attempts: usize,
}

/// One test whose outcome differed between shards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub identity: TestIdentity,
    /// `(shard, outcome)` pairs, deduplicated, sorted by shard then outcome.
    pub outcomes: Vec<(u32, ShardOutcome)>,
}

/// Result of merging every shard report of one suite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReport {
    /// How many shards the plan had.
    pub total_shards: u32,
    /// Unique tests, sorted by merge key.
    pub cases: Vec<MergedCase>,
    /// Tests reported more than once (several shards or a retry).
    pub duplicates: Vec<TestIdentity>,
    /// Tests whose outcomes disagreed.
    pub conflicts: Vec<Conflict>,
    /// Planned shard indices with no report, sorted.
    pub missing_shards: Vec<u32>,
    /// Reported indices outside the plan, sorted and deduplicated.
    pub unexpected_shards: Vec<u32>,
}

impl MergeReport {
    /// Passed, failed, skipped and unknown counts over the unique tests.
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let mut passed = 0;
        let mut failed = 0;
        let mut skipped = 0;
        let mut unknown = 0;
        for case in &self.cases {
            match case.outcome {
                ShardOutcome::Passed => passed += 1,
                ShardOutcome::Failed => failed += 1,
                ShardOutcome::Skipped => skipped += 1,
                ShardOutcome::Unknown => unknown += 1,
            }
        }
        (passed, failed, skipped, unknown)
    }

    /// One status line, e.g.
    /// `3 tests from 2/2 shards: 2 passed, 1 failed, 0 skipped`.
    ///
    /// Problem counts are appended only when they are non-zero.
    pub fn summary(&self) -> String {
        let (passed, failed, skipped, unknown) = self.counts();
        let reported = self.total_shards as usize - self.missing_shards.len();
        let mut text = format!(
            "{} tests from {}/{} shards: {} passed, {} failed, {} skipped",
            self.cases.len(),
            reported,
            self.total_shards,
            passed,
            failed,
            skipped
        );
        if unknown > 0 {
            text.push_str(&format!(", {unknown} unknown"));
        }
        if !self.duplicates.is_empty() {
            text.push_str(&format!("; {} duplicated", self.duplicates.len()));
        }
        if !self.conflicts.is_empty() {
            text.push_str(&format!("; {} conflicting", self.conflicts.len()));
        }
        if !self.missing_shards.is_empty() {
            text.push_str(&format!("; {} shards missing", self.missing_shards.len()));
        }
        if !self.unexpected_shards.is_empty() {
            text.push_str(&format!(
                "; {} unexpected shards",
                self.unexpected_shards.len()
            ));
        }
        text
    }

    /// Merged failed tests, sorted by merge key.
    pub fn failed(&self) -> Vec<&MergedCase> {
        self.cases
            .iter()
            .filter(|case| case.outcome.is_failure())
            .collect()
    }

    /// The merged entry for one identity, if it ran.
    pub fn case(&self, identity: &TestIdentity) -> Option<&MergedCase> {
        self.cases
            .iter()
            .find(|case| case.identity == *identity)
    }

    /// Whether every planned shard reported something.
    pub fn is_complete(&self) -> bool {
        self.missing_shards.is_empty()
    }
}

/// Merge the reports of one sharded run.
///
/// Reports may arrive in any order and a shard may report twice (a retry or a
/// second device); entries are merged by identity. Cases from an unexpected
/// shard are still kept - the index is listed in
/// [`unexpected_shards`](MergeReport::unexpected_shards) so the caller can
/// decide - and `missing_shards` is computed from the plan only.
pub fn merge(plan: &ShardPlan, reports: &[ShardReport]) -> MergeReport {
    struct Accumulator {
        identity: TestIdentity,
        outcome: ShardOutcome,
        duration_ms: u64,
        shards: Vec<u32>,
        attempts: usize,
        outcomes: Vec<(u32, ShardOutcome)>,
    }

    let mut cases: BTreeMap<String, Accumulator> = BTreeMap::new();
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let mut unexpected: BTreeSet<u32> = BTreeSet::new();

    for report in reports {
        if plan.contains(report.index) {
            seen.insert(report.index);
        } else {
            unexpected.insert(report.index);
        }
        for case in &report.cases {
            let entry = cases.entry(case.identity.key()).or_insert_with(|| Accumulator {
                identity: case.identity.clone(),
                outcome: case.outcome,
                duration_ms: case.duration_ms,
                shards: Vec::new(),
                attempts: 0,
                outcomes: Vec::new(),
            });
            entry.attempts += 1;
            entry.duration_ms = entry.duration_ms.max(case.duration_ms);
            if case.outcome.severity() > entry.outcome.severity() {
                entry.outcome = case.outcome;
            }
            if !entry.shards.contains(&report.index) {
                entry.shards.push(report.index);
            }
            let pair = (report.index, case.outcome);
            if !entry.outcomes.contains(&pair) {
                entry.outcomes.push(pair);
            }
        }
    }

    let mut merged = Vec::with_capacity(cases.len());
    let mut duplicates = Vec::new();
    let mut conflicts = Vec::new();
    for (_, mut accumulator) in cases {
        accumulator.shards.sort_unstable();
        accumulator
            .outcomes
            .sort_by_key(|(shard, outcome)| (*shard, outcome.severity()));
        if accumulator.attempts > 1 {
            duplicates.push(accumulator.identity.clone());
        }
        let distinct: BTreeSet<ShardOutcome> =
            accumulator.outcomes.iter().map(|(_, outcome)| *outcome).collect();
        if distinct.len() > 1 {
            conflicts.push(Conflict {
                identity: accumulator.identity.clone(),
                outcomes: accumulator.outcomes.clone(),
            });
        }
        merged.push(MergedCase {
            identity: accumulator.identity,
            outcome: accumulator.outcome,
            duration_ms: accumulator.duration_ms,
            shards: accumulator.shards,
            attempts: accumulator.attempts,
        });
    }

    let missing_shards = plan
        .indices()
        .into_iter()
        .filter(|index| !seen.contains(index))
        .collect();

    MergeReport {
        total_shards: plan.total(),
        cases: merged,
        duplicates,
        conflicts,
        missing_shards,
        unexpected_shards: unexpected.into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(text: &str) -> TestIdentity {
        TestIdentity::parse(text).expect("valid identity")
    }

    fn report(index: u32, cases: &[(&str, ShardOutcome, u64)]) -> ShardReport {
        let mut report = ShardReport::new(index);
        for (name, outcome, duration) in cases {
            assert!(report.record(name, *outcome, *duration), "bad sample: {name}");
        }
        report
    }

    #[test]
    fn plan_rejects_zero_shards() {
        let error = ShardPlan::new(0).expect_err("zero shards");
        assert_eq!(error, ShardError::ZeroShards);
        assert_eq!(error.message(), "a shard plan needs at least one shard");
        assert_eq!(error.to_string(), error.message());
    }

    #[test]
    fn plan_indices_and_args() {
        let plan = ShardPlan::new(3).expect("plan");
        assert_eq!(plan.total(), 3);
        assert_eq!(plan.indices(), [0, 1, 2]);
        assert!(plan.contains(2));
        assert!(!plan.contains(3));
        assert_eq!(
            plan.args(1).expect("args"),
            ["-e", "numShards", "3", "-e", "shardIndex", "1"]
        );
        let error = plan.args(3).expect_err("out of range");
        assert_eq!(error, ShardError::IndexOutOfRange { index: 3, total: 3 });
        assert_eq!(error.message(), "shard index 3 is outside 0..3");
    }

    #[test]
    fn plan_describe_reads_naturally() {
        assert_eq!(ShardPlan::new(1).expect("plan").describe(), "1 shard");
        assert_eq!(
            ShardPlan::new(4).expect("plan").describe(),
            "4 shards, indices 0..4"
        );
    }

    #[test]
    fn assignment_round_trips_through_args() {
        let assignment = ShardPlan::new(4).expect("plan").assignment(2).expect("shard");
        assert_eq!(assignment.label(), "shard 3/4");
        let args = assignment.args();
        assert_eq!(ShardAssignment::parse(&args), Some(assignment));
    }

    #[test]
    fn assignment_parse_accepts_adb_spellings_and_first_value_wins() {
        let args = [
            "--es", "numShards", "2", "--ei", "shardIndex", "1", "-e", "numShards", "9",
        ];
        assert_eq!(
            ShardAssignment::parse(&args),
            Some(ShardAssignment { index: 1, total: 2 })
        );
        // `-e` without a value, unknown keys and non-numeric values are inert.
        assert_eq!(ShardAssignment::parse(&["-e", "numShards", "2"]), None);
        assert_eq!(
            ShardAssignment::parse(&["-e", "numShards", "2", "-e", "shardIndex"]),
            None
        );
        assert_eq!(
            ShardAssignment::parse(&["-e", "numShards", "x", "-e", "shardIndex", "0"]),
            None
        );
        assert_eq!(
            ShardAssignment::parse(&["-e", "numShards", "2", "-e", "shardIndex", "2"]),
            None
        );
        assert_eq!(
            ShardAssignment::parse(&["-e", "numShards", "0", "-e", "shardIndex", "0"]),
            None
        );
    }

    #[test]
    fn identity_parses_am_instrument_form_with_parameters() {
        let test = identity("com.app.NoteValidatorTest#rejectsBlankTitle[0]");
        assert_eq!(test.class, "com.app.NoteValidatorTest");
        assert_eq!(test.method, "rejectsBlankTitle");
        assert_eq!(test.params, "[0]");
        assert!(test.is_parameterized());
        assert_eq!(test.key(), "com.app.NoteValidatorTest#rejectsBlankTitle[0]");
        assert_eq!(
            test.display(),
            "com.app.NoteValidatorTest.rejectsBlankTitle[0]"
        );
        assert_eq!(test.class_key(), "com.app.NoteValidatorTest");
    }

    #[test]
    fn identity_parses_gradle_and_display_forms() {
        let gradle = identity("com.app.NoteValidatorTest.rejectsBlankTitle");
        assert_eq!(gradle.class, "com.app.NoteValidatorTest");
        assert_eq!(gradle.method, "rejectsBlankTitle");
        assert_eq!(gradle.params, "");

        let display = identity("NoteValidatorTest > accepts[slow](param=1)");
        assert_eq!(display.class, "NoteValidatorTest");
        assert_eq!(display.method, "accepts");
        assert_eq!(display.params, "[slow](param=1)");
    }

    #[test]
    fn identity_class_only_forms() {
        let dotted = identity("com.app.NoteValidatorTest");
        assert_eq!(dotted.class, "com.app.NoteValidatorTest");
        assert_eq!(dotted.method, "");
        assert_eq!(dotted.key(), "com.app.NoteValidatorTest");

        let bare = identity("NoteValidatorTest");
        assert_eq!(bare.class, "NoteValidatorTest");
        assert_eq!(bare.method, "");

        // An explicit separator with an empty method stays class-level.
        let explicit = identity("com.app.NoteValidatorTest#");
        assert_eq!(explicit.method, "");
        assert_eq!(explicit.params, "");
    }

    #[test]
    fn identity_rejects_empty_and_separator_only_text() {
        assert_eq!(TestIdentity::parse(""), None);
        assert_eq!(TestIdentity::parse("   "), None);
        assert_eq!(TestIdentity::parse("#method"), None);
        assert_eq!(TestIdentity::parse("> method"), None);
        assert_eq!(TestIdentity::parse(".method"), None);
    }

    #[test]
    fn identity_nested_class_and_windows_paths_do_not_confuse_it() {
        let nested = identity("com.app.Outer$InnerTest#works");
        assert_eq!(nested.class, "com.app.Outer$InnerTest");
        assert_eq!(nested.method, "works");
    }

    #[test]
    fn outcome_parse_normalizes_known_spellings() {
        assert_eq!(ShardOutcome::parse(" PASSED "), ShardOutcome::Passed);
        assert_eq!(ShardOutcome::parse("failure"), ShardOutcome::Failed);
        assert_eq!(ShardOutcome::parse("ERROR"), ShardOutcome::Failed);
        assert_eq!(ShardOutcome::parse("crashed"), ShardOutcome::Failed);
        assert_eq!(ShardOutcome::parse("skipped"), ShardOutcome::Skipped);
        assert_eq!(ShardOutcome::parse("Ignored"), ShardOutcome::Skipped);
        assert_eq!(
            ShardOutcome::parse("assumption failure"),
            ShardOutcome::Skipped
        );
        assert_eq!(ShardOutcome::parse("pending"), ShardOutcome::Unknown);
        assert_eq!(ShardOutcome::parse(""), ShardOutcome::Unknown);
        assert_eq!(ShardOutcome::parse("banana"), ShardOutcome::Unknown);
        assert_eq!(ShardOutcome::Failed.label(), "failed");
        assert!(ShardOutcome::Failed.is_failure());
        assert!(!ShardOutcome::Passed.is_failure());
        assert!(ShardOutcome::Passed.is_finished());
        assert!(!ShardOutcome::Unknown.is_finished());
    }

    #[test]
    fn report_records_cases_and_lists_failures() {
        let mut report = ShardReport::on_device(0, "Pixel_8");
        assert_eq!(report.device_label(), "Pixel_8");
        assert!(report.is_empty());
        assert!(report.record("com.app.FooTest#ok", ShardOutcome::Passed, 12));
        assert!(report.record(
            "com.app.FooTest#bad",
            ShardOutcome::Failed,
            34
        ));
        assert!(!report.record("not a test", ShardOutcome::Passed, 1));
        assert!(!report.record("   ", ShardOutcome::Passed, 1));
        assert_eq!(report.cases.len(), 2);
        let failures = report.failures();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].identity.method, "bad");
        assert_eq!(ShardReport::new(1).device_label(), "unknown device");
    }

    #[test]
    fn merge_two_disjoint_shards_covers_the_suite() {
        let plan = ShardPlan::new(2).expect("plan");
        let reports = [
            report(
                0,
                &[
                    ("com.app.FooTest#one", ShardOutcome::Passed, 10),
                    ("com.app.FooTest#two", ShardOutcome::Failed, 20),
                ],
            ),
            report(
                1,
                &[("com.app.BarTest#three", ShardOutcome::Passed, 30)],
            ),
        ];
        let merged = merge(&plan, &reports);
        assert_eq!(merged.cases.len(), 3);
        assert_eq!(merged.counts(), (2, 1, 0, 0));
        assert!(merged.is_complete());
        assert!(merged.duplicates.is_empty());
        assert!(merged.conflicts.is_empty());
        let failed: Vec<String> = merged
            .failed()
            .iter()
            .map(|case| case.identity.display())
            .collect();
        assert_eq!(failed, ["com.app.FooTest.two"]);
        assert_eq!(
            merged.summary(),
            "3 tests from 2/2 shards: 2 passed, 1 failed, 0 skipped"
        );
        assert!(merged
            .case(&identity("com.app.BarTest#three"))
            .is_some());
    }

    #[test]
    fn merge_same_case_from_two_shards_is_one_entry() {
        let plan = ShardPlan::new(2).expect("plan");
        let reports = [
            report(0, &[("com.app.FooTest#retry", ShardOutcome::Passed, 50)]),
            report(1, &[("com.app.FooTest#retry", ShardOutcome::Passed, 70)]),
        ];
        let merged = merge(&plan, &reports);
        assert_eq!(merged.cases.len(), 1);
        let case = &merged.cases[0];
        assert_eq!(case.attempts, 2);
        assert_eq!(case.shards, [0, 1]);
        assert_eq!(case.duration_ms, 70);
        assert_eq!(case.outcome, ShardOutcome::Passed);
        assert_eq!(merged.duplicates.len(), 1);
        assert!(merged.conflicts.is_empty());
        assert_eq!(
            merged.summary(),
            "1 tests from 2/2 shards: 1 passed, 0 failed, 0 skipped; 1 duplicated"
        );
    }

    #[test]
    fn merge_conflicting_outcomes_keep_the_failure() {
        let plan = ShardPlan::new(2).expect("plan");
        let reports = [
            report(0, &[("com.app.FooTest#flaky", ShardOutcome::Passed, 10)]),
            report(1, &[("com.app.FooTest#flaky", ShardOutcome::Failed, 15)]),
        ];
        let merged = merge(&plan, &reports);
        let case = &merged.cases[0];
        assert_eq!(case.outcome, ShardOutcome::Failed);
        assert_eq!(merged.conflicts.len(), 1);
        let conflict = &merged.conflicts[0];
        assert_eq!(conflict.identity.method, "flaky");
        assert_eq!(
            conflict.outcomes,
            [(0, ShardOutcome::Passed), (1, ShardOutcome::Failed)]
        );
        assert!(merged.summary().contains("1 conflicting"));
    }

    #[test]
    fn merge_reports_missing_and_unexpected_shards() {
        let plan = ShardPlan::new(3).expect("plan");
        let reports = [
            report(0, &[("com.app.FooTest#one", ShardOutcome::Passed, 1)]),
            report(5, &[("com.app.FooTest#five", ShardOutcome::Passed, 1)]),
        ];
        let merged = merge(&plan, &reports);
        assert_eq!(merged.missing_shards, [1, 2]);
        assert_eq!(merged.unexpected_shards, [5]);
        assert!(!merged.is_complete());
        assert_eq!(
            merged.summary(),
            "2 tests from 1/3 shards: 2 passed, 0 failed, 0 skipped; 2 shards missing; 1 unexpected shards"
        );
    }

    #[test]
    fn merge_keeps_parameterized_cases_apart() {
        let plan = ShardPlan::new(1).expect("plan");
        let reports = [report(
            0,
            &[
                ("com.app.FooTest#case[0]", ShardOutcome::Passed, 1),
                ("com.app.FooTest#case[1]", ShardOutcome::Failed, 2),
                ("com.app.FooTest#case(param=a)", ShardOutcome::Passed, 3),
            ],
        )];
        let merged = merge(&plan, &reports);
        assert_eq!(merged.cases.len(), 3);
        assert_eq!(merged.counts(), (2, 1, 0, 0));
    }

    #[test]
    fn merge_same_shard_twice_counts_once_for_completeness() {
        let plan = ShardPlan::new(2).expect("plan");
        let reports = [
            report(0, &[("com.app.FooTest#one", ShardOutcome::Passed, 5)]),
            report(0, &[("com.app.FooTest#one", ShardOutcome::Failed, 9)]),
        ];
        let merged = merge(&plan, &reports);
        assert_eq!(merged.missing_shards, [1]);
        assert_eq!(merged.cases.len(), 1);
        assert_eq!(merged.cases[0].outcome, ShardOutcome::Failed);
        assert_eq!(merged.cases[0].shards, [0]);
        assert_eq!(merged.cases[0].attempts, 2);
        assert_eq!(merged.conflicts[0].outcomes.len(), 2);
    }

    #[test]
    fn merge_empty_reports_marks_every_shard_missing() {
        let plan = ShardPlan::new(2).expect("plan");
        let merged = merge(&plan, &[]);
        assert!(merged.cases.is_empty());
        assert_eq!(merged.missing_shards, [0, 1]);
        assert_eq!(merged.counts(), (0, 0, 0, 0));
        assert_eq!(
            merged.summary(),
            "0 tests from 0/2 shards: 0 passed, 0 failed, 0 skipped; 2 shards missing"
        );
        assert!(merged.failed().is_empty());
    }

    #[test]
    fn merge_counts_skipped_and_unknown_separately() {
        let plan = ShardPlan::new(1).expect("plan");
        let reports = [report(
            0,
            &[
                ("com.app.FooTest#skip", ShardOutcome::Skipped, 1),
                ("com.app.FooTest#lost", ShardOutcome::Unknown, 2),
                ("com.app.FooTest#pass", ShardOutcome::Passed, 3),
            ],
        )];
        let merged = merge(&plan, &reports);
        assert_eq!(merged.counts(), (1, 0, 1, 1));
        assert_eq!(
            merged.summary(),
            "3 tests from 1/1 shards: 1 passed, 0 failed, 1 skipped, 1 unknown"
        );
    }

    #[test]
    fn malformed_names_and_outcomes_never_panic() {
        let samples = [
            "",
            " ",
            "#",
            "##",
            ">",
            ".",
            "..",
            "...",
            "foo.",
            ".foo",
            "Foo#bar[baz",
            "Foo#bar(baz",
            "Foo > > bar",
            "a\tb",
            "com.app.FooTest#\u{1F600}",
            "\u{0}\u{1}\u{2}",
            "com.app.FooTest#method[0][1](x)",
        ];
        for sample in samples {
            let _ = TestIdentity::parse(sample);
            let _ = ShardOutcome::parse(sample);
            let mut report = ShardReport::new(0);
            let _ = report.record(sample, ShardOutcome::Unknown, 0);
        }
        let plan = ShardPlan::new(1).expect("plan");
        let merged = merge(&plan, &[ShardReport::new(0)]);
        assert!(merged.is_complete());
        assert_eq!(merged.summary(), "0 tests from 1/1 shards: 0 passed, 0 failed, 0 skipped");
    }

    #[test]
    fn large_indices_do_not_overflow() {
        let plan = ShardPlan::new(u32::MAX).expect("plan");
        assert!(plan.contains(u32::MAX - 1));
        assert!(!plan.contains(u32::MAX));
        let assignment = plan.assignment(u32::MAX - 1).expect("last shard");
        assert_eq!(assignment.label(), format!("shard {}/{}", u32::MAX, u32::MAX));
        assert_eq!(
            ShardAssignment::parse(&assignment.args()),
            Some(assignment)
        );
    }
}
