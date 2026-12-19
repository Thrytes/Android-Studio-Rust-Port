//! Android Test Orchestrator isolation: one instrumentation session per test,
//! parsed back into one attributable run (parity item RS-623).
//!
//! Android Test Orchestrator (ATO) trades speed for isolation: instead of one
//! `am instrument` call for a whole suite, it starts a fresh instrumentation
//! session for every test. A crash, a leaked static or a stuck service can
//! therefore only spoil the test that caused it, and every outcome belongs to
//! the invocation that produced it.
//!
//! The orchestrator is itself an instrumentation runner. Discovery lists the
//! tests first:
//!
//! ```text
//! adb shell am instrument -w -r \
//!   -e listTestsForOrchestrator true \
//!   -e targetInstrumentation com.example.test/androidx.test.runner.AndroidJUnitRunner \
//!   androidx.test.orchestrator/androidx.test.orchestrator.AndroidTestOrchestrator
//! ```
//!
//! and each test is then executed by the same component with `-e class`
//! instead of the listing flag. `clearPackageData true` wipes the app under
//! test between invocations and `testServices` names the services that have to
//! run in every session.
//!
//! The raw output of `am instrument -w -r` is a sequence of blocks:
//!
//! ```text
//! INSTRUMENTATION_STATUS: class=com.example.notes.NoteValidatorTest
//! INSTRUMENTATION_STATUS: test=rejectsBlankTitle
//! INSTRUMENTATION_STATUS: stack=java.lang.AssertionError: expected:<false> but was:<true>
//!     at com.example.notes.NoteValidatorTest.rejectsBlankTitle(NoteValidatorTest.kt:42)
//! INSTRUMENTATION_STATUS_CODE: -2
//! ```
//!
//! A `key=value` line opens a field and the lines that follow, up to the next
//! marker, continue its value - that is how stack traces and `stream=` text
//! arrive. The closing `INSTRUMENTATION_STATUS_CODE` decides the outcome: `0`
//! passed, `-1` error, `-2` failure, `-3` ignored, `-4` assumption failure;
//! `1` only announces that a test started. Output is written while tests run
//! and a crashed process leaves a start without a verdict, so a started test
//! that never finishes is reported as [`Outcome::Interrupted`] - never as a
//! pass. Unknown codes, missing identities and unreadable code lines degrade
//! to [`Outcome::Unknown`] instead of panicking.
//!
//! The module is std-only and self-contained, so it can be compiled and tested
//! on its own:
//!
//! ```text
//! rustc --edition 2021 --test src/testorchestrator.rs -o testorchestrator_tests.exe
//! ```

use std::fmt;

/// Package that hosts the orchestrator.
pub const ORCHESTRATOR_PACKAGE: &str = "androidx.test.orchestrator";

/// Runner class that drives the orchestrator.
pub const ORCHESTRATOR_RUNNER: &str = "androidx.test.orchestrator.AndroidTestOrchestrator";

/// Instrumentation argument that lists tests instead of running them.
pub const LIST_TESTS_ARG: &str = "listTestsForOrchestrator";

/// Instrumentation argument naming the runner under test.
pub const TARGET_INSTRUMENTATION_ARG: &str = "targetInstrumentation";

/// Instrumentation argument that wipes app data between tests.
pub const CLEAR_PACKAGE_DATA_ARG: &str = "clearPackageData";

/// Instrumentation argument listing the test services of a session.
pub const TEST_SERVICES_ARG: &str = "testServices";

/// Instrumentation argument selecting one test (`class` or `class#method`).
pub const CLASS_ARG: &str = "class";

/// The test identity the orchestrator isolates: a class and an optional
/// method.
///
/// The method keeps the parameter suffix the runner wrote (`[0]`,
/// `(param=1)`), because parameterized cases are separate tests.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TestCase {
    /// Fully qualified test class, e.g. `com.example.notes.NoteValidatorTest`.
    pub class: String,
    /// Optional method, possibly with a parameter suffix.
    pub method: Option<String>,
}

impl TestCase {
    /// Parse `class` or `class#method`.
    ///
    /// `#` is the separator `am instrument -e class` understands, so a fully
    /// qualified class name is never split at its last dot. Empty input, an
    /// empty class or an empty method returns `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }

