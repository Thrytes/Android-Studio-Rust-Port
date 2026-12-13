//! Binder transaction correlation.
//!
//! A recorded synchronous binder call appears twice in a trace: a `client`
//! event on the caller thread when `transact` starts, and a `server` event on
//! the binder thread that handles the call. Both sides carry the same
//! transaction id, so pairing them reconstructs the round trip.
//!
//! Input lines are key/value text, e.g.
//! `ts=100 thread=10 client tx=5 dur=20`. [`parse`] reads them into [`Event`]
//! values sorted by timestamp. [`correlate`] pairs the two sides per
//! transaction and reports `(tx, client ts, server ts, total duration)`, where
//! the duration runs from the caller starting to the server slice ending.
//! [`matched`], [`unmatched`] and [`summary`] describe which transactions could
//! be paired. Malformed lines are skipped rather than causing a panic.

/// One recorded side of a binder transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Timestamp of the event start, in the trace's time base.
    pub ts: u64,
    /// Thread id that recorded the event.
    pub thread: u32,
    /// `"client"` for the caller side, `"server"` for the binder thread side.
    pub kind: String,
    /// Binder transaction id shared by both sides of the call.
    pub transaction: u32,
    /// How long this side ran, so `ts + dur` is its end.
    pub dur: u64,
}

/// Parse trace lines into events sorted by timestamp.
///
/// Each line is a whitespace-separated list of `key=value` fields (`ts`,
/// `thread`, `tx`, `dur`) plus the bare kind token `client` or `server`.
/// Lines missing a field, or naming another kind, are ignored. Sorting makes
/// the rest of the module independent of the order the trace was printed in.
pub fn parse(text: &str) -> Vec<Event> {
    let mut events: Vec<Event> = text.lines().filter_map(parse_line).collect();
    // Traces are often printed per thread, so timestamps are not in order.
    events.sort_by_key(|event| event.ts);
    events
}

/// Correlate client/server pairs per transaction, sorted by transaction id.
///
/// Returns `(tx, client ts, server ts, total duration)` where the duration is
/// the server slice end (`server ts + server dur`) minus the client start. A
/// transaction whose server side starts before its client side has no pair:
/// the ids were reused or the trace is incomplete.
pub fn correlate(events: &[Event]) -> Vec<(u32, u64, u64, u64)> {
    let mut pairs = Vec::new();
    for tx in transactions(events) {
        if let Some((client, server)) = pair(events, tx) {
            // `server.ts >= client.ts` guarantees the subtraction is safe;
            // saturating_add only guards a malformed overflowing duration.
            let total = server.ts.saturating_add(server.dur) - client.ts;
            pairs.push((tx, client.ts, server.ts, total));
        }
    }
    pairs
}

/// Number of transactions that recorded both a client and a server side.
pub fn matched(events: &[Event]) -> usize {
    transactions(events)
        .into_iter()
        .filter(|&tx| has_kind(events, tx, "client") && has_kind(events, tx, "server"))
        .count()
}

/// Transactions that recorded only one side, sorted by transaction id.
pub fn unmatched(events: &[Event]) -> Vec<u32> {
    transactions(events)
        .into_iter()
        .filter(|&tx| has_kind(events, tx, "client") != has_kind(events, tx, "server"))
        .collect()
}

/// One-line overview, e.g. `2 transaction(s): 1 matched, 1 unmatched`.
pub fn summary(events: &[Event]) -> String {
    format!(
        "{} transaction(s): {} matched, {} unmatched",
        transactions(events).len(),
        matched(events),
        unmatched(events).len()
    )
}

/// Parse one `ts=... thread=... client tx=... dur=...` line.
fn parse_line(line: &str) -> Option<Event> {
    let mut ts = None;
    let mut thread = None;
    let mut kind = None;
    let mut transaction = None;
    let mut dur = None;

    for token in line.split_whitespace() {
        if let Some((key, value)) = token.split_once('=') {
            match key {
                "ts" => ts = value.parse().ok(),
                "thread" => thread = value.parse().ok(),
                "tx" => transaction = value.parse().ok(),
                "dur" => dur = value.parse().ok(),
                // Traces carry extra fields; they are not needed here.
                _ => {}
            }
        } else if token == "client" || token == "server" {
            kind = Some(token.to_string());
        }
    }

    Some(Event {
        ts: ts?,
        thread: thread?,
        kind: kind?,
        transaction: transaction?,
        dur: dur?,
    })
}

