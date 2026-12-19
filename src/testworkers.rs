//! Parallel test worker attribution (catalog RS-630).
//!
//! A Gradle test task with `maxParallelForks > 1` runs tests in several forked
//! JVMs at once, and the console output of those workers arrives interleaved.
//! A single shared parser that assumes "the next indented line belongs to the
//! last test" mislabels a stack frame as soon as another worker prints between
//! a failure header and its trace. This module keeps one small state machine
//! per worker, so every block stays attached to the test that opened it.
//!
//! # Input format
//!
//! The input is the merged plain-console stream of one test task. It is line
//! based and never rejected as a whole; unknown lines are kept in
//! [`RunLog::detached`].
//!
//! ```text
//! > Task :app:testDebugUnitTest
//! Gradle Test Executor 1 started.
//! Gradle Test Executor 2 started.
//! [1] com.example.notes.NoteValidatorTest > rejectsBlankTitle FAILED (0.142s)
//! [1]     java.lang.AssertionError: expected:<false> but was:<true>
//! [1]         at com.example.notes.NoteValidatorTest.rejectsBlankTitle(NoteValidatorTest.kt:42)
//! [2] com.example.notes.EditorTest > savesDraft PASSED
//! [1]         at org.junit.runners.JUnit4.run(JUnit4.java:120)
//! [2] com.example.notes.EditorTest > savesDraft STANDARD_OUT
//! [2]     draft saved to cache
//! Gradle Test Executor 2 finished.
//! ```
//!
//! - **Worker tag**: `[N] `, `Gradle Test Executor N > ` or `Worker N: ` at
//!   column 0. Tags always start a line; an indented `[2]` is test output, not
//!   a tag.
//! - **Lifecycle**: `Gradle Test Executor N started.` and
//!   `Gradle Test Executor N finished.`.
//! - **Event**: `<class> > <display name> <OUTCOME>`, where the class has no
//!   whitespace and the outcome is the case-sensitive Gradle token `PASSED`,
//!   `FAILED`, `SKIPPED`, `IGNORED` or `STANDARD_OUT` / `STANDARD_ERROR`.
//!   Parameter suffixes such as `test[0]`, `test[a=1]` and `test[when a > b]`
//!   are part of the display name and therefore of the test identity.
//! - **Duration**: an optional `(123ms)`, `(1.5s)` or `(2 s)` suffix after the
//!   outcome is read as milliseconds.
//! - **Body**: lines indented after a header belong to that header. A failure
//!   body is parsed into an exception line and stack frames; an output body is
//!   kept verbatim.
//!
//! # Attribution rules
//!
//! 1. A tagged line belongs to its worker, even after that worker finished.
//! 2. An untagged header belongs to a worker only when exactly one worker is
//!    open; otherwise it is [`UNATTRIBUTED`] (worker 0) instead of a guess.
//! 3. An untagged body line continues the most recent header's worker, or the
//!    only worker with an open block.
//! 4. Every worker keeps its own open block, so interleaved output from
//!    another worker cannot steal a stack frame.
//!
//! # Merging
//!
//! The same test can run more than once (retries, several devices). Merged
//! tests are listed once per `class` + display name: the merged outcome uses
//! `FAILED > PASSED > SKIPPED > UNKNOWN` so a failure is never hidden by a
//! later pass, `conflict` marks a run that both passed and failed, the
//! duration is the slowest run and the first failure is kept.
//!
//! The module is std-only and self-contained, so it can be compiled and tested
//! on its own:
//!
//! ```text
//! rustc --edition 2021 --test src/testworkers.rs -o testworkers_tests.exe
//! ```

use std::collections::{BTreeMap, BTreeSet};

/// Worker id used for lines and tests that carry no worker identity.
pub const UNATTRIBUTED: u32 = 0;

/// Class-name prefixes treated as test framework code by
/// [`Frame::is_framework`].
pub const FRAMEWORK_PREFIXES: &[&str] = &[
    "androidx.test.",
    "com.sun.",
    "dalvik.",
    "java.",
    "javax.",
    "jdk.",
    "junit.",
    "kotlin.",
    "kotlinx.",
    "libcore.",
    "org.gradle.",
    "org.junit.",
    "org.robolectric.",
    "sun.",
];

/// Outcome of one test event.
///
/// The variants are not ordered by `Ord` on purpose: [`Outcome::merge`]
/// defines the only ordering the view needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// The test ran and passed.
    Passed,
    /// The test was skipped or ignored.
    Skipped,
    /// The runner did not report a usable outcome.
    Unknown,
    /// The test ran and failed.
    Failed,
}

impl Outcome {
    /// Parse a Gradle outcome token.
    ///
    /// Matching is case-sensitive: a display name ending in the word
    /// `passed` must not turn a header into a result.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "PASSED" => Some(Self::Passed),
            "FAILED" => Some(Self::Failed),
            "SKIPPED" | "IGNORED" => Some(Self::Skipped),
            "UNKNOWN" => Some(Self::Unknown),
            _ => None,
        }
    }

    /// The token written back to a report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "PASSED",
            Self::Skipped => "SKIPPED",
            Self::Unknown => "UNKNOWN",
            Self::Failed => "FAILED",
        }
    }

    /// Whether this outcome is a failure.
    pub fn is_failure(self) -> bool {
        self == Self::Failed
    }

    /// The more significant of two outcomes.
    ///
    /// Significance is `FAILED > PASSED > SKIPPED > UNKNOWN`: a failure is
    /// never hidden, a real pass is more informative than a skip, and an
    /// unknown outcome only wins when nothing better was reported.
    pub fn merge(self, other: Self) -> Self {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::Skipped => 1,
            Self::Passed => 2,
            Self::Failed => 3,
        }
    }
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One parsed stack frame of a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The line as written, trimmed.
    pub raw: String,
    /// Declaring class, when the member was qualified.
    pub class: Option<String>,
    /// Method or constructor name.
    pub method: Option<String>,
    /// Source file name, when the runtime knew it.
    pub file: Option<String>,
    /// 1-based source line, when the runtime knew it.
    pub line: Option<u32>,
}

