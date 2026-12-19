//! Gradle sync progress and outcome model.
//!
//! Gradle sync (parity item RS-081) is one long Gradle invocation whose console
//! text is the only live signal the IDE gets. This module turns that stream
//! into a small state machine plus counters, so the Sync window can show a
//! phase, a percentage, the project or task being worked on, and - when it
//! ends - a structured failure instead of the last twenty-five log lines.
//!
//! # Input format
//!
//! `gradlew --console=plain` prints ordinary text. The shapes that carry
//! meaning are:
//!
//! ```text
//! Starting a Gradle Daemon, 1 incompatible Daemon could not be reused
//! > Configure project :app
//! Download https://repo.maven.apache.org/maven2/.../guava-32.1.3-jre.pom
//! > Task :app:preBuild UP-TO-DATE
//! > Task :app:compileDebugKotlin
//! Configuration cache entry stored.
//! BUILD SUCCESSFUL in 1m 12s
//! ```
//!
//! and, on failure:
//!
//! ```text
//! FAILURE: Build failed with an exception.
//!
//! * What went wrong:
//! Execution failed for task ':app:processDebugResources'.
//! > A failure occurred while executing ...
//!    > Android resource linking failed
//!
//! * Where:
//! Build file 'C:\proj\app\build.gradle.kts' line: 42
//!
//! * Try:
//! > Run with --stacktrace option to get the stack trace.
//!
//! BUILD FAILED in 4s
//! ```
//!
//! A `> Task` line may end in one of Gradle's outcome markers:
//! `UP-TO-DATE`, `FROM-CACHE`, `NO-SOURCE`, `SKIPPED` or `FAILED`; anything
//! else counts as `executed`.
//!
//! # Behaviour
//!
//! [`SyncProgress::push_line`] is incremental: feed it one line at a time as
//! the process runs. Phases only move forward, so out-of-order output (a late
//! download line after tasks started) cannot make the progress bar jump back.
//! Junk lines are ignored and never panic - the parser is written for logs
//! that can be truncated mid-section, carry Windows line endings, or contain
//! arbitrary compiler text.
//!
//! [`SyncProgress::finish`] reconciles the model with the process exit code:
//! a zero exit marks a still-running sync as succeeded, a non-zero exit marks
//! it failed, and an explicit `BUILD FAILED` is never overwritten by a zero
//! exit. A cancelled sync stays cancelled.

use std::collections::BTreeMap;

/// Coarse phase of a Gradle invocation, in the order they normally occur.
///
/// The ordering (`Starting < Configuring < Resolving < Executing < Finishing <
/// Finished`) is what keeps progress monotonic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    /// Gradle started, daemon startup or wrapper checks.
    Starting,
    /// Evaluating settings and build scripts (`> Configure project :app`).
    Configuring,
    /// Resolving dependencies, downloading artifacts.
    Resolving,
    /// Running tasks (`> Task :app:...`).
    Executing,
    /// Gradle is writing its result (failure report or summary).
    Finishing,
    /// `BUILD SUCCESSFUL`, `BUILD FAILED`, or a caller-forced finish.
    Finished,
}

impl Phase {
    /// Short lower-case name for the status bar.
    pub fn label(self) -> &'static str {
        match self {
            Phase::Starting => "starting",
            Phase::Configuring => "configuring",
            Phase::Resolving => "resolving dependencies",
            Phase::Executing => "executing tasks",
            Phase::Finishing => "finishing",
            Phase::Finished => "finished",
        }
    }

    /// Rough share of the work done by the time this phase is reached.
    ///
    /// The weights are a display heuristic, not a measurement: configuration
    /// and dependency resolution dominate a cold sync, task execution
    /// dominates a warm one.
    pub fn percent(self) -> u8 {
        match self {
            Phase::Starting => 5,
            Phase::Configuring => 20,
            Phase::Resolving => 40,
            Phase::Executing => 70,
            Phase::Finishing => 90,
            Phase::Finished => 100,
        }
    }
}

/// Final or current outcome of the sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Still running (or nothing has been fed yet).
    Running,
    /// Gradle reported success or exited with code 0.
    Succeeded,
    /// Gradle reported failure or exited with a non-zero code.
    Failed,
    /// The caller cancelled the build; later output cannot revive it.
    Cancelled,
}

impl Status {
    /// Whether the sync is still in progress.
    pub fn is_running(self) -> bool {
        self == Status::Running
    }

    /// Short lower-case name for the status bar.
    pub fn label(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Succeeded => "succeeded",
            Status::Failed => "failed",
            Status::Cancelled => "cancelled",
        }
    }
}

/// A file and 1-based line Gradle blamed for a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// Path as Gradle printed it (may be absolute, relative or a `file:///` URI
    /// stripped of its scheme by the caller).
    pub file: String,
    /// 1-based line number.
    pub line: usize,
}

/// The parsed `FAILURE` report of a failed sync.
///
/// Every field is optional in practice: a truncated log may only keep the
/// first message line, a configuration error may have no `* Where:` section at
/// all. The struct is empty when nothing was parsed yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Failure {
    /// First line of `* What went wrong:` (or the first cause).
    pub message: String,
    /// Further `>`-prefixed or indented lines of the report.
    pub details: Vec<String>,
    /// `Caused by:` chain, outermost first.
    pub causes: Vec<String>,
    /// Bullets from `* Try:`.
    pub hints: Vec<String>,
    /// Task named by `Execution failed for task ':app:x'`.
    pub task: Option<String>,
    /// First location from `* Where:`.
    pub location: Option<Location>,
}

