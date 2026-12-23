//! Offline Gradle mode: build the invocation and explain what is missing.
//!
//! Offline builds are the only option on a machine without network access, but
//! Gradle fails with long, nested resolution errors when a dependency was never
//! cached. The studio needs two things from that output: a short list of the
//! coordinates that are missing, and a clear hint that offline mode (or a
//! one-time download) is the way out. The parsing lives here so it stays
//! testable without running Gradle.

/// Assemble the Gradle command-line arguments.
///
/// `--offline` must come before task names, Gradle itself rejects options after
/// tasks. Extra flags keep their caller order because some of them (`-P`,
/// `--stacktrace`) are order sensitive in practice, and empty task names are
/// dropped so an accidental blank entry cannot turn into a Gradle error.
pub fn invocation_args(tasks: &[String], offline: bool, extra: &[String]) -> Vec<String> {
    let mut args = Vec::new();
    if offline {
        args.push("--offline".to_string());
    }
    args.extend(extra.iter().cloned());
    for task in tasks {
        if !task.trim().is_empty() {
            args.push(task.clone());
        }
    }
    args
}

/// Arguments that force Gradle to re-execute tasks instead of skipping them.
///
/// `--rerun-tasks` is a Gradle option, so it goes before the task names with
/// the other extras. Nothing here restricts it to `assemble`: the ordinary
/// task path can request a rerun for any task.
pub fn rerun_args(tasks: &[String], offline: bool) -> Vec<String> {
    invocation_args(tasks, offline, &["--rerun-tasks".to_string()])
}

/// The `> Task <name> ...` line Gradle printed for `task`, if any.
fn task_line<'a>(output: &'a str, task: &str) -> Option<&'a str> {
    let wanted = task.trim().trim_start_matches(':');
    output.lines().find(|line| {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("> Task ") else {
            return false;
        };
        let name = rest.split_whitespace().next().unwrap_or("");
        name.trim_start_matches(':') == wanted
    })
}

/// Whether Gradle reported `task` as up to date, i.e. skipped it.
pub fn was_up_to_date(output: &str, task: &str) -> bool {
    task_line(output, task).is_some_and(|line| line.contains("UP-TO-DATE"))
}

/// Whether Gradle actually executed `task` in `output`.
///
/// A task that was up to date, restored from cache or had no sources did not
/// produce a fresh output, so only a plain `> Task <name>` line counts.
pub fn task_executed(output: &str, task: &str) -> bool {
    task_line(output, task).is_some_and(|line| {
        !line.contains("UP-TO-DATE") && !line.contains("FROM-CACHE") && !line.contains("NO-SOURCE")
    })
}

/// Markers Gradle uses when a dependency cannot be resolved.
const NO_CACHED: &str = "No cached version of ";
const NO_CACHED_END: &str = " available for offline mode";
const COULD_NOT_RESOLVE: &str = "Could not resolve ";
const COULD_NOT_FIND: &str = "Could not find ";

/// Extract the dependency coordinates Gradle could not resolve offline.
///
/// Gradle prints the same coordinate several times (once per configuration or
/// per consumer), so the result is deduped in first-seen order. `Could not
/// resolve` also appears for ordinary online failures and for non-dependency
/// targets ("all files for configuration ...", "project :app"), therefore the
/// whole output must mention offline mode or a cached version before anything
/// is collected, and each candidate must look like a Maven coordinate.
pub fn missing_cached_artifacts(output: &str) -> Vec<String> {
    if !mentions_offline(output) {
        return Vec::new();
    }

    let mut found = Vec::new();
    for line in output.lines() {
        if let Some(start) = line.find(NO_CACHED) {
            let rest = &line[start + NO_CACHED.len()..];
            // The coordinate sits between the marker and the fixed suffix; the
            // suffix may be absent in truncated logs, hence the fallback.
            let raw = rest.split(NO_CACHED_END).next().unwrap_or(rest);
            push_coordinate(&mut found, raw);
        } else if let Some(raw) = after_marker(line, COULD_NOT_RESOLVE) {
            push_coordinate(&mut found, raw);
        } else if let Some(raw) = after_marker(line, COULD_NOT_FIND) {
            push_coordinate(&mut found, raw);
        }
    }
    found
}