impl Frame {
    /// Parse a frame line such as
    /// `at com.example.FooTest.bar(FooTest.kt:42)`.
    ///
    /// Returns `None` when the line is not a frame.
    pub fn parse(line: &str) -> Option<Self> {
        let raw = line.trim();
        let rest = raw.strip_prefix("at ")?.trim();
        if rest.is_empty() {
            return None;
        }

        let (member, location) = match rest.rfind('(') {
            Some(open) if rest.ends_with(')') => (&rest[..open], Some(&rest[open + 1..rest.len() - 1])),
            _ => (rest, None),
        };
        let member = member.trim();
        if member.is_empty() {
            return None;
        }

        let (class, method) = match member.rfind('.') {
            Some(dot) => (
                Some(member[..dot].to_string()),
                Some(member[dot + 1..].to_string()),
            ),
            None => (None, Some(member.to_string())),
        };
        let (file, line) = split_location(location);

        Some(Self {
            raw: raw.to_string(),
            class,
            method,
            file,
            line,
        })
    }

    /// `file:line`, `file`, or `None` when the frame has no source location.
    pub fn location(&self) -> Option<String> {
        match (&self.file, self.line) {
            (Some(file), Some(line)) => Some(format!("{file}:{line}")),
            (Some(file), None) => Some(file.clone()),
            _ => None,
        }
    }

    /// Whether the frame belongs to a runtime, framework or test library.
    ///
    /// A frame without a class counts as framework: it cannot be app code.
    pub fn is_framework(&self) -> bool {
        match &self.class {
            Some(class) => FRAMEWORK_PREFIXES
                .iter()
                .any(|prefix| class.starts_with(prefix)),
            None => true,
        }
    }
}

fn split_location(location: Option<&str>) -> (Option<String>, Option<u32>) {
    let Some(location) = location else {
        return (None, None);
    };
    let location = location.trim();
    if location.is_empty() || location == "Native Method" || location == "Unknown Source" {
        return (None, None);
    }
    match location.rsplit_once(':') {
        Some((file, line)) if !file.is_empty() => match line.trim().parse::<u32>() {
            Ok(line) => (Some(file.to_string()), Some(line)),
            Err(_) => (Some(location.to_string()), None),
        },
        _ => (Some(location.to_string()), None),
    }
}

/// The assertion or exception that failed a test.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Failure {
    /// Exception class of the first exception line, e.g.
    /// `java.lang.AssertionError`.
    pub exception: Option<String>,
    /// Message of that line, without the class name.
    pub message: Option<String>,
    /// Parsed `at ...` frames, in the order written.
    pub frames: Vec<Frame>,
    /// Every body line verbatim, including causes and suppressed traces.
    pub raw: Vec<String>,
}

impl Failure {
    /// The first frame that is app code and has a source location.
    ///
    /// Framework frames (JUnit, the JVM, AndroidX Test) are skipped because
    /// they never point at the test the developer wants to open.
    pub fn first_app_frame(&self) -> Option<&Frame> {
        self.frames
            .iter()
            .find(|frame| !frame.is_framework() && frame.file.is_some())
    }

    /// One line for a result row: `Exception: message`.
    pub fn summary(&self) -> String {
        match (&self.exception, &self.message) {
            (Some(exception), Some(message)) if !message.is_empty() => {
                format!("{exception}: {message}")
            }
            (Some(exception), _) => exception.clone(),
            (None, Some(message)) => message.clone(),
            (None, None) => "test failed".to_string(),
        }
    }
}

fn push_failure_line(failure: &mut Failure, line: &str) {
    failure.raw.push(line.to_string());
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }
    if trimmed.starts_with("at ") {
        if let Some(frame) = Frame::parse(trimmed) {
            failure.frames.push(frame);
        }
        return;
    }
    if failure.exception.is_none() && looks_like_exception(trimmed) {
        let (exception, message) = split_exception(trimmed);
        failure.exception = Some(exception);
        failure.message = message;
    }
}

fn looks_like_exception(text: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or("");
    let name = first.trim_end_matches(':');
    name.contains('.')
        && !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '$')
}

fn split_exception(text: &str) -> (String, Option<String>) {
    match text.split_once(": ") {
        Some((head, tail)) => (head.trim().to_string(), Some(tail.to_string())),
        None => (text.trim_end_matches(':').trim().to_string(), None),
    }
}

/// One test result reported by one worker.
#[derive(Debug, Clone, PartialEq)]
pub struct TestResult {
    /// Worker that reported it; [`UNATTRIBUTED`] when no identity was known.
    pub worker: u32,
    /// Fully qualified test class.
    pub class: String,
    /// Display name, including parameter suffixes.
    pub method: String,
    /// Reported outcome.
    pub outcome: Outcome,
    /// Runtime in milliseconds, when the runner printed it.
    pub duration_ms: Option<f64>,
    /// Standard output and error lines, verbatim and in arrival order.
    pub output: Vec<String>,
    /// Failure detail for a failed result.
    pub failure: Option<Failure>,
}

