//! Inspects one worker's state: status, run attempts and scheduling details.
//!
//! The Background Task Inspector prints a worker per line
//! (`123 com.app.SyncWorker FAILED attempt=3 next=120000 constraints=battery,network`).
//! This module turns that dump into [`WorkerState`] values and derives the
//! scheduling line and header counts the inspector shows. Everything here is
//! pure data handling, so the UI and the tests share the same rules.

/// First retry delay; every further attempt doubles it.
const BASE_DELAY_MS: u64 = 30_000;

/// Five hours: retries never wait longer than this.
const MAX_DELAY_MS: u64 = 18_000_000;

/// Display order of the [`summary`] buckets.
const SUMMARY_ORDER: [&str; 7] = [
    "running",
    "ready",
    "retrying",
    "succeeded",
    "failed",
    "cancelled",
    "other",
];

/// One worker as reported by the inspector dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerState {
    /// WorkManager's job id (`123`).
    pub id: String,
    /// Worker class that runs the job (`com.app.SyncWorker`).
    pub worker: String,
    /// Current lifecycle status, uppercase (`FAILED`, `RUNNING`, ...).
    pub status: String,
    /// How many times the worker has run so far.
    pub run_attempt: u32,
    /// Milliseconds until the next scheduled run, when one is planned.
    pub next_run_ms: Option<u64>,
    /// Named constraints the job waits on (`battery`, `network`, ...).
    pub constraints: Vec<String>,
}

/// Parse a worker dump, one worker per line.
///
/// The first three tokens are always `id worker status`; the remaining tokens
/// are `key=value` fields (`attempt=`, `next=`, `constraints=`) in any order and
/// may be missing. Malformed field values are ignored rather than dropping the
/// whole line. A worker is usually logged several times as it changes state, so
/// the latest line for an id wins; the id keeps its first position so rows do
/// not reshuffle.
pub fn parse(text: &str) -> Vec<WorkerState> {
    let mut states: Vec<WorkerState> = Vec::new();

    for line in text.lines() {
        let Some(state) = parse_line(line) else {
            continue;
        };
        match states.iter_mut().find(|existing| existing.id == state.id) {
            // The newest line is the current snapshot; replacing in place keeps
            // the row order stable while updating every field at once.
            Some(existing) => *existing = state,
            None => states.push(state),
        }
    }

    states
}

/// Delay before the next run after `attempt` failed runs: 30 s, doubled per
/// attempt, capped at five hours.
///
/// Attempt 1 is the first retry and gets the base delay; attempt 0 (no attempt
/// recorded yet) also gets the base.
pub fn backoff(attempt: u32) -> u64 {
    // Saturating shift and multiply: absurd attempt counts must clamp to the
    // cap instead of overflowing.
    let doublings = attempt.saturating_sub(1).min(63);
    BASE_DELAY_MS
        .saturating_mul(1u64 << doublings)
        .min(MAX_DELAY_MS)
}

/// Scheduling line for one worker, e.g. `retry in 120s (attempt 3)`.
///
/// Running and queued workers get fixed words. For every other status a known
/// next run means a retry; without one the worker is finished and the status
/// is echoed so the inspector still shows why.
pub fn scheduling(state: &WorkerState) -> String {
    match phase(state) {
        Phase::Running => "running".to_string(),
        Phase::Ready => "ready".to_string(),
        Phase::Retrying => {
            // Retrying is only chosen when a next run is known.
            let seconds = state.next_run_ms.map_or(0, |ms| ms / 1000);
            format!("retry in {seconds}s (attempt {})", state.run_attempt)
        }
        Phase::Finished => format!("finished ({})", state.status),
    }
}

/// Constraints of `state` that `available` does not satisfy, in declaration
/// order.
pub fn unsatisfied<'a>(state: &'a WorkerState, available: &[&str]) -> Vec<&'a str> {
    state
        .constraints
        .iter()
        .map(String::as_str)
        .filter(|constraint| !available.contains(constraint))
        .collect()
}

