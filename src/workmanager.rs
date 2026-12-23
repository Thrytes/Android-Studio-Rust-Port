//! Observes WorkManager jobs and their dependency chains.
//!
//! The Background Task Inspector receives WorkManager's state as plain text,
//! one job per line (`ENQUEUED 123 com.app.SyncWorker (chain 45)`). This module
//! parses that text into jobs, orders them by lifecycle state, and exposes the
//! chain relations the inspector draws as a dependency tree. Everything here
//! is pure data handling so the UI and the tests share the same rules.

/// One WorkManager job as reported by the inspector dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// WorkManager's job id (`123`).
    pub id: String,
    /// Worker class that runs the job (`com.app.SyncWorker`).
    pub worker: String,
    /// Lifecycle state, uppercase (`ENQUEUED`, `RUNNING`, ...).
    pub state: String,
    /// Chain id when the job belongs to a dependency chain.
    pub chain: Option<String>,
}

/// Lifecycle position used for ordering; lower runs earlier.
///
/// Unknown states sort last so a state added by a newer WorkManager version
/// stays visible at the end instead of silently jumping into the middle.
pub fn state_order(state: &str) -> u8 {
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

/// Parse a WorkManager dump, one job per line.
///
/// A line is `STATE ID WORKER` plus an optional `(chain N)` annotation. Lines
/// that do not fit that shape are skipped: the dump may contain headers or
/// notes, and dropping them is better than inventing jobs. A job is usually
/// logged several times as it changes state, so the latest line for an id wins;
/// the id keeps its first position so the list does not reshuffle.
pub fn parse(text: &str) -> Vec<Job> {
    let mut jobs: Vec<Job> = Vec::new();

    for line in text.lines() {
        let Some(job) = parse_line(line) else {
            continue;
        };
        match jobs.iter_mut().find(|existing| existing.id == job.id) {
            // Replace in place: the newest line carries the current state, but
            // moving the job to the end would make rows jump on every update.
            Some(existing) => *existing = job,
            None => jobs.push(job),
        }
    }

    jobs
}

/// Jobs currently executing.
pub fn running(jobs: &[Job]) -> Vec<&Job> {
    jobs.iter().filter(|job| job.state == "RUNNING").collect()
}

/// Jobs of one chain, ordered by lifecycle state then id.
pub fn chain<'a>(jobs: &'a [Job], chain_id: &str) -> Vec<&'a Job> {
    chain_sorted(jobs, chain_id)
}

/// Jobs waiting on an earlier job in their chain.
pub fn blocked(jobs: &[Job]) -> Vec<&Job> {
    jobs.iter().filter(|job| job.state == "BLOCKED").collect()
}

/// Whether a job reached a terminal state.
pub fn is_finished(job: &Job) -> bool {
    matches!(job.state.as_str(), "SUCCEEDED" | "FAILED" | "CANCELLED")
}

/// Jobs that are still part of the live queue (not finished).
pub fn active(jobs: &[Job]) -> Vec<&Job> {
    jobs.iter().filter(|job| !is_finished(job)).collect()
}

/// One state transition observed between two dumps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Job id.
    pub id: String,
    /// Previous state, or `NEW` for a job seen for the first time.
    pub from: String,
    /// Current state.
    pub to: String,
}

impl Change {
    /// One-line text for the inspector's update list.
    pub fn summary(&self) -> String {
        format!("{} {} -> {}", self.id, self.from, self.to)
    }
}

/// Transitions between two dumps of the same queue.
///
/// Only jobs present in `current` are reported: WorkManager prunes finished
/// jobs, so a vanished id is not a state change. A job seen for the first time
/// starts from `NEW`. Order follows the current dump's lifecycle order, so the
/// update list is stable while several jobs change at once.
pub fn changes(previous: &[Job], current: &[Job]) -> Vec<Change> {
    let mut changes: Vec<Change> = current
        .iter()
        .filter_map(|job| {
            let from = previous
                .iter()
                .find(|known| known.id == job.id)
                .map(|known| known.state.clone())
                .unwrap_or_else(|| "NEW".to_string());
            (from != job.state).then(|| Change {
                id: job.id.clone(),
                from,
                to: job.state.clone(),
            })
        })
        .collect();
    changes.sort_by(|a, b| {
        state_order(&a.to)
            .cmp(&state_order(&b.to))
            .then_with(|| a.id.cmp(&b.id))
    });
    changes
}

/// Number of jobs per state, sorted by lifecycle order.
///
/// Only states that occur are returned; unknown states tie-break by name so
/// the result is deterministic.
pub fn state_counts(jobs: &[Job]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();

    for job in jobs {
        match counts.iter_mut().find(|(state, _)| state == &job.state) {
            Some((_, count)) => *count += 1,
            None => counts.push((job.state.clone(), 1)),
        }
    }

    counts.sort_by(|a, b| {
        state_order(&a.0)
            .cmp(&state_order(&b.0))
            .then_with(|| a.0.cmp(&b.0))
    });
    counts
}