impl TestResult {
    /// An empty result for one test.
    pub fn new(worker: u32, class: &str, method: &str, outcome: Outcome) -> Self {
        Self {
            worker,
            class: class.to_string(),
            method: method.to_string(),
            outcome,
            duration_ms: None,
            output: Vec::new(),
            failure: None,
        }
    }

    /// Test identity as the report writes it: `class > method`.
    pub fn display_name(&self) -> String {
        format!("{} > {}", self.class, self.method)
    }

    /// The pair that identifies the test across workers.
    pub fn identity(&self) -> (&str, &str) {
        (&self.class, &self.method)
    }
}

/// Everything one worker reported.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkerReport {
    /// Worker id; 0 is the unattributed bucket.
    pub id: u32,
    /// Whether a `started` marker was seen (a tag alone does not set it).
    pub started: bool,
    /// Whether a `finished` marker was seen. Late output is still kept.
    pub finished: bool,
    /// Results in arrival order; a retried test appears more than once.
    pub tests: Vec<TestResult>,
}

impl WorkerReport {
    /// An empty report for `id`.
    pub fn new(id: u32) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    /// How many results have `outcome`.
    pub fn count(&self, outcome: Outcome) -> usize {
        self.tests.iter().filter(|test| test.outcome == outcome).count()
    }

    /// Number of passing results.
    pub fn passed(&self) -> usize {
        self.count(Outcome::Passed)
    }

    /// Number of failing results.
    pub fn failed(&self) -> usize {
        self.count(Outcome::Failed)
    }

    /// Number of skipped results.
    pub fn skipped(&self) -> usize {
        self.count(Outcome::Skipped)
    }

    /// Number of results without a usable outcome.
    pub fn unknown(&self) -> usize {
        self.count(Outcome::Unknown)
    }

    /// The last result for one identity, if this worker ran it.
    pub fn test(&self, class: &str, method: &str) -> Option<&TestResult> {
        self.tests
            .iter()
            .rev()
            .find(|test| test.class == class && test.method == method)
    }

    /// One line for the worker header.
    pub fn describe(&self) -> String {
        let mut text = if self.id == UNATTRIBUTED {
            format!("unattributed: {} test(s)", self.tests.len())
        } else {
            format!("worker {}: {} test(s)", self.id, self.tests.len())
        };
        let failed = self.failed();
        if failed > 0 {
            text.push_str(&format!(", {failed} failed"));
        }
        if self.started {
            text.push_str(", started");
        }
        if self.finished {
            text.push_str(", finished");
        }
        text
    }
}

/// One test after every worker's runs of it were merged.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedTest {
    /// Fully qualified test class.
    pub class: String,
    /// Display name, including parameter suffixes.
    pub method: String,
    /// Most significant outcome over all runs.
    pub outcome: Outcome,
    /// Workers that ran it, in ascending order.
    pub workers: Vec<u32>,
    /// Number of runs (retries and repeated devices included).
    pub runs: usize,
    /// Whether the runs disagree about passing and failing.
    pub conflict: bool,
    /// Slowest reported run, in milliseconds.
    pub duration_ms: Option<f64>,
    /// First failure detail seen; never dropped because a later run passed.
    pub failure: Option<Failure>,
    /// Output of every run, concatenated in worker order.
    pub output: Vec<String>,
}

impl MergedTest {
    /// Test identity as the report writes it: `class > method`.
    pub fn display_name(&self) -> String {
        format!("{} > {}", self.class, self.method)
    }

    /// Whether the merged outcome is a failure.
    pub fn failed(&self) -> bool {
        self.outcome.is_failure()
    }
}

/// Counts over a whole run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    /// Workers with a real identity (worker 0 is not counted).
    pub workers: usize,
    /// Distinct tests after merging.
    pub tests: usize,
    /// Merged tests that passed.
    pub passed: usize,
    /// Merged tests that failed.
    pub failed: usize,
    /// Merged tests that were skipped.
    pub skipped: usize,
    /// Merged tests without a usable outcome.
    pub unknown: usize,
    /// Merged tests that both passed and failed.
    pub conflicts: usize,
    /// Merged tests seen only without worker identity.
    pub unattributed_tests: usize,
    /// Lines kept outside every test block.
    pub detached_lines: usize,
}

impl Summary {
    /// One status line, e.g. `4 test(s): 2 passed, 1 failed, 1 skipped
    /// across 2 worker(s)`.
    pub fn line(&self) -> String {
        let mut text = format!(
            "{} test(s): {} passed, {} failed, {} skipped",
            self.tests, self.passed, self.failed, self.skipped
        );
        if self.unknown > 0 {
            text.push_str(&format!(", {} unknown", self.unknown));
        }
        if self.conflicts > 0 {
            text.push_str(&format!(", {} conflicting", self.conflicts));
        }
        if self.unattributed_tests > 0 {
            text.push_str(&format!(", {} unattributed", self.unattributed_tests));
        }
        text.push_str(&format!(" across {} worker(s)", self.workers));
        text
    }
}

/// The attributed result of one merged test stream.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunLog {
    /// One report per worker id that appeared, in ascending order.
    /// Worker 0 is present only when something carried no identity.
    pub workers: Vec<WorkerReport>,
    /// Distinct tests, in first-seen order by worker id then stream order.
    pub tests: Vec<MergedTest>,
    /// Lines that belong to no test block, verbatim and in stream order.
    pub detached: Vec<String>,
}

impl RunLog {
    /// Parse a merged test-worker stream.
    ///
    /// Never fails: malformed lines are detached, a truncated failure keeps
    /// the exception it did report, and empty input yields an empty log.
    pub fn parse(input: &str) -> Self {
        let mut parser = LogParser::default();
        for line in input.lines() {
            parser.feed(line);
        }
        let workers: Vec<WorkerReport> = parser.workers.into_values().collect();
        let tests = merge_tests(&workers);
        Self {
            workers,
            tests,
            detached: parser.detached,
        }
    }

