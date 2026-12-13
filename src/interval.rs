//! Measure the interval between named events: mark each boundary on its own
//! track and report the timestamp difference.
//!
//! Producers log one marker per line:
//!
//! ```text
//! name=start ts=100 track=1
//! name=stop ts=600 track=9
//! ```
//!
//! `ts` is a monotonic tick and `track` is the lane the marker was recorded
//! on. The interval between two markers is meaningful even when they arrive
//! on different tracks: tracks say where an event was logged, not when.
//! Unknown `key=value` fields are ignored so a newer producer cannot break
//! this reader.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

/// One named point in time, tagged with the track that recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub name: String,
    pub ts: u64,
    pub track: u32,
}

/// Parse marker lines into markers ordered by timestamp, then name.
///
/// Lines without a `name` cannot be addressed by [`between`] and are dropped
/// on their own, so one malformed line does not hide the rest of the capture.
/// Missing or unparsable `ts`/`track` default to 0. The name breaks timestamp
/// ties so equal ticks still come out in a stable, reproducible order.
pub fn parse(text: &str) -> Vec<Marker> {
    let mut markers = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut name: Option<&str> = None;
        let mut ts: u64 = 0;
        let mut track: u32 = 0;
        for token in line.split_whitespace() {
            match token.split_once('=') {
                Some(("name", value)) => name = Some(value),
                Some(("ts", value)) => ts = value.parse().unwrap_or(0),
                Some(("track", value)) => track = value.parse().unwrap_or(0),
                // Other fields belong to producers we do not know about yet.
                Some(_) => {}
                None => {}
            }
        }
        if let Some(name) = name {
            markers.push(Marker {
                name: name.to_string(),
                ts,
                track,
            });
        }
    }
    markers.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.name.cmp(&b.name)));
    markers
}

/// Elapsed ticks from marker `a` to marker `b`, or `None` if either is absent.
///
/// Tracks are deliberately ignored: a handoff between tracks is still one
/// interval. Reversed names are a caller mistake, not a negative duration, so
/// the difference saturates at 0. With duplicate names the first occurrence
/// in the slice wins.
pub fn between(markers: &[Marker], a: &str, b: &str) -> Option<u64> {
    let first = markers.iter().find(|marker| marker.name == a)?;
    let second = markers.iter().find(|marker| marker.name == b)?;
    Some(second.ts.saturating_sub(first.ts))
}

/// Consecutive markers, sorted by timestamp, as `(from, to, difference)`.
///
/// This is the per-boundary view of the same capture: each pair is one
/// interval, and the differences add up to the full span. The input is sorted
/// here so an unsorted capture gives the same answer as a sorted one.
pub fn boundaries(markers: &[Marker]) -> Vec<(String, String, u64)> {
    let mut sorted: Vec<&Marker> = markers.iter().collect();
    sorted.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.name.cmp(&b.name)));
    sorted
        .windows(2)
        .map(|pair| {
            let (from, to) = (pair[0], pair[1]);
            (
                from.name.clone(),
                to.name.clone(),
                to.ts.saturating_sub(from.ts),
            )
        })
        .collect()
}

/// Whether two markers were recorded on the same track.
pub fn same_track(a: &Marker, b: &Marker) -> bool {
    a.track == b.track
}

/// One line for the status bar: marker count and first-to-last span.
///
/// A single marker spans 0: there is no second boundary to measure against.
pub fn summary(markers: &[Marker]) -> String {
    let span = match (
        markers.iter().map(|marker| marker.ts).min(),
        markers.iter().map(|marker| marker.ts).max(),
    ) {
        (Some(min), Some(max)) => max.saturating_sub(min),
        _ => 0,
    };
    format!("{} event(s), span {} us", markers.len(), span)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(name: &str, ts: u64, track: u32) -> Marker {
        Marker {
            name: name.to_string(),
            ts,
            track,
        }
    }

    #[test]
    fn parse_sorts_by_timestamp_then_name() {
        let markers = parse(
            "name=stop ts=600 track=2 frame=7\n\
             name=start ts=100 track=1\n\
             # a comment\n\
             name=begin ts=100 track=9",
        );
        assert_eq!(
            markers,
            vec![
                marker("begin", 100, 9),
                marker("start", 100, 1),
                marker("stop", 600, 2),
            ]
        );
    }

    #[test]
    fn between_measures_across_tracks() {
        let markers = vec![marker("start", 100, 1), marker("stop", 600, 7)];
        assert_eq!(between(&markers, "start", "stop"), Some(500));
    }

    #[test]
    fn between_reversed_saturates_at_zero() {
        let markers = vec![marker("start", 100, 1), marker("stop", 600, 1)];
        assert_eq!(between(&markers, "stop", "start"), Some(0));
    }

    #[test]
    fn between_missing_marker_is_none() {
        let markers = vec![marker("start", 100, 1)];
        assert_eq!(between(&markers, "start", "stop"), None);
        assert_eq!(between(&markers, "stop", "start"), None);
    }

    #[test]
    fn boundaries_pairs_consecutive_markers() {
        // Deliberately unsorted: boundaries sorts before pairing.
        let markers = vec![
            marker("b", 300, 2),
            marker("a", 100, 1),
            marker("c", 500, 1),
        ];
        assert_eq!(
            boundaries(&markers),
            vec![
                ("a".to_string(), "b".to_string(), 200),
                ("b".to_string(), "c".to_string(), 200),
            ]
        );
    }

    #[test]
    fn same_track_compares_lanes() {
        assert!(same_track(&marker("a", 100, 3), &marker("b", 900, 3)));
        assert!(!same_track(&marker("a", 100, 3), &marker("b", 900, 4)));
    }

    #[test]
    fn summary_counts_markers_and_span() {
        let markers = vec![
            marker("start", 100, 1),
            marker("mid", 350, 2),
            marker("stop", 600, 1),
        ];
        assert_eq!(summary(&markers), "3 event(s), span 500 us");
    }

    #[test]
    fn empty_input_is_quiet() {
        assert!(parse("").is_empty());
        assert_eq!(between(&[], "a", "b"), None);
        assert!(boundaries(&[]).is_empty());
        assert_eq!(summary(&[]), "0 event(s), span 0 us");
    }
}