impl Failure {
    /// Whether nothing was captured.
    pub fn is_empty(&self) -> bool {
        self.message.is_empty()
            && self.details.is_empty()
            && self.causes.is_empty()
            && self.hints.is_empty()
            && self.task.is_none()
            && self.location.is_none()
    }

    /// One-line headline: the message, else the first cause, else a fallback.
    pub fn headline(&self) -> String {
        if !self.message.is_empty() {
            self.message.clone()
        } else if let Some(cause) = self.causes.first() {
            cause.clone()
        } else {
            "Gradle build failed".to_string()
        }
    }

    /// Message, details and causes joined by newlines (hints excluded).
    pub fn text(&self) -> String {
        let mut all = Vec::new();
        if !self.message.is_empty() {
            all.push(self.message.clone());
        }
        all.extend(self.details.iter().cloned());
        all.extend(self.causes.iter().cloned());
        all.join("\n")
    }
}

/// Everything known about one Gradle sync at one point in time.
///
/// Build it incrementally with [`SyncProgress::push_line`], or in one go with
/// [`SyncProgress::parse`]. One instance models one invocation; start a new
/// one for the next build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncProgress {
    /// Current or final outcome.
    pub status: Status,
    /// Current or final phase.
    pub phase: Phase,
    /// Last project Gradle configured (`:app`), including the root (`:`).
    pub current_project: Option<String>,
    /// Last task Gradle started, as a full path (`:app:compileDebugKotlin`).
    pub current_task: Option<String>,
    /// How many `> Configure project` lines were seen.
    pub configured_projects: usize,
    /// How many `> Task` lines were seen.
    pub tasks_seen: usize,
    /// Task outcome marker to count: `executed`, `up-to-date`, `from-cache`,
    /// `no-source`, `skipped`, `failed`.
    pub outcomes: BTreeMap<String, usize>,
    /// Tasks that ended in `FAILED`, in output order.
    pub failed_tasks: Vec<String>,
    /// How many `Download ...` lines were seen.
    pub downloads: usize,
    /// Non-fatal warning lines, verbatim (trimmed).
    pub warnings: Vec<String>,
    /// Error lines, verbatim (trimmed).
    pub errors: Vec<String>,
    /// The `FAILURE` report, when Gradle printed one.
    pub failure: Option<Failure>,
    /// `BUILD ... in <duration>` converted to milliseconds.
    pub duration_ms: Option<u64>,
    /// Configuration-cache state: `reused`, `stored`, `discarded`,
    /// `calculating`, `disabled` or `reported`.
    pub configuration_cache: Option<String>,
    /// Whether the output announced a Gradle daemon start.
    pub daemon_started: bool,
    /// Which failure-report section following lines belong to.
    section: Section,
}

/// Section of the `FAILURE` report currently being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    WhatWentWrong,
    Try,
    Where,
}

impl SyncProgress {
    /// An empty, running progress at [`Phase::Starting`].
    pub fn new() -> Self {
        SyncProgress {
            status: Status::Running,
            phase: Phase::Starting,
            current_project: None,
            current_task: None,
            configured_projects: 0,
            tasks_seen: 0,
            outcomes: BTreeMap::new(),
            failed_tasks: Vec::new(),
            downloads: 0,
            warnings: Vec::new(),
            errors: Vec::new(),
            failure: None,
            duration_ms: None,
            configuration_cache: None,
            daemon_started: false,
            section: Section::None,
        }
    }

    /// Feed a whole log at once.
    pub fn parse(output: &str) -> Self {
        let mut progress = SyncProgress::new();
        for line in output.lines() {
            progress.push_line(line);
        }
        progress
    }

    /// Feed one line of Gradle output.
    ///
    /// Accepts lines with or without their trailing `\r`/`\n`. Unknown text is
    /// ignored; only the shapes documented on the module are interpreted.
    pub fn push_line(&mut self, line: &str) {
        let line = line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if self.section == Section::Try {
                self.section = Section::None;
            }
            return;
        }

        if let Some(rest) = trimmed.strip_prefix("BUILD SUCCESSFUL") {
            if self.status != Status::Cancelled {
                self.status = Status::Succeeded;
            }
            self.phase = Phase::Finished;
            if let Some(ms) = parse_duration(rest) {
                self.duration_ms = Some(ms);
            }
            self.section = Section::None;
            return;
        }
        if let Some(rest) = trimmed.strip_prefix("BUILD FAILED") {
            if self.status != Status::Cancelled {
                self.status = Status::Failed;
            }
            self.phase = Phase::Finished;
            if let Some(ms) = parse_duration(rest) {
                self.duration_ms = Some(ms);
            }
            self.section = Section::None;
            return;
        }
        if is_cancel_line(trimmed) {
            self.cancel();
            return;
        }

        if trimmed.starts_with("Starting a Gradle Daemon") {
            self.daemon_started = true;
            return;
        }

        if let Some(rest) = trimmed.strip_prefix("> Configure project ") {
            self.advance(Phase::Configuring);
            self.configured_projects += 1;
            let path = rest.trim();
            if !path.is_empty() {
                self.current_project = Some(path.to_string());
            }
            return;
        }

        if let Some(rest) = trimmed.strip_prefix("> Task ") {
            self.advance(Phase::Executing);
            let (task, outcome) = split_task(rest);
            if task.is_empty() {
                return;
            }
            self.tasks_seen += 1;
            *self.outcomes.entry(outcome.to_string()).or_insert(0) += 1;
            if outcome == "failed" {
                self.failed_tasks.push(task.clone());
            }
            self.current_task = Some(task);
            return;
        }

