//! Before-launch tasks for deployment.
//!
//! The IDE keeps a small ordered list of tasks to run before installing an
//! APK. This module owns the pure part: parsing the list, editing it, and
//! deciding whether a failed task must stop deployment. Running the commands
//! stays with the caller so this logic is testable without Gradle or a shell.

/// What a before-launch entry runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskKind {
    Build,
    Test,
    Gradle,
    Shell,
}

/// One configured before-launch task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeforeLaunchTask {
    pub name: String,
    pub kind: TaskKind,
    pub command: Vec<String>,
}

/// Parse one task per line.
///
/// Blank lines and `#`/`//` comments are skipped. The first token names the
/// task and selects its kind. For `build`, `test`, `gradle` and `shell` the
/// remaining tokens are the command; a bare Gradle task such as
/// `:app:assembleDebug` is a build and keeps the whole line as its command.
/// Duplicate names get `-2`, `-3`, ... suffixes because the name is the task's
/// identity in the UI.
pub fn parse(text: &str) -> Vec<BeforeLaunchTask> {
    let mut tasks = Vec::new();
    let mut names: Vec<String> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }

        let mut words = line.split_whitespace();
        let Some(first) = words.next() else {
            continue;
        };

        let (kind, command) = match first.to_ascii_lowercase().as_str() {
            "build" => (TaskKind::Build, words.map(str::to_string).collect()),
            "test" => (TaskKind::Test, words.map(str::to_string).collect()),
            "gradle" => (TaskKind::Gradle, words.map(str::to_string).collect()),
            "shell" => (TaskKind::Shell, words.map(str::to_string).collect()),
            // A bare Gradle task is still a build. Keeping the token in the
            // command lets the caller run it without a special case.
            _ => (
                TaskKind::Build,
                std::iter::once(first)
                    .chain(words)
                    .map(str::to_string)
                    .collect(),
            ),
        };

        let name = unique_name(first, &names);
        names.push(name.clone());
        tasks.push(BeforeLaunchTask { name, kind, command });
    }

    tasks
}

/// The placeholder task shown for a new project.
pub fn default_tasks() -> Vec<BeforeLaunchTask> {
    vec![BeforeLaunchTask {
        name: "Gradle-aware Make".to_string(),
        kind: TaskKind::Build,
        command: vec!["assembleDebug".to_string()],
    }]
}

/// Add `task` unless a task with the same name is already present.
///
/// The name is the identity used by the editor and by [`remove`], so keeping
/// the first entry avoids two rows that cannot be told apart.
pub fn add(tasks: &[BeforeLaunchTask], task: BeforeLaunchTask) -> Vec<BeforeLaunchTask> {
    let mut out = tasks.to_vec();
    if !out.iter().any(|existing| existing.name == task.name) {
        out.push(task);
    }
    out
}

/// Remove every task called `name`.
pub fn remove(tasks: &[BeforeLaunchTask], name: &str) -> Vec<BeforeLaunchTask> {
    tasks
        .iter()
        .filter(|task| task.name != name)
        .cloned()
        .collect()
}

/// The first failed task, or `None` when every task succeeded.
///
/// Deployment is all-or-nothing: the caller stops at the first failure rather
/// than installing an APK whose preconditions did not all pass.
pub fn blocks_deployment(results: &[(String, bool)]) -> Option<String> {
    results
        .iter()
        .find(|(_, succeeded)| !succeeded)
        .map(|(name, _)| name.clone())
}

/// Deployment decision after before-launch tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// Every chosen task ran and succeeded.
    Proceed,
    /// Deployment must stop at this task.
    Blocked { task: String, reason: String },
}

impl Gate {
    /// True when deployment may continue.
    pub fn allows(&self) -> bool {
        matches!(self, Self::Proceed)
    }

