//! Cancel a scheduled worker (RS-796).
//!
//! The Background Task Inspector lists WorkManager jobs as `id STATE` lines
//! (`123 ENQUEUED`). Cancelling one is only valid while the job can still run,
//! and the result is read back as a state transition: a queued or running job
//! becomes `CANCELLED`, while a finished job must not be reported as cancelled.
//! This module keeps the parsing, the adb command and the transition check
//! together so the inspector and the tests apply the same rules. Everything is
//! std only and free of crate references, so this file compiles and tests on
//! its own as a crate root.

/// Parse inspector lines into `(worker id, state)` pairs, sorted by id.
///
/// A line is `ID STATE`; the leading pair is all that is needed, so trailing
/// inspector detail after the state is ignored. Lines without an uppercase
/// state token are headers or prose and are skipped rather than turned into
/// fake workers. The sort is stable, keeping dump order for repeated ids.
pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut items: Vec<(String, String)> = text.lines().filter_map(parse_line).collect();
    items.sort_by(|left, right| left.0.cmp(&right.0));
    items
}

/// Whether a worker in `state` can still be cancelled.
///
/// WorkManager only accepts cancellation for work that has not finished:
/// queued work is removed and running work is stopped. Terminal states already
/// have an outcome, so cancelling them would only rewrite history.
pub fn allowed(state: &str) -> bool {
    matches!(state, "ENQUEUED" | "RUNNING")
}

/// adb command that asks the fixture app to cancel `worker` on `serial`.
pub fn cancel_command(serial: &str, worker: &str) -> String {
    format!("adb -s {serial} shell am broadcast -a com.example.CANCEL --es id {worker}")
}

/// The adb command for cancelling `worker`, or why it must not be sent.
///
/// A worker that already finished has an outcome; sending the broadcast would
/// only rewrite history, so the inspector disables the action instead.
pub fn plan(serial: &str, worker: &str, state: &str) -> Result<String, String> {
    if !allowed(state) {
        return Err(format!("worker {worker} is {state}, not cancellable"));
    }
    Ok(cancel_command(serial, worker))
}

/// Check the state read back after a cancel command.
///
/// Returns the transition label on success. `unchanged` is reported as a
/// retryable error (the broadcast may still be in flight) and any other pair
/// as an unexpected transition, so a finished job never counts as cancelled.
pub fn confirm(before: &str, after: &str) -> Result<&'static str, String> {
    match transition(before, after) {
        "cancelled" => Ok("cancelled"),
        "unchanged" => Err(format!(
            "worker still {after}; the cancel broadcast may not have arrived"
        )),
        _ => Err(format!("unexpected {before} -> {after}")),
    }
}

/// Classify the observed WorkManager state change.
///
/// `cancelled` means the cancellation actually took effect for work that was
/// queued or running. Equal states mean the job did not move (the broadcast may
/// not have reached the app yet), and every other pair is unexpected: a
/// finished job must not turn into `CANCELLED`, and a cancelled job must not
/// come back to life.
pub fn transition(before: &str, after: &str) -> &'static str {
    if before == after {
        return "unchanged";
    }
    match (before, after) {
        ("ENQUEUED" | "RUNNING", "CANCELLED") => "cancelled",
        _ => "unexpected",
    }
}

/// One-line overview for the inspector header, e.g.
/// `3 worker(s): 2 enqueued, 1 cancelled`.
pub fn summary(items: &[(String, String)]) -> String {
    let counts = state_counts(items);
    if counts.is_empty() {
        return "0 worker(s)".to_string();
    }

    let parts: Vec<String> = counts
        .iter()
        .map(|(state, count)| format!("{count} {}", state.to_ascii_lowercase()))
        .collect();
    format!("{} worker(s): {}", items.len(), parts.join(", "))
}

/// Count workers per state, in lifecycle order.
fn state_counts(items: &[(String, String)]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (_, state) in items {
        match counts.iter_mut().find(|(known, _)| known == state) {
            Some((_, count)) => *count += 1,
            None => counts.push((state.clone(), 1)),
        }
    }

    // The inspector reads top-down in lifecycle order; unknown states sort
    // last by name so a state from a newer WorkManager stays deterministic.
    counts.sort_by(|left, right| {
        state_order(&left.0)
            .cmp(&state_order(&right.0))
            .then_with(|| left.0.cmp(&right.0))
    });
    counts
}