        match text.split_once('#') {
            Some((class, method)) => {
                let class = class.trim();
                let method = method.trim();
                if class.is_empty() || method.is_empty() {
                    return None;
                }
                Some(Self {
                    class: class.to_string(),
                    method: Some(method.to_string()),
                })
            }
            None => Some(Self {
                class: text.to_string(),
                method: None,
            }),
        }
    }

    /// The value for `am instrument -e class`: `class#method` or `class`.
    pub fn filter(&self) -> String {
        match &self.method {
            Some(method) => format!("{}#{method}", self.class),
            None => self.class.clone(),
        }
    }
}

impl fmt::Display for TestCase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.filter())
    }
}

/// Verdict of one instrumentation block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// Status code `0`: the test passed.
    Passed,
    /// Status code `-2`: an assertion failed.
    Failed,
    /// Status code `-1`: the runner or the test threw outside an assertion.
    Error,
    /// Status code `-3`: the test is `@Ignore`d.
    Ignored,
    /// Status code `-4`: a failed assumption.
    AssumptionFailure,
    /// The test started but the process ended without a verdict.
    Interrupted,
    /// A code the runner does not define, or an unreadable one.
    Unknown,
}

impl Outcome {
    /// Map a terminal `INSTRUMENTATION_STATUS_CODE`.
    ///
    /// `1` starts a test and returns `None`. Every other number maps to an
    /// outcome - the five documented codes, or [`Outcome::Unknown`] for
    /// anything else, so a new runner code is never mistaken for a pass.
    pub fn from_status_code(code: i32) -> Option<Self> {
        match code {
            1 => None,
            0 => Some(Self::Passed),
            -1 => Some(Self::Error),
            -2 => Some(Self::Failed),
            -3 => Some(Self::Ignored),
            -4 => Some(Self::AssumptionFailure),
            _ => Some(Self::Unknown),
        }
    }

    /// Short lower-case label for the results tree.
    pub fn label(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Error => "error",
            Self::Ignored => "ignored",
            Self::AssumptionFailure => "assumption failed",
            Self::Interrupted => "interrupted",
            Self::Unknown => "unknown",
        }
    }

    /// Whether the outcome needs attention: failed, error, interrupted or
    /// unknown.
    ///
    /// Ignored tests and assumption failures do not block a green run.
    pub fn is_problem(self) -> bool {
        matches!(
            self,
            Self::Failed | Self::Error | Self::Interrupted | Self::Unknown
        )
    }

    /// Whether the outcome is a clean pass.
    pub fn is_pass(self) -> bool {
        matches!(self, Self::Passed)
    }
}

/// One instrumentation block that reached a verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolatedResult {
    /// The test the block describes; `None` when the output had no class.
    pub case: Option<TestCase>,
    /// Verdict from the status code.
    pub outcome: Outcome,
    /// First line of the stack trace, when there was one.
    pub message: Option<String>,
    /// Full stack trace text, when there was one.
    pub stack: Option<String>,
}

/// Everything one orchestrator run needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestratorConfig {
    /// adb serial; empty means "let adb pick the only connected device".
    pub serial: String,
    /// Package of the test APK, e.g. `com.example.notes.test`.
    pub test_package: String,
    /// Instrumentation runner of the test APK, e.g.
    /// `androidx.test.runner.AndroidJUnitRunner`.
    pub runner: String,
    /// Wipe the app's data between tests (`clearPackageData true`).
    pub clear_package_data: bool,
    /// Test services started in every session (`testServices`, comma joined).
    pub test_services: Vec<String>,
}

impl OrchestratorConfig {
    /// A config that keeps app data and starts no test services.
    pub fn new(serial: &str, test_package: &str, runner: &str) -> Self {
        Self {
            serial: serial.to_string(),
            test_package: test_package.to_string(),
            runner: runner.to_string(),
            clear_package_data: false,
            test_services: Vec::new(),
        }
    }
}

/// Why a config cannot build a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    /// `test_package` is empty.
    EmptyPackage,
    /// `runner` is empty.
    EmptyRunner,
}

impl ConfigError {
    /// One human-readable sentence.
    pub fn message(self) -> &'static str {
        match self {
            Self::EmptyPackage => "the test package is empty",
            Self::EmptyRunner => "the instrumentation runner is empty",
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

/// Outcome counts of one orchestrator run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    /// Tests that passed.
    pub passed: usize,
    /// Tests with a failed assertion.
    pub failed: usize,
    /// Tests that errored.
    pub errors: usize,
    /// Tests that were ignored.
    pub ignored: usize,
    /// Tests that failed an assumption.
    pub assumption_failures: usize,
    /// Tests that started but never finished.
    pub interrupted: usize,
    /// Blocks with an unrecognized or unreadable code.
    pub unknown: usize,
}

impl Summary {
    /// Every result counted once.
    pub fn total(self) -> usize {
        self.passed
            + self.failed
            + self.errors
            + self.ignored
            + self.assumption_failures
            + self.interrupted
            + self.unknown
    }