/// Format the user-facing hint for missing offline artifacts.
///
/// An empty list means the build did not report a cache problem, so the hint
/// is empty and callers can append it unconditionally.
pub fn offline_hint(artifacts: &[String]) -> String {
    if artifacts.is_empty() {
        return String::new();
    }
    format!(
        "{} artifact(s) missing from the cache: {}. Disable offline mode or download them first.",
        artifacts.len(),
        artifacts.join(", ")
    )
}

/// True when the output is a resolution failure caused by offline mode.
///
/// This is the cheap check for deciding whether to show the offline hint; the
/// detailed list comes from [`missing_cached_artifacts`].
pub fn is_offline_failure(output: &str) -> bool {
    if !mentions_offline(output) {
        return false;
    }
    let lower = output.to_ascii_lowercase();
    lower.contains("no cached version")
        || lower.contains("could not resolve")
        || lower.contains("could not find")
}

/// True when the output talks about offline mode or cached artifacts.
fn mentions_offline(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    lower.contains("offline") || lower.contains("cached version")
}

/// Text after `marker` on the line, if the line contains it.
fn after_marker<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    line.find(marker).map(|start| &line[start + marker.len()..])
}

/// Keep `raw` if it is a Maven coordinate, deduped against `found`.
fn push_coordinate(found: &mut Vec<String>, raw: &str) {
    let coordinate = clean_coordinate(raw);
    if !coordinate.is_empty() && !found.contains(&coordinate) {
        found.push(coordinate);
    }
}