    /// One-line status for the panel or a banner.
    pub fn message(&self) -> String {
        match self {
            Self::Proceed => "before-launch tasks passed".to_string(),
            Self::Blocked { task, reason } => {
                format!("{task} {reason}; deployment blocked")
            }
        }
    }
}

/// The chosen tasks in configured order.
///
/// `chosen` is matched by task name and unknown names are ignored. An empty
/// list selects nothing, so the caller must opt in rather than accidentally
/// running every task.
pub fn selected(tasks: &[BeforeLaunchTask], chosen: &[String]) -> Vec<BeforeLaunchTask> {
    tasks
        .iter()
        .filter(|task| chosen.iter().any(|name| name == &task.name))
        .cloned()
        .collect()
}

/// Decide deployment from the tasks that must run and their results.
///
/// Unlike [`blocks_deployment`], a task with no result blocks too: a chosen
/// task that never ran is not a success. The first problem in task order is
/// returned.
pub fn gate(tasks: &[BeforeLaunchTask], results: &[(String, bool)]) -> Gate {
    for task in tasks {
        match results.iter().find(|(name, _)| name == &task.name) {
            Some((_, true)) => {}
            Some((_, false)) => {
                return Gate::Blocked {
                    task: task.name.clone(),
                    reason: "failed".to_string(),
                }
            }
            None => {
                return Gate::Blocked {
                    task: task.name.clone(),
                    reason: "did not run".to_string(),
                }
            }
        }
    }
    Gate::Proceed
}

/// [`gate`] over the tasks selected by `chosen`.
pub fn gate_selected(
    tasks: &[BeforeLaunchTask],
    chosen: &[String],
    results: &[(String, bool)],
) -> Gate {
    gate(&selected(tasks, chosen), results)
}

/// Execute the chosen tasks in configured order with `run`.
///
/// `run` executes one task and reports success or an error message (the
/// caller logs the message). The returned `(name, succeeded)` pairs are in
/// execution order and feed [`gate`] directly. Execution stops at the first
/// failure, so a later task is absent from the results and the gate blocks on
/// the failed one instead of pretending the rest passed.
pub fn execute(
    tasks: &[BeforeLaunchTask],
    chosen: &[String],
    mut run: impl FnMut(&BeforeLaunchTask) -> Result<(), String>,
) -> Vec<(String, bool)> {
    let mut results = Vec::new();
    for task in selected(tasks, chosen) {
        match run(&task) {
            Ok(()) => results.push((task.name.clone(), true)),
            Err(_) => {
                results.push((task.name.clone(), false));
                break;
            }
        }
    }
    results
}

/// Execute the chosen tasks and decide deployment in one call.
pub fn execute_gate(
    tasks: &[BeforeLaunchTask],
    chosen: &[String],
    run: impl FnMut(&BeforeLaunchTask) -> Result<(), String>,
) -> Gate {
    gate_selected(tasks, chosen, &execute(tasks, chosen, run))
}

/// One-line description of the configured task list.
pub fn summary(tasks: &[BeforeLaunchTask]) -> String {
    let names: Vec<&str> = tasks.iter().map(|task| task.name.as_str()).collect();
    format!(
        "{} before-launch task(s): {}",
        tasks.len(),
        names.join(", ")
    )
}

