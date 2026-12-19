//! Gradle task dry run (catalog RS-517).
//!
//! `gradlew <tasks> --dry-run` walks the task graph and prints every task it
//! would execute, in execution order, without running a single action. The
//! acceptance check for RS-517 is "preview task order and verify that no task
//! actions executed", so this module is the headless half: it builds the
//! wrapper arguments ([`invocation_args`]), parses the console output into an
//! ordered [`DryRunPlan`], and answers whether the run really was actionless
//! ([`DryRunPlan::is_clean_dry_run`]).
//!
//! # Console format
//!
//! With `--console=plain` Gradle prints one line per task:
//!
//! ```text
//! > Task :app:preBuild SKIPPED
//! > Task :app:compileDebugKotlin SKIPPED
//! ```
//!
//! Older Gradle versions (and trimmed logs) drop the `> Task ` prefix:
//!
//! ```text
//! :app:preBuild SKIPPED
//! ```
//!
//! The suffix is the task outcome: `SKIPPED` during a dry run, but
//! `UP-TO-DATE`, `FROM-CACHE`, `NO-SOURCE` or `FAILED` can appear too. A task
//! line with *no* suffix means the task actually ran. The run ends with
//! `BUILD SUCCESSFUL in 1s` or `BUILD FAILED in 2s`, usually followed by a
//! summary such as `34 actionable tasks: 34 skipped`.
//!
//! Parsing is deliberately forgiving: ANSI colour codes are stripped, unknown
//! prose is ignored, repeated task paths collapse (the most severe status
//! wins), and malformed input yields an empty or partial plan rather than a
//! panic.

/// Outcome Gradle prints after a task path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    /// `SKIPPED`: the dry run visited the task but executed no action.
    Skipped,
    /// `UP-TO-DATE`: outputs were current, so nothing had to run.
    UpToDate,
    /// `FROM-CACHE`: outputs were restored from the build cache.
    FromCache,
    /// `NO-SOURCE`: inputs were missing, so nothing had to run.
    NoSource,
    /// No suffix at all: the task really executed its actions.
    Executed,
    /// `FAILED`: the task ran and failed.
    Failed,
}

impl TaskStatus {
    /// Parse one Gradle outcome suffix (`SKIPPED`, `UP-TO-DATE`, ...).
    ///
    /// Matching is ASCII-case-insensitive. Returns `None` for any other word,
    /// which is how a prose line that happens to start with `:` is rejected.
    pub fn from_suffix(suffix: &str) -> Option<Self> {
        match suffix.to_ascii_uppercase().as_str() {
            "SKIPPED" => Some(Self::Skipped),
            "UP-TO-DATE" => Some(Self::UpToDate),
            "FROM-CACHE" => Some(Self::FromCache),
            "NO-SOURCE" => Some(Self::NoSource),
            "FAILED" => Some(Self::Failed),
            _ => None,
        }
    }

    /// True when the task executed (or attempted) real work.
    pub fn ran(self) -> bool {
        matches!(self, Self::Executed | Self::Failed)
    }

    /// The console word for the status; empty for [`TaskStatus::Executed`].
    pub fn label(self) -> &'static str {
        match self {
            Self::Skipped => "SKIPPED",
            Self::UpToDate => "UP-TO-DATE",
            Self::FromCache => "FROM-CACHE",
            Self::NoSource => "NO-SOURCE",
            Self::Executed => "",
            Self::Failed => "FAILED",
        }
    }

    /// Severity used when the same task path is printed more than once.
    fn rank(self) -> u8 {
        match self {
            Self::Skipped => 0,
            Self::NoSource => 1,
            Self::UpToDate => 2,
            Self::FromCache => 3,
            Self::Executed => 4,
            Self::Failed => 5,
        }
    }
}

