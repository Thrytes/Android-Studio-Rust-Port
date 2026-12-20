//! Rerun tasks ignoring up-to-date state (parity catalog RS-518).
//!
//! Builds `--rerun-tasks` arguments, parses the per-task states Gradle prints
//! (`UP-TO-DATE`, `FROM-CACHE`, `EXECUTED`), and compares a before/after log
//! to show which tasks that were up-to-date actually re-executed. A fresh
//! `Output marker:` line is the observable proof that a task really ran.
//!
//! Standalone: std only, no crate-internal references.

const UP_TO_DATE: &str = "UP-TO-DATE";
const FROM_CACHE: &str = "FROM-CACHE";
const EXECUTED: &str = "EXECUTED";

/// Arguments for a forced rerun: `--rerun-tasks` followed by the tasks.
///
/// Empty task names are dropped: a blank entry would become a positional
/// argument Gradle tries (and fails) to resolve.
pub fn rerun_args(tasks: &[String]) -> Vec<String> {
    let mut args: Vec<String> = vec!["--rerun-tasks".to_string()];
    args.extend(tasks.iter().filter(|t| !t.is_empty()).cloned());
    args
}

/// Task name -> state, in first-seen order.
///
/// Recognizes `> Task :app:x UP-TO-DATE` lines. Only the three known state
/// words are states; a task line without one (Gradle omits the word when the
/// task executed) is `EXECUTED`. A task mentioned twice keeps its first
/// position but the state of its last mention, matching what the final build
/// log reports.
pub fn parse_output(output: &str) -> Vec<(String, String)> {
    let mut tasks: Vec<(String, String)> = Vec::new();

    for line in output.lines() {
        let Some(rest) = line.trim().strip_prefix("> Task ") else {
            continue;
        };
        let mut words = rest.split_whitespace();
        let Some(name) = words.next() else {
            continue;
        };
        let state = state_of(words.next());

        if let Some(entry) = tasks.iter_mut().find(|(task, _)| task == name) {
            entry.1 = state.to_string();
        } else {
            tasks.push((name.to_string(), state.to_string()));
        }
    }

    tasks
}

/// Whether the log's last mention of `task` is `UP-TO-DATE`.
pub fn was_up_to_date(output: &str, task: &str) -> bool {
    parse_output(output)
        .iter()
        .any(|(name, state)| name == task && state == UP_TO_DATE)
}

/// Value of the last `Output marker: <value>` line.
///
/// The last one wins because a rerun appends a new marker after the old one;
/// an empty value is not a marker, so it is ignored.
pub fn fresh_marker(output: &str) -> Option<String> {
    let mut marker = None;
    for line in output.lines() {
        if let Some(rest) = line.trim().strip_prefix("Output marker:") {
            let value = rest.trim();
            if !value.is_empty() {
                marker = Some(value.to_string());
            }
        }
    }
    marker
}

/// Tasks that were `UP-TO-DATE` before but `EXECUTED` after, sorted.
///
/// This is the proof that `--rerun-tasks` ignored the up-to-date check.
pub fn compare(before: &str, after: &str) -> Vec<String> {
    let before_tasks = parse_output(before);
    let mut reexecuted: Vec<String> = parse_output(after)
        .into_iter()
        .filter(|(name, state)| {
            state == EXECUTED
                && before_tasks
                    .iter()
                    .any(|(old_name, old_state)| old_name == name && old_state == UP_TO_DATE)
        })
        .map(|(name, _)| name)
        .collect();
    reexecuted.sort();
    reexecuted
}

/// Command line for a forced rerun of `tasks`.
pub fn rerun_command(tasks: &[String]) -> String {
    let mut command = String::from("./gradlew");
    for arg in rerun_args(tasks) {
        command.push(' ');
        command.push_str(&arg);
    }
    command
}

/// Evidence that a forced rerun really ignored the up-to-date state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proof {
    /// Tasks up-to-date before and executed after.
    pub reexecuted: Vec<String>,
    /// Output marker value after the rerun.
    pub marker: Option<String>,
    /// True when a task re-executed and a fresh marker was printed.
    pub proven: bool,
    /// `summary` of the after log.
    pub summary: String,
}

/// Compare the before/after logs of a forced rerun.
///
/// A rerun is proven only when at least one previously up-to-date task
/// actually executed *and* the task printed a fresh output marker; either
/// half alone could come from a stale log.
pub fn proof(before: &str, after: &str) -> Proof {
    let reexecuted = compare(before, after);
    let marker = fresh_marker(after);
    Proof {
        proven: !reexecuted.is_empty() && marker.is_some(),
        summary: summary(after),
        reexecuted,
        marker,
    }
}

/// One-line human summary, e.g. `3 task(s) executed, 1 up-to-date`.
///
/// `FROM-CACHE` tasks are neither executed nor up-to-date, so they are not
/// counted in either bucket.
pub fn summary(output: &str) -> String {
    let tasks = parse_output(output);
    let executed = tasks.iter().filter(|(_, state)| state == EXECUTED).count();
    let up_to_date = tasks
        .iter()
        .filter(|(_, state)| state == UP_TO_DATE)
        .count();
    format!("{} task(s) executed, {} up-to-date", executed, up_to_date)
}