    /// Outcomes that need attention.
    pub fn problems(self) -> usize {
        self.failed + self.errors + self.interrupted + self.unknown
    }

    /// True when nothing needs attention; ignored tests and assumption
    /// failures do not block a green run.
    pub fn is_success(self) -> bool {
        self.problems() == 0
    }
}

/// `package/runner` for the orchestrator itself.
pub fn orchestrator_component() -> String {
    format!("{ORCHESTRATOR_PACKAGE}/{ORCHESTRATOR_RUNNER}")
}

/// `package/runner` for the test APK.
pub fn target_component(config: &OrchestratorConfig) -> String {
    format!("{}/{}", config.test_package, config.runner)
}

/// Check that a config names a test package and a runner.
///
/// An empty serial is valid: adb then targets the only connected device.
pub fn validate(config: &OrchestratorConfig) -> Result<(), ConfigError> {
    if config.test_package.trim().is_empty() {
        return Err(ConfigError::EmptyPackage);
    }
    if config.runner.trim().is_empty() {
        return Err(ConfigError::EmptyRunner);
    }
    Ok(())
}

/// adb arguments that list the tests the orchestrator would run.
///
/// The listing goes through the orchestrator so it applies the same filters
/// as the real run.
pub fn discover_args(config: &OrchestratorConfig) -> Vec<String> {
    let mut args = instrument_prefix(config);
    push_pair(&mut args, LIST_TESTS_ARG, "true");
    push_pair(&mut args, TARGET_INSTRUMENTATION_ARG, &target_component(config));
    args.push(orchestrator_component());
    args
}

/// adb arguments that run exactly one test in its own session.
///
/// `clear_package_data` adds `clearPackageData true`, and the non-empty,
/// trimmed test services are joined with `,` for `testServices`.
pub fn run_args(config: &OrchestratorConfig, case: &TestCase) -> Vec<String> {
    let mut args = instrument_prefix(config);
    push_pair(&mut args, CLASS_ARG, &case.filter());
    push_pair(&mut args, TARGET_INSTRUMENTATION_ARG, &target_component(config));
    if config.clear_package_data {
        push_pair(&mut args, CLEAR_PACKAGE_DATA_ARG, "true");
    }
    let services: Vec<&str> = config
        .test_services
        .iter()
        .map(|service| service.trim())
        .filter(|service| !service.is_empty())
        .collect();
    if !services.is_empty() {
        push_pair(&mut args, TEST_SERVICES_ARG, &services.join(","));
    }
    args.push(orchestrator_component());
    args
}

/// Parse `am instrument -w -r` output into per-test results.
///
/// Blocks are emitted in output order. A block whose status code is `1` is a
/// start, not a result; if it is never followed by a terminal code it becomes
/// an [`Outcome::Interrupted`] entry at the end. Started tests are matched
/// last-started-first-finished, which is how a sequential orchestrator run
/// behaves. Continuation lines belong to the field opened by the previous
/// `key=value` marker, so multi-line stack traces survive intact. Result
/// blocks (`INSTRUMENTATION_RESULT`) carry the run summary and are ignored:
/// the per-test blocks are authoritative.
pub fn parse_results(output: &str) -> Vec<IsolatedResult> {
    let mut results: Vec<IsolatedResult> = Vec::new();
    let mut pending = Pending::default();
    let mut field: Option<Field> = None;
    let mut started: Vec<Option<TestCase>> = Vec::new();

    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("INSTRUMENTATION_STATUS: ") {
            field = Some(pending.open(rest));
            continue;
        }
        if line.starts_with("INSTRUMENTATION_RESULT: ") {
            field = None;
            continue;
        }
        if let Some(rest) = line.strip_prefix("INSTRUMENTATION_STATUS_CODE:") {
            field = None;
            match rest.trim().parse::<i32>() {
                Ok(1) => started.push(pending.case()),
                Ok(code) => {
                    started.pop();
                    let outcome = Outcome::from_status_code(code).unwrap_or(Outcome::Unknown);
                    results.push(pending.finish(outcome));
                }
                // An unreadable code still closes the block: the case must
                // never be mistaken for a pass.
                Err(_) => {
                    started.pop();
                    results.push(pending.finish(Outcome::Unknown));
                }
            }
            continue;
        }
        if line.starts_with("INSTRUMENTATION_CODE:") {
            field = None;
            continue;
        }
        if let Some(field) = &field {
            pending.append(field, line);
        }
    }