/// One task in the previewed execution order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedTask {
    /// Full Gradle path, for example `:app:compileDebugKotlin`.
    pub path: String,
    /// Owning project path (`:app`, `:app:sub`), or `:` for the root project.
    pub module: String,
    /// Task name inside the module, for example `compileDebugKotlin`.
    pub name: String,
    /// Outcome printed for the task.
    pub status: TaskStatus,
    /// Zero-based position in the previewed order.
    pub order: usize,
}

/// How the Gradle invocation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildOutcome {
    /// `BUILD SUCCESSFUL` was printed.
    Successful,
    /// `BUILD FAILED` or `FAILURE:` was printed.
    Failed,
    /// Neither line appeared (empty or truncated output).
    Unknown,
}

impl Default for BuildOutcome {
    fn default() -> Self {
        Self::Unknown
    }
}

/// Parsed `N actionable tasks: ...` trailer.
///
/// Counts that Gradle did not mention stay zero, so `total` is authoritative
/// and the individual fields are only meaningful when non-zero.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActionableSummary {
    /// Number Gradle reported before `actionable task(s):`.
    pub total: usize,
    /// Tasks that executed.
    pub executed: usize,
    /// Tasks skipped (the normal dry-run case).
    pub skipped: usize,
    /// Tasks that were up to date.
    pub up_to_date: usize,
    /// Tasks restored from the build cache.
    pub from_cache: usize,
    /// Tasks without sources.
    pub no_source: usize,
}

impl ActionableSummary {
    /// True when Gradle reported no executed task.
    pub fn is_actionless(&self) -> bool {
        self.executed == 0
    }
}

/// Everything recovered from one `--dry-run` console log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DryRunPlan {
    /// Tasks in preview order, de-duplicated by path.
    pub tasks: Vec<PlannedTask>,
    /// Final build line, or [`BuildOutcome::Unknown`] when absent.
    pub outcome: BuildOutcome,
    /// Build duration in milliseconds when the build line carried one.
    pub duration_millis: Option<u64>,
    /// Trailer with actionable-task counts, when present.
    pub summary: Option<ActionableSummary>,
}