/// Map the trailing word of a task line to a canonical state.
fn state_of(word: Option<&str>) -> &'static str {
    match word {
        Some("UP-TO-DATE") => UP_TO_DATE,
        Some("FROM-CACHE") => FROM_CACHE,
        // No word, `EXECUTED`, or any other status: the task action ran.
        _ => EXECUTED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| x.to_string()).collect()
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(task, state)| (task.to_string(), state.to_string()))
            .collect()
    }

    #[test]
    fn parses_all_states() {
        let out = "\
> Task :app:a UP-TO-DATE
> Task :app:b FROM-CACHE
> Task :app:c EXECUTED
> Task :app:d
";
        assert_eq!(
            parse_output(out),
            pairs(&[
                (":app:a", "UP-TO-DATE"),
                (":app:b", "FROM-CACHE"),
                (":app:c", "EXECUTED"),
                (":app:d", "EXECUTED"),
            ])
        );
    }

    #[test]
    fn dedupes_keeping_last_state() {
        let out = "\
> Task :app:a UP-TO-DATE
> Task :app:b UP-TO-DATE
> Task :app:a EXECUTED
";
        assert_eq!(
            parse_output(out),
            pairs(&[(":app:a", "EXECUTED"), (":app:b", "UP-TO-DATE")])
        );
    }

    #[test]
    fn was_up_to_date_true_and_false() {
        let out = "\
> Task :app:a UP-TO-DATE
> Task :app:b EXECUTED
";
        assert!(was_up_to_date(out, ":app:a"));
        assert!(!was_up_to_date(out, ":app:b"));
        assert!(!was_up_to_date(out, ":app:missing"));
    }

    #[test]
    fn fresh_marker_takes_last() {
        let out = "\
Output marker: old
> Task :app:a
Output marker: new
";
        assert_eq!(fresh_marker(out), Some("new".to_string()));
    }

    #[test]
    fn fresh_marker_absent() {
        assert_eq!(fresh_marker("> Task :app:a EXECUTED"), None);
    }

    #[test]
    fn compare_lists_reexecuted_sorted() {
        let before = "\
> Task :app:z UP-TO-DATE
> Task :app:a UP-TO-DATE
> Task :app:b UP-TO-DATE
";
        let after = "\
> Task :app:z EXECUTED
> Task :app:a EXECUTED
> Task :app:b UP-TO-DATE
";
        assert_eq!(compare(before, after), s(&[":app:a", ":app:z"]));
    }

    #[test]
    fn compare_empty_when_nothing_reexecuted() {
        let before = "> Task :app:a UP-TO-DATE\n";
        let after = "> Task :app:a UP-TO-DATE\n";
        assert!(compare(before, after).is_empty());
        assert!(compare("", "").is_empty());
    }

    #[test]
    fn summary_counts_executed_and_up_to_date() {
        let out = "\
> Task :app:a
> Task :app:b EXECUTED
> Task :app:c EXECUTED
> Task :app:d UP-TO-DATE
> Task :app:e FROM-CACHE
";
        assert_eq!(summary(out), "3 task(s) executed, 1 up-to-date");
    }

    #[test]
    fn empty_output() {
        assert!(parse_output("").is_empty());
        assert!(!was_up_to_date("", ":app:a"));
        assert_eq!(fresh_marker(""), None);
        assert_eq!(summary(""), "0 task(s) executed, 0 up-to-date");
    }

    #[test]
    fn rerun_args_keep_non_empty_tasks() {
        assert_eq!(
            rerun_args(&s(&["assembleDebug", "", "test"])),
            s(&["--rerun-tasks", "assembleDebug", "test"])
        );
        assert_eq!(rerun_args(&[]), s(&["--rerun-tasks"]));
    }

    #[test]
    fn rerun_command_names_gradlew_and_tasks() {
        assert_eq!(
            rerun_command(&s(&["assembleDebug"])),
            "./gradlew --rerun-tasks assembleDebug"
        );
        assert_eq!(rerun_command(&[]), "./gradlew --rerun-tasks");
    }

    #[test]
    fn proof_needs_a_reexecuted_task_and_a_marker() {
        let before = "> Task :app:a UP-TO-DATE\n> Task :app:b UP-TO-DATE\n";
        let after = "> Task :app:a\n> Task :app:b UP-TO-DATE\nOutput marker: run-2\n";
        let observed = proof(before, after);
        assert_eq!(observed.reexecuted, s(&[":app:a"]));
        assert_eq!(observed.marker.as_deref(), Some("run-2"));
        assert!(observed.proven);
        assert_eq!(observed.summary, "1 task(s) executed, 1 up-to-date");

        // No marker: not proven even though a task ran.
        assert!(!proof(before, "> Task :app:a\n").proven);
        // No re-execution: not proven even with a marker.
        assert!(!proof(before, "> Task :app:a UP-TO-DATE\nOutput marker: run-2\n").proven);
        // Unchanged up-to-date state is never proof.
        assert!(proof(before, before).reexecuted.is_empty());
    }
}
