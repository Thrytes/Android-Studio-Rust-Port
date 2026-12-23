//! Thread tracks for the profiler: parse, expand and summarise per-thread slices.
//!
//! The profiler reports thread activity as text, one line per thread:
//!
//! ```text
//! thread-12: 100-200 foo, 300-400 bar
//! ```
//!
//! A slice is `start-end label` in microseconds. Intervals are read as
//! `[start_us, end_us)`, so `end_us` is where the thread went idle again.
//! Slices are comma separated after the thread name. A malformed slice is
//! dropped on its own instead of discarding the whole track, so one bad
//! producer entry cannot hide the rest of a thread's work.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

/// One busy interval on a thread track, in microseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    pub start_us: u64,
    pub end_us: u64,
    pub label: String,
}

/// One named thread and the slices recorded on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub name: String,
    pub slices: Vec<Slice>,
}

/// Parse the thread track listing.
///
/// Lines are `name: slice, slice, ...`; a line without a colon or with an
/// empty name is not a track. Tracks come back sorted by name so the UI order
/// is stable regardless of the order the profiler emitted them in.
pub fn parse(text: &str) -> Vec<Track> {
    let mut tracks: Vec<Track> = Vec::new();
    for raw in text.lines() {
        let Some((name, rest)) = raw.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        tracks.push(Track {
            name: name.to_string(),
            slices: rest.split(',').filter_map(parse_slice).collect(),
        });
    }
    tracks.sort_by(|a, b| a.name.cmp(&b.name));
    tracks
}

/// Parse one `start-end label` slice; `None` when it is malformed.
///
/// `end < start` is rejected: a negative duration would silently poison the
/// busy time and gap math downstream.
fn parse_slice(raw: &str) -> Option<Slice> {
    let (range, label) = raw.trim().split_once(char::is_whitespace)?;
    let (start, end) = range.split_once('-')?;
    let start_us: u64 = start.trim().parse().ok()?;
    let end_us: u64 = end.trim().parse().ok()?;
    let label = label.trim();
    if label.is_empty() || end_us < start_us {
        return None;
    }
    Some(Slice {
        start_us,
        end_us,
        label: label.to_string(),
    })
}

/// Slices of every track named `name`, sorted by start time.
///
/// An unknown name gives an empty list: the caller toggled a thread that is
/// no longer in the capture, which is a normal race, not an error.
pub fn expand(tracks: &[Track], name: &str) -> Vec<Slice> {
    let mut slices: Vec<Slice> = tracks
        .iter()
        .filter(|track| track.name == name)
        .flat_map(|track| track.slices.iter().cloned())
        .collect();
    slices.sort_by_key(|slice| slice.start_us);
    slices
}

/// Add `name` to the expanded set, or remove it when already present.
///
/// The result stays sorted so the set has one canonical order no matter how
/// many times the user toggled tracks.
pub fn toggle(expanded: &[String], name: &str) -> Vec<String> {
    let mut out: Vec<String> = expanded.to_vec();
    if is_expanded(expanded, name) {
        out.retain(|entry| entry != name);
    } else {
        out.push(name.to_string());
    }
    out.sort_unstable();
    out
}

/// Whether `name` is in the expanded set.
pub fn is_expanded(expanded: &[String], name: &str) -> bool {
    expanded.iter().any(|entry| entry == name)
}

/// Total busy time of the track, in microseconds.
///
/// Saturating math: tracks can also be built by hand (tests, fixtures) with
/// `end_us < start_us`, and a panic in a summary view would be worse than a
/// clamped number.
pub fn total_busy(track: &Track) -> u64 {
    track.slices.iter().fold(0, |sum, slice| {
        sum.saturating_add(slice.end_us.saturating_sub(slice.start_us))
    })
}

/// Idle gaps between slices as `(start, end)` microsecond pairs.
///
/// Slices are sorted first because a producer may emit them out of order, and
/// overlapping slices are merged by moving the cursor to the furthest end.
pub fn gaps(track: &Track) -> Vec<(u64, u64)> {
    let mut slices: Vec<&Slice> = track.slices.iter().collect();
    slices.sort_by_key(|slice| slice.start_us);
    let mut out = Vec::new();
    let Some(first) = slices.first() else {
        return out;
    };
    let mut cursor = first.end_us;
    for slice in &slices[1..] {
        if slice.start_us > cursor {
            out.push((cursor, slice.start_us));
        }
        cursor = cursor.max(slice.end_us);
    }
    out
}

/// One line describing the track: name, slice count and busy time.
pub fn summary(track: &Track) -> String {
    format!(
        "{}: {} slice(s), {} us busy",
        track.name,
        track.slices.len(),
        total_busy(track)
    )
}

/// Slices intersecting the `[start, end]` time range, in start order.
///
/// The range is the visible viewport of an expanded track: a slice that only
/// touches an edge is partly on screen and stays. An empty or reversed range
/// is read as the single instant `start`, mirroring the half-open slices.
pub fn in_range(track: &Track, start: u64, end: u64) -> Vec<&Slice> {
    let (start, end) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    let mut slices: Vec<&Slice> = track
        .slices
        .iter()
        .filter(|slice| slice.start_us <= end && slice.end_us >= start)
        .collect();
    slices.sort_by_key(|slice| slice.start_us);
    slices
}