/// One-line overview for the inspector header, e.g.
/// `3 worker(s): 1 running, 1 retrying, 1 failed`.
pub fn summary(states: &[WorkerState]) -> String {
    if states.is_empty() {
        return "0 worker(s)".to_string();
    }

    let parts: Vec<String> = SUMMARY_ORDER
        .iter()
        .filter_map(|kind| {
            let count = states
                .iter()
                .filter(|state| bucket(state) == *kind)
                .count();
            (count > 0).then(|| format!("{count} {kind}"))
        })
        .collect();
    format!("{} worker(s): {}", states.len(), parts.join(", "))
}

/// Total run attempts across `states`.
pub fn attempts(states: &[WorkerState]) -> u32 {
    // Attempt counters come from a dump; saturate so a corrupt value cannot
    // panic a debug build.
    states
        .iter()
        .fold(0, |total, state| total.saturating_add(state.run_attempt))
}

/// The worker with this id, or the first whose class ends in `.<name>`.
///
/// The suffix rule lets the panel select `com.app.SyncWorker` from `SyncWorker`
/// when only the short class name is shown.
pub fn find<'a>(states: &'a [WorkerState], id: &str) -> Option<&'a WorkerState> {
    states
        .iter()
        .find(|state| state.id == id)
        .or_else(|| {
            let suffix = format!(".{id}");
            states.iter().find(|state| state.worker.ends_with(&suffix))
        })
}

/// Rows of the worker details panel, in display order.
///
/// Constraints the environment already satisfies are left out; when one is
/// missing it is listed under `waiting on` so the panel explains why the
/// worker is not running.
pub fn detail_rows(state: &WorkerState, available: &[&str]) -> Vec<(String, String)> {
    let mut rows = vec![
        ("worker".to_string(), state.worker.clone()),
        ("status".to_string(), state.status.clone()),
        ("attempt".to_string(), state.run_attempt.to_string()),
        ("schedule".to_string(), scheduling(state)),
    ];
    if let Some(ms) = state.next_run_ms {
        rows.push(("next run".to_string(), format!("{}s", ms / 1000)));
    }
    let waiting = unsatisfied(state, available);
    if !waiting.is_empty() {
        rows.push(("waiting on".to_string(), waiting.join(", ")));
    }
    rows
}

/// What the inspector shows for a worker, shared by [`scheduling`] and
/// [`summary`] so both agree on the retry rule.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Ready,
    Retrying,
    Finished,
}

/// Classify one worker. Queued and running win over a scheduled next run;
/// anything else with a next run is retrying, and the rest is finished.
fn phase(state: &WorkerState) -> Phase {
    match state.status.as_str() {
        "RUNNING" => Phase::Running,
        "ENQUEUED" => Phase::Ready,
        _ if state.next_run_ms.is_some() => Phase::Retrying,
        _ => Phase::Finished,
    }
}

/// Summary bucket for one worker; terminal states keep their name.
fn bucket(state: &WorkerState) -> &'static str {
    match phase(state) {
        Phase::Running => "running",
        Phase::Ready => "ready",
        Phase::Retrying => "retrying",
        Phase::Finished => match state.status.as_str() {
            "SUCCEEDED" => "succeeded",
            "CANCELLED" => "cancelled",
            "FAILED" => "failed",
            _ => "other",
        },
    }
}