/// Make `base` unique in `used` by adding `-2`, `-3`, ... suffixes.
fn unique_name(base: &str, used: &[String]) -> String {
    if !used.iter().any(|name| name == base) {
        return base.to_string();
    }

    let mut suffix = 2;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !used.iter().any(|name| name == &candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(name: &str, kind: TaskKind, command: &[&str]) -> BeforeLaunchTask {
        BeforeLaunchTask {
            name: name.to_string(),
            kind,
            command: command.iter().map(|part| part.to_string()).collect(),
        }
    }

    #[test]
    fn parse_recognises_all_four_kinds() {
        let tasks = parse("build :app:assembleDebug\ntest\ngradle lint\nshell echo hi");

        assert_eq!(tasks.len(), 4);
        assert_eq!(
            tasks[0],
            task("build", TaskKind::Build, &[":app:assembleDebug"])
        );
        assert_eq!(tasks[1], task("test", TaskKind::Test, &[]));
        assert_eq!(tasks[2], task("gradle", TaskKind::Gradle, &["lint"]));
        assert_eq!(tasks[3], task("shell", TaskKind::Shell, &["echo", "hi"]));
    }

    #[test]
    fn parse_dedupes_names_with_numeric_suffixes() {
        let tasks = parse("test\ntest\ntest");
        let names: Vec<&str> = tasks.iter().map(|task| task.name.as_str()).collect();

        assert_eq!(names, ["test", "test-2", "test-3"]);
    }

    #[test]
    fn bare_gradle_task_is_a_build() {
        let tasks = parse(":app:assembleDebug");

        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].name, ":app:assembleDebug");
        assert_eq!(tasks[0].kind, TaskKind::Build);
        assert_eq!(
            tasks[0].command,
            vec![":app:assembleDebug".to_string()]
        );
    }

    #[test]
    fn blank_and_comment_lines_are_skipped() {
        let tasks = parse("\n  # a comment\n// another comment\ntest\n");

        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].name, "test");
    }

    #[test]
    fn defaults_contain_a_gradle_aware_make() {
        let tasks = default_tasks();

        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].name, "Gradle-aware Make");
        assert_eq!(tasks[0].kind, TaskKind::Build);
        assert_eq!(tasks[0].command, vec!["assembleDebug".to_string()]);
    }

    #[test]
    fn add_ignores_a_duplicate_name() {
        let tasks = vec![task("lint", TaskKind::Gradle, &["lint"])];
        let tasks = add(&tasks, task("lint", TaskKind::Gradle, &["other"]));

        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].command, vec!["lint".to_string()]);
    }

    #[test]
    fn remove_drops_the_named_task() {
        let tasks = vec![
            task("lint", TaskKind::Gradle, &["lint"]),
            task("test", TaskKind::Test, &[]),
        ];

        let tasks = remove(&tasks, "lint");

        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].name, "test");
    }

    #[test]
    fn first_failure_blocks_deployment() {
        let results = vec![
            ("compile".to_string(), true),
            ("lint".to_string(), false),
            ("test".to_string(), false),
        ];

        assert_eq!(blocks_deployment(&results), Some("lint".to_string()));
    }

    #[test]
    fn all_successes_do_not_block_deployment() {
        let results = vec![
            ("compile".to_string(), true),
            ("test".to_string(), true),
        ];

        assert_eq!(blocks_deployment(&results), None);
    }

    #[test]
    fn summary_lists_task_names() {
        let tasks = vec![
            task("Gradle-aware Make", TaskKind::Build, &["assembleDebug"]),
            task("lint", TaskKind::Gradle, &["lint"]),
        ];

        assert_eq!(
            summary(&tasks),
            "2 before-launch task(s): Gradle-aware Make, lint"
        );
    }

    #[test]
    fn selected_keeps_configured_order_and_ignores_unknown_names() {
        let tasks = vec![
            task("build", TaskKind::Build, &["assembleDebug"]),
            task("lint", TaskKind::Gradle, &["lint"]),
            task("test", TaskKind::Test, &[]),
        ];
        let chosen = vec![
            "test".to_string(),
            "build".to_string(),
            "missing".to_string(),
        ];
        let picked = selected(&tasks, &chosen);
        let names: Vec<&str> = picked.iter().map(|task| task.name.as_str()).collect();
        assert_eq!(names, ["build", "test"]);
        assert!(selected(&tasks, &[]).is_empty());
    }

    #[test]
    fn gate_proceeds_when_every_chosen_task_passed() {
        let tasks = vec![task("build", TaskKind::Build, &["assembleDebug"])];
        let results = vec![("build".to_string(), true)];
        let gate = gate(&tasks, &results);
        assert_eq!(gate, Gate::Proceed);
        assert!(gate.allows());
        assert_eq!(gate.message(), "before-launch tasks passed");
    }

    #[test]
    fn gate_blocks_on_a_failed_chosen_task() {
        let tasks = vec![task("lint", TaskKind::Gradle, &["lint"])];
        let results = vec![("lint".to_string(), false)];
        let gate = gate(&tasks, &results);
        assert_eq!(
            gate,
            Gate::Blocked {
                task: "lint".to_string(),
                reason: "failed".to_string()
            }
        );
        assert!(!gate.allows());
        assert_eq!(gate.message(), "lint failed; deployment blocked");
    }

    #[test]
    fn gate_blocks_when_a_chosen_task_never_ran() {
        let tasks = vec![task("test", TaskKind::Test, &[])];
        let gate = gate(&tasks, &[]);
        assert_eq!(
            gate,
            Gate::Blocked {
                task: "test".to_string(),
                reason: "did not run".to_string()
            }
        );
    }

    #[test]
    fn gate_selected_ignores_unchosen_failures() {
        let tasks = vec![
            task("build", TaskKind::Build, &["assembleDebug"]),
            task("lint", TaskKind::Gradle, &["lint"]),
        ];
        let results = vec![("build".to_string(), true), ("lint".to_string(), false)];
        assert_eq!(
            gate_selected(&tasks, &["build".to_string()], &results),
            Gate::Proceed
        );
        assert!(!gate_selected(&tasks, &["lint".to_string()], &results).allows());
    }

    #[test]
    fn gate_reports_the_first_problem_in_task_order() {
        let tasks = vec![
            task("first", TaskKind::Test, &[]),
            task("second", TaskKind::Test, &[]),
        ];
        let results = vec![("second".to_string(), false)];
        let gate = gate(&tasks, &results);
        assert_eq!(
            gate,
            Gate::Blocked {
                task: "first".to_string(),
                reason: "did not run".to_string()
            }
        );
    }

    #[test]
    fn execute_runs_chosen_tasks_in_configured_order_and_stops_at_failure() {
        let tasks = vec![
            task("build", TaskKind::Build, &["assembleDebug"]),
            task("lint", TaskKind::Gradle, &["lint"]),
            task("test", TaskKind::Test, &[]),
        ];
        // Selection order is ignored: configured order wins.
        let chosen = vec!["test".to_string(), "lint".to_string()];
        let mut ran = Vec::new();
        let results = execute(&tasks, &chosen, |task| {
            ran.push(task.name.clone());
            if task.name == "lint" {
                Err("lint failed".to_string())
            } else {
                Ok(())
            }
        });
        // The failure stops the run, so `test` never executes.
        assert_eq!(ran, ["lint"]);
        assert_eq!(results, vec![("lint".to_string(), false)]);
        assert_eq!(
            gate_selected(&tasks, &chosen, &results),
            Gate::Blocked {
                task: "lint".to_string(),
                reason: "failed".to_string()
            }
        );
    }

    #[test]
    fn execute_gate_proceeds_only_when_every_chosen_task_passes() {
        let tasks = vec![
            task("build", TaskKind::Build, &["assembleDebug"]),
            task("test", TaskKind::Test, &[]),
        ];
        let chosen = vec!["build".to_string(), "test".to_string()];
        let ran = std::cell::RefCell::new(Vec::new());
        let gate = execute_gate(&tasks, &chosen, |task| {
            ran.borrow_mut().push(task.name.clone());
            Ok(())
        });
        assert_eq!(gate, Gate::Proceed);
        assert_eq!(*ran.borrow(), ["build", "test"]);

        let blocked = execute_gate(&tasks, &chosen, |task| {
            if task.name == "build" {
                Err("compile error".to_string())
            } else {
                Ok(())
            }
        });
        assert!(!blocked.allows());
    }
}
