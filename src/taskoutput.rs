//! Splits Gradle output into one section per task.
//!
//! The Build window shows a single interleaved log, but a developer debugging
//! a failure only cares about the task that broke. Gradle marks each task with
//! a `> Task :path` header, so the log can be regrouped cheaply: every header
//! starts a section, everything until the next header belongs to it, and a
//! section is flagged failed when it carries a failure marker or a Kotlin
//! compiler error. The UI can then collapse the long sections and expand just
//! the failed one.

/// One task's slice of the build log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSection {
    /// Full Gradle path (`:app:compileDebugKotlin`), or `""` for the preamble.
    pub task: String,
    /// Output lines that followed the task header.
    pub lines: Vec<String>,
    /// True when the section contains a failure marker or compiler error.
    pub failed: bool,
}

/// Group raw build output into per-task sections, in output order.
///
/// Lines before the first task header are kept in a section named `""` so a
/// failure printed there is not lost. Empty input has no sections at all.
pub fn parse(lines: &[String]) -> Vec<TaskSection> {
    let mut sections: Vec<TaskSection> = Vec::new();
    let mut current: Option<TaskSection> = None;

    for line in lines {
        if let Some((task, failed)) = task_header(line) {
            // A new header closes the previous section, even when it was empty:
            // Gradle prints one header per task and each one is a real section.
            if let Some(section) = current.take() {
                sections.push(section);
            }
            current = Some(TaskSection {
                task: task.to_string(),
                lines: Vec::new(),
                failed,
            });
        } else if let Some(section) = current.as_mut() {
            section.failed |= marks_failure(line);
            section.lines.push(line.clone());
        } else {
            current = Some(TaskSection {
                task: String::new(),
                lines: vec![line.clone()],
                failed: marks_failure(line),
            });
        }
    }

    if let Some(section) = current {
        sections.push(section);
    }
    sections
}

/// Sections that are worth expanding in the Build window, in output order.
pub fn failed(sections: &[TaskSection]) -> Vec<&TaskSection> {
    sections.iter().filter(|section| section.failed).collect()
}

/// Joined output of one task, matched by full path or by path suffix.
///
/// The suffix form lets a short name such as `compileDebugKotlin` find
/// `:app:compileDebugKotlin` without the caller rebuilding the module prefix.
/// An exact match wins so a suffix cannot shadow a task that is named exactly.
pub fn output_of<'a>(sections: &'a [TaskSection], task: &str) -> Option<String> {
    let section = sections
        .iter()
        .find(|section| section.task == task)
        .or_else(|| {
            sections.iter().find(|section| {
                // The preamble's empty name would otherwise be a suffix of
                // every task, and an empty query would match the first section.
                !section.task.is_empty() && !task.is_empty() && section.task.ends_with(task)
            })
        })?;

    Some(section.lines.join("\n"))
}

/// Text shown when the section is expanded: the header plus its output.
///
/// The preamble has no header to show, so only its lines are returned.
pub fn expand(section: &TaskSection) -> String {
    if section.task.is_empty() {
        return section.lines.join("\n");
    }

    let mut out = format!("> Task {}", section.task);
    for line in &section.lines {
        out.push('\n');
        out.push_str(line);
    }
    out
}

/// Whether the section is long enough that the UI should collapse it.
pub fn collapsible(section: &TaskSection) -> bool {
    section.lines.len() > 3
}

/// Recognise a Gradle task header, returning its path and whether it failed.
///
/// `FAILED` sits on the header itself in Gradle's console output
/// (`> Task :app:compileDebugKotlin FAILED`), so it must be read here too.
fn task_header(line: &str) -> Option<(&str, bool)> {
    let rest = line.trim_start().strip_prefix("> Task ")?;
    let mut parts = rest.split_whitespace();
    let task = parts.next()?;
    let failed = parts.any(|part| part == "FAILED");
    Some((task, failed))
}

