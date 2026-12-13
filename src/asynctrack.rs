//! Track custom async work: match `begin` and `end` events that share an
//! async id, even when the two halves arrive on different threads.
//!
//! The runtime emits one line per event:
//!
//! ```text
//! ts=100 thread=1 begin id=42
//! ts=250 thread=7 end id=42
//! ```
//!
//! `ts` is a monotonic tick, `thread` is the OS thread that logged the event
//! and `id` identifies the work item. Unknown `key=value` fields are ignored so
//! a newer producer cannot break this reader.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

use std::collections::{BTreeMap, BTreeSet};

/// One traced async boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub ts: u64,
    pub thread: u32,
    pub kind: String,
    pub async_id: u32,
}

/// Parse trace lines into events ordered by timestamp.
///
/// Lines without a `begin`/`end` kind or without an id cannot be matched and
/// are dropped on their own, so one malformed line does not hide the rest of
/// the capture. Sorting is stable: equal timestamps keep the producer order,
/// which is the only ordering hint left when ticks collide.
pub fn parse(text: &str) -> Vec<Event> {
    let mut events = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut ts: u64 = 0;
        let mut thread: u32 = 0;
        let mut kind: Option<&str> = None;
        let mut async_id: Option<u32> = None;
        for token in line.split_whitespace() {
            match token.split_once('=') {
                Some(("ts", value)) => ts = value.parse().unwrap_or(0),
                Some(("thread", value)) => thread = value.parse().unwrap_or(0),
                Some(("id", value)) => {
                    if let Ok(id) = value.parse() {
                        async_id = Some(id);
                    }
                }
                // Other fields belong to producers we do not know about yet.
                Some(_) => {}
                None if token == "begin" || token == "end" => kind = Some(token),
                None => {}
            }
        }
        if let (Some(kind), Some(async_id)) = (kind, async_id) {
            events.push(Event {
                ts,
                thread,
                kind: kind.to_string(),
                async_id,
            });
        }
    }
    events.sort_by_key(|event| event.ts);
    events
}

/// Earliest begin per id paired with the earliest end that follows it.
///
/// This is the single definition of "matched" used by `pair`,
/// `across_threads` and `summary`, so the views can never disagree. Ids come
/// out sorted because the grouping map is ordered.
fn matched(events: &[Event]) -> Vec<(u32, &Event, &Event)> {
    let mut by_id: BTreeMap<u32, Vec<&Event>> = BTreeMap::new();
    for event in events {
        by_id.entry(event.async_id).or_default().push(event);
    }
    let mut pairs = Vec::new();
    for (id, group) in by_id {
        let Some(begin) = group
            .iter()
            .copied()
            .filter(|event| event.kind == "begin")
            .min_by_key(|event| event.ts)
        else {
            continue;
        };
        // `>=`, not `>`: an end stamped in the same tick as its begin still
        // closes the work item; traces only have tick resolution.
        let end = group
            .iter()
            .copied()
            .filter(|event| event.kind == "end" && event.ts >= begin.ts)
            .min_by_key(|event| event.ts);
        if let Some(end) = end {
            pairs.push((id, begin, end));
        }
    }
    pairs
}

/// Matched pairs as `(id, begin ts, end ts, threads involved)` sorted by id.
///
/// Threads are sorted and deduped: a work item that began and ended on the
/// same thread reports that thread once, not twice.
pub fn pair(events: &[Event]) -> Vec<(u32, u64, u64, Vec<u32>)> {
    matched(events)
        .into_iter()
        .map(|(id, begin, end)| {
            let mut threads = vec![begin.thread, end.thread];
            threads.sort_unstable();
            threads.dedup();
            (id, begin.ts, end.ts, threads)
        })
        .collect()
}

/// Ids whose begin thread differs from the end thread, sorted.
///
/// A handoff between threads is what makes custom async work interesting:
/// the begin/end pair is the only place the two threads are tied together.
pub fn across_threads(events: &[Event]) -> Vec<u32> {
    matched(events)
        .into_iter()
        .filter(|(_, begin, end)| begin.thread != end.thread)
        .map(|(id, _, _)| id)
        .collect()
}