impl DryRunPlan {
    /// Parse Gradle console output into a plan.
    ///
    /// Every line is cleaned of ANSI escapes and classified independently:
    /// build result lines set the outcome and duration, an actionable-task
    /// trailer fills the summary, task lines are appended in order, and
    /// anything else is ignored. The parser never fails: malformed input
    /// simply contributes nothing.
    pub fn parse(output: &str) -> Self {
        let mut plan = Self::default();
        for raw in output.lines() {
            let cleaned = strip_ansi(raw);
            let line = cleaned.trim();
            if line.is_empty() {
                continue;
            }

            if let Some(rest) = line.strip_prefix("BUILD SUCCESSFUL") {
                if rest.is_empty() || rest.starts_with(" in ") {
                    plan.outcome = BuildOutcome::Successful;
                    plan.duration_millis = duration_after_in(rest).or(plan.duration_millis);
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("BUILD FAILED") {
                if rest.is_empty() || rest.starts_with(" in ") {
                    plan.outcome = BuildOutcome::Failed;
                    plan.duration_millis = duration_after_in(rest).or(plan.duration_millis);
                }
                continue;
            }
            if line.starts_with("FAILURE:") {
                if plan.outcome == BuildOutcome::Unknown {
                    plan.outcome = BuildOutcome::Failed;
                }
                continue;
            }
            if let Some(summary) = parse_actionable(line) {
                plan.summary = Some(summary);
                continue;
            }
            if let Some((path, status)) = parse_task_line(line) {
                plan.push_task(path, status);
            }
        }
        plan
    }

    /// Append a task, or upgrade the status of an already-seen path.
    fn push_task(&mut self, path: String, status: TaskStatus) {
        if let Some(existing) = self.tasks.iter_mut().find(|task| task.path == path) {
            if status.rank() > existing.status.rank() {
                existing.status = status;
            }
            return;
        }
        let (module, name) = split_task_path(&path);
        let order = self.tasks.len();
        self.tasks.push(PlannedTask {
            path,
            module,
            name,
            status,
            order,
        });
    }

    /// Task paths in preview order.
    pub fn task_order(&self) -> Vec<&str> {
        self.tasks.iter().map(|task| task.path.as_str()).collect()
    }

    /// The planned task with exactly this path.
    pub fn task(&self, path: &str) -> Option<&PlannedTask> {
        self.tasks.iter().find(|task| task.path == path)
    }

    /// True when the plan contains this task path.
    pub fn contains(&self, path: &str) -> bool {
        self.task(path).is_some()
    }

    /// Zero-based position of a task path, if planned.
    pub fn order_of(&self, path: &str) -> Option<usize> {
        self.task(path).map(|task| task.order)
    }

    /// Number of planned tasks.
    pub fn planned_count(&self) -> usize {
        self.tasks.len()
    }

    /// True when no task line was recognised.
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    /// Tasks grouped by owning module, in first-seen order.
    pub fn modules(&self) -> Vec<ModuleSummary> {
        let mut modules: Vec<ModuleSummary> = Vec::new();
        for task in &self.tasks {
            match modules
                .iter_mut()
                .find(|entry| entry.module == task.module)
            {
                Some(entry) => entry.tasks += 1,
                None => modules.push(ModuleSummary {
                    module: task.module.clone(),
                    tasks: 1,
                    first_order: task.order,
                }),
            }
        }
        modules
    }

    /// Tasks that executed real work instead of being skipped.
    pub fn executed_tasks(&self) -> Vec<&PlannedTask> {
        self.tasks
            .iter()
            .filter(|task| task.status.ran())
            .collect()
    }

    /// True when this really is a clean dry run.
    ///
    /// Requires a successful build line, at least one previewed task, and no
    /// task that executed or failed. A truncated log fails the check on
    /// purpose: absence of evidence is not evidence of a dry run.
    pub fn is_clean_dry_run(&self) -> bool {
        self.outcome == BuildOutcome::Successful
            && !self.tasks.is_empty()
            && self.executed_tasks().is_empty()
    }
}

/// Tasks belonging to one Gradle module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleSummary {
    /// Project path, `:` for the root project.
    pub module: String,
    /// Number of planned tasks in this module.
    pub tasks: usize,
    /// Order index of its first task.
    pub first_order: usize,
}

/// Difference between two dry-run plans.
///
/// `reordered` lists every task whose position in the common subsequence
/// changed, so a single moved task usually flags itself and its neighbour.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanDiff {
    /// Tasks present only in the new plan, in new-plan order.
    pub added: Vec<String>,
    /// Tasks present only in the old plan, in old-plan order.
    pub removed: Vec<String>,
    /// Tasks in both plans whose relative position changed.
    pub reordered: Vec<String>,
}

impl PlanDiff {
    /// True when nothing was added, removed or reordered.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.reordered.is_empty()
    }

    /// One-line human summary, for example `1 added, 2 reordered`.
    pub fn summary(&self) -> String {
        if self.is_empty() {
            return "no plan changes".to_string();
        }
        let mut parts = Vec::new();
        if !self.added.is_empty() {
            parts.push(format!("{} added", self.added.len()));
        }
        if !self.removed.is_empty() {
            parts.push(format!("{} removed", self.removed.len()));
        }
        if !self.reordered.is_empty() {
            parts.push(format!("{} reordered", self.reordered.len()));
        }
        parts.join(", ")
    }
}