/// Busy microseconds per label, largest first, ties by label.
///
/// Overlapping slices are counted like [`total_busy`] counts them, so the
/// per-label numbers add up to the track total.
pub fn by_label(track: &Track) -> Vec<(String, u64)> {
    let mut totals: Vec<(String, u64)> = Vec::new();
    for slice in &track.slices {
        let busy = slice.end_us.saturating_sub(slice.start_us);
        match totals.iter_mut().find(|(label, _)| *label == slice.label) {
            Some((_, total)) => *total = total.saturating_add(busy),
            None => totals.push((slice.label.clone(), busy)),
        }
    }
    totals.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    totals
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(start_us: u64, end_us: u64, label: &str) -> Slice {
        Slice {
            start_us,
            end_us,
            label: label.to_string(),
        }
    }

    fn track(name: &str, slices: Vec<Slice>) -> Track {
        Track {
            name: name.to_string(),
            slices,
        }
    }

    #[test]
    fn parse_one_track() {
        let tracks = parse("thread-12: 100-200 foo, 300-400 bar");
        assert_eq!(
            tracks,
            vec![track(
                "thread-12",
                vec![slice(100, 200, "foo"), slice(300, 400, "bar")]
            )]
        );
    }

    #[test]
    fn parse_sorts_two_tracks_by_name() {
        let tracks = parse("thread-2: 0-10 b\nthread-1: 0-10 a");
        let names: Vec<&str> = tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["thread-1", "thread-2"]);
    }

    #[test]
    fn parse_skips_malformed_slices() {
        let tracks = parse("thread-1: 100-200 ok, nonsense, 5-1 reversed, 300-400 also-ok");
        assert_eq!(
            tracks[0].slices,
            vec![slice(100, 200, "ok"), slice(300, 400, "also-ok")]
        );
    }

    #[test]
    fn parse_ignores_lines_without_name_or_colon() {
        let tracks = parse("no colon here\n: 0-10 orphan\nthread-1: 0-10 a");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].name, "thread-1");
    }

    #[test]
    fn expand_known_track_sorted_by_start() {
        let tracks = parse("thread-1: 300-400 b, 100-200 a");
        assert_eq!(
            expand(&tracks, "thread-1"),
            vec![slice(100, 200, "a"), slice(300, 400, "b")]
        );
    }

    #[test]
    fn expand_unknown_track_is_empty() {
        let tracks = parse("thread-1: 100-200 a");
        assert!(expand(&tracks, "thread-9").is_empty());
    }

    #[test]
    fn toggle_adds_new_track_sorted() {
        let expanded = vec!["b".to_string()];
        assert_eq!(
            toggle(&expanded, "a"),
            vec!["a".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn toggle_removes_existing_track() {
        let expanded = vec!["a".to_string(), "b".to_string()];
        assert_eq!(toggle(&expanded, "a"), vec!["b".to_string()]);
    }

    #[test]
    fn is_expanded_checks_membership() {
        let expanded = vec!["a".to_string()];
        assert!(is_expanded(&expanded, "a"));
        assert!(!is_expanded(&expanded, "b"));
    }

    #[test]
    fn total_busy_sums_slice_durations() {
        let t = track("t", vec![slice(0, 100, "a"), slice(200, 350, "b")]);
        assert_eq!(total_busy(&t), 250);
    }

    #[test]
    fn gaps_lists_idle_spans_between_sorted_slices() {
        let t = track(
            "t",
            vec![
                slice(300, 400, "b"),
                slice(100, 200, "a"),
                slice(450, 500, "c"),
            ],
        );
        assert_eq!(gaps(&t), vec![(200, 300), (400, 450)]);
    }

    #[test]
    fn gaps_merge_overlapping_slices() {
        let t = track("t", vec![slice(100, 300, "a"), slice(200, 250, "nested")]);
        assert!(gaps(&t).is_empty());
    }

    #[test]
    fn summary_reports_count_and_busy_time() {
        let tracks = parse("thread-12: 100-200 foo, 300-400 bar, 500-550 baz");
        assert_eq!(summary(&tracks[0]), "thread-12: 3 slice(s), 250 us busy");
    }

    #[test]
    fn empty_track_is_idle() {
        let t = track("idle", Vec::new());
        assert_eq!(total_busy(&t), 0);
        assert!(gaps(&t).is_empty());
        assert_eq!(summary(&t), "idle: 0 slice(s), 0 us busy");
        assert!(expand(std::slice::from_ref(&t), "idle").is_empty());
    }

    #[test]
    fn in_range_keeps_touching_edges_and_sorts() {
        let t = track(
            "t",
            vec![
                slice(300, 400, "b"),
                slice(100, 200, "a"),
                slice(450, 500, "c"),
            ],
        );
        let labels: Vec<&str> = in_range(&t, 150, 350)
            .iter()
            .map(|slice| slice.label.as_str())
            .collect();
        // `a` ends at 150 and `b` starts at 300: both touch the range.
        assert_eq!(labels, vec!["a", "b"]);
        // Reversed bounds are normalised; an empty range keeps the instant.
        assert_eq!(in_range(&t, 350, 150).len(), 2);
        assert_eq!(in_range(&t, 350, 350)[0].label, "b");
        assert!(in_range(&t, 600, 700).is_empty());
    }

    #[test]
    fn by_label_sums_and_orders() {
        let t = track(
            "t",
            vec![
                slice(0, 100, "foo"),
                slice(100, 300, "bar"),
                slice(300, 350, "foo"),
            ],
        );
        assert_eq!(
            by_label(&t),
            vec![("bar".to_string(), 200), ("foo".to_string(), 150)]
        );
        // Per-label busy time adds up to the track total.
        let sum: u64 = by_label(&t).iter().map(|(_, busy)| busy).sum();
        assert_eq!(sum, total_busy(&t));
        assert!(by_label(&track("idle", Vec::new())).is_empty());
    }
}
