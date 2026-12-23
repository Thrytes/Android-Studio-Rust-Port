//! Gradle configuration-cache problems from a build report.
//!
//! When the configuration cache cannot be reused, Gradle prints one
//! `problem:` block per incompatible thing, followed by `because ...` message
//! lines and `at file:line` trace lines. The report is plain text, so a line
//! scanner is enough: each `problem:` starts a new entry and the kind is
//! inferred from the location text (`task`, `property`, `input`, `script` or
//! `unknown`) so callers can rank blockers without understanding Gradle.
//!
//! All line numbers are 1-based, exactly as Gradle prints them.

/// One configuration-cache problem and the evidence that followed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Inferred category: `task`, `property`, `input`, `script` or `unknown`.
    pub kind: String,
    /// The text after `problem:` - a task path or the offending access.
    pub location: String,
    /// Joined `because ...` lines, without the `because` prefix.
    pub message: String,
    /// Raw `at ...` trace lines, in report order.
    pub trace: Vec<String>,
}

const KINDS: [&str; 5] = ["task", "property", "input", "script", "unknown"];

/// Parse a configuration-cache report into problems.
///
/// A `problem:` line starts a new entry. `because ...` lines are joined into
/// the message and `at ...` lines are kept as the trace, until the next
/// `problem:` line. Other lines (blank separators, report headers) are
/// ignored, so a report pasted with extra context still parses.
pub fn parse(text: &str) -> Vec<Problem> {
    let mut problems: Vec<Problem> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("problem:") {
            let location = rest.trim().to_string();
            problems.push(Problem {
                kind: infer_kind(&location).to_string(),
                location,
                message: String::new(),
                trace: Vec::new(),
            });
            continue;
        }
        let Some(current) = problems.last_mut() else {
            // Evidence before the first problem belongs to no entry.
            continue;
        };
        if let Some(message) = because_message(line) {
            // Gradle wraps long reasons over several `because` lines; keep
            // them as one sentence so `blame` stays one line per problem.
            if !message.is_empty() {
                if !current.message.is_empty() {
                    current.message.push(' ');
                }
                current.message.push_str(message);
            }
        } else if line.starts_with("at ") {
            current.trace.push(line.to_string());
        }
    }
    problems
}

/// Problems that block a configuration-cache hit, direct blockers first.
///
/// Tasks and properties are what the user can usually fix, so they come
/// before input/script/unknown entries; within a group the order is by kind
/// then location, which keeps reports diffable between builds.
pub fn incompatible(problems: &[Problem]) -> Vec<&Problem> {
    let mut result: Vec<&Problem> = problems.iter().collect();
    result.sort_by(|left, right| {
        rank(&left.kind)
            .cmp(&rank(&right.kind))
            .then_with(|| left.kind.cmp(&right.kind))
            .then_with(|| left.location.cmp(&right.location))
    });
    result
}

/// The first blocker after sorting, or `None` when the report is clean.
pub fn primary(problems: &[Problem]) -> Option<&Problem> {
    incompatible(problems).into_iter().next()
}

/// The task path or property a problem points at, without the prose around it.
///
/// `task :app:compileDebugKotlin` yields `:app:compileDebugKotlin` and
/// `invoking 'Task.project' at execution time` yields `Task.project`; anything
/// else keeps its trimmed location.
pub fn target(problem: &Problem) -> String {
    let location = problem.location.trim();
    if let Some(rest) = location.strip_prefix("task ") {
        return rest.trim().trim_matches('\'').to_string();
    }
    if let Some(quoted) = first_quoted(location) {
        return quoted;
    }
    location.to_string()
}

/// One-line location of the main blocker: `target (kind) at file:line`.
pub fn locate(problems: &[Problem]) -> Option<String> {
    let problem = primary(problems)?;
    let mut line = format!("{} ({})", target(problem), problem.kind);
    if let Some((file, line_number)) = source(problem) {
        line.push_str(&format!(" at {file}:{line_number}"));
    }
    Some(line)
}

/// Text between the first pair of single quotes.
fn first_quoted(text: &str) -> Option<String> {
    let start = text.find('\'')?;
    let rest = &text[start + 1..];
    let end = rest.find('\'')?;
    Some(rest[..end].to_string())
}

/// One sorted `location: message` line per problem, for a build log.
pub fn blame(problems: &[Problem]) -> Vec<String> {
    let mut lines: Vec<String> = problems
        .iter()
        .map(|problem| {
            if problem.message.is_empty() {
                problem.location.clone()
            } else {
                format!("{}: {}", problem.location, problem.message)
            }
        })
        .collect();
    lines.sort();
    lines
}