        if is_download(trimmed) {
            self.advance(Phase::Resolving);
            self.downloads += 1;
            return;
        }

        if let Some(state) = configuration_cache_state(trimmed) {
            self.configuration_cache = Some(state.to_string());
            return;
        }

        if trimmed.starts_with("FAILURE: Build failed") {
            self.advance(Phase::Finishing);
            self.failure.get_or_insert_with(Failure::default);
            self.section = Section::None;
            return;
        }

        if trimmed.starts_with("* What went wrong") {
            self.failure.get_or_insert_with(Failure::default);
            self.section = Section::WhatWentWrong;
            return;
        }
        if trimmed.starts_with("* Try:") {
            self.failure.get_or_insert_with(Failure::default);
            self.section = Section::Try;
            return;
        }
        if trimmed.starts_with("* Where:") {
            self.failure.get_or_insert_with(Failure::default);
            self.section = Section::Where;
            return;
        }
        if trimmed.starts_with("* ") {
            // `* Exception is:`, `* Get more help ...` and unknown sections.
            self.section = Section::None;
            return;
        }

        if let Some(rest) = trimmed.strip_prefix("Caused by:") {
            let cause = rest.trim();
            if !cause.is_empty() {
                self.failure
                    .get_or_insert_with(Failure::default)
                    .causes
                    .push(cause.to_string());
            }
            return;
        }

        match self.section {
            Section::WhatWentWrong => {
                self.what_went_wrong(trimmed);
                return;
            }
            Section::Try => {
                if let Some(rest) = trimmed.strip_prefix('>') {
                    let hint = rest.trim();
                    if !hint.is_empty() && !hint.starts_with("Get more help") {
                        self.failure
                            .get_or_insert_with(Failure::default)
                            .hints
                            .push(hint.to_string());
                    }
                } else {
                    self.section = Section::None;
                }
                return;
            }
            Section::Where => {
                if let Some(location) = parse_location(trimmed) {
                    let failure = self.failure.get_or_insert_with(Failure::default);
                    if failure.location.is_none() {
                        failure.location = Some(location);
                    }
                }
                return;
            }
            Section::None => {}
        }

        if trimmed.starts_with("Execution failed for task") {
            let task = extract_task(trimmed);
            let failure = self.failure.get_or_insert_with(Failure::default);
            if failure.task.is_none() {
                failure.task = task;
            }
            if failure.message.is_empty() {
                failure.message = trimmed.trim_end_matches('.').to_string();
            }
            self.advance(Phase::Finishing);
            return;
        }

        if is_error_line(trimmed) {
            self.errors.push(trimmed.to_string());
            return;
        }
        if is_warning_line(trimmed) {
            self.warnings.push(trimmed.to_string());
        }
    }

    /// Mark the sync finished from the process exit code.
    ///
    /// A zero exit marks a running sync as succeeded, except when Gradle had
    /// already printed `BUILD FAILED`. A non-zero exit always marks it failed.
    /// A cancelled sync keeps its status and only moves to
    /// [`Phase::Finished`].
    pub fn finish(&mut self, exit_code: i32) {
        if self.status != Status::Cancelled {
            self.status = if exit_code == 0 && self.status != Status::Failed {
                Status::Succeeded
            } else {
                Status::Failed
            };
        }
        self.phase = Phase::Finished;
    }

    /// Mark the sync cancelled. Later output cannot change the status.
    pub fn cancel(&mut self) {
        self.status = Status::Cancelled;
        self.phase = Phase::Finished;
        self.section = Section::None;
    }

    /// Whether the sync is still running.
    pub fn is_running(&self) -> bool {
        self.status.is_running()
    }

    /// Whether the sync reached a terminal status.
    pub fn is_finished(&self) -> bool {
        !self.status.is_running()
    }

    /// Display percentage, from the phase while running, else 100.
    pub fn percent(&self) -> u8 {
        if self.status != Status::Running {
            return 100;
        }
        self.phase.percent()
    }

    /// Count of tasks with a given outcome marker, e.g. `up-to-date`.
    pub fn outcome(&self, name: &str) -> usize {
        self.outcomes.get(name).copied().unwrap_or(0)
    }

    /// One-line status for a status bar or tooltip.
    pub fn summary(&self) -> String {
        let duration = self
            .duration_ms
            .map(|ms| format!(" in {}", format_duration(ms)))
            .unwrap_or_default();
        match self.status {
            Status::Running => {
                let subject = self
                    .current_task
                    .as_deref()
                    .or(self.current_project.as_deref());
                match subject {
                    Some(subject) => format!(
                        "Syncing {} - {} ({}%)",
                        subject,
                        self.phase.label(),
                        self.percent()
                    ),
                    None => format!("Syncing - {} ({}%)", self.phase.label(), self.percent()),
                }
            }
            Status::Succeeded => {
                format!("Sync succeeded{}{}", duration, self.task_clause())
            }
            Status::Failed => {
                let reason = self
                    .failure
                    .as_ref()
                    .map(Failure::headline)
                    .unwrap_or_else(|| "Gradle build failed".to_string());
                format!("Sync failed{} - {}", duration, reason)
            }
            Status::Cancelled => format!("Sync cancelled{}", duration),
        }
    }

    /// Actionable hints: the `* Try:` bullets plus suggestions for known
    /// Android/Gradle failure phrases.
    pub fn advice(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(failure) = &self.failure {
            for hint in &failure.hints {
                push_unique(&mut out, hint.clone());
            }
            let text = failure.text();
            for (needle, hint) in KNOWN_PROBLEMS {
                if text.contains(needle) {
                    push_unique(&mut out, (*hint).to_string());
                }
            }
        }
        if self.status == Status::Failed && out.is_empty() {
            out.push(
                "Open the Build window for the full Gradle output and check the first failure."
                    .to_string(),
            );
        }
        out
    }

    /// Move the phase forward, never back, and never out of `Finished`.
    fn advance(&mut self, phase: Phase) {
        if self.phase != Phase::Finished && phase > self.phase {
            self.phase = phase;
        }
    }

    /// Route one line of the `* What went wrong:` section.
    fn what_went_wrong(&mut self, line: &str) {
        if let Some(task) = extract_task(line) {
            let failure = self.failure.get_or_insert_with(Failure::default);
            if failure.task.is_none() {
                failure.task = Some(task);
            }
        }
        let text = line.trim_start_matches('>').trim();
        if text.is_empty() {
            return;
        }
        let failure = self.failure.get_or_insert_with(Failure::default);
        if failure.message.is_empty() {
            failure.message = text.to_string();
        } else {
            failure.details.push(text.to_string());
        }
    }

    /// ` - 12 task(s) (7 executed, 5 up-to-date)`, empty when no task ran.
    fn task_clause(&self) -> String {
        if self.tasks_seen == 0 {
            return String::new();
        }
        let parts: Vec<String> = self
            .outcomes
            .iter()
            .filter(|(_, count)| **count > 0)
            .map(|(name, count)| format!("{} {}", count, name))
            .collect();
        format!(" - {} task(s) ({})", self.tasks_seen, parts.join(", "))
    }
}

