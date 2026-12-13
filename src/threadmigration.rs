//! Show thread migration: follow one thread across CPU tracks while keeping
//! its identity intact.
//!
//! The scheduler emits one line per sample:
//!
//! ```text
//! ts=100 cpu=0 tid=42
//! ts=150 cpu=1 tid=42
//! ```
//!
//! `ts` is a monotonic tick, `cpu` is the CPU track the thread ran on and
//! `tid` identifies the thread. A thread that shows up on a different CPU
//! track between two consecutive samples has migrated. Unknown `key=value`
//! fields are ignored so a newer producer cannot break this reader.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

use std::collections::{BTreeMap, BTreeSet};

/// One scheduler sample: a thread seen on a CPU track at a timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    pub ts: u64,
    pub cpu: u32,
    pub tid: u64,
}

/// Parse trace lines into slices ordered by thread, then time.
///
/// Lines missing any of `ts`, `cpu` or `tid` are dropped: without all three a
/// sample cannot be placed on a track, and inventing zeros would fake a
/// migration. Unknown fields are ignored for forward compatibility.
pub fn parse(text: &str) -> Vec<Slice> {
    let mut slices = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut ts: Option<u64> = None;
        let mut cpu: Option<u32> = None;
        let mut tid: Option<u64> = None;
        for token in line.split_whitespace() {
            match token.split_once('=') {
                Some(("ts", value)) => ts = value.parse().ok(),
                Some(("cpu", value)) => cpu = value.parse().ok(),
                Some(("tid", value)) => tid = value.parse().ok(),
                // Other fields belong to producers we do not know about yet.
                Some(_) => {}
                None => {}
            }
        }
        if let (Some(ts), Some(cpu), Some(tid)) = (ts, cpu, tid) {
            slices.push(Slice { ts, cpu, tid });
        }
    }
    slices.sort_by_key(|slice| (slice.tid, slice.ts));
    slices
}

/// Consecutive samples of one thread that landed on different CPUs.
///
/// Each result is `(tid, from cpu, to cpu)`. Grouping by thread first means a
/// thread is followed across tracks even when other threads interleave in the
/// input. Timestamps decide the order inside a track; the input order only
/// breaks timestamp ties.
pub fn migrations(slices: &[Slice]) -> Vec<(u64, u32, u32)> {
    let mut by_thread: BTreeMap<u64, Vec<&Slice>> = BTreeMap::new();
    for slice in slices {
        by_thread.entry(slice.tid).or_default().push(slice);
    }
    let mut out = Vec::new();
    for (tid, mut track) in by_thread {
        track.sort_by_key(|slice| slice.ts);
        for pair in track.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if from.cpu != to.cpu {
                out.push((tid, from.cpu, to.cpu));
            }
        }
    }
    out.sort();
    out
}

/// Threads that changed CPU track at least once, unique and sorted.
pub fn migrated_threads(slices: &[Slice]) -> Vec<u64> {
    migrations(slices)
        .into_iter()
        .map(|(tid, _, _)| tid)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The `(ts, cpu)` track of one thread, sorted by timestamp.
///
/// This is the identity view: every entry belongs to the requested thread, so
/// two threads can be compared without confusing one for the other.
pub fn identity(slices: &[Slice], tid: u64) -> Vec<(u64, u32)> {
    let mut track: Vec<(u64, u32)> = slices
        .iter()
        .filter(|slice| slice.tid == tid)
        .map(|slice| (slice.ts, slice.cpu))
        .collect();
    track.sort();
    track
}

/// One-line overview: distinct threads and total migrations.
pub fn summary(slices: &[Slice]) -> String {
    let threads: BTreeSet<u64> = slices.iter().map(|slice| slice.tid).collect();
    format!(
        "{} thread(s), {} migration(s)",
        threads.len(),
        migrations(slices).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACE: &str = "\
ts=200 cpu=2 tid=42
ts=120 cpu=0 tid=7
ts=100 cpu=0 tid=42
ts=260 cpu=1 tid=7
ts=150 cpu=1 tid=42";

    #[test]
    fn parse_sorts_by_thread_then_time() {
        let slices = parse(TRACE);
        let order: Vec<(u64, u64)> = slices.iter().map(|slice| (slice.tid, slice.ts)).collect();
        assert_eq!(
            order,
            vec![(7, 120), (7, 260), (42, 100), (42, 150), (42, 200)]
        );
        assert_eq!(
            slices[0],
            Slice {
                ts: 120,
                cpu: 0,
                tid: 7
            }
        );
    }

    #[test]
    fn migrations_follow_one_thread_across_tracks() {
        let slices = parse(TRACE);
        assert_eq!(
            migrations(&slices),
            vec![(7, 0, 1), (42, 0, 1), (42, 1, 2)]
        );
    }

    #[test]
    fn same_cpu_is_not_a_migration() {
        let slices = parse("ts=1 cpu=0 tid=5\nts=2 cpu=0 tid=5\nts=3 cpu=0 tid=5");
        assert!(migrations(&slices).is_empty());
        assert!(migrated_threads(&slices).is_empty());
    }

    #[test]
    fn migrated_threads_are_unique_and_sorted() {
        let slices = parse(TRACE);
        assert_eq!(migrated_threads(&slices), vec![7, 42]);
    }

    #[test]
    fn identity_keeps_the_thread_track() {
        let slices = parse(TRACE);
        assert_eq!(identity(&slices, 42), vec![(100, 0), (150, 1), (200, 2)]);
        assert_eq!(identity(&slices, 7), vec![(120, 0), (260, 1)]);
        assert!(identity(&slices, 99).is_empty());
    }

    #[test]
    fn summary_counts_threads_and_migrations() {
        let slices = parse(TRACE);
        assert_eq!(summary(&slices), "2 thread(s), 3 migration(s)");
    }

    #[test]
    fn empty_input_has_no_tracks() {
        let slices = parse("");
        assert!(slices.is_empty());
        assert!(migrations(&slices).is_empty());
        assert!(migrated_threads(&slices).is_empty());
        assert!(identity(&slices, 1).is_empty());
        assert_eq!(summary(&slices), "0 thread(s), 0 migration(s)");
    }
}
