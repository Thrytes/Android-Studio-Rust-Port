//! Parses `gradlew tasks --all` output for the Gradle tool window.
//!
//! The output is human-oriented text, not a machine format: a group is a
//! heading underlined with dashes, and each task is one `name - description`
//! line. Subproject tasks keep their project prefix (`app:assembleDebug`) so
//! two modules can expose the same task name without colliding.

/// One runnable Gradle task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GradleTask {
    pub name: String,
    pub description: String,
    pub group: String,
}

/// Group used for tasks printed before any heading.
const DEFAULT_GROUP: &str = "other";

/// Parse `gradlew tasks --all` output.
///
/// The banner, progress lines (`> Task :tasks`) and entries without a
/// description are skipped: they are not tasks the user can run from the tool
/// window.
pub fn parse_tasks(output: &str) -> Vec<GradleTask> {
    let lines: Vec<&str> = output.lines().collect();
    let mut tasks = Vec::new();
    let mut group = DEFAULT_GROUP.to_string();

    for (index, raw) in lines.iter().enumerate() {
        let line = raw.trim();

        if is_underline(line) {
            // Gradle underlines a group heading with dashes, so the heading is
            // the line directly above it. The banner is followed by a rule too,
            // which is why banner text is rejected here as well.
            if index > 0 {
                let heading = lines[index - 1].trim();
                if !heading.is_empty() && !is_underline(heading) && !is_banner(heading) {
                    group = heading.to_string();
                }
            }
            continue;
        }

        // `> Task :tasks` is Gradle's own progress output, and the banner names
        // the build rather than a task.
        if line.is_empty() || line.starts_with("> Task") || is_banner(line) {
            continue;
        }

        // A task without a description has no ` - ` separator; Gradle only
        // prints its name, which gives the tool window nothing to show.
        let Some((name, description)) = line.split_once(" - ") else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }

        tasks.push(GradleTask {
            name: name.to_string(),
            description: description.trim().to_string(),
            group: group.clone(),
        });
    }

    tasks
}

/// Case-insensitive substring filter over task names and descriptions.
///
/// An empty query keeps every task, which is what the tool window's search
/// box expects before the user types anything.
pub fn matching<'a>(tasks: &'a [GradleTask], query: &str) -> Vec<&'a GradleTask> {
    if query.is_empty() {
        return tasks.iter().collect();
    }

    let needle = query.to_lowercase();
    tasks
        .iter()
        .filter(|task| {
            task.name.to_lowercase().contains(&needle)
                || task.description.to_lowercase().contains(&needle)
        })
        .collect()
}

/// True for a line made only of dashes, Gradle's heading underline.
fn is_underline(line: &str) -> bool {
    line.len() >= 2 && line.bytes().all(|byte| byte == b'-')
}

/// True for the build banner Gradle prints around the task list.
fn is_banner(line: &str) -> bool {
    line.starts_with("Tasks runnable from") || line.starts_with("All tasks runnable from")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Realistic excerpt: two groups, a project-prefixed task, and a task
    // without a description (only shown because --all was used).
    const SAMPLE: &str = "\
> Task :tasks

------------------------------------------------------------
Tasks runnable from root project - Demo
------------------------------------------------------------

Android tasks
-------------
androidDependencies - Displays the Android dependencies of the project.
signingReport - Displays the signing info for the base and all modules.

Build tasks
-----------
app:assembleDebug - Assembles the Debug build of the app module.
app:assembleRelease - Assembles the Release build of the app module.
app:clean
assemble - Assembles the outputs of this project.

To see all tasks and more detail, run gradlew tasks --all
";

    #[test]
    fn parses_groups_and_keeps_project_prefix() {
        let tasks = parse_tasks(SAMPLE);

        // Banner, `> Task :tasks` and `app:clean` (no description) are skipped.
        assert_eq!(tasks.len(), 5);

        assert_eq!(tasks[0].name, "androidDependencies");
        assert_eq!(tasks[0].group, "Android tasks");

        assert_eq!(tasks[2].name, "app:assembleDebug");
        assert_eq!(tasks[2].group, "Build tasks");
        assert_eq!(
            tasks[2].description,
            "Assembles the Debug build of the app module."
        );

        assert!(tasks.iter().all(|task| task.name != "app:clean"));
    }

    #[test]
    fn tasks_before_a_heading_belong_to_other() {
        let tasks = parse_tasks("orphanTask - Does something.\n");

        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].group, "other");
    }

    #[test]
    fn matching_finds_tasks_by_name_case_insensitively() {
        let tasks = parse_tasks(SAMPLE);
        let found = matching(&tasks, "ASSEMBLEDEBUG");

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "app:assembleDebug");
    }

    #[test]
    fn matching_finds_tasks_by_description() {
        let tasks = parse_tasks(SAMPLE);
        let found = matching(&tasks, "signing info");

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "signingReport");
    }

    #[test]
    fn empty_query_returns_every_task() {
        let tasks = parse_tasks(SAMPLE);

        assert_eq!(matching(&tasks, "").len(), tasks.len());
    }
}