impl Default for SyncProgress {
    fn default() -> Self {
        SyncProgress::new()
    }
}

/// Parse a Gradle duration fragment such as ` in 1m 12s` or `123ms`.
///
/// Returns whole milliseconds. Every `number + unit` pair is summed, so
/// `1h 2m 3s` works; unknown units (a version like `8.7`) contribute nothing.
/// Returns `None` when no unit was recognised.
pub fn parse_duration(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let mut total = 0u64;
    let mut found = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let value = match text[start..i].parse::<u64>() {
                Ok(value) => value,
                Err(_) => continue,
            };
            let unit_start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            let unit = &text[unit_start..i];
            let millis = match unit {
                "ms" => Some(value),
                "s" => Some(value.saturating_mul(1_000)),
                "m" => Some(value.saturating_mul(60_000)),
                "h" => Some(value.saturating_mul(3_600_000)),
                _ => None,
            };
            if let Some(millis) = millis {
                total = total.saturating_add(millis);
                found = true;
            }
        } else {
            i += 1;
        }
    }
    if found {
        Some(total)
    } else {
        None
    }
}

/// Split a task line body into its path and outcome marker.
fn split_task(rest: &str) -> (String, &'static str) {
    let rest = rest.trim();
    if let Some((head, tail)) = rest.rsplit_once(' ') {
        let outcome = match tail {
            "UP-TO-DATE" => Some("up-to-date"),
            "FROM-CACHE" => Some("from-cache"),
            "NO-SOURCE" => Some("no-source"),
            "SKIPPED" => Some("skipped"),
            "FAILED" => Some("failed"),
            _ => None,
        };
        if let Some(outcome) = outcome {
            return (head.trim_end().to_string(), outcome);
        }
    }
    (rest.to_string(), "executed")
}

/// Whether a line announces a dependency download.
fn is_download(line: &str) -> bool {
    match line
        .strip_prefix("Downloading ")
        .or_else(|| line.strip_prefix("Download "))
    {
        Some(rest) => rest.starts_with("http"),
        None => false,
    }
}

/// Configuration-cache state carried by a line, if any.
fn configuration_cache_state(line: &str) -> Option<&'static str> {
    if line.starts_with("Configuration cache entry") {
        for state in ["reused", "stored", "discarded"] {
            if line.contains(state) {
                return Some(state);
            }
        }
        return Some("reported");
    }
    if line.starts_with("Reusing configuration cache") {
        return Some("reused");
    }
    if line.starts_with("Calculating task graph") {
        return Some("calculating");
    }
    if line.starts_with("Configuration cache is disabled") {
        return Some("disabled");
    }
    None
}

/// Whether the line says the build was cancelled.
fn is_cancel_line(line: &str) -> bool {
    line.contains("Build was cancelled")
        || line.starts_with("Build cancelled")
        || line.starts_with("Cancelling build")
}

/// Whether a line is a compiler or Gradle error worth keeping.
fn is_error_line(line: &str) -> bool {
    line.starts_with("e: ")
        || line.starts_with("error: ")
        || line.starts_with("ERROR: ")
        || line.starts_with("Error: ")
        || line.contains(": error: ")
        || line.starts_with("Could not resolve ")
        || line.starts_with("Could not find ")
        || line.starts_with("Failed to apply plugin")
}

/// Whether a line is a compiler or Gradle warning worth keeping.
fn is_warning_line(line: &str) -> bool {
    line.starts_with("w: ")
        || line.starts_with("warning: ")
        || line.starts_with("Warning: ")
        || line.contains(": warning: ")
        || line.starts_with("Deprecated Gradle features were used")
}

