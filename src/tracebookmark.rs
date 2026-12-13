//! Trace event bookmarks: named points in a trace timeline.
//!
//! A bookmark remembers both a timestamp and the track it was taken on, so
//! jumping back to it can move the view to another track instead of only
//! scrolling the current one. The text form is one bookmark per line:
//!
//! ```text
//! name=start ts=100 track=1
//! ```
//!
//! Fields are whitespace separated `key=value` pairs; unknown keys are ignored
//! so a newer producer cannot break this reader, and lines missing `name`,
//! `ts` or `track` are dropped on their own.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

use std::collections::BTreeSet;

/// One named point in a trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub name: String,
    pub ts: u64,
    pub track: u32,
}

/// Parse bookmark lines, sorted by name.
///
/// Sorting here (rather than at every use site) gives lists, summaries and
/// lookups one deterministic order regardless of how the capture was written.
/// A malformed line is skipped instead of hiding the rest of the file.
pub fn parse(text: &str) -> Vec<Bookmark> {
    let mut bookmarks = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut name: Option<String> = None;
        let mut ts: Option<u64> = None;
        let mut track: Option<u32> = None;
        for token in line.split_whitespace() {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            match key {
                "name" => name = Some(value.to_string()),
                "ts" => ts = value.parse().ok(),
                "track" => track = value.parse().ok(),
                // Other fields belong to producers we do not know about yet.
                _ => {}
            }
        }
        if let (Some(name), Some(ts), Some(track)) = (name, ts, track) {
            bookmarks.push(Bookmark { name, ts, track });
        }
    }
    bookmarks.sort_by(|a, b| a.name.cmp(&b.name));
    bookmarks
}

/// Add a bookmark, replacing any bookmark that already has the same name.
///
/// Keeping one entry per name means `jump` and `remove` can never be ambiguous
/// about which bookmark they act on.
pub fn add(bookmarks: &[Bookmark], name: &str, ts: u64, track: u32) -> Vec<Bookmark> {
    let mut next = bookmarks.to_vec();
    match next.iter_mut().find(|bookmark| bookmark.name == name) {
        Some(existing) => {
            existing.ts = ts;
            existing.track = track;
        }
        None => next.push(Bookmark {
            name: name.to_string(),
            ts,
            track,
        }),
    }
    next
}

/// Target timestamp and track for a bookmark, or `None` when it is unknown.
///
/// `current_track` deliberately does not filter the result: jumping from one
/// track to a bookmark on another must move the view, which is the reason a
/// bookmark stores its track at all. The argument is kept so callers can pass
/// the state they already have without a special case.
pub fn jump(bookmarks: &[Bookmark], name: &str, current_track: u32) -> Option<(u64, u32)> {
    let _ = current_track;
    bookmarks
        .iter()
        .find(|bookmark| bookmark.name == name)
        .map(|bookmark| (bookmark.ts, bookmark.track))
}

/// Bookmarks that are not on `track`, in the order they were stored.
pub fn from_other_track<'a>(bookmarks: &'a [Bookmark], track: u32) -> Vec<&'a Bookmark> {
    bookmarks
        .iter()
        .filter(|bookmark| bookmark.track != track)
        .collect()
}

/// Remove the bookmark with `name`, if any.
pub fn remove(bookmarks: &[Bookmark], name: &str) -> Vec<Bookmark> {
    bookmarks
        .iter()
        .filter(|bookmark| bookmark.name != name)
        .cloned()
        .collect()
}

/// One line for the status bar: bookmark count and how many tracks they span.
pub fn summary(bookmarks: &[Bookmark]) -> String {
    let tracks: BTreeSet<u32> = bookmarks.iter().map(|bookmark| bookmark.track).collect();
    format!(
        "{} bookmark(s) on {} track(s)",
        bookmarks.len(),
        tracks.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmark(name: &str, ts: u64, track: u32) -> Bookmark {
        Bookmark {
            name: name.to_string(),
            ts,
            track,
        }
    }

    #[test]
    fn parse_two_sorted_by_name() {
        // Deliberately out of order, with an unknown field and a bad line.
        let bookmarks = parse(
            "name=zeta ts=300 track=2 extra=ignored\n\
             name=alpha ts=100 track=1\n\
             name=broken ts=oops track=1",
        );
        assert_eq!(
            bookmarks,
            vec![bookmark("alpha", 100, 1), bookmark("zeta", 300, 2)]
        );
    }

    #[test]
    fn add_new_bookmark() {
        let bookmarks = add(&[bookmark("a", 1, 0)], "b", 2, 1);
        assert_eq!(bookmarks, vec![bookmark("a", 1, 0), bookmark("b", 2, 1)]);
    }

    #[test]
    fn add_replaces_same_name() {
        let bookmarks = add(&[bookmark("a", 1, 0), bookmark("b", 2, 1)], "a", 9, 3);
        assert_eq!(bookmarks, vec![bookmark("a", 9, 3), bookmark("b", 2, 1)]);
    }

    #[test]
    fn jump_from_same_track() {
        assert_eq!(jump(&[bookmark("a", 100, 2)], "a", 2), Some((100, 2)));
    }

    #[test]
    fn jump_from_other_track_returns_target_track() {
        assert_eq!(jump(&[bookmark("a", 100, 2)], "a", 7), Some((100, 2)));
    }

    #[test]
    fn from_other_track_excludes_current_track() {
        let all = vec![
            bookmark("a", 1, 0),
            bookmark("b", 2, 1),
            bookmark("c", 3, 0),
        ];
        assert_eq!(from_other_track(&all, 0), vec![&all[1]]);
    }

    #[test]
    fn remove_drops_by_name() {
        let bookmarks = remove(&[bookmark("a", 1, 0), bookmark("b", 2, 0)], "a");
        assert_eq!(bookmarks, vec![bookmark("b", 2, 0)]);
    }

    #[test]
    fn summary_counts_bookmarks_and_tracks() {
        let bookmarks = vec![
            bookmark("a", 1, 0),
            bookmark("b", 2, 1),
            bookmark("c", 3, 0),
        ];
        assert_eq!(summary(&bookmarks), "3 bookmark(s) on 2 track(s)");
    }

    #[test]
    fn empty_input_has_empty_views() {
        assert!(parse("").is_empty());
        assert_eq!(jump(&[], "a", 0), None);
        assert!(from_other_track(&[], 0).is_empty());
        assert_eq!(summary(&[]), "0 bookmark(s) on 0 track(s)");
    }
}