/// Reduce a resolution message tail to a bare `group:artifact[:version]`.
///
/// Gradle appends punctuation and prose ("required by", configuration names),
/// so only the first token is kept and trailing sentence punctuation removed.
/// Anything without at least two non-empty colon-separated fields (for example
/// `all`, `project`, or a project path like `:app`) is not a dependency
/// coordinate and is rejected.
fn clean_coordinate(raw: &str) -> String {
    let token = raw.split_whitespace().next().unwrap_or("");
    let token = token.trim_end_matches(['.', ',', ';', ')', ']', '\'']);

    let parts: Vec<&str> = token.split(':').collect();
    if parts.len() < 2 || parts.iter().any(|part| part.is_empty()) {
        return String::new();
    }
    token.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn offline_flag_is_added_and_comes_first() {
        let tasks = strings(&["assembleDebug"]);
        assert_eq!(
            invocation_args(&tasks, true, &[]),
            strings(&["--offline", "assembleDebug"])
        );
        assert_eq!(
            invocation_args(&tasks, false, &[]),
            strings(&["assembleDebug"])
        );
    }

    #[test]
    fn extra_flags_come_before_tasks() {
        let tasks = strings(&["testDebugUnitTest"]);
        let extra = strings(&["--stacktrace", "-PskipLint=true"]);
        assert_eq!(
            invocation_args(&tasks, true, &extra),
            strings(&[
                "--offline",
                "--stacktrace",
                "-PskipLint=true",
                "testDebugUnitTest"
            ])
        );
    }

    #[test]
    fn empty_tasks_are_dropped() {
        let tasks = strings(&["", "  ", "assembleRelease"]);
        assert_eq!(
            invocation_args(&tasks, true, &[]),
            strings(&["--offline", "assembleRelease"])
        );
        assert_eq!(invocation_args(&[], false, &[]), Vec::<String>::new());
    }

    #[test]
    fn parses_one_missing_artifact() {
        let output = "\
> Could not resolve all files for configuration ':app:debugCompileClasspath'.
   > No cached version of androidx.core:core:1.12.0 available for offline mode
";
        assert_eq!(
            missing_cached_artifacts(output),
            strings(&["androidx.core:core:1.12.0"])
        );
    }

    #[test]
    fn dedupes_repeated_coordinates_in_first_seen_order() {
        let output = "\
> Could not resolve com.google.code.gson:gson:2.10.1.
> No cached version of com.google.code.gson:gson:2.10.1 available for offline mode
> Could not find androidx.core:core:1.12.0.
> No cached version of com.google.code.gson:gson:2.10.1 available for offline mode
";
        assert_eq!(
            missing_cached_artifacts(output),
            strings(&[
                "com.google.code.gson:gson:2.10.1",
                "androidx.core:core:1.12.0"
            ])
        );
    }

    #[test]
    fn ignores_could_not_resolve_without_offline_context() {
        let output =
            "> Could not resolve com.example:demo:1.0.\n> Could not find other:thing:2.0.\n";
        assert!(missing_cached_artifacts(output).is_empty());
    }

    #[test]
    fn ignores_non_coordinate_targets() {
        let output = "\
Offline mode is enabled.
> Could not resolve all files for configuration ':app:debugCompileClasspath'.
> Could not resolve project :lib.
";
        assert!(missing_cached_artifacts(output).is_empty());
    }

    #[test]
    fn hint_lists_artifacts_and_is_empty_without_them() {
        let artifacts = strings(&[
            "androidx.core:core:1.12.0",
            "com.google.code.gson:gson:2.10.1",
        ]);
        assert_eq!(
            offline_hint(&artifacts),
            "2 artifact(s) missing from the cache: androidx.core:core:1.12.0, com.google.code.gson:gson:2.10.1. Disable offline mode or download them first."
        );
        assert_eq!(offline_hint(&[]), "");
    }

    #[test]
    fn detects_offline_failure() {
        let offline_failure = "\
> Could not resolve all files for configuration ':app:debugCompileClasspath'.
   > No cached version of androidx.core:core:1.12.0 available for offline mode
";
        assert!(is_offline_failure(offline_failure));

        let offline_resolve = "Offline mode.\n> Could not resolve com.example:demo:1.0.\n";
        assert!(is_offline_failure(offline_resolve));
    }

    #[test]
    fn unrelated_output_is_not_an_offline_failure() {
        assert!(!is_offline_failure("BUILD SUCCESSFUL in 3s\n"));
        assert!(!is_offline_failure(
            "> Could not resolve com.example:demo:1.0.\n"
        ));
    }

    #[test]
    fn rerun_args_force_any_task_to_run_again() {
        let tasks = strings(&[":app:testDebugUnitTest"]);
        assert_eq!(
            rerun_args(&tasks, false),
            strings(&["--rerun-tasks", ":app:testDebugUnitTest"])
        );
        assert_eq!(
            rerun_args(&tasks, true),
            strings(&["--offline", "--rerun-tasks", ":app:testDebugUnitTest"])
        );
    }

    #[test]
    fn rerun_marks_a_previously_up_to_date_task_as_executed() {
        let skipped = "> Task :app:testDebugUnitTest UP-TO-DATE\n";
        assert!(was_up_to_date(skipped, ":app:testDebugUnitTest"));
        assert!(!task_executed(skipped, ":app:testDebugUnitTest"));

        // A rerun drops the marker and prints the task again.
        let fresh = "> Task :app:testDebugUnitTest\n";
        assert!(!was_up_to_date(fresh, ":app:testDebugUnitTest"));
        assert!(task_executed(fresh, ":app:testDebugUnitTest"));

        // Cached and empty tasks did not really re-run.
        assert!(!task_executed("> Task :app:x FROM-CACHE\n", "x"));
        assert!(!task_executed("> Task :app:y NO-SOURCE\n", "y"));
        assert!(!was_up_to_date("", "z"));
    }
}