/// Ids that have only a begin or only an end, sorted.
///
/// The symmetric difference of the two id sets answers exactly that, and the
/// ordered sets keep the result sorted without a second pass.
pub fn unmatched(events: &[Event]) -> Vec<u32> {
    let mut begins = BTreeSet::new();
    let mut ends = BTreeSet::new();
    for event in events {
        match event.kind.as_str() {
            "begin" => {
                begins.insert(event.async_id);
            }
            "end" => {
                ends.insert(event.async_id);
            }
            _ => {}
        }
    }
    begins.symmetric_difference(&ends).copied().collect()
}

/// One line for the status bar: id count, matched, unmatched and across threads.
pub fn summary(events: &[Event]) -> String {
    let ids: BTreeSet<u32> = events.iter().map(|event| event.async_id).collect();
    format!(
        "{} async id(s): {} matched, {} unmatched, {} across thread(s)",
        ids.len(),
        pair(events).len(),
        unmatched(events).len(),
        across_threads(events).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(ts: u64, thread: u32, kind: &str, id: u32) -> Event {
        Event {
            ts,
            thread,
            kind: kind.to_string(),
            async_id: id,
        }
    }

    #[test]
    fn parse_sorts_by_timestamp() {
        let events = parse(
            "ts=200 thread=2 end id=7\n\
             ts=100 thread=1 begin id=7\n\
             # a comment\n\
             ts=150 thread=3 begin id=9",
        );
        assert_eq!(
            events,
            vec![
                event(100, 1, "begin", 7),
                event(150, 3, "begin", 9),
                event(200, 2, "end", 7),
            ]
        );
    }

    #[test]
    fn pair_matches_begin_and_end() {
        let events = vec![event(100, 1, "begin", 42), event(250, 2, "end", 42)];
        assert_eq!(pair(&events), vec![(42, 100, 250, vec![1, 2])]);
    }

    #[test]
    fn pair_uses_earliest_end_after_begin() {
        // Ends are deliberately out of order: the 200 end wins over 300.
        let events = vec![
            event(300, 1, "end", 42),
            event(100, 1, "begin", 42),
            event(200, 2, "end", 42),
        ];
        assert_eq!(pair(&events), vec![(42, 100, 200, vec![1, 2])]);
    }

    #[test]
    fn across_threads_reports_ids_spanning_threads() {
        let events = vec![
            event(100, 1, "begin", 1),
            event(110, 2, "end", 1),
            event(120, 3, "begin", 2),
            event(130, 3, "end", 2),
        ];
        assert_eq!(across_threads(&events), vec![1]);
    }

    #[test]
    fn same_thread_is_not_across_threads() {
        let events = vec![event(100, 1, "begin", 5), event(150, 1, "end", 5)];
        assert!(across_threads(&events).is_empty());
        // Same thread is still reported once in the pair's thread list.
        assert_eq!(pair(&events), vec![(5, 100, 150, vec![1])]);
    }

    #[test]
    fn unmatched_reports_half_open_ids() {
        let events = vec![
            event(100, 1, "begin", 1),
            event(110, 1, "begin", 2),
            event(120, 1, "end", 2),
            event(130, 1, "end", 3),
        ];
        assert_eq!(unmatched(&events), vec![1, 3]);
    }

    #[test]
    fn summary_counts_ids_pairs_and_threads() {
        let events = vec![
            event(100, 1, "begin", 1),
            event(110, 2, "end", 1),
            event(120, 1, "begin", 2),
        ];
        assert_eq!(
            summary(&events),
            "2 async id(s): 1 matched, 1 unmatched, 1 across thread(s)"
        );
    }

    #[test]
    fn empty_input_is_quiet() {
        assert!(parse("").is_empty());
        assert!(pair(&[]).is_empty());
        assert!(across_threads(&[]).is_empty());
        assert!(unmatched(&[]).is_empty());
        assert_eq!(
            summary(&[]),
            "0 async id(s): 0 matched, 0 unmatched, 0 across thread(s)"
        );
    }
}