/// One-line overview for the inspector header, e.g.
/// `5 job(s): 2 enqueued, 1 running, 1 succeeded, 1 failed`.
pub fn summary(jobs: &[Job]) -> String {
    let counts = state_counts(jobs);
    if counts.is_empty() {
        return format!("{} job(s)", jobs.len());
    }

    let parts: Vec<String> = counts
        .iter()
        .map(|(state, count)| format!("{} {}", count, state.to_lowercase()))
        .collect();
    format!("{} job(s): {}", jobs.len(), parts.join(", "))
}

/// Other jobs in the same chain that come after `id`.
///
/// Order follows [`chain`], so "after" means later in the chain's lifecycle
/// order - the work that depends on the given job.
pub fn dependents<'a>(jobs: &'a [Job], id: &str) -> Vec<&'a Job> {
    let Some(job) = jobs.iter().find(|job| job.id == id) else {
        return Vec::new();
    };
    let Some(chain_id) = job.chain.as_deref() else {
        return Vec::new();
    };

    let ordered = chain_sorted(jobs, chain_id);
    match ordered.iter().position(|job| job.id == id) {
        Some(position) => ordered.into_iter().skip(position + 1).collect(),
        None => Vec::new(),
    }
}

/// Parse one dump line; `None` when it is not a job line.
fn parse_line(line: &str) -> Option<Job> {
    let mut parts = line.split_whitespace();
    let state = parts.next()?;
    if !is_state(state) {
        return None;
    }
    let id = parts.next()?;
    let worker = parts.next()?;

    let rest = parts.collect::<Vec<_>>().join(" ");
    let chain = if rest.is_empty() {
        None
    } else {
        // Only the chain annotation may follow the worker; anything else means
        // this is prose, not a job line.
        let inner = rest.strip_prefix("(chain ")?.strip_suffix(')')?;
        Some(inner.trim().to_string())
    };

    Some(Job {
        id: id.to_string(),
        worker: worker.to_string(),
        state: state.to_string(),
        chain,
    })
}

/// Whether a token looks like a lifecycle state: an uppercase word.
fn is_state(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| c.is_ascii_uppercase() || c == '_')
}