/// Pull a Gradle task path out of `... task ':app:name' ...`.
fn extract_task(text: &str) -> Option<String> {
    let marker = "task '";
    let start = text.find(marker)? + marker.len();
    let rest = &text[start..];
    let end = rest.find('\'')?;
    let task = rest[..end].trim();
    if task.is_empty() {
        None
    } else {
        Some(task.to_string())
    }
}

/// Parse a `* Where:` line such as `Build file 'C:\p\build.gradle.kts' line: 42`.
fn parse_location(line: &str) -> Option<Location> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let (head, tail) = line.rsplit_once(':')?;
    let number: usize = tail.trim().parse().ok()?;
    let mut file = head.trim();
    if let Some(open) = file.find('\'') {
        if let Some(close) = file.rfind('\'') {
            if close > open {
                file = &file[open + 1..close];
            }
        }
    } else {
        file = file.trim_end_matches("line").trim();
    }
    if file.is_empty() {
        return None;
    }
    Some(Location {
        file: file.to_string(),
        line: number,
    })
}

/// Human duration for summaries: `123ms`, `4.0s`, `1m 12s`.
fn format_duration(ms: u64) -> String {
    if ms < 1_000 {
        format!("{}ms", ms)
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let seconds = ms / 1000;
        format!("{}m {}s", seconds / 60, seconds % 60)
    }
}

/// Append a string unless it is already present.
fn push_unique(list: &mut Vec<String>, value: String) {
    if !list.contains(&value) {
        list.push(value);
    }
}

