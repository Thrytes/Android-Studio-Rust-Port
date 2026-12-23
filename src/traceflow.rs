//! Trace event flow navigation.
//!
//! A trace can record flow edges that connect a slice on one track to a slice
//! on another track. Each edge is printed as `id=1 from=100@2 to=150@5`, where
//! `from` / `to` are `timestamp@track` pairs. [`parse`] turns that text into
//! [`Flow`] values.
//!
//! [`outgoing`] lists the edges that leave a timestamp, [`follow`] walks the
//! chain of timestamps and [`track_path`] walks the tracks it visits. When a
//! timestamp has several outgoing edges the lowest id is followed, so the walk
//! is deterministic, and a cycle simply ends the walk instead of looping.

use std::collections::HashSet;

/// One recorded flow edge between two trace slices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    /// Edge id from `id=`.
    pub id: u32,
    /// Timestamp of the source slice from `from=`.
    pub from_ts: u64,
    /// Track of the source slice from `from=`.
    pub from_track: u32,
    /// Timestamp of the destination slice from `to=`.
    pub to_ts: u64,
    /// Track of the destination slice from `to=`.
    pub to_track: u32,
}

/// Parse `id=1 from=100@2 to=150@5` lines into flows, sorted by id.
///
/// Lines that miss a field or hold a non-numeric value are skipped instead of
/// causing a panic, so a trace file may mix in unrelated text.
pub fn parse(text: &str) -> Vec<Flow> {
    let mut flows = Vec::new();

    for line in text.lines() {
        let mut id = None;
        let mut from = None;
        let mut to = None;

        for token in line.split_whitespace() {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            match key {
                "id" => id = value.parse().ok(),
                "from" => from = parse_point(value),
                "to" => to = parse_point(value),
                _ => {}
            }
        }

        // All three fields must be present and valid for the edge to count.
        if let (Some(id), Some((from_ts, from_track)), Some((to_ts, to_track))) = (id, from, to) {
            flows.push(Flow {
                id,
                from_ts,
                from_track,
                to_ts,
                to_track,
            });
        }
    }

    flows.sort_by_key(|flow| flow.id);
    flows
}

/// Parse a `timestamp@track` point, e.g. `100@2`.
fn parse_point(text: &str) -> Option<(u64, u32)> {
    let (ts, track) = text.split_once('@')?;
    Some((ts.parse().ok()?, track.parse().ok()?))
}

/// Flows that start at `ts`, sorted by id.
pub fn outgoing(flows: &[Flow], ts: u64) -> Vec<&Flow> {
    let mut found: Vec<&Flow> = flows.iter().filter(|flow| flow.from_ts == ts).collect();
    found.sort_by_key(|flow| flow.id);
    found
}

/// Lowest-id edge leaving `ts`, if any.
///
/// A timestamp may branch; picking the lowest id keeps [`follow`] and
/// [`track_path`] deterministic without needing the sorted `outgoing` vector.
fn first_outgoing(flows: &[Flow], ts: u64) -> Option<&Flow> {
    flows
        .iter()
        .filter(|flow| flow.from_ts == ts)
        .min_by_key(|flow| flow.id)
}

/// Chain of timestamps reached from `ts`, starting with `ts` itself.
///
/// The walk stops at a timestamp without outgoing flows, and a timestamp that
/// was already visited ends it too, so a cycle cannot loop forever.
pub fn follow(flows: &[Flow], ts: u64) -> Vec<u64> {
    let mut chain = vec![ts];
    let mut seen = HashSet::new();
    seen.insert(ts);
    let mut current = ts;

    while let Some(flow) = first_outgoing(flows, current) {
        // Check before pushing so a cycle does not repeat its first timestamp.
        if !seen.insert(flow.to_ts) {
            break;
        }
        chain.push(flow.to_ts);
        current = flow.to_ts;
    }

    chain
}

