//! Scheduler latency: how long a runnable thread waited for a CPU.
//!
//! A trace is one slice per line:
//!
//! ```text
//! audio runnable ts=100 dur=50
//! audio running ts=220 dur=30
//! ```
//!
//! A `runnable` slice marks when a thread became runnable; the next `running`
//! slice on the same thread marks when a CPU actually scheduled it. The gap
//! between the two timestamps is the latency [`analyze`] reports, while
//! [`total_runnable`] sums how long threads sat waiting in total.
//!
//! Malformed lines are skipped rather than guessed at, and timestamps are
//! plain microseconds, so every result stays an integer `u64`.

/// One scheduler slice from a trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    /// Thread name, e.g. `audio`.
    pub thread: String,
    /// `runnable` (waiting for a CPU) or `running` (on a CPU).
    pub kind: String,
    /// Slice start timestamp in microseconds.
    pub ts: u64,
    /// Slice duration in microseconds.
    pub dur: u64,
}

/// Parse slices from `text`, sorted by thread then timestamp.
///
/// Each line is `<thread> <kind> ts=<u64> dur=<u64>`. Blank lines, unknown
/// kinds, and lines with a missing or non-numeric `ts`/`dur` are skipped.
pub fn parse(text: &str) -> Vec<Slice> {
    let mut slices = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(thread), Some(kind)) = (fields.next(), fields.next()) else {
            continue;
        };
        // Why: later stages only understand these two states; keeping an
        // unknown kind would make pairing silently wrong instead of skipped.
        if kind != "runnable" && kind != "running" {
            continue;
        }
        let mut ts = None;
        let mut dur = None;
        for field in fields {
            if let Some(value) = field.strip_prefix("ts=") {
                ts = value.parse::<u64>().ok();
            } else if let Some(value) = field.strip_prefix("dur=") {
                dur = value.parse::<u64>().ok();
            }
        }
        let (Some(ts), Some(dur)) = (ts, dur) else {
            continue;
        };
        slices.push(Slice {
            thread: thread.to_string(),
            kind: kind.to_string(),
            ts,
            dur,
        });
    }

    // Why: pairing walks one thread in timestamp order, so grouping here means
    // every later function consumes the parse output as-is.
    slices.sort_by(|a, b| a.thread.cmp(&b.thread).then_with(|| a.ts.cmp(&b.ts)));
    slices
}

/// Wait from `runnable` to `running`, or `None` when the two slices cannot pair.
///
/// They must be on the same thread, and the running slice must not predate the
/// runnable one. A running slice at the same timestamp gives a zero latency:
/// the thread was scheduled the instant it became runnable.
pub fn latency(runnable: &Slice, running: &Slice) -> Option<u64> {
    if runnable.thread != running.thread || running.ts < runnable.ts {
        return None;
    }
    Some(running.ts - runnable.ts)
}

/// One latency per runnable/running pair, sorted by thread then latency.
///
/// Slices are walked per thread in timestamp order: a `runnable` opens a wait,
/// the next `running` closes it. A running slice with no wait open is ignored,
/// and a wait still open at the end of a thread produces nothing.
pub fn analyze(slices: &[Slice]) -> Vec<(String, u64)> {
    let mut sorted: Vec<&Slice> = slices.iter().collect();
    // Why: at an equal timestamp the wake and the switch can share a tick;
    // ordering runnable first keeps that zero-wait pair instead of losing it.
    sorted.sort_by(|a, b| {
        a.thread
            .cmp(&b.thread)
            .then_with(|| a.ts.cmp(&b.ts))
            .then_with(|| kind_order(&a.kind).cmp(&kind_order(&b.kind)))
    });

    let mut pairs = Vec::new();
    let mut pending: Option<&Slice> = None;
    let mut current_thread: Option<&str> = None;
    for slice in sorted {
        // Why: a thread boundary must drop an unmatched wait, otherwise it
        // would be paired with an unrelated thread's running slice.
        if current_thread != Some(slice.thread.as_str()) {
            current_thread = Some(slice.thread.as_str());
            pending = None;
        }
        match slice.kind.as_str() {
            "runnable" => {
                // Why: the wait started when the thread first became runnable;
                // a second runnable slice is a re-wake and must not reset it.
                if pending.is_none() {
                    pending = Some(slice);
                }
            }
            "running" => {
                if let Some(runnable) = pending.take() {
                    if let Some(wait) = latency(runnable, slice) {
                        pairs.push((slice.thread.clone(), wait));
                    }
                }
            }
            _ => {}
        }
    }

    pairs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    pairs
}

/// The `limit` longest latencies, descending.
///
/// Ties are ordered by thread name so the output is deterministic.
pub fn worst(slices: &[Slice], limit: usize) -> Vec<(String, u64)> {
    let mut pairs = analyze(slices);
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    pairs.truncate(limit);
    pairs
}

/// Total time threads spent runnable (waiting for a CPU), in microseconds.
///
/// Saturating addition keeps a corrupted trace from overflowing.
pub fn total_runnable(slices: &[Slice]) -> u64 {
    slices
        .iter()
        .filter(|slice| slice.kind == "runnable")
        .fold(0u64, |sum, slice| sum.saturating_add(slice.dur))
}