    /// The report for one worker id.
    pub fn worker(&self, id: u32) -> Option<&WorkerReport> {
        self.workers.iter().find(|worker| worker.id == id)
    }

    /// The merged entry for one test identity.
    pub fn merged(&self, class: &str, method: &str) -> Option<&MergedTest> {
        self.tests
            .iter()
            .find(|test| test.class == class && test.method == method)
    }

    /// Every merged test whose outcome is a failure.
    pub fn failed(&self) -> Vec<&MergedTest> {
        self.tests
            .iter()
            .filter(|test| test.outcome.is_failure())
            .collect()
    }

    /// Counts over the whole run.
    pub fn summary(&self) -> Summary {
        let mut summary = Summary {
            workers: self
                .workers
                .iter()
                .filter(|worker| worker.id != UNATTRIBUTED)
                .count(),
            tests: self.tests.len(),
            unattributed_tests: self
                .tests
                .iter()
                .filter(|test| test.workers.len() == 1 && test.workers[0] == UNATTRIBUTED)
                .count(),
            detached_lines: self.detached.len(),
            ..Summary::default()
        };
        for test in &self.tests {
            match test.outcome {
                Outcome::Passed => summary.passed += 1,
                Outcome::Failed => summary.failed += 1,
                Outcome::Skipped => summary.skipped += 1,
                Outcome::Unknown => summary.unknown += 1,
            }
            if test.conflict {
                summary.conflicts += 1;
            }
        }
        summary
    }
}

/// Parse a merged test-worker stream; shorthand for [`RunLog::parse`].
pub fn parse(input: &str) -> RunLog {
    RunLog::parse(input)
}

fn merge_tests(workers: &[WorkerReport]) -> Vec<MergedTest> {
    let mut merged: Vec<MergedTest> = Vec::new();
    let mut index: BTreeMap<(String, String), usize> = BTreeMap::new();

    for worker in workers {
        for result in &worker.tests {
            let key = (result.class.clone(), result.method.clone());
            match index.get(&key) {
                Some(&position) => {
                    let entry = &mut merged[position];
                    entry.runs += 1;
                    if !entry.workers.contains(&result.worker) {
                        entry.workers.push(result.worker);
                    }
                    let previous = entry.outcome;
                    entry.outcome = previous.merge(result.outcome);
                    if (previous == Outcome::Passed && result.outcome == Outcome::Failed)
                        || (previous == Outcome::Failed && result.outcome == Outcome::Passed)
                    {
                        entry.conflict = true;
                    }
                    entry.duration_ms = max_duration(entry.duration_ms, result.duration_ms);
                    if entry.failure.is_none() {
                        entry.failure = result.failure.clone();
                    }
                    entry.output.extend(result.output.iter().cloned());
                }
                None => {
                    index.insert(key, merged.len());
                    merged.push(MergedTest {
                        class: result.class.clone(),
                        method: result.method.clone(),
                        outcome: result.outcome,
                        workers: vec![result.worker],
                        runs: 1,
                        conflict: false,
                        duration_ms: result.duration_ms,
                        failure: result.failure.clone(),
                        output: result.output.clone(),
                    });
                }
            }
        }
    }

    merged
}

fn max_duration(left: Option<f64>, right: Option<f64>) -> Option<f64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

/// One worker's open block: which test it feeds and what kind of body follows.
#[derive(Debug, Clone, Copy)]
struct Block {
    test: usize,
    body: BlockBody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockBody {
    Failure,
    Output,
    Detail,
}

/// A parsed test event header.
#[derive(Debug, Clone, PartialEq)]
struct Event {
    class: String,
    method: String,
    kind: EventKind,
    duration_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EventKind {
    Outcome(Outcome),
    Stdout,
    Stderr,
}

#[derive(Debug, Default)]
struct LogParser {
    workers: BTreeMap<u32, WorkerReport>,
    open: BTreeSet<u32>,
    blocks: BTreeMap<u32, Block>,
    last_header: Option<u32>,
    detached: Vec<String>,
}

impl LogParser {
    fn worker_mut(&mut self, id: u32) -> &mut WorkerReport {
        self.workers
            .entry(id)
            .or_insert_with(|| WorkerReport::new(id))
    }

    fn feed(&mut self, line: &str) {
        let (tag, rest) = strip_worker_tag(line);

        if rest.trim().is_empty() {
            if let Some(worker) = self.body_worker(tag) {
                self.append_body(worker, rest);
            }
            return;
        }

        if rest.starts_with(char::is_whitespace) {
            match self.body_worker(tag) {
                Some(worker) => self.append_body(worker, rest),
                None => self.detached.push(line.to_string()),
            }
            return;
        }

        if let Some((id, finished)) = parse_lifecycle(rest) {
            let report = self.worker_mut(id);
            if finished {
                report.finished = true;
                self.open.remove(&id);
                self.blocks.remove(&id);
            } else {
                report.started = true;
                self.open.insert(id);
            }
            return;
        }

        if let Some(event) = parse_event(rest) {
            self.header(tag, event);
            return;
        }

        if let Some(id) = tag {
            self.blocks.remove(&id);
        }
        self.detached.push(line.to_string());
    }

    fn body_worker(&self, tag: Option<u32>) -> Option<u32> {
        if let Some(id) = tag {
            return if self.blocks.contains_key(&id) {
                Some(id)
            } else {
                None
            };
        }
        if let Some(last) = self.last_header {
            if self.blocks.contains_key(&last) {
                return Some(last);
            }
        }
        if self.blocks.len() == 1 {
            return self.blocks.keys().next().copied();
        }
        None
    }