/// Tracks visited while following the chain from `ts`.
///
/// Empty when `ts` has no outgoing flow, since no track is entered.
pub fn track_path(flows: &[Flow], ts: u64) -> Vec<u32> {
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();
    seen.insert(ts);
    let mut current = ts;

    while let Some(flow) = first_outgoing(flows, current) {
        // The source track of the first edge is where the walk starts.
        if tracks.is_empty() {
            tracks.push(flow.from_track);
        }
        if !seen.insert(flow.to_ts) {
            break;
        }
        tracks.push(flow.to_track);
        current = flow.to_ts;
    }

    tracks
}

/// Render one edge, e.g. `100 (track 2) -> 150 (track 5)`.
pub fn display(flow: &Flow) -> String {
    format!(
        "{} (track {}) -> {} (track {})",
        flow.from_ts, flow.from_track, flow.to_ts, flow.to_track
    )
}

/// Render totals, e.g. `3 flow(s) over 2 track(s)`.
pub fn summary(flows: &[Flow]) -> String {
    let mut tracks = HashSet::new();
    for flow in flows {
        tracks.insert(flow.from_track);
        tracks.insert(flow.to_track);
    }
    format!("{} flow(s) over {} track(s)", flows.len(), tracks.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Flow> {
        parse("id=2 from=150@5 to=200@7\nid=1 from=100@2 to=150@5\nid=3 from=300@9 to=350@4")
    }

    #[test]
    fn parse_sorts_by_id() {
        let flows = sample();
        assert_eq!(
            flows.iter().map(|flow| flow.id).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(flows[0].from_ts, 100);
        assert_eq!(flows[0].from_track, 2);
        assert_eq!(flows[0].to_ts, 150);
        assert_eq!(flows[0].to_track, 5);
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let flows =
            parse("id=1 from=100@2 to=150@5\nnonsense\nid=x from=1@1 to=2@2\nid=2 from=3 to=4@4");
        assert_eq!(flows.len(), 1);
        assert_eq!(flows[0].id, 1);
    }

    #[test]
    fn outgoing_filters_and_sorts() {
        let flows =
            parse("id=9 from=100@2 to=900@1\nid=4 from=100@2 to=400@3\nid=5 from=200@1 to=500@1");
        let out = outgoing(&flows, 100);
        assert_eq!(
            out.iter().map(|flow| flow.id).collect::<Vec<_>>(),
            vec![4, 9]
        );
        assert!(outgoing(&flows, 999).is_empty());
    }

    #[test]
    fn follow_chain() {
        assert_eq!(follow(&sample(), 100), vec![100, 150, 200]);
    }

    #[test]
    fn follow_stops_without_outgoing() {
        assert_eq!(follow(&sample(), 200), vec![200]);
        assert_eq!(follow(&sample(), 999), vec![999]);
    }

    #[test]
    fn follow_terminates_on_cycle() {
        let flows = parse("id=1 from=100@1 to=150@2\nid=2 from=150@2 to=100@1");
        assert_eq!(follow(&flows, 100), vec![100, 150]);
    }

    #[test]
    fn track_path_walks_tracks() {
        assert_eq!(track_path(&sample(), 100), vec![2, 5, 7]);
        assert!(track_path(&sample(), 999).is_empty());
    }

    #[test]
    fn display_edge() {
        let flow = Flow {
            id: 1,
            from_ts: 100,
            from_track: 2,
            to_ts: 150,
            to_track: 5,
        };
        assert_eq!(display(&flow), "100 (track 2) -> 150 (track 5)");
    }

    #[test]
    fn summary_counts() {
        let flows = parse("id=1 from=100@2 to=150@5\nid=2 from=150@5 to=200@2");
        assert_eq!(summary(&flows), "2 flow(s) over 2 track(s)");
    }

    #[test]
    fn empty_input() {
        let flows = parse("");
        assert!(flows.is_empty());
        assert!(outgoing(&flows, 0).is_empty());
        assert_eq!(follow(&flows, 42), vec![42]);
        assert!(track_path(&flows, 42).is_empty());
        assert_eq!(summary(&flows), "0 flow(s) over 0 track(s)");
    }
}