/// Every distinct transaction id, sorted.
fn transactions(events: &[Event]) -> Vec<u32> {
    let mut txs: Vec<u32> = events.iter().map(|event| event.transaction).collect();
    txs.sort_unstable();
    txs.dedup();
    txs
}

/// Whether `tx` recorded a side of `kind`.
fn has_kind(events: &[Event], tx: u32, kind: &str) -> bool {
    events
        .iter()
        .any(|event| event.transaction == tx && event.kind == kind)
}

/// Earliest client side of `tx` and the earliest server side that starts at or
/// after it. Duplicate sides would be retries, so the earliest ones are used.
fn pair(events: &[Event], tx: u32) -> Option<(&Event, &Event)> {
    let client = events
        .iter()
        .filter(|event| event.transaction == tx && event.kind == "client")
        .min_by_key(|event| event.ts)?;
    let server = events
        .iter()
        .filter(|event| {
            event.transaction == tx && event.kind == "server" && event.ts >= client.ts
        })
        .min_by_key(|event| event.ts)?;
    Some((client, server))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(ts: u64, thread: u32, kind: &str, transaction: u32, dur: u64) -> Event {
        Event {
            ts,
            thread,
            kind: kind.to_string(),
            transaction,
            dur,
        }
    }

    #[test]
    fn parse_sorted() {
        let text = "\
ts=300 thread=12 server tx=5 dur=7
ts=100 thread=10 client tx=5 dur=20
";
        let events = parse(text);

        assert_eq!(
            events,
            vec![
                event(100, 10, "client", 5, 20),
                event(300, 12, "server", 5, 7),
            ]
        );
    }

    #[test]
    fn correlate_pair() {
        let events = vec![
            event(100, 10, "client", 5, 20),
            event(110, 12, "server", 5, 5),
        ];

        // 100 + 20 = 120 is not the end: the round trip ends with the server
        // slice at 110 + 5 = 115, so the total is 15.
        assert_eq!(correlate(&events), vec![(5, 100, 110, 15)]);
    }

    #[test]
    fn correlate_two_sorted() {
        let events = vec![
            event(500, 11, "client", 9, 10),
            event(510, 13, "server", 9, 4),
            event(100, 10, "client", 3, 8),
            event(120, 12, "server", 3, 6),
        ];

        assert_eq!(
            correlate(&events),
            vec![(3, 100, 120, 26), (9, 500, 510, 14)]
        );
    }

    #[test]
    fn server_before_client_no_pair() {
        let events = vec![
            event(90, 12, "server", 5, 5),
            event(100, 10, "client", 5, 20),
        ];

        assert!(correlate(&events).is_empty());
    }

    #[test]
    fn matched_count() {
        let events = vec![
            event(100, 10, "client", 1, 5),
            event(110, 12, "server", 1, 5),
            event(200, 10, "client", 2, 5),
            event(300, 12, "server", 3, 5),
        ];

        assert_eq!(matched(&events), 1);
    }

    #[test]
    fn unmatched_list() {
        let events = vec![
            event(300, 12, "server", 3, 5),
            event(100, 10, "client", 1, 5),
            event(110, 12, "server", 1, 5),
            event(200, 10, "client", 2, 5),
        ];

        assert_eq!(unmatched(&events), vec![2, 3]);
    }

    #[test]
    fn summary_line() {
        let events = vec![
            event(100, 10, "client", 1, 5),
            event(110, 12, "server", 1, 5),
            event(200, 10, "client", 2, 5),
        ];

        assert_eq!(summary(&events), "2 transaction(s): 1 matched, 1 unmatched");
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(correlate(&[]).is_empty());
        assert_eq!(matched(&[]), 0);
        assert!(unmatched(&[]).is_empty());
        assert_eq!(summary(&[]), "0 transaction(s): 0 matched, 0 unmatched");
    }
}