    for case in started {
        results.push(IsolatedResult {
            case,
            outcome: Outcome::Interrupted,
            message: None,
            stack: None,
        });
    }

    results
}

/// Count the outcomes of one run.
pub fn summarize(results: &[IsolatedResult]) -> Summary {
    let mut summary = Summary::default();
    for result in results {
        match result.outcome {
            Outcome::Passed => summary.passed += 1,
            Outcome::Failed => summary.failed += 1,
            Outcome::Error => summary.errors += 1,
            Outcome::Ignored => summary.ignored += 1,
            Outcome::AssumptionFailure => summary.assumption_failures += 1,
            Outcome::Interrupted => summary.interrupted += 1,
            Outcome::Unknown => summary.unknown += 1,
        }
    }
    summary
}

/// Identities that need a rerun, in first-problem order, without duplicates.
///
/// Every [`Outcome::is_problem`] result with an identity is included, so a
/// failed retry and a later pass do not hide the original failure and an
/// interrupted test is retried as well.
pub fn failed_cases(results: &[IsolatedResult]) -> Vec<TestCase> {
    let mut cases: Vec<TestCase> = Vec::new();
    for result in results {
        if !result.outcome.is_problem() {
            continue;
        }
        let Some(case) = &result.case else {
            continue;
        };
        if !cases.contains(case) {
            cases.push(case.clone());
        }
    }
    cases
}

/// One line for the status bar, e.g. `FAILED: 3 tests, 1 passed, 1 failed`.
pub fn summary_line(summary: &Summary) -> String {
    let mut parts = vec![format!("{} passed", summary.passed)];
    if summary.failed > 0 {
        parts.push(format!("{} failed", summary.failed));
    }
    if summary.errors > 0 {
        parts.push(format!("{} errored", summary.errors));
    }
    if summary.ignored > 0 {
        parts.push(format!("{} ignored", summary.ignored));
    }
    if summary.assumption_failures > 0 {
        parts.push(format!("{} assumption failed", summary.assumption_failures));
    }
    if summary.interrupted > 0 {
        parts.push(format!("{} interrupted", summary.interrupted));
    }
    if summary.unknown > 0 {
        parts.push(format!("{} unknown", summary.unknown));
    }
    let verdict = if summary.is_success() {
        "OK"
    } else {
        "FAILED"
    };
    format!("{verdict}: {} tests, {}", summary.total(), parts.join(", "))
}

/// Field of a status block that continuation lines can extend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Class,
    Test,
    Stack,
    Stream,
    Other,
}

/// The block currently being read.
#[derive(Debug, Default)]
struct Pending {
    class: String,
    test: String,
    stack: String,
    stream: String,
}

impl Pending {
    /// Open a field from a `key=value` line and return it.
    fn open(&mut self, rest: &str) -> Field {
        let (key, value) = match rest.split_once('=') {
            Some((key, value)) => (key.trim(), value),
            None => (rest.trim(), ""),
        };
        match key {
            "class" => {
                self.class = value.trim().to_string();
                Field::Class
            }
            "test" => {
                self.test = value.trim().to_string();
                Field::Test
            }
            "stack" => {
                self.stack = value.to_string();
                Field::Stack
            }
            "stream" => {
                self.stream = value.to_string();
                Field::Stream
            }
            _ => Field::Other,
        }
    }

    /// Append a continuation line to the open field.
    fn append(&mut self, field: &Field, line: &str) {
        let target = match field {
            Field::Class => &mut self.class,
            Field::Test => &mut self.test,
            Field::Stack => &mut self.stack,
            Field::Stream => &mut self.stream,
            Field::Other => return,
        };
        if !target.is_empty() {
            target.push('\n');
        }
        target.push_str(line);
    }

    /// The identity of the block, when the output named a class.
    fn case(&self) -> Option<TestCase> {
        let class = self.class.trim();
        if class.is_empty() {
            return None;
        }
        let method = self.test.trim();
        Some(TestCase {
            class: class.to_string(),
            method: (!method.is_empty()).then(|| method.to_string()),
        })
    }

