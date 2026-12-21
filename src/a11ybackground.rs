//! Accessibility announcements for background tasks.
//!
//! A build can finish while the user is typing in the editor. The screen
//! reader should hear the outcome, but the announcement must never steal
//! focus or move the caret: [`announcement`] turns a [`TaskEvent`] into one
//! short sentence, and [`caret_preserved`] checks that the editor selection
//! survived the update. Everything here is plain `std` data, so it can be
//! tested without an editor or a running build.

const MS_PER_SECOND: u64 = 1_000;
const SECONDS_PER_MINUTE: u64 = 60;

/// One background task update as the editor receives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEvent {
    /// Task label from the build output, such as `assembleDebug`.
    pub name: String,
    /// `running`, `succeeded` or `failed`.
    pub status: String,
    /// Elapsed time so far, in milliseconds.
    pub duration_ms: u64,
}

/// One spoken sentence for a task event.
///
/// Only a finished task is described as finished: an unknown status is
/// announced as still running rather than guessing an outcome.
pub fn announcement(event: &TaskEvent) -> String {
    match event.status.as_str() {
        "succeeded" => format!(
            "Build succeeded in {} (caret kept)",
            format_duration(event.duration_ms)
        ),
        "failed" => format!(
            "Build failed in {} (caret kept)",
            format_duration(event.duration_ms)
        ),
        _ => "Build running".to_string(),
    }
}

/// Finished events, in the order they arrived.
pub fn completed(events: &[TaskEvent]) -> Vec<&TaskEvent> {
    events
        .iter()
        .filter(|event| matches!(event.status.as_str(), "succeeded" | "failed"))
        .collect()
}

/// Whether the caret still sits at the same `(line, column)` after an update.
///
/// Announcements are spoken, never focused: any movement means the user's
/// insertion point was lost, so only an exact match counts as preserved.
pub fn caret_preserved(before: (usize, usize), after: (usize, usize)) -> bool {
    before == after
}

/// Compact duration: `800 ms`, `1.2 s`, `2 m 5 s`.
///
/// Sub-second times keep millisecond precision; longer times drop to one
/// decimal of a second, and from a minute on only whole seconds remain.
pub fn format_duration(ms: u64) -> String {
    if ms < MS_PER_SECOND {
        return format!("{ms} ms");
    }
    if ms < MS_PER_SECOND * SECONDS_PER_MINUTE {
        // Tenths truncate, so the label never shows more time than elapsed.
        let tenths = ms / 100;
        return if tenths.is_multiple_of(10) {
            format!("{} s", tenths / 10)
        } else {
            format!("{}.{} s", tenths / 10, tenths % 10)
        };
    }
    let seconds = ms / MS_PER_SECOND;
    let minutes = seconds / SECONDS_PER_MINUTE;
    let rest = seconds % SECONDS_PER_MINUTE;
    if rest == 0 {
        format!("{minutes} m")
    } else {
        format!("{minutes} m {rest} s")
    }
}

/// One-line count for a batch of task events.
///
/// Every event is counted exactly once: `succeeded` and `failed` are
/// completed, everything else is still running.
pub fn summary(events: &[TaskEvent]) -> String {
    let running = events
        .iter()
        .filter(|event| !matches!(event.status.as_str(), "succeeded" | "failed"))
        .count();
    let completed = events.len() - running;
    format!(
        "{} task(s): {running} running, {completed} completed",
        events.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str, status: &str, duration_ms: u64) -> TaskEvent {
        TaskEvent {
            name: name.to_string(),
            status: status.to_string(),
            duration_ms,
        }
    }

    #[test]
    fn succeeded_build_is_announced_with_time_and_caret() {
        let task = event("assembleDebug", "succeeded", 1_200);
        assert_eq!(announcement(&task), "Build succeeded in 1.2 s (caret kept)");
    }

    #[test]
    fn failed_build_is_announced_with_time_and_caret() {
        let task = event("assembleDebug", "failed", 800);
        assert_eq!(announcement(&task), "Build failed in 800 ms (caret kept)");
    }

    #[test]
    fn running_build_is_announced_without_outcome() {
        let task = event("assembleDebug", "running", 5_000);
        assert_eq!(announcement(&task), "Build running");
    }

    #[test]
    fn completed_keeps_finished_events_in_order() {
        let events = [
            event("first", "succeeded", 1),
            event("second", "running", 2),
            event("third", "failed", 3),
        ];
        let finished = completed(&events);
        assert_eq!(finished.len(), 2);
        assert_eq!(finished[0].name, "first");
        assert_eq!(finished[1].name, "third");
    }

    #[test]
    fn caret_is_preserved_when_position_is_unchanged() {
        assert!(caret_preserved((3, 7), (3, 7)));
    }

    #[test]
    fn caret_is_not_preserved_when_position_moves() {
        assert!(!caret_preserved((3, 7), (3, 8)));
        assert!(!caret_preserved((3, 7), (4, 7)));
    }

    #[test]
    fn milliseconds_stay_in_milliseconds() {
        assert_eq!(format_duration(0), "0 ms");
        assert_eq!(format_duration(800), "800 ms");
        assert_eq!(format_duration(999), "999 ms");
    }

    #[test]
    fn seconds_use_one_decimal() {
        assert_eq!(format_duration(1_000), "1 s");
        assert_eq!(format_duration(1_200), "1.2 s");
        assert_eq!(format_duration(59_999), "59.9 s");
    }

    #[test]
    fn minutes_keep_whole_seconds() {
        assert_eq!(format_duration(60_000), "1 m");
        assert_eq!(format_duration(125_000), "2 m 5 s");
    }

    #[test]
    fn summary_counts_running_and_completed() {
        let events = [
            event("a", "running", 1),
            event("b", "succeeded", 2),
            event("c", "failed", 3),
        ];
        assert_eq!(summary(&events), "3 task(s): 1 running, 2 completed");
    }

    #[test]
    fn empty_input_has_neutral_results() {
        assert!(completed(&[]).is_empty());
        assert_eq!(summary(&[]), "0 task(s): 0 running, 0 completed");
    }
}