/// First `at file:line` trace entry, as `(file, 1-based line)`.
///
/// The split is on the last colon so Windows paths (`C:\src\Main.kt:12`)
/// keep their drive letter and directories in the file name.
pub fn source(problem: &Problem) -> Option<(String, usize)> {
    problem.trace.iter().find_map(|entry| {
        let location = entry.strip_prefix("at ").unwrap_or(entry);
        let (file, line) = location.rsplit_once(':')?;
        let line = line.trim().parse::<usize>().ok()?;
        if file.trim().is_empty() {
            return None;
        }
        Some((file.trim().to_string(), line))
    })
}

/// One-line count per kind, for example `3 problem(s): 1 task, 2 property`.
///
/// Kinds with a zero count are omitted; an empty list is just
/// `0 problem(s)`.
pub fn summary(problems: &[Problem]) -> String {
    let mut out = format!("{} problem(s)", problems.len());
    let mut parts = Vec::new();
    for kind in KINDS {
        let count = problems
            .iter()
            .filter(|problem| problem.kind == kind)
            .count();
        if count > 0 {
            parts.push(format!("{count} {kind}"));
        }
    }
    if !parts.is_empty() {
        out.push_str(": ");
        out.push_str(&parts.join(", "));
    }
    out
}

/// Short, actionable hint for a problem kind.
pub fn fix_hint(kind: &str) -> &'static str {
    match kind {
        "task" => "Declare the task dependency or move the work to configuration time.",
        "property" => {
            "Capture the value at configuration time; do not read project state while executing."
        }
        "input" => "Make the value serializable or register it as an explicit task input.",
        "script" => "Stop reading external state in scripts; move it into a task or an input.",
        _ => "Open the report entry and remove the external state access.",
    }
}

/// Map the location text to a problem kind.
///
/// `invoking 'Task.project'` mentions a Task but is really a property read at
/// execution time, so invocation words are checked before plain `task`.
fn infer_kind(location: &str) -> &'static str {
    let lower = location.to_ascii_lowercase();
    if lower.contains("script") {
        "script"
    } else if lower.contains("invoking") || lower.contains("property") || lower.contains("project")
    {
        "property"
    } else if lower.contains("input")
        || lower.contains("serial")
        || lower.contains("value")
        || lower.contains("file")
    {
        "input"
    } else if lower.starts_with("task") || lower.contains("task :") || lower.contains("task '") {
        "task"
    } else {
        "unknown"
    }
}

/// Text after a `because` keyword, or `None` for unrelated lines.
fn because_message(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("because")?;
    if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
        Some(rest.trim())
    } else {
        None
    }
}

