//! Gradle dry-run preview (parity catalog RS-517).
//!
//! Builds `--dry-run -m` arguments, parses the task order Gradle prints
//! without executing anything, and heuristically verifies that no task
//! action actually ran.
//!
//! Standalone: std only, no crate-internal references.

use std::collections::HashSet;

/// Arguments for a Gradle dry run: `--dry-run -m` followed by the tasks.
///
/// Empty task names are dropped so a blank entry never turns into a
/// positional argument Gradle would try to resolve.
pub fn dry_run_args(tasks: &[String]) -> Vec<String> {
    let mut args: Vec<String> = vec!["--dry-run".to_string(), "-m".to_string()];
    args.extend(tasks.iter().filter(|t| !t.is_empty()).cloned());
    args
}

/// Task names in execution order, deduped in first-seen order.
///
/// Recognizes `> Task :app:compileDebugKotlin` lines and bare
/// `:app:x SKIPPED` lines (Gradle omits the `> Task` prefix for skipped
/// tasks). Trailing status words (`SKIPPED`, `UP-TO-DATE`, ...) are not
/// part of the task name.
pub fn order(output: &str) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut tasks: Vec<String> = Vec::new();

    for line in output.lines() {
        let trimmed = line.trim();
        let rest = if let Some(rest) = trimmed.strip_prefix("> Task ") {
            rest
        } else if trimmed.starts_with(':') && trimmed.ends_with(" SKIPPED") {
            trimmed
        } else {
            continue;
        };

        // Task path is the first token; anything after is a status word.
        if let Some(name) = rest.split_whitespace().next() {
            if seen.insert(name.to_string()) {
                tasks.push(name.to_string());
            }
        }
    }

    tasks
}

/// Best-effort proof that a dry run did not execute task actions.
///
/// Heuristic, not a guarantee:
/// - Err immediately if any line contains `Executing` (Gradle prints
///   `Executing task ...` when it actually runs a task).
/// - If the output contains `BUILD SUCCESSFUL`, every non-blank line must
///   start with `> Task`, or contain `SKIPPED`, or start with `BUILD` or
///   `Deprecated`. Anything else is treated as a sign of real work.
/// - Without `BUILD SUCCESSFUL` the output cannot be judged, so Ok.
pub fn verify_no_execution(output: &str) -> Result<(), String> {
    if let Some(line) = output.lines().find(|l| l.contains("Executing")) {
        return Err(format!("task executed during dry run: {}", line.trim()));
    }

    if !output.contains("BUILD SUCCESSFUL") {
        return Ok(());
    }

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("> Task")
            || trimmed.contains("SKIPPED")
            || trimmed.starts_with("BUILD")
            || trimmed.starts_with("Deprecated")
        {
            continue;
        }
        return Err(format!("unexpected line in dry-run output: {}", trimmed));
    }

    Ok(())
}

/// Number of distinct tasks that would run.
pub fn would_run(output: &str) -> usize {
    order(output).len()
}

/// One-line human summary of a dry-run preview.
pub fn summary(output: &str) -> String {
    format!("{} task(s) would run, none executed", would_run(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn args_with_two_tasks() {
        assert_eq!(
            dry_run_args(&s(&["assembleDebug", "test"])),
            s(&["--dry-run", "-m", "assembleDebug", "test"])
        );
    }

    #[test]
    fn args_empty() {
        assert_eq!(dry_run_args(&[]), s(&["--dry-run", "-m"]));
    }

    #[test]
    fn order_from_task_lines() {
        let out = "\
> Task :app:preBuild
> Task :app:compileDebugKotlin
> Task :app:assembleDebug
";
        assert_eq!(
            order(out),
            s(&[
                ":app:preBuild",
                ":app:compileDebugKotlin",
                ":app:assembleDebug"
            ])
        );
    }

    #[test]
    fn order_dedupes() {
        let out = "\
> Task :app:compileDebugKotlin
> Task :app:compileDebugKotlin
> Task :app:mergeDebugResources
";
        assert_eq!(
            order(out),
            s(&[":app:compileDebugKotlin", ":app:mergeDebugResources"])
        );
    }

    #[test]
    fn order_with_skipped() {
        let out = "\
> Task :app:preBuild
:app:lint SKIPPED
> Task :app:test SKIPPED
";
        assert_eq!(order(out), s(&[":app:preBuild", ":app:lint", ":app:test"]));
    }

    #[test]
    fn verify_ok_for_dry_run_output() {
        let out = "\
> Task :app:preBuild
:app:lint SKIPPED
> Task :app:assembleDebug

BUILD SUCCESSFUL in 1s
";
        assert_eq!(verify_no_execution(out), Ok(()));
    }

    #[test]
    fn verify_err_for_executing_line() {
        let out = "\
> Task :app:preBuild
Executing task ':app:compileDebugKotlin'
BUILD SUCCESSFUL in 1s
";
        assert!(verify_no_execution(out).is_err());
    }

    #[test]
    fn would_run_counts() {
        let out = "\
> Task :app:a
> Task :app:b
> Task :app:a
:app:c SKIPPED
";
        assert_eq!(would_run(out), 3);
    }

    #[test]
    fn summary_formats_count() {
        let out = "\
> Task :app:a
> Task :app:b
> Task :app:c
";
        assert_eq!(summary(out), "3 task(s) would run, none executed");
    }

    #[test]
    fn empty_output() {
        assert!(order("").is_empty());
        assert_eq!(would_run(""), 0);
        assert_eq!(verify_no_execution(""), Ok(()));
        assert_eq!(summary(""), "0 task(s) would run, none executed");
    }
}