    fn append_body(&mut self, worker: u32, line: &str) {
        let Some(block) = self.blocks.get(&worker).copied() else {
            return;
        };
        let Some(report) = self.workers.get_mut(&worker) else {
            return;
        };
        let Some(test) = report.tests.get_mut(block.test) else {
            return;
        };
        match block.body {
            BlockBody::Failure => {
                let failure = test.failure.get_or_insert_with(Failure::default);
                push_failure_line(failure, line);
            }
            BlockBody::Output | BlockBody::Detail => test.output.push(line.to_string()),
        }
    }

    fn header(&mut self, tag: Option<u32>, event: Event) {
        let id = self.header_worker(tag);
        self.last_header = Some(id);
        let report = self.worker_mut(id);

        let (index, body) = match event.kind {
            EventKind::Outcome(outcome) => {
                let mut result = TestResult::new(id, &event.class, &event.method, outcome);
                result.duration_ms = event.duration_ms;
                report.tests.push(result);
                let index = report.tests.len() - 1;
                let body = if outcome == Outcome::Failed {
                    BlockBody::Failure
                } else {
                    BlockBody::Detail
                };
                (index, body)
            }
            EventKind::Stdout | EventKind::Stderr => {
                let index = match report
                    .tests
                    .iter()
                    .rposition(|test| test.class == event.class && test.method == event.method)
                {
                    Some(index) => index,
                    None => {
                        let mut result =
                            TestResult::new(id, &event.class, &event.method, Outcome::Unknown);
                        result.duration_ms = event.duration_ms;
                        report.tests.push(result);
                        report.tests.len() - 1
                    }
                };
                (index, BlockBody::Output)
            }
        };
        self.blocks.insert(id, Block { test: index, body });
    }

    fn header_worker(&self, tag: Option<u32>) -> u32 {
        match tag {
            Some(id) => id,
            None if self.open.len() == 1 => {
                self.open.iter().next().copied().unwrap_or(UNATTRIBUTED)
            }
            None => UNATTRIBUTED,
        }
    }
}

fn strip_worker_tag(line: &str) -> (Option<u32>, &str) {
    if line.starts_with(char::is_whitespace) {
        return (None, line);
    }

    if let Some(rest) = line.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let digits = &rest[..end];
            if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
                if let Ok(id) = digits.parse::<u32>() {
                    let after = &rest[end + 1..];
                    return (Some(id), after.strip_prefix(' ').unwrap_or(after));
                }
            }
        }
    }

    if let Some(rest) = line.strip_prefix("Gradle Test Executor ") {
        if let Some((id, after)) = split_number(rest) {
            if let Some(after) = after.strip_prefix(" > ") {
                return (Some(id), after);
            }
        }
    }

    if let Some(rest) = line.strip_prefix("Worker ") {
        if let Some((id, after)) = split_number(rest) {
            if let Some(after) = after.strip_prefix(": ") {
                return (Some(id), after);
            }
        }
    }

    (None, line)
}

fn split_number(text: &str) -> Option<(u32, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    let id = text[..end].parse().ok()?;
    Some((id, &text[end..]))
}

fn parse_lifecycle(text: &str) -> Option<(u32, bool)> {
    let rest = text.strip_prefix("Gradle Test Executor ")?;
    let (id, rest) = split_number(rest)?;
    match rest.trim() {
        "started." | "started" => Some((id, false)),
        "finished." | "finished" => Some((id, true)),
        _ => None,
    }
}

fn parse_event(text: &str) -> Option<Event> {
    let (class, rest) = text.split_once(" > ")?;
    let class = class.trim();
    if class.is_empty() || class.chars().any(char::is_whitespace) {
        return None;
    }

    let (rest, duration_ms) = strip_duration(rest);
    let split = rest.rfind(char::is_whitespace)?;
    let method = rest[..split].trim_end();
    let token = rest[split..].trim();
    if method.is_empty() {
        return None;
    }

    let kind = match token {
        "STANDARD_OUT" => EventKind::Stdout,
        "STANDARD_ERROR" => EventKind::Stderr,
        other => EventKind::Outcome(Outcome::parse(other)?),
    };

    Some(Event {
        class: class.to_string(),
        method: method.to_string(),
        kind,
        duration_ms,
    })
}

/// Split an optional `(123ms)` / `(1.5s)` suffix off an event line.
fn strip_duration(text: &str) -> (&str, Option<f64>) {
    let text = text.trim_end();
    if let Some(body) = text.strip_suffix(')') {
        if let Some(open) = body.rfind('(') {
            if let Some(duration) = parse_duration(&body[open + 1..]) {
                return (text[..open].trim_end(), Some(duration));
            }
        }
    }
    (text, None)
}