/// Lifecycle position used to order [`summary`] buckets.
fn state_order(state: &str) -> u8 {
    match state {
        "BLOCKED" => 0,
        "ENQUEUED" => 1,
        "RUNNING" => 2,
        "SUCCEEDED" => 3,
        "FAILED" => 4,
        "CANCELLED" => 5,
        _ => 9,
    }
}

/// Parse one inspector line; `None` when it is not `ID STATE`.
fn parse_line(line: &str) -> Option<(String, String)> {
    let mut parts = line.split_whitespace();
    let id = parts.next()?;
    let state = parts.next()?;
    // States are uppercase Android lifecycle words; this rejects prose such as
    // "WorkManager jobs" while accepting future states like "PAUSED".
    if !is_state(state) {
        return None;
    }
    Some((id.to_string(), state.to_string()))
}

/// Whether a token looks like a WorkManager state: an uppercase word.
fn is_state(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, state: &str) -> (String, String) {
        (id.to_string(), state.to_string())
    }

    #[test]
    fn parses_two_lines_sorted_by_id() {
        let items = parse("124 RUNNING\nnot a job line\n123 ENQUEUED");

        assert_eq!(
            items,
            vec![item("123", "ENQUEUED"), item("124", "RUNNING")]
        );
    }

    #[test]
    fn allowed_only_while_work_can_still_be_cancelled() {
        assert!(allowed("ENQUEUED"));
        assert!(allowed("RUNNING"));
        assert!(!allowed("CANCELLED"));
        assert!(!allowed("SUCCEEDED"));
        assert!(!allowed("FAILED"));
    }

    #[test]
    fn cancel_command_targets_the_fixture_receiver() {
        assert_eq!(
            cancel_command("emulator-5554", "123"),
            "adb -s emulator-5554 shell am broadcast -a com.example.CANCEL --es id 123"
        );
    }

    #[test]
    fn plan_sends_only_for_cancellable_workers() {
        assert_eq!(
            plan("emulator-5554", "123", "ENQUEUED").unwrap(),
            "adb -s emulator-5554 shell am broadcast -a com.example.CANCEL --es id 123"
        );
        assert_eq!(
            plan("emulator-5554", "123", "SUCCEEDED").unwrap_err(),
            "worker 123 is SUCCEEDED, not cancellable"
        );
    }

    #[test]
    fn confirm_accepts_only_the_cancel_transition() {
        assert_eq!(confirm("ENQUEUED", "CANCELLED"), Ok("cancelled"));
        assert_eq!(
            confirm("RUNNING", "RUNNING").unwrap_err(),
            "worker still RUNNING; the cancel broadcast may not have arrived"
        );
        assert_eq!(
            confirm("SUCCEEDED", "CANCELLED").unwrap_err(),
            "unexpected SUCCEEDED -> CANCELLED"
        );
    }

    #[test]
    fn transition_reports_cancelled_unchanged_and_unexpected() {
        assert_eq!(transition("ENQUEUED", "CANCELLED"), "cancelled");
        assert_eq!(transition("RUNNING", "CANCELLED"), "cancelled");
        assert_eq!(transition("CANCELLED", "CANCELLED"), "unchanged");
        assert_eq!(transition("ENQUEUED", "RUNNING"), "unexpected");
        assert_eq!(transition("SUCCEEDED", "CANCELLED"), "unexpected");
    }

    #[test]
    fn summary_counts_states_in_lifecycle_order() {
        let items = vec![
            item("1", "ENQUEUED"),
            item("2", "CANCELLED"),
            item("3", "ENQUEUED"),
        ];

        assert_eq!(summary(&items), "3 worker(s): 2 enqueued, 1 cancelled");
    }

    #[test]
    fn empty_text_has_no_workers() {
        let items = parse("");

        assert!(items.is_empty());
        assert_eq!(summary(&items), "0 worker(s)");
    }
}