    /// Close the block with an outcome and reset for the next one.
    fn finish(&mut self, outcome: Outcome) -> IsolatedResult {
        let stack = self.stack.trim();
        let message = stack
            .lines()
            .next()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string);
        let result = IsolatedResult {
            case: self.case(),
            outcome,
            message,
            stack: (!stack.is_empty()).then(|| stack.to_string()),
        };
        *self = Pending::default();
        result
    }
}

/// Common adb prefix: optional `-s serial` then the `am instrument` flags.
fn instrument_prefix(config: &OrchestratorConfig) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let serial = config.serial.trim();
    if !serial.is_empty() {
        args.push("-s".to_string());
        args.push(serial.to_string());
    }
    for part in ["shell", "am", "instrument", "-w", "-r"] {
        args.push(part.to_string());
    }
    args
}

/// Push an `-e key value` triple.
fn push_pair(args: &mut Vec<String>, key: &str, value: &str) {
    args.push("-e".to_string());
    args.push(key.to_string());
    args.push(value.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn config() -> OrchestratorConfig {
        OrchestratorConfig::new(
            "emulator-5554",
            "com.example.notes.test",
            "androidx.test.runner.AndroidJUnitRunner",
        )
    }

    fn case(class: &str, method: Option<&str>) -> TestCase {
        TestCase {
            class: class.to_string(),
            method: method.map(str::to_string),
        }
    }

    fn result(outcome: Outcome) -> IsolatedResult {
        IsolatedResult {
            case: None,
            outcome,
            message: None,
            stack: None,
        }
    }

    fn contains_pair(args: &[String], key: &str, value: &str) -> bool {
        args.windows(3)
            .any(|window| window[0] == "-e" && window[1] == key && window[2] == value)
    }

    const RUN: &str = "\
INSTRUMENTATION_STATUS: class=com.example.notes.NoteValidatorTest
INSTRUMENTATION_STATUS: current=1
INSTRUMENTATION_STATUS: id=AndroidJUnitRunner
INSTRUMENTATION_STATUS: numtests=3
INSTRUMENTATION_STATUS: stream=
com.example.notes.NoteValidatorTest:
INSTRUMENTATION_STATUS: test=acceptsTitle
INSTRUMENTATION_STATUS_CODE: 1
INSTRUMENTATION_STATUS: class=com.example.notes.NoteValidatorTest
INSTRUMENTATION_STATUS: current=1
INSTRUMENTATION_STATUS: id=AndroidJUnitRunner
INSTRUMENTATION_STATUS: numtests=3
INSTRUMENTATION_STATUS: stream=.
INSTRUMENTATION_STATUS: test=acceptsTitle
INSTRUMENTATION_STATUS_CODE: 0
INSTRUMENTATION_STATUS: class=com.example.notes.NoteValidatorTest
INSTRUMENTATION_STATUS: current=2
INSTRUMENTATION_STATUS: id=AndroidJUnitRunner
INSTRUMENTATION_STATUS: numtests=3
INSTRUMENTATION_STATUS: stack=java.lang.AssertionError: expected:<false> but was:<true>
\tat org.junit.Assert.fail(Assert.java:89)
\tat com.example.notes.NoteValidatorTest.rejectsBlankTitle(NoteValidatorTest.kt:42)
INSTRUMENTATION_STATUS: test=rejectsBlankTitle
INSTRUMENTATION_STATUS_CODE: -2
INSTRUMENTATION_STATUS: class=com.example.notes.NoteValidatorTest
INSTRUMENTATION_STATUS: current=3
INSTRUMENTATION_STATUS: id=AndroidJUnitRunner
INSTRUMENTATION_STATUS: numtests=3
INSTRUMENTATION_STATUS: stack=org.junit.AssumptionViolatedException: not supported on API 21
INSTRUMENTATION_STATUS: test=trailingSpaces
INSTRUMENTATION_STATUS_CODE: -4
INSTRUMENTATION_RESULT: stream=

Time: 1.234

FAILURES!!!
Tests run: 3,  Failures: 1

INSTRUMENTATION_CODE: -1
";

    #[test]
    fn orchestrator_component_is_package_slash_runner() {
        assert_eq!(
            orchestrator_component(),
            "androidx.test.orchestrator/androidx.test.orchestrator.AndroidTestOrchestrator"
        );
    }

    #[test]
    fn discover_args_list_tests_through_the_orchestrator() {
        assert_eq!(
            discover_args(&config()),
            strings(&[
                "-s",
                "emulator-5554",
                "shell",
                "am",
                "instrument",
                "-w",
                "-r",
                "-e",
                "listTestsForOrchestrator",
                "true",
                "-e",
                "targetInstrumentation",
                "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner",
                "androidx.test.orchestrator/androidx.test.orchestrator.AndroidTestOrchestrator",
            ])
        );
    }

    #[test]
    fn run_args_isolate_one_test() {
        assert_eq!(
            run_args(
                &config(),
                &case("com.example.notes.NoteValidatorTest", Some("rejectsBlankTitle"))
            ),
            strings(&[
                "-s",
                "emulator-5554",
                "shell",
                "am",
                "instrument",
                "-w",
                "-r",
                "-e",
                "class",
                "com.example.notes.NoteValidatorTest#rejectsBlankTitle",
                "-e",
                "targetInstrumentation",
                "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner",
                "androidx.test.orchestrator/androidx.test.orchestrator.AndroidTestOrchestrator",
            ])
        );
    }

    #[test]
    fn run_args_add_data_clearing_and_test_services() {
        let mut config = config();
        config.clear_package_data = true;
        config.test_services = vec![
            "androidx.test.services.shellexecutor.ShellMain".to_string(),
            " ".to_string(),
            "androidx.test.services.storage.TestStorage".to_string(),
        ];
        let args = run_args(&config, &case("com.example.NotesTest", None));
        assert!(contains_pair(&args, "clearPackageData", "true"));
        assert!(contains_pair(
            &args,
            "testServices",
            "androidx.test.services.shellexecutor.ShellMain,androidx.test.services.storage.TestStorage"
        ));
        assert_eq!(
            args.last().map(String::as_str),
            Some("androidx.test.orchestrator/androidx.test.orchestrator.AndroidTestOrchestrator")
        );
    }

    #[test]
    fn run_args_leave_out_clearing_when_disabled() {
        let args = run_args(&config(), &case("com.example.NotesTest", None));
        assert!(!args.iter().any(|arg| arg == "clearPackageData"));
        assert!(!args.iter().any(|arg| arg == "testServices"));
    }

    #[test]
    fn empty_serial_omits_dash_s() {
        let config = OrchestratorConfig::new("", "com.example.notes.test", "Runner");
        assert_eq!(discover_args(&config)[0], "shell");
        assert!(!discover_args(&config).iter().any(|arg| arg == "-s"));
    }

    #[test]
    fn validate_requires_package_and_runner() {
        assert_eq!(validate(&config()), Ok(()));
        assert_eq!(
            validate(&OrchestratorConfig::new("serial", "", "Runner")),
            Err(ConfigError::EmptyPackage)
        );
        assert_eq!(
            validate(&OrchestratorConfig::new("serial", "com.example.test", " ")),
            Err(ConfigError::EmptyRunner)
        );
        assert_eq!(
            validate(&OrchestratorConfig::new("", "com.example.test", "Runner")),
            Ok(())
        );
        assert_eq!(ConfigError::EmptyPackage.message(), "the test package is empty");
        assert_eq!(
            ConfigError::EmptyRunner.to_string(),
            "the instrumentation runner is empty"
        );
    }

    #[test]
    fn case_parse_accepts_class_and_hash_method() {
        assert_eq!(
            TestCase::parse("com.example.FooTest"),
            Some(case("com.example.FooTest", None))
        );
        assert_eq!(
            TestCase::parse("com.example.FooTest#bar"),
            Some(case("com.example.FooTest", Some("bar")))
        );
        assert_eq!(
            TestCase::parse("  com.example.FooTest#bar[2]  "),
            Some(case("com.example.FooTest", Some("bar[2]")))
        );
        assert_eq!(TestCase::parse(""), None);
        assert_eq!(TestCase::parse("#bar"), None);
        assert_eq!(TestCase::parse("Foo#"), None);
        assert_eq!(TestCase::parse("   "), None);
    }

    #[test]
    fn case_display_round_trips() {
        let id = case("com.example.FooTest", Some("bar"));
        assert_eq!(id.to_string(), "com.example.FooTest#bar");
        assert_eq!(TestCase::parse(&id.to_string()), Some(id));
        assert_eq!(case("Foo", None).to_string(), "Foo");
    }

    #[test]
    fn parses_pass_failure_and_assumption() {
        let results = parse_results(RUN);
        assert_eq!(results.len(), 3);

        assert_eq!(results[0].outcome, Outcome::Passed);
        assert_eq!(
            results[0].case,
            Some(case("com.example.notes.NoteValidatorTest", Some("acceptsTitle")))
        );
        assert_eq!(results[0].message, None);
        assert_eq!(results[0].stack, None);

        assert_eq!(results[1].outcome, Outcome::Failed);
        assert_eq!(
            results[1].message.as_deref(),
            Some("java.lang.AssertionError: expected:<false> but was:<true>")
        );
        let stack = results[1].stack.as_deref().unwrap();
        assert!(stack.contains("org.junit.Assert.fail(Assert.java:89)"));
        assert!(stack.contains("NoteValidatorTest.rejectsBlankTitle(NoteValidatorTest.kt:42)"));

        assert_eq!(results[2].outcome, Outcome::AssumptionFailure);
        assert_eq!(
            results[2].message.as_deref(),
            Some("org.junit.AssumptionViolatedException: not supported on API 21")
        );
    }

    #[test]
    fn stream_text_is_not_reported_as_a_failure_message() {
        let output = "\
INSTRUMENTATION_STATUS: class=com.example.FooTest
INSTRUMENTATION_STATUS: stream=
com.example.FooTest:
INSTRUMENTATION_STATUS: test=bar
INSTRUMENTATION_STATUS_CODE: 0
";
        let results = parse_results(output);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].outcome, Outcome::Passed);
        assert_eq!(results[0].message, None);
        assert_eq!(results[0].stack, None);
    }

    #[test]
    fn started_without_terminal_is_interrupted() {
        let output = "\
INSTRUMENTATION_STATUS: class=com.example.FooTest
INSTRUMENTATION_STATUS: test=bar
INSTRUMENTATION_STATUS_CODE: 1
";
        let results = parse_results(output);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].outcome, Outcome::Interrupted);
        assert_eq!(results[0].case, Some(case("com.example.FooTest", Some("bar"))));
        assert!(results[0].outcome.is_problem());
    }

    #[test]
    fn finished_test_is_not_interrupted() {
        let output = "\
INSTRUMENTATION_STATUS: class=com.example.FooTest
INSTRUMENTATION_STATUS: test=bar
INSTRUMENTATION_STATUS_CODE: 1
INSTRUMENTATION_STATUS: class=com.example.FooTest
INSTRUMENTATION_STATUS: test=bar
INSTRUMENTATION_STATUS_CODE: 0
";
        let results = parse_results(output);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].outcome, Outcome::Passed);
    }

    #[test]
    fn unknown_status_code_is_unknown() {
        let output = "\
INSTRUMENTATION_STATUS: class=com.example.FooTest
INSTRUMENTATION_STATUS: test=bar
INSTRUMENTATION_STATUS_CODE: -9
";
        let results = parse_results(output);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].outcome, Outcome::Unknown);
    }

    #[test]
    fn unreadable_status_code_still_closes_the_block() {
        let output = "\
INSTRUMENTATION_STATUS: class=com.example.FooTest
INSTRUMENTATION_STATUS_CODE: not-a-number
";
        let results = parse_results(output);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].outcome, Outcome::Unknown);
        assert_eq!(results[0].case, Some(case("com.example.FooTest", None)));
    }

    #[test]
    fn missing_class_yields_no_case() {
        let output = "\
INSTRUMENTATION_STATUS: test=bar
INSTRUMENTATION_STATUS_CODE: -2
";
        let results = parse_results(output);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].case, None);
        assert_eq!(results[0].outcome, Outcome::Failed);
    }

    #[test]
    fn garbage_input_never_panics() {
        let garbage = "\
not a marker
INSTRUMENTATION_STATUS:
INSTRUMENTATION_STATUS: =value
INSTRUMENTATION_STATUS_CODE:
INSTRUMENTATION_STATUS_CODE: abc
<testsuite name=\"x\">
\0\u{fffd}
";
        let results = parse_results(garbage);
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|result| result.outcome == Outcome::Unknown));
        assert!(results.iter().all(|result| result.case.is_none()));
    }

    #[test]
    fn empty_output_has_no_results() {
        assert!(parse_results("").is_empty());
        assert!(parse_results("\n\n").is_empty());
    }

    #[test]
    fn crlf_output_parses_like_lf() {
        let crlf = RUN.replace('\n', "\r\n");
        assert_eq!(parse_results(&crlf), parse_results(RUN));
    }

    #[test]
    fn summarize_counts_every_outcome() {
        let results = vec![
            result(Outcome::Passed),
            result(Outcome::Failed),
            result(Outcome::Error),
            result(Outcome::Ignored),
            result(Outcome::AssumptionFailure),
            result(Outcome::Interrupted),
            result(Outcome::Unknown),
        ];
        let summary = summarize(&results);
        assert_eq!(summary.passed, 1);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.errors, 1);
        assert_eq!(summary.ignored, 1);
        assert_eq!(summary.assumption_failures, 1);
        assert_eq!(summary.interrupted, 1);
        assert_eq!(summary.unknown, 1);
        assert_eq!(summary.total(), 7);
        assert_eq!(summary.problems(), 4);
        assert!(!summary.is_success());
        assert!(summarize(&[]).is_success());
    }

    #[test]
    fn ignored_and_assumption_do_not_block_success() {
        let results = vec![
            result(Outcome::Passed),
            result(Outcome::Ignored),
            result(Outcome::AssumptionFailure),
        ];
        let summary = summarize(&results);
        assert_eq!(summary.problems(), 0);
        assert!(summary.is_success());
    }

    #[test]
    fn failed_cases_dedupes_retries_and_keeps_order() {
        let first = IsolatedResult {
            case: Some(case("com.example.FooTest", Some("bar"))),
            outcome: Outcome::Failed,
            message: None,
            stack: None,
        };
        let retry = IsolatedResult {
            outcome: Outcome::Passed,
            ..first.clone()
        };
        let error = IsolatedResult {
            case: Some(case("com.example.BazTest", None)),
            outcome: Outcome::Error,
            message: None,
            stack: None,
        };
        let unknown = IsolatedResult {
            case: Some(case("com.example.QuxTest", Some("x"))),
            outcome: Outcome::Unknown,
            message: None,
            stack: None,
        };
        let ignored = IsolatedResult {
            case: Some(case("com.example.SkippedTest", None)),
            outcome: Outcome::Ignored,
            message: None,
            stack: None,
        };

        let cases = failed_cases(&[first.clone(), error, retry, first, unknown, ignored]);
        assert_eq!(
            cases,
            vec![
                case("com.example.FooTest", Some("bar")),
                case("com.example.BazTest", None),
                case("com.example.QuxTest", Some("x")),
            ]
        );
    }

    #[test]
    fn summary_line_reports_the_verdict() {
        let green = Summary {
            passed: 3,
            ignored: 1,
            ..Summary::default()
        };
        let line = summary_line(&green);
        assert!(line.starts_with("OK:"));
        assert!(line.contains("3 passed"));
        assert!(line.contains("1 ignored"));

        let red = Summary {
            passed: 1,
            failed: 2,
            ..Summary::default()
        };
        let line = summary_line(&red);
        assert!(line.starts_with("FAILED:"));
        assert!(line.contains("2 failed"));
        assert_eq!(summary_line(&Summary::default()), "OK: 0 tests, 0 passed");
    }

    #[test]
    fn outcome_mapping_and_labels() {
        assert_eq!(Outcome::from_status_code(1), None);
        assert_eq!(Outcome::from_status_code(0), Some(Outcome::Passed));
        assert_eq!(Outcome::from_status_code(-1), Some(Outcome::Error));
        assert_eq!(Outcome::from_status_code(-2), Some(Outcome::Failed));
        assert_eq!(Outcome::from_status_code(-3), Some(Outcome::Ignored));
        assert_eq!(Outcome::from_status_code(-4), Some(Outcome::AssumptionFailure));
        assert_eq!(Outcome::from_status_code(42), Some(Outcome::Unknown));

        assert_eq!(Outcome::Passed.label(), "passed");
        assert_eq!(Outcome::Failed.label(), "failed");
        assert_eq!(Outcome::Error.label(), "error");
        assert_eq!(Outcome::Ignored.label(), "ignored");
        assert_eq!(Outcome::AssumptionFailure.label(), "assumption failed");
        assert_eq!(Outcome::Interrupted.label(), "interrupted");
        assert_eq!(Outcome::Unknown.label(), "unknown");

        assert!(Outcome::Passed.is_pass());
        assert!(!Outcome::Ignored.is_pass());
        assert!(Outcome::Interrupted.is_problem());
        assert!(Outcome::Unknown.is_problem());
        assert!(!Outcome::Ignored.is_problem());
        assert!(!Outcome::AssumptionFailure.is_problem());
    }
}