/// Failure phrases that have a known fix, checked against the failure text.
const KNOWN_PROBLEMS: &[(&str, &str)] = &[
    (
        "SDK location not found",
        "Set ANDROID_HOME or sdk.dir in local.properties to the Android SDK directory.",
    ),
    (
        "Unsupported class file major version",
        "The Gradle JVM is older than the classes it loads; select a newer JDK for Gradle.",
    ),
    (
        "Minimum supported Gradle version",
        "Upgrade the Gradle wrapper to the version this Android Gradle Plugin requires.",
    ),
    (
        "requires Java",
        "Install the JDK version the Android Gradle Plugin requires and select it for Gradle.",
    ),
    (
        "Namespace not specified",
        "Set android.namespace in the module build file.",
    ),
    (
        "compileSdkVersion is not specified",
        "Set compileSdk in the module build file.",
    ),
    (
        "Duplicate class",
        "Two dependencies contain the same class; align their versions or exclude one.",
    ),
    (
        "Manifest merger failed",
        "Fix the manifest merger conflict; the report names the files and attributes involved.",
    ),
    (
        "Could not resolve all",
        "Check repositories and network access; the missing coordinates are listed above.",
    ),
    (
        "Failed to apply plugin",
        "A plugin id or version is wrong; check pluginManagement in settings.gradle.",
    ),
    (
        "Could not find method",
        "The build script calls a DSL method this Gradle or AGP version does not provide.",
    ),
    (
        "Unsupported Gradle",
        "This Android Gradle Plugin does not support the current Gradle version; upgrade or downgrade the wrapper.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    const SUCCESS_LOG: &str = "\
Starting a Gradle Daemon, 1 incompatible Daemon could not be reused, use --status for details
Welcome to Gradle 8.7!
> Configure project :
> Configure project :app
> Configure project :shared
Download https://repo.maven.apache.org/maven2/com/google/guava/guava/32.1.3-jre/guava-32.1.3-jre.pom
> Task :app:preBuild UP-TO-DATE
> Task :app:preDebugBuild UP-TO-DATE
> Task :app:generateDebugBuildConfig
> Task :app:processDebugResources
> Task :shared:compileDebugKotlin FROM-CACHE
> Task :app:compileDebugKotlin
> Task :app:compileDebugJavaWithJavac NO-SOURCE
> Task :app:mergeDebugAssets
> Task :app:packageDebug
Configuration cache entry stored.

BUILD SUCCESSFUL in 1m 12s
";

    const FAILURE_LOG: &str = "\
> Configure project :app
> Task :app:processDebugResources FAILED

FAILURE: Build failed with an exception.

* What went wrong:
Execution failed for task ':app:processDebugResources'.
> A failure occurred while executing com.android.build.gradle.internal.tasks.Workers$ActionFacade
   > Android resource linking failed
     C:\\proj\\app\\src\\main\\res\\values\\strings.xml:12:4: AAPT: error: not well-formed (invalid token).

* Where:
Build file 'C:\\proj\\app\\build.gradle.kts' line: 42

* Try:
> Run with --stacktrace option to get the stack trace.
> Get more help at https://help.gradle.org.

BUILD FAILED in 4s
";

    #[test]
    fn empty_input_is_running() {
        let progress = SyncProgress::new();
        assert_eq!(progress.status, Status::Running);
        assert_eq!(progress.phase, Phase::Starting);
        assert_eq!(progress.percent(), 5);
        assert!(progress.is_running());
        assert!(!progress.is_finished());
        assert_eq!(progress.tasks_seen, 0);
        assert_eq!(progress.outcome("executed"), 0);
        assert!(progress.failure.is_none());
        assert_eq!(SyncProgress::default(), progress);
    }

    #[test]
    fn phases_advance_and_never_regress() {
        let mut progress = SyncProgress::new();
        assert_eq!(progress.phase, Phase::Starting);
        progress.push_line("> Configure project :app");
        assert_eq!(progress.phase, Phase::Configuring);
        progress.push_line("Download https://example.invalid/a.pom");
        assert_eq!(progress.phase, Phase::Resolving);
        progress.push_line("> Task :app:compileDebugKotlin");
        assert_eq!(progress.phase, Phase::Executing);
        // A late download line cannot pull the phase back.
        progress.push_line("Download https://example.invalid/b.pom");
        assert_eq!(progress.phase, Phase::Executing);
        progress.push_line("BUILD SUCCESSFUL in 3s");
        assert_eq!(progress.phase, Phase::Finished);
        progress.push_line("> Task :app:lateTask");
        assert_eq!(progress.phase, Phase::Finished);
    }

    #[test]
    fn configure_project_updates_project() {
        let mut progress = SyncProgress::new();
        progress.push_line("> Configure project :products:mobile");
        assert_eq!(progress.current_project.as_deref(), Some(":products:mobile"));
        assert_eq!(progress.configured_projects, 1);
        progress.push_line("> Configure project :");
        assert_eq!(progress.current_project.as_deref(), Some(":"));
        assert_eq!(progress.configured_projects, 2);
    }

    #[test]
    fn task_lines_count_outcomes_and_failures() {
        let mut progress = SyncProgress::new();
        for line in [
            "> Task :app:preBuild UP-TO-DATE",
            "> Task :app:compileDebugKotlin",
            "> Task :app:mergeDebugResources FROM-CACHE",
            "> Task :app:compileDebugJavaWithJavac NO-SOURCE",
            "> Task :app:lint SKIPPED",
            "> Task :app:packageDebug FAILED",
        ] {
            progress.push_line(line);
        }
        assert_eq!(progress.tasks_seen, 6);
        assert_eq!(progress.outcome("up-to-date"), 1);
        assert_eq!(progress.outcome("executed"), 1);
        assert_eq!(progress.outcome("from-cache"), 1);
        assert_eq!(progress.outcome("no-source"), 1);
        assert_eq!(progress.outcome("skipped"), 1);
        assert_eq!(progress.outcome("failed"), 1);
        assert_eq!(progress.outcome("unknown"), 0);
        assert_eq!(progress.failed_tasks, vec![":app:packageDebug"]);
        assert_eq!(progress.current_task.as_deref(), Some(":app:packageDebug"));
    }

    #[test]
    fn bare_task_header_is_not_a_task() {
        let mut progress = SyncProgress::new();
        progress.push_line("> Task ");
        progress.push_line("> Task");
        assert_eq!(progress.tasks_seen, 0);
    }

    #[test]
    fn downloads_are_counted() {
        let mut progress = SyncProgress::new();
        progress.push_line("Download https://example.invalid/a.pom");
        progress.push_line("Downloading https://example.invalid/b.jar");
        progress.push_line("Download failed: not counted");
        assert_eq!(progress.downloads, 2);
    }

    #[test]
    fn successful_build_banner_sets_status_and_duration() {
        let progress = SyncProgress::parse(SUCCESS_LOG);
        assert_eq!(progress.status, Status::Succeeded);
        assert_eq!(progress.phase, Phase::Finished);
        assert_eq!(progress.duration_ms, Some(72_000));
        assert_eq!(progress.percent(), 100);
        assert_eq!(progress.configuration_cache.as_deref(), Some("stored"));
        assert!(progress.daemon_started);
        assert_eq!(progress.configured_projects, 3);
        assert_eq!(progress.tasks_seen, 9);
        assert_eq!(progress.downloads, 1);
        assert!(progress.failure.is_none());
    }

    #[test]
    fn failed_build_banner_sets_status_and_duration() {
        let progress = SyncProgress::parse("BUILD FAILED in 4s");
        assert_eq!(progress.status, Status::Failed);
        assert_eq!(progress.phase, Phase::Finished);
        assert_eq!(progress.duration_ms, Some(4_000));
    }

    #[test]
    fn duration_units() {
        assert_eq!(parse_duration(" in 123ms"), Some(123));
        assert_eq!(parse_duration(" in 12s"), Some(12_000));
        assert_eq!(parse_duration(" in 1m 12s"), Some(72_000));
        assert_eq!(parse_duration("in 1h 2m 3s"), Some(3_723_000));
        assert_eq!(parse_duration("no numbers"), None);
        assert_eq!(parse_duration("version 8.7"), None);
        assert_eq!(parse_duration(""), None);
    }

    #[test]
    fn failure_message_and_details() {
        let progress = SyncProgress::parse(FAILURE_LOG);
        let failure = progress.failure.as_ref().expect("failure report");
        assert_eq!(
            failure.message,
            "Execution failed for task ':app:processDebugResources'."
        );
        assert!(failure
            .details
            .iter()
            .any(|detail| detail.contains("Android resource linking failed")));
        assert!(failure.details.iter().any(|detail| detail.contains("AAPT")));
        assert!(failure.causes.is_empty());
    }

    #[test]
    fn failure_task_is_extracted() {
        let progress = SyncProgress::parse(FAILURE_LOG);
        let failure = progress.failure.as_ref().expect("failure report");
        assert_eq!(failure.task.as_deref(), Some(":app:processDebugResources"));
        assert_eq!(progress.failed_tasks, vec![":app:processDebugResources"]);
    }

    #[test]
    fn causes_are_captured_in_order() {
        let progress = SyncProgress::parse(
            "FAILURE: Build failed with an exception.\n\
             * What went wrong:\n\
             A problem occurred configuring project ':app'.\n\
             Caused by: org.gradle.api.internal.plugins.PluginApplicationException: Failed to apply plugin\n\
             Caused by: java.lang.IllegalStateException: Android Gradle plugin requires Java 17\n\
             BUILD FAILED in 2s\n",
        );
        let failure = progress.failure.as_ref().expect("failure report");
        assert_eq!(failure.causes.len(), 2);
        assert!(failure.causes[0].starts_with("org.gradle.api"));
        assert!(failure.causes[1].contains("requires Java 17"));
    }

    #[test]
    fn try_hints_are_captured() {
        let progress = SyncProgress::parse(FAILURE_LOG);
        let failure = progress.failure.as_ref().expect("failure report");
        assert_eq!(
            failure.hints,
            vec!["Run with --stacktrace option to get the stack trace."]
        );
    }

    #[test]
    fn where_section_sets_location() {
        let progress = SyncProgress::parse(FAILURE_LOG);
        let location = progress
            .failure
            .as_ref()
            .and_then(|failure| failure.location.as_ref())
            .expect("location");
        assert_eq!(location.file, "C:\\proj\\app\\build.gradle.kts");
        assert_eq!(location.line, 42);
    }

    #[test]
    fn location_without_quotes() {
        assert_eq!(
            parse_location("C:\\proj\\settings.gradle.kts line: 7"),
            Some(Location {
                file: "C:\\proj\\settings.gradle.kts".to_string(),
                line: 7,
            })
        );
        assert_eq!(parse_location("no line number"), None);
        assert_eq!(parse_location("'file' line: not-a-number"), None);
    }

    #[test]
    fn compiler_errors_and_warnings_are_collected() {
        let progress = SyncProgress::parse(
            "e: file:///C:/proj/A.kt:12:5: unresolved reference: foo\n\
             w: file:///C:/proj/A.kt:3:1: unused variable\n\
             warning: [options] source value 8 is obsolete\n\
             Deprecated Gradle features were used in this build, making it incompatible with Gradle 9.0.\n",
        );
        assert_eq!(progress.errors.len(), 1);
        assert!(progress.errors[0].contains("unresolved reference"));
        assert_eq!(progress.warnings.len(), 3);
    }

    #[test]
    fn configuration_cache_states() {
        for (line, expected) in [
            ("Configuration cache entry reused.", Some("reused")),
            ("Configuration cache entry stored.", Some("stored")),
            (
                "Configuration cache entry discarded with 2 problems.",
                Some("discarded"),
            ),
            ("Reusing configuration cache.", Some("reused")),
            ("Configuration cache is disabled.", Some("disabled")),
            ("Configuration cache entry written.", Some("reported")),
            ("unrelated", None),
        ] {
            let progress = SyncProgress::parse(line);
            assert_eq!(
                progress.configuration_cache.as_deref(),
                expected,
                "line: {line}"
            );
        }
    }

    #[test]
    fn daemon_start_is_flagged() {
        let progress = SyncProgress::parse("Starting a Gradle Daemon, 2 busy Daemons could not be reused");
        assert!(progress.daemon_started);
        assert!(!SyncProgress::parse("Welcome to Gradle 8.7!").daemon_started);
    }

    #[test]
    fn finish_uses_exit_code() {
        let mut progress = SyncProgress::parse("> Task :app:compileDebugKotlin");
        assert!(progress.is_running());
        progress.finish(0);
        assert_eq!(progress.status, Status::Succeeded);
        assert_eq!(progress.phase, Phase::Finished);
        assert_eq!(progress.percent(), 100);

        let mut progress = SyncProgress::parse("> Task :app:compileDebugKotlin");
        progress.finish(1);
        assert_eq!(progress.status, Status::Failed);
        assert_eq!(progress.phase, Phase::Finished);
    }

    #[test]
    fn finish_does_not_erase_an_explicit_failure() {
        let mut progress = SyncProgress::parse("BUILD FAILED in 1s");
        progress.finish(0);
        assert_eq!(progress.status, Status::Failed);
        assert_eq!(progress.phase, Phase::Finished);
    }

    #[test]
    fn cancel_is_sticky() {
        let mut progress = SyncProgress::parse("> Task :app:compileDebugKotlin");
        progress.cancel();
        assert_eq!(progress.status, Status::Cancelled);
        progress.push_line("BUILD FAILED in 1s");
        progress.finish(1);
        assert_eq!(progress.status, Status::Cancelled);
        assert_eq!(progress.phase, Phase::Finished);
    }

    #[test]
    fn cancel_line_is_recognised() {
        assert_eq!(
            SyncProgress::parse("Build was cancelled.").status,
            Status::Cancelled
        );
        assert_eq!(
            SyncProgress::parse("Cancelling build daemon.").status,
            Status::Cancelled
        );
    }

    #[test]
    fn crlf_lines_are_tolerated() {
        let mut progress = SyncProgress::new();
        progress.push_line("> Task :app:preBuild UP-TO-DATE\r");
        progress.push_line("BUILD SUCCESSFUL in 1s\r");
        assert_eq!(progress.outcome("up-to-date"), 1);
        assert_eq!(progress.status, Status::Succeeded);
        assert_eq!(progress.duration_ms, Some(1_000));
    }

    #[test]
    fn malformed_input_never_panics() {
        let long_line = format!("> Task :app:{}", "x".repeat(100_000));
        let inputs = [
            String::new(),
            "\r".to_string(),
            "BUILD SUCCESSFUL in".to_string(),
            "BUILD FAILED".to_string(),
            "FAILURE: Build failed with an exception.".to_string(),
            "* What went wrong:".to_string(),
            "Caused by:".to_string(),
            "> Task".to_string(),
            "> Task ".to_string(),
            "> Task :".to_string(),
            "> Configure project".to_string(),
            "Download".to_string(),
            "* Where:".to_string(),
            "* Try:".to_string(),
            "line:".to_string(),
            "''".to_string(),
            "::::".to_string(),
            "日本語のログ".to_string(),
            "BUILD SUCCESSFUL in 999999999999999999999999h".to_string(),
            "> Task :app:x NOT-A-REAL-OUTCOME".to_string(),
            long_line,
        ];
        let mut progress = SyncProgress::new();
        for input in &inputs {
            progress.push_line(input);
        }
        assert!(progress.is_finished());
        // The malformed duration must not wrap into a bogus number.
        assert_eq!(progress.duration_ms, None);
        // `> Task :`, the unknown outcome marker and the very long task path.
        assert_eq!(progress.outcome("executed"), 3);
        let _ = progress.summary();
        let _ = progress.advice();
    }

    #[test]
    fn realistic_sync_failure() {
        let progress = SyncProgress::parse(FAILURE_LOG);
        assert_eq!(progress.status, Status::Failed);
        assert_eq!(progress.duration_ms, Some(4_000));
        let failure = progress.failure.as_ref().expect("failure report");
        assert!(!failure.is_empty());
        assert!(failure.text().contains("Android resource linking failed"));
        assert!(progress.summary().contains("Sync failed in 4.0s"));
        assert!(progress.summary().contains("processDebugResources"));
    }

    #[test]
    fn realistic_sync_success() {
        let progress = SyncProgress::parse(SUCCESS_LOG);
        assert_eq!(progress.status, Status::Succeeded);
        assert_eq!(progress.percent(), 100);
        assert_eq!(progress.outcome("executed"), 5);
        assert_eq!(progress.outcome("up-to-date"), 2);
        assert_eq!(progress.outcome("from-cache"), 1);
        assert_eq!(progress.outcome("no-source"), 1);
        assert_eq!(
            progress.summary(),
            "Sync succeeded in 1m 12s - 9 task(s) (5 executed, 1 from-cache, 1 no-source, 2 up-to-date)"
        );
    }

    #[test]
    fn advice_for_known_problems() {
        let sdk = SyncProgress::parse(
            "FAILURE: Build failed with an exception.\n\
             * What went wrong:\n\
             SDK location not found. Define a valid SDK location with an ANDROID_HOME variable.\n\
             BUILD FAILED in 1s\n",
        );
        assert!(sdk
            .advice()
            .iter()
            .any(|hint| hint.contains("ANDROID_HOME")));

        let java = SyncProgress::parse(
            "FAILURE: Build failed with an exception.\n\
             * What went wrong:\n\
             > Failed to apply plugin 'com.android.internal.application'.\n\
                > Android Gradle plugin requires Java 17 to run. You are currently using Java 11.\n\
             BUILD FAILED in 2s\n",
        );
        let advice = java.advice();
        assert!(advice.iter().any(|hint| hint.contains("JDK version")));
        assert!(advice.iter().any(|hint| hint.contains("plugin id or version")));
    }

    #[test]
    fn advice_falls_back_for_unknown_failures() {
        let progress = SyncProgress::parse("BUILD FAILED in 1s");
        assert_eq!(progress.advice().len(), 1);
        assert!(progress.advice()[0].contains("Build window"));
        assert!(SyncProgress::new().advice().is_empty());
    }

    #[test]
    fn summary_shapes() {
        let mut running = SyncProgress::parse("> Configure project :app");
        assert_eq!(running.summary(), "Syncing :app - configuring (20%)");
        running.push_line("> Task :app:compileDebugKotlin");
        assert_eq!(
            running.summary(),
            "Syncing :app:compileDebugKotlin - executing tasks (70%)"
        );
        assert_eq!(
            SyncProgress::parse("BUILD SUCCESSFUL in 2s").summary(),
            "Sync succeeded in 2.0s"
        );
        assert_eq!(
            SyncProgress::parse("BUILD FAILED in 1s").summary(),
            "Sync failed in 1.0s - Gradle build failed"
        );
        let mut cancelled = SyncProgress::parse("> Task :a:b");
        cancelled.cancel();
        assert_eq!(cancelled.summary(), "Sync cancelled");
    }

    #[test]
    fn failure_helpers() {
        let empty = Failure::default();
        assert!(empty.is_empty());
        assert_eq!(empty.headline(), "Gradle build failed");
        assert_eq!(empty.text(), "");

        let filled = Failure {
            message: "boom".to_string(),
            details: vec!["detail".to_string()],
            causes: vec!["cause".to_string()],
            ..Failure::default()
        };
        assert!(!filled.is_empty());
        assert_eq!(filled.headline(), "boom");
        assert_eq!(filled.text(), "boom\ndetail\ncause");

        let cause_only = Failure {
            causes: vec!["root cause".to_string()],
            ..Failure::default()
        };
        assert_eq!(cause_only.headline(), "root cause");
    }

    #[test]
    fn percent_follows_phase_and_status() {
        let mut progress = SyncProgress::new();
        assert_eq!(progress.percent(), 5);
        progress.push_line("> Configure project :app");
        assert_eq!(progress.percent(), 20);
        progress.push_line("Download https://example.invalid/a.pom");
        assert_eq!(progress.percent(), 40);
        progress.push_line("> Task :app:compileDebugKotlin");
        assert_eq!(progress.percent(), 70);
        progress.push_line("FAILURE: Build failed with an exception.");
        assert_eq!(progress.percent(), 90);
        progress.push_line("BUILD FAILED in 1s");
        assert_eq!(progress.percent(), 100);
    }
}