/// Parse one dump line; `None` when it is not a worker line.
fn parse_line(line: &str) -> Option<WorkerState> {
    let mut tokens = line.split_whitespace();
    let id = tokens.next()?;
    let worker = tokens.next()?;
    let status = tokens.next()?;
    // Headers and prose share the dump with real lines; a status is always an
    // uppercase word, so anything else is skipped.
    if !is_status(status) {
        return None;
    }

    let mut state = WorkerState {
        id: id.to_string(),
        worker: worker.to_string(),
        status: status.to_string(),
        run_attempt: 0,
        next_run_ms: None,
        constraints: Vec::new(),
    };

    for token in tokens {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "attempt" => {
                if let Ok(attempt) = value.parse() {
                    state.run_attempt = attempt;
                }
            }
            "next" => {
                if let Ok(ms) = value.parse() {
                    state.next_run_ms = Some(ms);
                }
            }
            "constraints" => {
                state.constraints = value
                    .split(',')
                    .map(str::trim)
                    .filter(|constraint| !constraint.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            // Unknown fields belong to newer dumps; ignoring them keeps this
            // parser forward compatible.
            _ => {}
        }
    }

    Some(state)
}

/// Whether a token looks like a lifecycle status: an uppercase word.
fn is_status(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_uppercase() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(
        id: &str,
        status: &str,
        attempt: u32,
        next: Option<u64>,
        constraints: &[&str],
    ) -> WorkerState {
        WorkerState {
            id: id.to_string(),
            worker: format!("com.app.Worker{id}"),
            status: status.to_string(),
            run_attempt: attempt,
            next_run_ms: next,
            constraints: constraints.iter().map(|c| c.to_string()).collect(),
        }
    }

    #[test]
    fn parses_full_line() {
        let states = parse(
            "123 com.app.SyncWorker FAILED attempt=3 next=120000 \
             constraints=battery,network",
        );

        assert_eq!(states.len(), 1);
        let state = &states[0];
        assert_eq!(state.id, "123");
        assert_eq!(state.worker, "com.app.SyncWorker");
        assert_eq!(state.status, "FAILED");
        assert_eq!(state.run_attempt, 3);
        assert_eq!(state.next_run_ms, Some(120_000));
        assert_eq!(
            state.constraints,
            vec!["battery".to_string(), "network".to_string()]
        );
    }

    #[test]
    fn parses_minimal_line() {
        let states = parse("7 com.app.CleanupWorker ENQUEUED");

        assert_eq!(states.len(), 1);
        assert_eq!(states[0].id, "7");
        assert_eq!(states[0].worker, "com.app.CleanupWorker");
        assert_eq!(states[0].status, "ENQUEUED");
        assert_eq!(states[0].run_attempt, 0);
        assert_eq!(states[0].next_run_ms, None);
        assert!(states[0].constraints.is_empty());
    }

    #[test]
    fn fields_may_come_in_any_order() {
        let first = parse("1 com.app.W FAILED next=5000 constraints=wifi attempt=2");
        let second = parse("1 com.app.W FAILED attempt=2 constraints=wifi next=5000");

        assert_eq!(first, second);
        assert_eq!(first[0].run_attempt, 2);
        assert_eq!(first[0].next_run_ms, Some(5000));
        assert_eq!(first[0].constraints, vec!["wifi".to_string()]);
    }

    #[test]
    fn malformed_fields_are_ignored() {
        let states = parse("1 com.app.W FAILED attempt=x next=oops constraints=");

        assert_eq!(states.len(), 1);
        assert_eq!(states[0].run_attempt, 0);
        assert_eq!(states[0].next_run_ms, None);
        assert!(states[0].constraints.is_empty());
    }

    #[test]
    fn dedupe_keeps_latest_status() {
        let states = parse(
            "1 com.app.SyncWorker ENQUEUED attempt=1\n\
             2 com.app.UploadWorker RUNNING\n\
             1 com.app.SyncWorker FAILED attempt=2 next=60000",
        );

        assert_eq!(states.len(), 2);
        // The first id keeps its position but carries the newest snapshot.
        assert_eq!(states[0].id, "1");
        assert_eq!(states[0].status, "FAILED");
        assert_eq!(states[0].run_attempt, 2);
        assert_eq!(states[0].next_run_ms, Some(60_000));
        assert_eq!(states[1].id, "2");
        assert_eq!(states[1].status, "RUNNING");
    }

    #[test]
    fn backoff_doubles_and_caps() {
        assert_eq!(backoff(0), 30_000);
        assert_eq!(backoff(1), 30_000);
        assert_eq!(backoff(2), 60_000);
        assert_eq!(backoff(3), 120_000);
        assert_eq!(backoff(10), 15_360_000);
        assert_eq!(backoff(11), 18_000_000);
        assert_eq!(backoff(u32::MAX), 18_000_000);
    }

    #[test]
    fn scheduling_reports_retry_ready_running_and_finished() {
        assert_eq!(
            scheduling(&state("1", "FAILED", 3, Some(120_000), &[])),
            "retry in 120s (attempt 3)"
        );
        assert_eq!(
            scheduling(&state("2", "ENQUEUED", 0, None, &[])),
            "ready"
        );
        assert_eq!(scheduling(&state("3", "RUNNING", 0, None, &[])), "running");
        assert_eq!(
            scheduling(&state("4", "SUCCEEDED", 1, None, &[])),
            "finished (SUCCEEDED)"
        );
        assert_eq!(
            scheduling(&state("5", "FAILED", 1, None, &[])),
            "finished (FAILED)"
        );
    }

    #[test]
    fn unsatisfied_lists_missing_constraints() {
        let worker = state(
            "1",
            "ENQUEUED",
            0,
            None,
            &["battery", "network", "wifi"],
        );

        assert_eq!(unsatisfied(&worker, &["wifi", "network"]), vec!["battery"]);
        assert!(unsatisfied(&worker, &["battery", "network", "wifi"]).is_empty());
    }

    #[test]
    fn summary_counts_workers() {
        let states = vec![
            state("1", "RUNNING", 0, None, &[]),
            state("2", "FAILED", 2, Some(60_000), &[]),
            state("3", "FAILED", 1, None, &[]),
        ];

        assert_eq!(
            summary(&states),
            "3 worker(s): 1 running, 1 retrying, 1 failed"
        );
    }

    #[test]
    fn summary_orders_ready_before_succeeded() {
        let states = vec![
            state("1", "SUCCEEDED", 1, None, &[]),
            state("2", "ENQUEUED", 0, None, &[]),
        ];

        assert_eq!(summary(&states), "2 worker(s): 1 ready, 1 succeeded");
    }

    #[test]
    fn attempts_sums_run_attempts() {
        let states = vec![
            state("1", "FAILED", 2, None, &[]),
            state("2", "RUNNING", 3, None, &[]),
        ];

        assert_eq!(attempts(&states), 5);
        assert_eq!(attempts(&[]), 0);
    }

    #[test]
    fn empty_input_is_empty() {
        let states = parse("");

        assert!(states.is_empty());
        assert_eq!(summary(&states), "0 worker(s)");
        assert_eq!(attempts(&states), 0);
        assert!(unsatisfied(&state("1", "ENQUEUED", 0, None, &[]), &[]).is_empty());
    }

    #[test]
    fn find_uses_id_then_worker_suffix() {
        let states = parse(
            "1 com.app.SyncWorker RUNNING\n\
             2 com.app.UploadWorker FAILED attempt=2",
        );
        assert_eq!(find(&states, "2").unwrap().worker, "com.app.UploadWorker");
        assert_eq!(find(&states, "SyncWorker").unwrap().id, "1");
        assert!(find(&states, "MissingWorker").is_none());
    }

    #[test]
    fn detail_rows_explain_a_waiting_worker() {
        let worker = state(
            "1",
            "ENQUEUED",
            0,
            Some(120_000),
            &["battery", "network"],
        );
        assert_eq!(
            detail_rows(&worker, &["network"]),
            vec![
                ("worker".to_string(), "com.app.Worker1".to_string()),
                ("status".to_string(), "ENQUEUED".to_string()),
                ("attempt".to_string(), "0".to_string()),
                ("schedule".to_string(), "ready".to_string()),
                ("next run".to_string(), "120s".to_string()),
                ("waiting on".to_string(), "battery".to_string()),
            ]
        );
        // All constraints satisfied: the row is omitted.
        assert!(!detail_rows(&worker, &["battery", "network"])
            .iter()
            .any(|(name, _)| name == "waiting on"));
    }
}