/// One-line overview, e.g. `2 thread(s), 3 pair(s), worst 120 us`.
///
/// Threads are counted across all slices, pairs and the worst latency come
/// from [`analyze`]. Empty input reports zeros.
pub fn summary(slices: &[Slice]) -> String {
    let mut threads: Vec<&str> = slices.iter().map(|slice| slice.thread.as_str()).collect();
    threads.sort();
    threads.dedup();

    let pairs = analyze(slices);
    let max = pairs.iter().map(|(_, wait)| *wait).max().unwrap_or(0);
    format!(
        "{} thread(s), {} pair(s), worst {} us",
        threads.len(),
        pairs.len(),
        max
    )
}

/// Sort rank used only to break timestamp ties in [`analyze`].
fn kind_order(kind: &str) -> u8 {
    match kind {
        "runnable" => 0,
        "running" => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(thread: &str, kind: &str, ts: u64, dur: u64) -> Slice {
        Slice {
            thread: thread.to_string(),
            kind: kind.to_string(),
            ts,
            dur,
        }
    }

    #[test]
    fn parse_keeps_slices_sorted_by_thread_then_ts() {
        let parsed = parse(
            "audio running ts=220 dur=30\n\
             audio runnable ts=100 dur=50\n\
             binder runnable ts=10 dur=5\n",
        );
        assert_eq!(
            parsed,
            vec![
                slice("audio", "runnable", 100, 50),
                slice("audio", "running", 220, 30),
                slice("binder", "runnable", 10, 5),
            ]
        );
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let parsed =
            parse("audio runnable ts=x dur=5\naudio sleeping ts=1 dur=2\naudio running dur=3\n\n");
        assert!(parsed.is_empty());
    }

    #[test]
    fn latency_measures_wait_until_running() {
        assert_eq!(
            latency(
                &slice("audio", "runnable", 100, 50),
                &slice("audio", "running", 220, 30)
            ),
            Some(120)
        );
        // Same timestamp still pairs: the CPU was granted immediately.
        assert_eq!(
            latency(
                &slice("audio", "runnable", 100, 50),
                &slice("audio", "running", 100, 30)
            ),
            Some(0)
        );
    }

    #[test]
    fn latency_is_none_when_running_comes_first() {
        assert_eq!(
            latency(
                &slice("audio", "runnable", 220, 50),
                &slice("audio", "running", 100, 30)
            ),
            None
        );
    }

    #[test]
    fn latency_is_none_across_threads() {
        assert_eq!(
            latency(
                &slice("audio", "runnable", 100, 50),
                &slice("binder", "running", 220, 30)
            ),
            None
        );
    }

    #[test]
    fn analyze_pairs_each_runnable_with_next_running() {
        let slices = vec![
            slice("audio", "running", 220, 30),
            slice("audio", "runnable", 100, 50),
            slice("audio", "runnable", 300, 10),
            slice("audio", "running", 310, 5),
            slice("binder", "runnable", 10, 5),
            slice("binder", "running", 130, 5),
        ];
        assert_eq!(
            analyze(&slices),
            vec![
                ("audio".to_string(), 10),
                ("audio".to_string(), 120),
                ("binder".to_string(), 120),
            ]
        );
    }

    #[test]
    fn worst_returns_latencies_descending_capped_at_limit() {
        let slices = vec![
            slice("audio", "runnable", 100, 1),
            slice("audio", "running", 220, 0),
            slice("binder", "runnable", 10, 1),
            slice("binder", "running", 30, 0),
            slice("camera", "runnable", 0, 1),
            slice("camera", "running", 200, 0),
        ];
        assert_eq!(
            worst(&slices, 2),
            vec![("camera".to_string(), 200), ("audio".to_string(), 120)]
        );
        assert!(worst(&slices, 0).is_empty());
        assert_eq!(worst(&slices, 9).len(), 3);
    }

    #[test]
    fn total_runnable_sums_only_runnable_durations() {
        let slices = vec![
            slice("audio", "runnable", 100, 50),
            slice("audio", "running", 220, 30),
            slice("binder", "runnable", 10, 15),
        ];
        assert_eq!(total_runnable(&slices), 65);
    }

    #[test]
    fn summary_counts_threads_pairs_and_worst() {
        let slices = vec![
            slice("audio", "runnable", 100, 50),
            slice("audio", "running", 220, 30),
            slice("audio", "runnable", 300, 10),
            slice("audio", "running", 310, 5),
            slice("binder", "runnable", 10, 5),
            slice("binder", "running", 130, 5),
        ];
        assert_eq!(summary(&slices), "2 thread(s), 3 pair(s), worst 120 us");
    }

    #[test]
    fn empty_input_is_handled() {
        assert!(parse("").is_empty());
        assert!(analyze(&[]).is_empty());
        assert!(worst(&[], 5).is_empty());
        assert_eq!(total_runnable(&[]), 0);
        assert_eq!(summary(&[]), "0 thread(s), 0 pair(s), worst 0 us");
    }
}