/// Shared ordering for [`chain`] and [`dependents`].
fn chain_sorted<'a>(jobs: &'a [Job], chain_id: &str) -> Vec<&'a Job> {
    let mut jobs: Vec<&Job> = jobs
        .iter()
        .filter(|job| job.chain.as_deref() == Some(chain_id))
        .collect();
    jobs.sort_by(|a, b| {
        state_order(&a.state)
            .cmp(&state_order(&b.state))
            .then_with(|| a.id.cmp(&b.id))
    });
    jobs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, state: &str, chain: Option<&str>) -> Job {
        Job {
            id: id.to_string(),
            worker: format!("com.app.Worker{id}"),
            state: state.to_string(),
            chain: chain.map(str::to_string),
        }
    }

    #[test]
    fn parses_two_lines() {
        let jobs = parse(
            "ENQUEUED 123 com.app.SyncWorker (chain 45)\n\
             RUNNING 124 com.app.UploadWorker",
        );

        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].state, "ENQUEUED");
        assert_eq!(jobs[0].id, "123");
        assert_eq!(jobs[0].worker, "com.app.SyncWorker");
        assert_eq!(jobs[0].chain.as_deref(), Some("45"));
        assert_eq!(jobs[1].state, "RUNNING");
        assert_eq!(jobs[1].id, "124");
        assert_eq!(jobs[1].chain, None);
    }

    #[test]
    fn parses_chain_annotation() {
        let jobs = parse("CANCELLED 9 com.app.CleanupWorker (chain 7)");

        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].chain.as_deref(), Some("7"));
    }

    #[test]
    fn dedupe_keeps_latest_state() {
        let jobs = parse(
            "ENQUEUED 123 com.app.SyncWorker\n\
             RUNNING 123 com.app.SyncWorker",
        );

        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].state, "RUNNING");
    }

    #[test]
    fn unknown_lines_are_skipped() {
        let jobs = parse(
            "not a job line\n\
             ENQUEUED\n\
             lowercase 1 com.app.X\n\
             ENQUEUED 5 com.app.Y (not a chain)",
        );

        assert!(jobs.is_empty());
    }

    #[test]
    fn state_order_follows_lifecycle() {
        assert_eq!(state_order("BLOCKED"), 0);
        assert_eq!(state_order("ENQUEUED"), 1);
        assert_eq!(state_order("RUNNING"), 2);
        assert_eq!(state_order("SUCCEEDED"), 3);
        assert_eq!(state_order("FAILED"), 4);
        assert_eq!(state_order("CANCELLED"), 5);
        assert_eq!(state_order("PAUSED"), 9);
    }

    #[test]
    fn running_filters_running_jobs() {
        let jobs = vec![
            job("1", "RUNNING", None),
            job("2", "ENQUEUED", None),
            job("3", "RUNNING", None),
        ];

        let ids: Vec<&str> = running(&jobs).iter().map(|job| job.id.as_str()).collect();
        assert_eq!(ids, vec!["1", "3"]);
    }

    #[test]
    fn chain_sorts_by_state_then_id() {
        let jobs = vec![
            job("30", "SUCCEEDED", Some("7")),
            job("11", "ENQUEUED", Some("7")),
            job("20", "RUNNING", Some("7")),
            job("10", "ENQUEUED", Some("7")),
            job("99", "RUNNING", Some("8")),
        ];

        let ids: Vec<&str> = chain(&jobs, "7")
            .iter()
            .map(|job| job.id.as_str())
            .collect();
        assert_eq!(ids, vec!["10", "11", "20", "30"]);
    }

    #[test]
    fn blocked_filters_blocked_jobs() {
        let jobs = vec![
            job("1", "BLOCKED", None),
            job("2", "RUNNING", None),
            job("3", "BLOCKED", Some("7")),
        ];

        let ids: Vec<&str> = blocked(&jobs).iter().map(|job| job.id.as_str()).collect();
        assert_eq!(ids, vec!["1", "3"]);
    }

    #[test]
    fn state_counts_sorted_by_state_order() {
        let jobs = vec![
            job("1", "RUNNING", None),
            job("2", "ENQUEUED", None),
            job("3", "RUNNING", None),
            job("4", "PAUSED", None),
        ];

        assert_eq!(
            state_counts(&jobs),
            vec![
                ("ENQUEUED".to_string(), 1),
                ("RUNNING".to_string(), 2),
                ("PAUSED".to_string(), 1),
            ]
        );
    }

    #[test]
    fn summary_lists_non_zero_counts() {
        let jobs = vec![
            job("1", "ENQUEUED", None),
            job("2", "ENQUEUED", None),
            job("3", "RUNNING", None),
            job("4", "SUCCEEDED", None),
            job("5", "FAILED", None),
        ];

        assert_eq!(
            summary(&jobs),
            "5 job(s): 2 enqueued, 1 running, 1 succeeded, 1 failed"
        );
        assert_eq!(summary(&[]), "0 job(s)");
    }

    #[test]
    fn dependents_follow_the_given_job() {
        let jobs = vec![
            job("12", "SUCCEEDED", Some("7")),
            job("10", "ENQUEUED", Some("7")),
            job("11", "RUNNING", Some("7")),
            job("20", "RUNNING", Some("8")),
        ];

        let ids: Vec<&str> = dependents(&jobs, "10")
            .iter()
            .map(|job| job.id.as_str())
            .collect();
        assert_eq!(ids, vec!["11", "12"]);
        assert!(dependents(&jobs, "12").is_empty());
        assert!(dependents(&jobs, "99").is_empty());
        assert!(dependents(&jobs, "20").is_empty());
    }

    #[test]
    fn empty_input_is_empty() {
        let jobs = parse("");

        assert!(jobs.is_empty());
        assert!(running(&jobs).is_empty());
        assert!(blocked(&jobs).is_empty());
        assert!(state_counts(&jobs).is_empty());
    }

    #[test]
    fn changes_report_state_transitions_and_arrivals() {
        let previous = parse(
            "ENQUEUED 1 com.app.A\n\
             RUNNING 2 com.app.B\n\
             RUNNING 3 com.app.C",
        );
        let current = parse(
            "RUNNING 1 com.app.A\n\
             SUCCEEDED 2 com.app.B\n\
             ENQUEUED 4 com.app.D",
        );

        let transitions = changes(&previous, &current);
        // Job 3 vanished (pruned), so it is not a change. Sorted by the new
        // state's lifecycle order, then id.
        assert_eq!(
            transitions,
            vec![
                Change {
                    id: "4".to_string(),
                    from: "NEW".to_string(),
                    to: "ENQUEUED".to_string(),
                },
                Change {
                    id: "1".to_string(),
                    from: "ENQUEUED".to_string(),
                    to: "RUNNING".to_string(),
                },
                Change {
                    id: "2".to_string(),
                    from: "RUNNING".to_string(),
                    to: "SUCCEEDED".to_string(),
                },
            ]
        );
        assert_eq!(transitions[0].summary(), "4 NEW -> ENQUEUED");
        assert!(changes(&current, &current).is_empty());
    }

    #[test]
    fn finished_jobs_leave_the_active_list() {
        let jobs = vec![
            job("1", "RUNNING", None),
            job("2", "SUCCEEDED", None),
            job("3", "BLOCKED", None),
            job("4", "FAILED", None),
        ];
        let ids: Vec<&str> = active(&jobs).iter().map(|job| job.id.as_str()).collect();
        assert_eq!(ids, vec!["1", "3"]);
        assert!(is_finished(&jobs[1]));
        assert!(!is_finished(&jobs[0]));
    }
}