/// Compare two plans, usually before and after a build-script edit.
pub fn compare(before: &DryRunPlan, after: &DryRunPlan) -> PlanDiff {
    let before_order = before.task_order();
    let after_order = after.task_order();

    let added: Vec<String> = after_order
        .iter()
        .filter(|path| !before.contains(path))
        .map(|path| path.to_string())
        .collect();
    let removed: Vec<String> = before_order
        .iter()
        .filter(|path| !after.contains(path))
        .map(|path| path.to_string())
        .collect();

    let common_before: Vec<String> = before_order
        .iter()
        .filter(|path| after.contains(path))
        .map(|path| path.to_string())
        .collect();
    let common_after: Vec<String> = after_order
        .iter()
        .filter(|path| before.contains(path))
        .map(|path| path.to_string())
        .collect();
    let mut reordered: Vec<String> = Vec::new();
    for (index, path) in common_before.iter().enumerate() {
        if common_after.get(index) != Some(path) && !reordered.contains(path) {
            reordered.push(path.clone());
        }
    }

    PlanDiff {
        added,
        removed,
        reordered,
    }
}

/// Wrapper arguments for a dry run.
///
/// `--dry-run` and `--console=plain` come first so the output stays
/// line-oriented and parseable by [`DryRunPlan::parse`]. Extra flags follow in
/// caller order, then task names; blank entries are dropped and names trimmed.
pub fn invocation_args(tasks: &[&str], extra: &[&str]) -> Vec<String> {
    let mut args = vec!["--dry-run".to_string(), "--console=plain".to_string()];
    args.extend(
        extra
            .iter()
            .filter(|flag| !flag.trim().is_empty())
            .map(|flag| flag.trim().to_string()),
    );
    args.extend(
        tasks
            .iter()
            .filter(|task| !task.trim().is_empty())
            .map(|task| task.trim().to_string()),
    );
    args
}

/// Parse a Gradle duration such as `1s`, `350ms` or `1m 2s` into milliseconds.
///
/// Tokens are whole numbers with an `ms`, `s`, `m` or `h` suffix; anything
/// else makes the whole value unknown. Overflow saturates instead of wrapping.
pub fn parse_duration(text: &str) -> Option<u64> {
    let mut total: u64 = 0;
    let mut any = false;
    for token in text.split_whitespace() {
        let (number, factor) = if let Some(number) = token.strip_suffix("ms") {
            (number, 1)
        } else if let Some(number) = token.strip_suffix('s') {
            (number, 1_000)
        } else if let Some(number) = token.strip_suffix('m') {
            (number, 60_000)
        } else if let Some(number) = token.strip_suffix('h') {
            (number, 3_600_000)
        } else {
            return None;
        };
        let value: u64 = number.parse().ok()?;
        total = total.saturating_add(value.saturating_mul(factor));
        any = true;
    }
    if any {
        Some(total)
    } else {
        None
    }
}

/// Duration after the ` in ` of a `BUILD ...` line.
fn duration_after_in(rest: &str) -> Option<u64> {
    let (_, tail) = rest.split_once(" in ")?;
    parse_duration(tail)
}

/// Remove ANSI CSI escape sequences so coloured console output still parses.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                // A CSI sequence ends at the first byte in @..~.
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(character);
    }
    out
}

/// Characters allowed inside a Gradle task path segment.
fn is_task_char(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '-' | '.' | '$')
}

/// Validate and normalise `:module:task`; `None` for anything else.
fn normalize_task_path(path: &str) -> Option<String> {
    if !path.starts_with(':') || path.len() < 2 {
        return None;
    }
    let mut normalized = String::with_capacity(path.len());
    for segment in path.split(':').skip(1) {
        if segment.is_empty() || !segment.chars().all(is_task_char) {
            return None;
        }
        normalized.push(':');
        normalized.push_str(segment);
    }
    Some(normalized)
}

/// Split `:app:compileDebugKotlin` into (`:app`, `compileDebugKotlin`).
fn split_task_path(path: &str) -> (String, String) {
    match path.rfind(':') {
        Some(0) | None => (":".to_string(), path.trim_start_matches(':').to_string()),
        Some(index) => (path[..index].to_string(), path[index + 1..].to_string()),
    }
}