fn parse_duration(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, factor) = if let Some(number) = text.strip_suffix("ms") {
        (number, 1.0)
    } else if let Some(number) = text.strip_suffix('s') {
        (number, 1000.0)
    } else if let Some(number) = text.strip_suffix('m') {
        (number, 60_000.0)
    } else {
        return None;
    };
    let value: f64 = number.trim().parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value * factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARALLEL_LOG: &str = "\
> Task :app:testDebugUnitTest
Gradle Test Executor 1 started.
Gradle Test Executor 2 started.
[1] com.example.notes.NoteValidatorTest > rejectsBlankTitle FAILED (0.142s)
[1]     java.lang.AssertionError: expected:<false> but was:<true>
[1]         at com.example.notes.NoteValidatorTest.rejectsBlankTitle(NoteValidatorTest.kt:42)
[2] com.example.notes.EditorTest > savesDraft PASSED
[1]         at org.junit.runners.JUnit4.run(JUnit4.java:120)
[2] com.example.notes.EditorTest > savesDraft STANDARD_OUT
[2]     draft saved to cache
[2] com.example.notes.EditorTest > loadsDraft SKIPPED
[1] com.example.notes.NoteValidatorTest > normalizesWhitespace PASSED
[1]     slow start
Gradle Test Executor 1 finished.
Gradle Test Executor 2 finished.
";

    #[test]
    fn parses_two_interleaved_workers() {
        let log = RunLog::parse(PARALLEL_LOG);
        assert_eq!(log.workers.len(), 2);

        let first = log.worker(1).expect("worker 1");
        assert_eq!(first.tests.len(), 2);
        assert!(first.started && first.finished);
        assert_eq!(first.tests[0].method, "rejectsBlankTitle");
        assert_eq!(first.tests[0].outcome, Outcome::Failed);
        assert_eq!(first.tests[0].duration_ms, Some(142.0));
        assert_eq!(first.tests[1].outcome, Outcome::Passed);

        let second = log.worker(2).expect("worker 2");
        assert_eq!(second.tests.len(), 2, "STANDARD_OUT must not add a test");
        assert_eq!(second.tests[0].outcome, Outcome::Passed);
        assert_eq!(second.tests[1].outcome, Outcome::Skipped);
        assert_eq!(second.tests[0].output, vec!["    draft saved to cache".to_string()]);
    }

    #[test]
    fn failure_frames_stay_with_their_worker() {
        let log = RunLog::parse(PARALLEL_LOG);
        let failure = log.worker(1).unwrap().tests[0]
            .failure
            .as_ref()
            .expect("failure detail");
        assert_eq!(
            failure.exception.as_deref(),
            Some("java.lang.AssertionError")
        );
        assert_eq!(
            failure.message.as_deref(),
            Some("expected:<false> but was:<true>")
        );
        // The interleaved worker 2 PASSED line must not steal the JUnit frame.
        assert_eq!(failure.frames.len(), 2);
        assert_eq!(failure.frames[0].class.as_deref(), Some("com.example.notes.NoteValidatorTest"));
        assert_eq!(failure.frames[0].line, Some(42));
        assert_eq!(failure.frames[1].class.as_deref(), Some("org.junit.runners.JUnit4"));
    }

    #[test]
    fn plain_log_without_workers_still_parses() {
        let log = RunLog::parse(
            "com.example.FooTest > a PASSED\n\
             com.example.FooTest > b FAILED\n\
             \x20   java.lang.IllegalStateException: boom\n\
             \x20       at com.example.FooTest.b(FooTest.kt:9)\n",
        );
        let worker = log.worker(UNATTRIBUTED).expect("unattributed bucket");
        assert_eq!(worker.tests.len(), 2);
        assert_eq!(worker.tests[1].failure.as_ref().unwrap().frames.len(), 1);
        assert_eq!(log.summary().workers, 0);
        assert_eq!(log.summary().unattributed_tests, 2);
    }

    #[test]
    fn untagged_headers_with_two_open_workers_are_unattributed() {
        let log = RunLog::parse(
            "Gradle Test Executor 1 started.\n\
             Gradle Test Executor 2 started.\n\
             com.example.FooTest > a PASSED\n\
             [2] com.example.BarTest > b PASSED\n",
        );
        assert_eq!(log.worker(UNATTRIBUTED).unwrap().tests.len(), 1);
        assert_eq!(log.worker(2).unwrap().tests.len(), 1);
        assert!(log.worker(1).unwrap().tests.is_empty());
    }

    #[test]
    fn tag_forms_all_select_the_worker() {
        let log = RunLog::parse(
            "Gradle Test Executor 3 > com.example.FooTest > a PASSED\n\
             Worker 4: com.example.FooTest > b PASSED\n\
             [5] com.example.FooTest > c PASSED\n",
        );
        for id in [3, 4, 5] {
            assert_eq!(log.worker(id).unwrap().tests.len(), 1, "worker {id}");
        }
    }

    #[test]
    fn explicit_tag_without_start_marker_creates_worker() {
        let log = RunLog::parse("[7] com.example.FooTest > a PASSED\n");
        let worker = log.worker(7).unwrap();
        assert_eq!(worker.tests.len(), 1);
        assert!(!worker.started);
        assert!(!worker.finished);
    }

    #[test]
    fn late_output_after_finish_keeps_its_worker() {
        let log = RunLog::parse(
            "Gradle Test Executor 1 started.\n\
             Gradle Test Executor 1 finished.\n\
             [1] com.example.FooTest > late FAILED\n",
        );
        let worker = log.worker(1).unwrap();
        assert!(worker.started && worker.finished);
        assert_eq!(worker.tests.len(), 1);
    }

    #[test]
    fn merges_duplicate_test_across_workers() {
        let log = RunLog::parse(
            "[1] com.example.FooTest > flaky PASSED\n\
             [2] com.example.FooTest > flaky FAILED\n\
             [1] com.example.FooTest > flaky PASSED\n",
        );
        let merged = log.merged("com.example.FooTest", "flaky").expect("merged");
        assert_eq!(merged.outcome, Outcome::Failed, "a pass must not hide a failure");
        assert_eq!(merged.workers, vec![1, 2]);
        assert_eq!(merged.runs, 3);
        assert!(merged.conflict);
        assert_eq!(log.tests.len(), 1);
    }

    #[test]
    fn pass_and_skip_are_not_a_conflict() {
        let log = RunLog::parse(
            "[1] com.example.FooTest > assumed SKIPPED\n\
             [2] com.example.FooTest > assumed PASSED\n",
        );
        let merged = log.merged("com.example.FooTest", "assumed").unwrap();
        assert_eq!(merged.outcome, Outcome::Passed);
        assert!(!merged.conflict);
    }

    #[test]
    fn durations_keep_units_and_the_slowest_run() {
        let log = RunLog::parse(
            "[1] com.example.FooTest > a PASSED (150ms)\n\
             [2] com.example.FooTest > a PASSED (1.5s)\n\
             [1] com.example.FooTest > b PASSED (2 s)\n",
        );
        assert_eq!(log.merged("com.example.FooTest", "a").unwrap().duration_ms, Some(1500.0));
        assert_eq!(log.merged("com.example.FooTest", "b").unwrap().duration_ms, Some(2000.0));
    }

    #[test]
    fn parameterized_names_are_distinct_tests() {
        let log = RunLog::parse(
            "[1] com.example.FooTest > test[a=1] PASSED\n\
             [1] com.example.FooTest > test[a=2] FAILED\n\
             [1] com.example.FooTest > test[when a > b] PASSED\n",
        );
        assert_eq!(log.tests.len(), 3);
        assert!(log.merged("com.example.FooTest", "test[a=1]").is_some());
        assert!(log.merged("com.example.FooTest", "test[when a > b]").is_some());
    }

    #[test]
    fn standard_output_block_creates_placeholder_for_unknown_test() {
        let log = RunLog::parse(
            "[1] com.example.FooTest > ghost STANDARD_OUT\n\
             [1]     hello from ghost\n",
        );
        let worker = log.worker(1).unwrap();
        assert_eq!(worker.tests.len(), 1);
        assert_eq!(worker.tests[0].outcome, Outcome::Unknown);
        assert_eq!(worker.tests[0].output, vec!["    hello from ghost".to_string()]);
    }

    #[test]
    fn indented_bracket_is_output_not_a_worker_tag() {
        let log = RunLog::parse(
            "[1] com.example.FooTest > a PASSED\n\
             [1] com.example.FooTest > a STANDARD_OUT\n\
             [1]     [2] this is output from worker one\n",
        );
        let worker = log.worker(1).unwrap();
        assert_eq!(worker.tests[0].output, vec!["    [2] this is output from worker one".to_string()]);
        assert!(log.worker(2).is_none());
    }

    #[test]
    fn untagged_body_follows_the_last_tagged_header() {
        let log = RunLog::parse(
            "[1] com.example.FooTest > a FAILED\n\
             \x20   java.lang.AssertionError: nope\n\
             \x20       at com.example.FooTest.a(FooTest.kt:5)\n",
        );
        let failure = log.worker(1).unwrap().tests[0].failure.as_ref().unwrap();
        assert_eq!(failure.frames.len(), 1);
    }

    #[test]
    fn truncated_failure_keeps_partial_detail() {
        let log = RunLog::parse("[1] com.example.FooTest > a FAILED\n[1]     java.lang.IllegalStateException: broken pipe\n");
        let failure = log.worker(1).unwrap().tests[0].failure.as_ref().unwrap();
        assert_eq!(failure.exception.as_deref(), Some("java.lang.IllegalStateException"));
        assert_eq!(failure.message.as_deref(), Some("broken pipe"));
        assert!(failure.frames.is_empty());
        assert_eq!(failure.raw.len(), 1);
    }

    #[test]
    fn frame_parsing_variants() {
        let frame = Frame::parse("    at com.example.Foo.bar(Foo.kt:12)").unwrap();
        assert_eq!(frame.class.as_deref(), Some("com.example.Foo"));
        assert_eq!(frame.method.as_deref(), Some("bar"));
        assert_eq!(frame.file.as_deref(), Some("Foo.kt"));
        assert_eq!(frame.line, Some(12));
        assert_eq!(frame.location().as_deref(), Some("Foo.kt:12"));

        let constructor = Frame::parse("at com.example.Foo.<init>(Foo.kt)").unwrap();
        assert_eq!(constructor.method.as_deref(), Some("<init>"));
        assert_eq!(constructor.file.as_deref(), Some("Foo.kt"));
        assert_eq!(constructor.line, None);

        let native = Frame::parse("at com.example.Foo.nativeM(Native Method)").unwrap();
        assert_eq!(native.class.as_deref(), Some("com.example.Foo"));
        assert_eq!(native.file, None);

        let unknown = Frame::parse("at com.example.Foo.x(Unknown Source)").unwrap();
        assert_eq!(unknown.line, None);

        assert!(Frame::parse("not a frame").is_none());
        assert!(Frame::parse("at ").is_none());
    }

    #[test]
    fn first_app_frame_skips_framework_frames() {
        let failure = Failure {
            frames: vec![
                Frame::parse("at org.junit.runners.JUnit4.run(JUnit4.java:120)").unwrap(),
                Frame::parse("at java.lang.reflect.Method.invoke(Method.java:498)").unwrap(),
                Frame::parse("at com.example.FooTest.bar(FooTest.kt:7)").unwrap(),
            ],
            ..Failure::default()
        };
        let frame = failure.first_app_frame().expect("app frame");
        assert_eq!(frame.class.as_deref(), Some("com.example.FooTest"));
        assert_eq!(frame.location().as_deref(), Some("FooTest.kt:7"));

        let framework_only = Failure {
            frames: vec![Frame::parse("at org.junit.Assert.fail(Assert.java:88)").unwrap()],
            ..Failure::default()
        };
        assert!(framework_only.first_app_frame().is_none());
    }

    #[test]
    fn exception_without_message_and_message_with_colons() {
        let mut failure = Failure::default();
        push_failure_line(&mut failure, "    java.lang.NullPointerException");
        assert_eq!(failure.exception.as_deref(), Some("java.lang.NullPointerException"));
        assert_eq!(failure.message, None);

        let mut failure = Failure::default();
        push_failure_line(
            &mut failure,
            "    java.lang.AssertionError: expected:<a: b> but was:<c>",
        );
        assert_eq!(failure.exception.as_deref(), Some("java.lang.AssertionError"));
        assert_eq!(failure.message.as_deref(), Some("expected:<a: b> but was:<c>"));
        assert!(failure.summary().starts_with("java.lang.AssertionError: expected"));
    }

    #[test]
    fn crlf_input_is_accepted() {
        let log = RunLog::parse(
            "[1] com.example.FooTest > a PASSED\r\n\
             [1] com.example.FooTest > b FAILED\r\n\
             \x20   java.lang.AssertionError\r\n",
        );
        assert_eq!(log.worker(1).unwrap().tests.len(), 2);
        assert!(log.worker(1).unwrap().tests[1].failure.is_some());
    }

    #[test]
    fn malformed_input_never_panics() {
        let garbage = "\
[\n\
[1]\n\
[abc] unknown\n\
Gradle Test Executor x started.\n\
Foo >\n\
 > orphan PASSED\n\
com.example.Foo > PASSED\n\
[999999999999999999999] overflow\n\
    orphan frame at (Foo.kt:1)\n\
unicode → test ✓\n\
[2] com.example.UnicodeTest > ünïcödé ✓ PASSED\n\
[2] com.example.DurationTest > broken PASSED (NaNs)\n\
[2] com.example.DurationTest > negative PASSED (-1s)\n";
        let log = RunLog::parse(garbage);
        // Only the two well-formed events survive.
        assert_eq!(log.worker(2).unwrap().tests.len(), 1);
        assert_eq!(log.worker(2).unwrap().tests[0].method, "ünïcödé ✓");
        assert!(!log.detached.is_empty());
    }

    #[test]
    fn empty_and_noise_only_input_yields_empty_log() {
        let log = RunLog::parse("");
        assert!(log.workers.is_empty());
        assert!(log.tests.is_empty());
        assert!(log.detached.is_empty());

        let log = RunLog::parse("> Task :app:test\nBUILD SUCCESSFUL in 2s\n");
        assert!(log.workers.is_empty());
        assert!(log.tests.is_empty());
        assert_eq!(log.detached.len(), 2);
    }

    #[test]
    fn outcome_parse_and_merge() {
        assert_eq!(Outcome::parse("PASSED"), Some(Outcome::Passed));
        assert_eq!(Outcome::parse("FAILED"), Some(Outcome::Failed));
        assert_eq!(Outcome::parse("SKIPPED"), Some(Outcome::Skipped));
        assert_eq!(Outcome::parse("IGNORED"), Some(Outcome::Skipped));
        assert_eq!(Outcome::parse("passed"), None, "tokens are case-sensitive");
        assert_eq!(Outcome::parse("STANDARD_OUT"), None);

        assert_eq!(Outcome::Passed.merge(Outcome::Failed), Outcome::Failed);
        assert_eq!(Outcome::Failed.merge(Outcome::Passed), Outcome::Failed);
        assert_eq!(Outcome::Skipped.merge(Outcome::Passed), Outcome::Passed);
        assert_eq!(Outcome::Unknown.merge(Outcome::Skipped), Outcome::Skipped);
        assert_eq!(Outcome::Unknown.merge(Outcome::Unknown), Outcome::Unknown);
        assert!(Outcome::Failed.is_failure());
        assert!(!Outcome::Skipped.is_failure());
        assert_eq!(Outcome::Failed.to_string(), "FAILED");
    }

    #[test]
    fn summary_counts_and_line() {
        let log = RunLog::parse(PARALLEL_LOG);
        let summary = log.summary();
        assert_eq!(summary.workers, 2);
        assert_eq!(summary.tests, 4);
        assert_eq!(summary.passed, 2);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.skipped, 1);
        assert_eq!(summary.unknown, 0);
        assert_eq!(summary.conflicts, 0);
        assert_eq!(summary.detached_lines, 1);
        assert_eq!(
            summary.line(),
            "4 test(s): 2 passed, 1 failed, 1 skipped across 2 worker(s)"
        );

        let failed = log.failed();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].display_name(), "com.example.notes.NoteValidatorTest > rejectsBlankTitle");
    }

    #[test]
    fn worker_describe_reports_identity_and_counts() {
        let log = RunLog::parse(PARALLEL_LOG);
        let text = log.worker(1).unwrap().describe();
        assert!(text.starts_with("worker 1: 2 test(s)"));
        assert!(text.contains("1 failed"));
        assert!(text.contains("finished"));

        assert_eq!(WorkerReport::new(UNATTRIBUTED).describe(), "unattributed: 0 test(s)");
    }

    #[test]
    fn class_with_whitespace_is_not_an_event() {
        let log = RunLog::parse("com example Foo > a PASSED\n");
        assert!(log.tests.is_empty());
        assert_eq!(log.detached.len(), 1);
    }

    #[test]
    fn failed_test_without_detail_still_merges_as_failed() {
        let log = RunLog::parse("[1] com.example.FooTest > a FAILED\n");
        let merged = log.merged("com.example.FooTest", "a").unwrap();
        assert!(merged.failed());
        assert!(merged.failure.is_none());
        assert_eq!(merged.outcome, Outcome::Failed);
    }
}
