//! CPU flame chart: folded stacks in, aggregate frames laid out on a timeline.
//!
//! Each sample is a root-first stack plus how often it was observed. Stacks
//! sharing a prefix are merged into one frame whose duration is the summed
//! count, and children are packed left to right inside their parent, so a
//! frame's width is its inclusive time and its depth is its stack depth. The
//! chart can then be drilled: [`hot_path`] finds the widest frames and
//! [`callers`] walks back from a frame to the frames that invoked it.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

use std::collections::{BTreeMap, HashMap};

/// One aggregate frame placed on the chart timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub name: String,
    /// Left edge in samples, relative to the start of the whole chart.
    pub start: u64,
    /// Aggregate duration in samples.
    pub dur: u64,
    /// Stack depth: roots are 0.
    pub depth: usize,
}

/// Aggregated tree node: inclusive weight plus children by name.
#[derive(Default)]
struct Node {
    weight: u64,
    children: BTreeMap<String, Node>,
}

/// Aggregate `samples` into frames.
///
/// Each sample is `(stack root-first, count)`; a frame's duration is the
/// count of every sample whose stack passes through it. Children are laid out
/// inside their parent in name order, which keeps the chart stable for a
/// given recording. The result is pre-order, parents before children.
pub fn from_samples(samples: &[(Vec<String>, u32)]) -> Vec<Frame> {
    let mut root: BTreeMap<String, Node> = BTreeMap::new();
    for (stack, count) in samples {
        // A zero-count stack carries no time and would only add empty frames.
        if *count == 0 {
            continue;
        }
        let mut level = &mut root;
        for frame in stack {
            let node = level.entry(frame.clone()).or_default();
            node.weight = node.weight.saturating_add(u64::from(*count));
            level = &mut node.children;
        }
    }
    let mut frames = Vec::new();
    let mut cursor = 0;
    layout(&root, 0, &mut cursor, &mut frames);
    frames
}

/// Emit `children` in name order, packing them left to right from `cursor`.
fn layout(
    children: &BTreeMap<String, Node>,
    depth: usize,
    cursor: &mut u64,
    out: &mut Vec<Frame>,
) {
    for (name, node) in children {
        let start = *cursor;
        out.push(Frame {
            name: name.clone(),
            start,
            dur: node.weight,
            depth,
        });
        // Children share the parent's left edge and its width budget; any
        // remainder is the frame's self time.
        let mut child_cursor = start;
        layout(&node.children, depth + 1, &mut child_cursor, out);
        *cursor = (*cursor).saturating_add(node.weight);
    }
}

/// The `limit` widest frames, duration descending.
///
/// Name and position break ties so equal widths keep a stable order.
pub fn hot_path(frames: &[Frame], limit: usize) -> Vec<&Frame> {
    let mut ranked: Vec<&Frame> = frames.iter().collect();
    ranked.sort_by(|a, b| {
        b.dur.cmp(&a.dur)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.depth.cmp(&b.depth))
            .then_with(|| a.start.cmp(&b.start))
    });
    ranked.truncate(limit);
    ranked
}

/// Callers of every frame named `name`, ranked by time spent under them.
///
/// Pre-order output means a frame's ancestors are exactly the frames still
/// open at lower depths, so one depth-indexed stack finds every parent. A
/// root frame has no caller; unknown names yield an empty list.
pub fn callers(frames: &[Frame], name: &str) -> Vec<String> {
    let mut totals: HashMap<String, u64> = HashMap::new();
    let mut open: Vec<&Frame> = Vec::new();
    for frame in frames {
        // Close anything at this depth or deeper before looking for a parent.
        open.truncate(frame.depth);
        if let Some(parent) = open.last() {
            let inside = parent.start <= frame.start
                && frame.start.saturating_add(frame.dur)
                    <= parent.start.saturating_add(parent.dur);
            if inside && frame.name == name {
                let slot = totals.entry(parent.name.clone()).or_insert(0);
                *slot = slot.saturating_add(frame.dur);
            }
        }
        // Only a frame with all its ancestors open can parent the next one.
        if open.len() == frame.depth {
            open.push(frame);
        }
    }
    let mut ranked: Vec<(String, u64)> = totals.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.into_iter().map(|(name, _)| name).collect()
}

/// One line describing the chart: frames, levels and total samples.
pub fn summary(frames: &[Frame]) -> String {
    let levels = frames
        .iter()
        .map(|frame| frame.depth + 1)
        .max()
        .unwrap_or(0);
    let samples = frames
        .iter()
        .filter(|frame| frame.depth == 0)
        .fold(0u64, |sum, frame| sum.saturating_add(frame.dur));
    format!(
        "{} frame(s), {} level(s), {} sample(s)",
        frames.len(),
        levels,
        samples
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(stack: &[&str], count: u32) -> (Vec<String>, u32) {
        (stack.iter().map(|frame| frame.to_string()).collect(), count)
    }

    fn frame(name: &str, start: u64, dur: u64, depth: usize) -> Frame {
        Frame {
            name: name.to_string(),
            start,
            dur,
            depth,
        }
    }

    #[test]
    fn from_samples_aggregates_shared_prefixes() {
        let frames = from_samples(&[
            sample(&["main", "load"], 3),
            sample(&["main", "save"], 2),
            sample(&["main"], 5),
        ]);
        assert_eq!(
            frames,
            vec![
                frame("main", 0, 10, 0),
                frame("load", 0, 3, 1),
                frame("save", 3, 2, 1),
            ]
        );
    }

    #[test]
    fn roots_are_packed_in_name_order() {
        let frames = from_samples(&[sample(&["b"], 3), sample(&["a"], 2)]);
        assert_eq!(frames, vec![frame("a", 0, 2, 0), frame("b", 2, 3, 0)]);
    }

    #[test]
    fn recursion_stays_a_finite_tree() {
        let frames = from_samples(&[sample(&["a", "a"], 1)]);
        assert_eq!(frames, vec![frame("a", 0, 1, 0), frame("a", 0, 1, 1)]);
    }

    #[test]
    fn zero_counts_and_empty_stacks_add_no_frames() {
        assert!(from_samples(&[sample(&["a"], 0), sample(&[], 4)]).is_empty());
    }

    #[test]
    fn hot_path_sorts_by_duration_then_name_and_limits() {
        let frames = vec![
            frame("b", 0, 5, 0),
            frame("a", 5, 5, 0),
            frame("c", 10, 9, 0),
        ];
        assert_eq!(hot_path(&frames, 2), vec![&frames[2], &frames[1]]);
        assert!(hot_path(&frames, 0).is_empty());
    }

    #[test]
    fn callers_ranks_parents_by_time_under_them() {
        let frames = from_samples(&[
            sample(&["main", "work"], 5),
            sample(&["worker", "work"], 3),
        ]);
        assert_eq!(
            callers(&frames, "work"),
            vec!["main".to_string(), "worker".to_string()]
        );
        assert!(callers(&frames, "main").is_empty());
        assert!(callers(&frames, "missing").is_empty());
    }

    #[test]
    fn summary_reports_frames_levels_and_samples() {
        let frames = from_samples(&[sample(&["main", "load"], 3), sample(&["main"], 5)]);
        assert_eq!(summary(&frames), "2 frame(s), 2 level(s), 8 sample(s)");
        assert_eq!(summary(&[]), "0 frame(s), 0 level(s), 0 sample(s)");
    }
}