/// Recognise a task line and return its path and status.
fn parse_task_line(line: &str) -> Option<(String, TaskStatus)> {
    let body = line.strip_prefix("> Task ").unwrap_or(line).trim_start();
    if !body.starts_with(':') {
        return None;
    }
    let mut words = body.split_whitespace();
    let path = words.next()?;
    let status = match words.next() {
        Some(suffix) => TaskStatus::from_suffix(suffix)?,
        None => TaskStatus::Executed,
    };
    Some((normalize_task_path(path)?, status))
}

/// Parse `N actionable task[s]: X executed, Y skipped`.
fn parse_actionable(line: &str) -> Option<ActionableSummary> {
    let index = line.find("actionable task")?;
    let total: usize = line[..index].trim().parse().ok()?;
    let rest = &line[index + "actionable task".len()..];
    let rest = rest.strip_prefix('s').unwrap_or(rest);
    let details = rest.strip_prefix(':')?;

    let mut summary = ActionableSummary {
        total,
        ..ActionableSummary::default()
    };
    for item in details.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let Some(split) = item.find(char::is_whitespace) else {
            continue;
        };
        let Ok(count) = item[..split].parse::<usize>() else {
            continue;
        };
        match item[split..].trim() {
            "executed" => summary.executed = count,
            "skipped" => summary.skipped = count,
            "up-to-date" => summary.up_to_date = count,
            "from cache" => summary.from_cache = count,
            "no-source" => summary.no_source = count,
            _ => {}
        }
    }
    Some(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRY_RUN: &str = "\
> Task :app:preBuild SKIPPED
> Task :app:preDebugBuild SKIPPED
> Task :app:generateDebugBuildConfig SKIPPED
> Task :app:generateDebugResValues SKIPPED
> Task :app:processDebugManifest SKIPPED
> Task :app:mergeDebugResources SKIPPED
> Task :app:compileDebugKotlin SKIPPED
> Task :app:assembleDebug SKIPPED

BUILD SUCCESSFUL in 1s
8 actionable tasks: 8 skipped
";

    #[test]
    fn modern_output_parses_tasks_in_order() {
        let plan = DryRunPlan::parse(DRY_RUN);
        assert_eq!(
            plan.task_order(),
            vec![
                ":app:preBuild",
                ":app:preDebugBuild",
                ":app:generateDebugBuildConfig",
                ":app:generateDebugResValues",
                ":app:processDebugManifest",
                ":app:mergeDebugResources",
                ":app:compileDebugKotlin",
                ":app:assembleDebug",
            ]
        );
        assert_eq!(plan.planned_count(), 8);
        assert_eq!(plan.order_of(":app:mergeDebugResources"), Some(5));
        assert_eq!(plan.task(":app:assembleDebug").map(|task| task.name.as_str()), Some("assembleDebug"));
    }

    #[test]
    fn legacy_output_without_task_prefix() {
        let output = "\
:app:preBuild SKIPPED
:lib:preBuild SKIPPED
:app:compileDebugKotlin SKIPPED
BUILD SUCCESSFUL in 2s
3 actionable tasks: 3 skipped
";
        let plan = DryRunPlan::parse(output);
        assert_eq!(
            plan.task_order(),
            vec![":app:preBuild", ":lib:preBuild", ":app:compileDebugKotlin"]
        );
        assert_eq!(plan.outcome, BuildOutcome::Successful);
    }

    #[test]
    fn ansi_colors_are_stripped() {
        let output = "\u{1b}[32m> Task :app:compileDebugKotlin SKIPPED\u{1b}[0m\r\n\
                      \u{1b}[1mBUILD SUCCESSFUL in 3s\u{1b}[0m\r\n";
        let plan = DryRunPlan::parse(output);
        assert_eq!(plan.task_order(), vec![":app:compileDebugKotlin"]);
        assert_eq!(plan.outcome, BuildOutcome::Successful);
        assert_eq!(plan.duration_millis, Some(3_000));
    }

    #[test]
    fn duplicate_paths_collapse_and_keep_worst_status() {
        let output = "\
> Task :app:x SKIPPED
> Task :app:x SKIPPED
> Task :app:x FAILED
> Task :app:y SKIPPED
BUILD FAILED in 1s
";
        let plan = DryRunPlan::parse(output);
        assert_eq!(plan.planned_count(), 2);
        assert_eq!(plan.task(":app:x").map(|task| task.status), Some(TaskStatus::Failed));
        assert_eq!(plan.task(":app:x").map(|task| task.order), Some(0));
        assert_eq!(plan.task(":app:y").map(|task| task.order), Some(1));
    }

    #[test]
    fn tasks_group_by_module_in_first_seen_order() {
        let output = "\
:app:preBuild SKIPPED
:lib:preBuild SKIPPED
:app:compileDebugKotlin SKIPPED
:lib:compileDebugKotlin SKIPPED
:app:assembleDebug SKIPPED
";
        let modules = DryRunPlan::parse(output).modules();
        assert_eq!(modules.len(), 2);
        assert_eq!(modules[0], ModuleSummary { module: ":app".to_string(), tasks: 3, first_order: 0 });
        assert_eq!(modules[1], ModuleSummary { module: ":lib".to_string(), tasks: 2, first_order: 1 });
    }

    #[test]
    fn root_project_tasks_use_colon_module() {
        let plan = DryRunPlan::parse(":help SKIPPED\n:wrapper SKIPPED\n");
        assert_eq!(plan.tasks[0].module, ":");
        assert_eq!(plan.tasks[0].name, "help");
        assert_eq!(plan.tasks[1].module, ":");
        assert_eq!(plan.tasks[1].name, "wrapper");
    }

    #[test]
    fn nested_module_paths_keep_their_full_module() {
        let plan = DryRunPlan::parse(":app:feature:login:compileDebugKotlin SKIPPED\n");
        assert_eq!(plan.tasks[0].module, ":app:feature:login");
        assert_eq!(plan.tasks[0].name, "compileDebugKotlin");
    }

    #[test]
    fn build_success_line_sets_outcome_and_duration() {
        let plan = DryRunPlan::parse("BUILD SUCCESSFUL in 1m 2s\n");
        assert_eq!(plan.outcome, BuildOutcome::Successful);
        assert_eq!(plan.duration_millis, Some(62_000));
    }

    #[test]
    fn build_failure_line_and_failure_banner() {
        let failed = DryRunPlan::parse("BUILD FAILED in 800ms\n");
        assert_eq!(failed.outcome, BuildOutcome::Failed);
        assert_eq!(failed.duration_millis, Some(800));

        let banner = DryRunPlan::parse("FAILURE: Build failed with an exception.\n");
        assert_eq!(banner.outcome, BuildOutcome::Failed);
        assert_eq!(banner.duration_millis, None);
    }

    #[test]
    fn failed_task_is_treated_as_executed() {
        let output = "\
> Task :app:preBuild SKIPPED
> Task :app:compileDebugKotlin FAILED
BUILD FAILED in 2s
2 actionable tasks: 1 executed, 1 skipped
";
        let plan = DryRunPlan::parse(output);
        assert_eq!(plan.executed_tasks().len(), 1);
        assert_eq!(plan.executed_tasks()[0].path, ":app:compileDebugKotlin");
        assert!(!plan.is_clean_dry_run());
    }

    #[test]
    fn task_without_suffix_counts_as_executed() {
        let output = "\
> Task :app:preBuild
> Task :app:compileDebugKotlin SKIPPED
BUILD SUCCESSFUL in 2s
";
        let plan = DryRunPlan::parse(output);
        assert_eq!(plan.task(":app:preBuild").map(|task| task.status), Some(TaskStatus::Executed));
        assert!(!plan.is_clean_dry_run());
    }

    #[test]
    fn actionable_summary_with_counts() {
        let plan = DryRunPlan::parse(
            "BUILD SUCCESSFUL in 4s\n12 actionable tasks: 2 executed, 4 up-to-date, 5 skipped, 1 from cache\n",
        );
        let summary = plan.summary.expect("summary parsed");
        assert_eq!(summary.total, 12);
        assert_eq!(summary.executed, 2);
        assert_eq!(summary.up_to_date, 4);
        assert_eq!(summary.skipped, 5);
        assert_eq!(summary.from_cache, 1);
        assert!(!summary.is_actionless());
    }

    #[test]
    fn singular_actionable_task_line() {
        let plan = DryRunPlan::parse("1 actionable task: 1 executed\n");
        let summary = plan.summary.expect("summary parsed");
        assert_eq!(summary.total, 1);
        assert_eq!(summary.executed, 1);
    }

    #[test]
    fn clean_dry_run_needs_success_and_tasks() {
        assert!(DryRunPlan::parse(DRY_RUN).is_clean_dry_run());
        // Tasks but no build line: can't prove it was a dry run.
        assert!(!DryRunPlan::parse("> Task :app:x SKIPPED\n").is_clean_dry_run());
        // Build line but no task lines: nothing was previewed.
        assert!(!DryRunPlan::parse("BUILD SUCCESSFUL in 1s\n").is_clean_dry_run());
    }

    #[test]
    fn empty_output_is_unknown() {
        let plan = DryRunPlan::parse("");
        assert!(plan.is_empty());
        assert_eq!(plan.outcome, BuildOutcome::Unknown);
        assert_eq!(plan.summary, None);
        assert!(!plan.is_clean_dry_run());
    }

    #[test]
    fn prose_and_welcome_lines_are_ignored() {
        let output = "\
Welcome to Gradle 8.14!
Here are the highlights of this release: ...
To see a list of command-line options, run gradle --help
Starting a Gradle Daemon (subsequent builds will be faster)
> Task :app:preBuild SKIPPED
Deprecated Gradle features were used in this build, making it incompatible with Gradle 9.0.
BUILD SUCCESSFUL in 1s
";
        let plan = DryRunPlan::parse(output);
        assert_eq!(plan.task_order(), vec![":app:preBuild"]);
        assert_eq!(plan.outcome, BuildOutcome::Successful);
    }

    #[test]
    fn invalid_task_paths_are_rejected() {
        let output = "\
: SKIPPED
:app: SKIPPED
:app::x SKIPPED
> Task
> Task : SKIPPED
> Task :app:x/y SKIPPED
> Task :app:x? SKIPPED
";
        assert!(DryRunPlan::parse(output).is_empty());
    }

    #[test]
    fn unknown_status_suffix_is_ignored() {
        let plan = DryRunPlan::parse("> Task :app:x WHATEVER\n> Task :app:y SKIPPED\n");
        assert_eq!(plan.task_order(), vec![":app:y"]);
    }

    #[test]
    fn crlf_output_parses() {
        let output = "> Task :app:preBuild SKIPPED\r\nBUILD SUCCESSFUL in 1s\r\n1 actionable task: 1 skipped\r\n";
        let plan = DryRunPlan::parse(output);
        assert_eq!(plan.task_order(), vec![":app:preBuild"]);
        assert_eq!(plan.summary.map(|summary| summary.skipped), Some(1));
    }

    #[test]
    fn parse_duration_units() {
        assert_eq!(parse_duration("1s"), Some(1_000));
        assert_eq!(parse_duration("800ms"), Some(800));
        assert_eq!(parse_duration("1m 2s"), Some(62_000));
        assert_eq!(parse_duration("1h"), Some(3_600_000));
        assert_eq!(parse_duration("1m 2s 500ms"), Some(62_500));
    }

    #[test]
    fn parse_duration_rejects_garbage() {
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("banana"), None);
        assert_eq!(parse_duration("12"), None);
        assert_eq!(parse_duration("s"), None);
        assert_eq!(parse_duration("1x"), None);
        assert_eq!(parse_duration("1.5s"), None);
        assert_eq!(parse_duration("-1s"), None);
    }

    #[test]
    fn invocation_args_flag_order_and_blanks() {
        assert_eq!(
            invocation_args(&[":app:assembleDebug"], &[]),
            vec!["--dry-run", "--console=plain", ":app:assembleDebug"]
        );
        assert_eq!(
            invocation_args(&["", " :app:test "], &["--stacktrace", " "]),
            vec!["--dry-run", "--console=plain", "--stacktrace", ":app:test"]
        );
    }

    #[test]
    fn compare_reports_added_and_removed() {
        let before = DryRunPlan::parse(
            "> Task :app:preBuild SKIPPED\n> Task :app:assembleDebug SKIPPED\n",
        );
        let after = DryRunPlan::parse(
            "> Task :app:preBuild SKIPPED\n> Task :app:processDebugResources SKIPPED\n> Task :app:assembleDebug SKIPPED\n",
        );
        let diff = compare(&before, &after);
        assert_eq!(diff.added, vec![":app:processDebugResources"]);
        assert!(diff.removed.is_empty());
        assert!(diff.reordered.is_empty());

        let removed = compare(&after, &before);
        assert_eq!(removed.removed, vec![":app:processDebugResources"]);
    }

    #[test]
    fn compare_reports_reordering() {
        let before = DryRunPlan::parse("> Task :a:one SKIPPED\n> Task :a:two SKIPPED\n> Task :a:three SKIPPED\n");
        let after = DryRunPlan::parse("> Task :a:two SKIPPED\n> Task :a:one SKIPPED\n> Task :a:three SKIPPED\n");
        let diff = compare(&before, &after);
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
        assert_eq!(diff.reordered, vec![":a:one", ":a:two"]);
    }

    #[test]
    fn compare_identical_plans_is_empty() {
        let plan = DryRunPlan::parse(DRY_RUN);
        assert!(compare(&plan, &plan).is_empty());
        assert_eq!(compare(&plan, &plan).summary(), "no plan changes");
    }

    #[test]
    fn plan_diff_summary_formats_counts() {
        let diff = PlanDiff {
            added: vec![":a:x".to_string()],
            removed: vec![],
            reordered: vec![":a:y".to_string(), ":a:z".to_string()],
        };
        assert_eq!(diff.summary(), "1 added, 2 reordered");
    }

    #[test]
    fn hostile_input_never_panics() {
        let long = ":".repeat(10_000);
        let samples: Vec<String> = vec![
            String::new(),
            "\u{1b}".to_string(),
            "\u{1b}[".to_string(),
            "\u{1b}[31m> Task :app:x SKIPPED\u{1b}[0m".to_string(),
            "> Task".to_string(),
            "> Task :".to_string(),
            ":app::x SKIPPED".to_string(),
            ":app:".to_string(),
            "::".to_string(),
            "> Task :app:x WHAT".to_string(),
            "BUILD SUCCESSFUL in".to_string(),
            "BUILD FAILED in banana".to_string(),
            "BUILD SUCCESSFULLY in 1s".to_string(),
            "actionable tasks:".to_string(),
            "999999999999999999999999 actionable tasks: 1 executed".to_string(),
            "> Task :app:\u{1F600} SKIPPED".to_string(),
            "\u{0}\u{1}\u{2}".to_string(),
            long,
        ];
        for sample in &samples {
            let plan = DryRunPlan::parse(sample);
            let _ = plan.is_clean_dry_run();
            let _ = plan.modules();
            let _ = plan.task_order();
            let _ = plan.executed_tasks();
            let diff = compare(&plan, &DryRunPlan::parse("> Task :app:x SKIPPED\nBUILD SUCCESSFUL in 1s\n"));
            let _ = diff.summary();
            for duration in ["", "ms", "1", "1ms", "h h", "\u{1F600}"] {
                let _ = parse_duration(duration);
            }
        }
    }
}