/// Whether one output line signals that its section failed.
fn marks_failure(line: &str) -> bool {
    let trimmed = line.trim_start();
    // Kotlin prefixes compiler errors with `e: `; a Windows drive letter is
    // `e:\` and is not followed by a space, so it cannot be mistaken for one.
    trimmed.starts_with("e: ")
        || line.contains("FAILURE:")
        || line.split_whitespace().any(|word| word == "FAILED")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn splits_two_task_sections() {
        let sections = parse(&lines(&[
            "> Task :app:compileDebugKotlin",
            "Compiling Kotlin",
            "> Task :app:packageDebug",
            "Packaging APK",
        ]));

        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].task, ":app:compileDebugKotlin");
        assert_eq!(sections[0].lines, lines(&["Compiling Kotlin"]));
        assert_eq!(sections[1].task, ":app:packageDebug");
        assert_eq!(sections[1].lines, lines(&["Packaging APK"]));
    }

    #[test]
    fn failed_marked_by_failed_marker() {
        let sections = parse(&lines(&[
            "> Task :app:compileDebugKotlin FAILED",
            "some output",
            "> Task :app:packageDebug",
            "BUILD FAILED in 5s",
        ]));

        assert!(sections[0].failed);
        assert!(sections[1].failed);
        assert_eq!(failed(&sections).len(), 2);
    }

    #[test]
    fn failed_marked_by_compiler_error() {
        let sections = parse(&lines(&[
            "> Task :app:compileDebugKotlin",
            "e: file:///C:/proj/Main.kt: (3, 1): unresolved reference: foo",
        ]));

        assert!(sections[0].failed);
        assert_eq!(failed(&sections).len(), 1);
    }

    #[test]
    fn preamble_lines_before_first_task() {
        let sections = parse(&lines(&[
            "Starting a Gradle Daemon",
            "> Task :app:compileDebugKotlin",
            "Compiling Kotlin",
        ]));

        assert_eq!(sections[0].task, "");
        assert_eq!(sections[0].lines, lines(&["Starting a Gradle Daemon"]));
        assert_eq!(sections[1].task, ":app:compileDebugKotlin");
    }

    #[test]
    fn output_of_matches_exact_and_suffix() {
        let sections = parse(&lines(&[
            "> Task :app:compileDebugKotlin",
            "Compiling Kotlin",
            "> Task :app:packageDebug",
            "Packaging APK",
        ]));

        assert_eq!(
            output_of(&sections, ":app:compileDebugKotlin").as_deref(),
            Some("Compiling Kotlin")
        );
        assert_eq!(
            output_of(&sections, "compileDebugKotlin").as_deref(),
            Some("Compiling Kotlin")
        );
    }

    #[test]
    fn output_of_unknown_task_is_none() {
        let sections = parse(&lines(&["> Task :app:compileDebugKotlin", "output"]));

        assert_eq!(output_of(&sections, "doesNotExist"), None);
    }

    #[test]
    fn expand_adds_header_for_task_and_only_lines_for_preamble() {
        let task = TaskSection {
            task: ":app:compileDebugKotlin".to_string(),
            lines: lines(&["a", "b"]),
            failed: false,
        };
        assert_eq!(expand(&task), "> Task :app:compileDebugKotlin\na\nb");

        let preamble = TaskSection {
            task: String::new(),
            lines: lines(&["preamble line"]),
            failed: false,
        };
        assert_eq!(expand(&preamble), "preamble line");
    }

    #[test]
    fn collapsible_needs_more_than_three_lines() {
        let section = |count: usize| TaskSection {
            task: ":app:compileDebugKotlin".to_string(),
            lines: vec!["output".to_string(); count],
            failed: false,
        };

        assert!(!collapsible(&section(0)));
        assert!(!collapsible(&section(3)));
        assert!(collapsible(&section(4)));
    }

    #[test]
    fn empty_input_has_no_sections() {
        assert!(parse(&[]).is_empty());
    }
}