/// Sort bucket: 0 for the direct blockers, 1 for everything else.
fn rank(kind: &str) -> u8 {
    match kind {
        "task" | "property" => 0,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "\
problem: task :app:compileDebugKotlin
because Task ':app:compileDebugKotlin' uses this output of task ':app:mergeDebugResources' without declaring a dependency.
at com.app.Main.kt:12
at com.app.Task.kt:44
problem: invoking 'Task.project' at execution time
because Cannot access project at execution time.
at com.app.Main.kt:31
";

    fn problem(kind: &str, location: &str) -> Problem {
        Problem {
            kind: kind.to_string(),
            location: location.to_string(),
            message: String::new(),
            trace: Vec::new(),
        }
    }

    #[test]
    fn parses_two_problems_with_messages_and_traces() {
        let problems = parse(REPORT);
        assert_eq!(problems.len(), 2);
        assert_eq!(problems[0].kind, "task");
        assert_eq!(problems[0].location, "task :app:compileDebugKotlin");
        assert_eq!(
            problems[0].message,
            "Task ':app:compileDebugKotlin' uses this output of task ':app:mergeDebugResources' without declaring a dependency."
        );
        assert_eq!(
            problems[0].trace,
            ["at com.app.Main.kt:12", "at com.app.Task.kt:44"]
        );
        assert_eq!(problems[1].kind, "property");
        assert_eq!(
            problems[1].location,
            "invoking 'Task.project' at execution time"
        );
        assert_eq!(problems[1].trace, ["at com.app.Main.kt:31"]);
    }

    #[test]
    fn infers_kind_from_location() {
        let cases = [
            ("task :app:compileDebugKotlin", "task"),
            ("invoking 'Task.project' at execution time", "property"),
            ("input file 'gradle.properties' has changed", "input"),
            ("external script 'init.gradle'", "script"),
            ("plugin 'com.example' is not compatible", "unknown"),
        ];
        for (location, expected) in cases {
            let problems = parse(&format!("problem: {location}"));
            assert_eq!(problems[0].kind, expected, "location: {location}");
        }
    }

    #[test]
    fn unknown_kind_falls_back() {
        let problems = parse("problem: plugin 'com.example' is not compatible");
        assert_eq!(problems[0].kind, "unknown");
        // An unrecognised kind still gets the generic hint.
        assert_eq!(fix_hint("unknown"), fix_hint("something-else"));
    }

    #[test]
    fn incompatible_puts_tasks_and_properties_first() {
        let problems = vec![
            problem("unknown", "z-plugin"),
            problem("script", "init.gradle"),
            problem("task", ":app:z"),
            problem("input", "build.gradle"),
            problem("property", "Task.project"),
            problem("task", ":app:a"),
        ];
        let kinds: Vec<&str> = incompatible(&problems)
            .iter()
            .map(|problem| problem.kind.as_str())
            .collect();
        assert_eq!(
            kinds,
            ["property", "task", "task", "input", "script", "unknown"]
        );
        let tasks: Vec<&str> = incompatible(&problems)
            .iter()
            .filter(|problem| problem.kind == "task")
            .map(|problem| problem.location.as_str())
            .collect();
        assert_eq!(tasks, [":app:a", ":app:z"]);
    }

    #[test]
    fn blame_lines_are_sorted_location_message() {
        let lines = blame(&parse(REPORT));
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            "invoking 'Task.project' at execution time: Cannot access project at execution time."
        );
        assert_eq!(
            lines[1],
            "task :app:compileDebugKotlin: Task ':app:compileDebugKotlin' uses this output of task ':app:mergeDebugResources' without declaring a dependency."
        );
    }

    #[test]
    fn source_reads_first_trace_entry() {
        let problems = parse(REPORT);
        assert_eq!(
            source(&problems[0]),
            Some(("com.app.Main.kt".to_string(), 12))
        );
        assert_eq!(
            source(&problems[1]),
            Some(("com.app.Main.kt".to_string(), 31))
        );
        assert_eq!(source(&problem("task", ":app:x")), None);

        let windows = Problem {
            kind: "script".to_string(),
            location: "init.gradle".to_string(),
            message: String::new(),
            trace: vec!["at C:\\work\\init.gradle:7".to_string()],
        };
        assert_eq!(
            source(&windows),
            Some(("C:\\work\\init.gradle".to_string(), 7))
        );
    }

    #[test]
    fn summary_counts_by_kind() {
        let problems = vec![
            problem("task", ":app:compile"),
            problem("property", "Task.project"),
            problem("property", "Task.name"),
        ];
        assert_eq!(summary(&problems), "3 problem(s): 1 task, 2 property");
        assert_eq!(summary(&[]), "0 problem(s)");
        assert_eq!(summary(&parse(REPORT)), "2 problem(s): 1 task, 1 property");
    }

    #[test]
    fn every_kind_has_a_hint() {
        let mut hints = Vec::new();
        for kind in KINDS {
            let hint = fix_hint(kind);
            assert!(!hint.is_empty(), "missing hint for {kind}");
            hints.push(hint);
        }
        hints.sort();
        hints.dedup();
        assert_eq!(hints.len(), KINDS.len(), "hints should differ per kind");
    }

    #[test]
    fn multiple_because_lines_join() {
        let problems = parse("problem: task :app:x\nbecause first reason\nbecause second reason\n");
        assert_eq!(problems[0].message, "first reason second reason");
    }

    #[test]
    fn empty_text_has_no_problems() {
        assert!(parse("").is_empty());
        assert!(parse("   \n\n").is_empty());
        assert!(incompatible(&[]).is_empty());
        assert!(blame(&[]).is_empty());
    }

    #[test]
    fn target_extracts_task_and_property() {
        let problems = parse(REPORT);
        assert_eq!(target(&problems[0]), ":app:compileDebugKotlin");
        assert_eq!(target(&problems[1]), "Task.project");
    }

    #[test]
    fn target_prefers_a_quoted_name_then_falls_back() {
        assert_eq!(
            target(&problem(
                "unknown",
                "plugin 'com.example' is not compatible"
            )),
            "com.example"
        );
        assert_eq!(
            target(&problem("unknown", "no quotes here")),
            "no quotes here"
        );
    }

    #[test]
    fn primary_is_the_first_sorted_blocker() {
        let problems = vec![
            problem("unknown", "z-plugin"),
            problem("task", ":app:z"),
            problem("property", "Task.project"),
        ];
        assert_eq!(
            primary(&problems).map(|problem| problem.location.as_str()),
            Some("Task.project")
        );
        assert_eq!(primary(&[]), None);
    }

    #[test]
    fn locate_combines_target_kind_and_source() {
        assert_eq!(
            locate(&parse(REPORT)),
            Some("Task.project (property) at com.app.Main.kt:31".to_string())
        );
        assert_eq!(locate(&[]), None);
        assert_eq!(
            locate(&[problem("task", ":app:x")]),
            Some(":app:x (task)".to_string())
        );
    }
}
