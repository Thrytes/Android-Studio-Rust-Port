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
}
