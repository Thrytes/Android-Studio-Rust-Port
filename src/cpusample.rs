//! CPU call-stack sampling: folded stacks in, per-method totals and a flame
//! tree out.
//!
//! Samplers usually emit the folded format: one stack per line, frames
//! root-first separated by `;`, and an optional count after the last space
//! (`com.app.Main.foo;com.app.Main.bar 12`). A line without a count is one
//! sample. Identical stacks are merged so downstream passes see one entry.
//!
//! `self_time` attributes a sample to its leaf frame only; `total_time`
//! attributes it to every frame on the stack (inclusive). `flame_lines` renders
//! the same data as an indented text tree for the flame view.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

use std::collections::{BTreeMap, HashMap, HashSet};

/// One stack with the number of samples that observed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    /// Frames root-first: `stack[0]` is the entry point, the last element the
    /// leaf where the sample was taken.
    pub stack: Vec<String>,
    /// How many times this exact stack was sampled.
    pub count: u32,
}

/// Parse folded stacks, merging identical stacks by adding their counts.
///
/// Blank lines are skipped and a missing count means one sample. First
/// appearance order is kept so the output is stable for a given input.
pub fn parse(text: &str) -> Vec<Sample> {
    let mut samples: Vec<Sample> = Vec::new();
    // Stack -> index in `samples`, so a duplicate only updates the count.
    let mut index: HashMap<Vec<String>, usize> = HashMap::new();
    for line in text.lines() {
        let Some((stack, count)) = parse_line(line) else {
            continue;
        };
        match index.get(&stack) {
            Some(&i) => {
                // Counts come from the sampler and can overflow on corrupt
                // input; saturate instead of panicking in debug builds.
                samples[i].count = samples[i].count.saturating_add(count);
            }
            None => {
                index.insert(stack.clone(), samples.len());
                samples.push(Sample { stack, count });
            }
        }
    }
    samples
}

/// Split one folded line into its frames and count, or `None` if blank.
fn parse_line(line: &str) -> Option<(Vec<String>, u32)> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    // The count is the last whitespace-separated token when it parses as a
    // number. Frame names may contain spaces, hence splitting from the right.
    let (stack_text, count) = match line.rsplit_once(char::is_whitespace) {
        Some((head, tail)) => match tail.parse::<u32>() {
            Ok(count) => (head, count),
            Err(_) => (line, 1),
        },
        None => (line, 1),
    };
    let stack: Vec<String> = stack_text
        .split(';')
        .map(str::trim)
        .filter(|frame| !frame.is_empty())
        .map(str::to_string)
        .collect();
    // A line of only separators carries no frame to attribute.
    if stack.is_empty() {
        return None;
    }
    Some((stack, count))
}

/// Add `count` samples to `name`, saturating on overflow.
fn add(totals: &mut HashMap<String, u32>, name: &str, count: u32) {
    let slot = totals.entry(name.to_string()).or_insert(0);
    *slot = slot.saturating_add(count);
}

/// Turn per-frame counts into a ranked list: count descending, then name.
///
/// The name tiebreak keeps output deterministic across runs because
/// `HashMap` iteration order is not.
fn ranked(totals: HashMap<String, u32>) -> Vec<(String, u32)> {
    let mut entries: Vec<(String, u32)> = totals.into_iter().collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    entries
}

/// Total samples per leaf frame: a sample only counts toward the method that
/// was executing (`stack.last()`), not its callers.
pub fn self_time(samples: &[Sample]) -> Vec<(String, u32)> {
    let mut totals = HashMap::new();
    for sample in samples {
        if let Some(leaf) = sample.stack.last() {
            add(&mut totals, leaf, sample.count);
        }
    }
    ranked(totals)
}

/// Total samples per frame, inclusive: a frame counts for every sample whose
/// stack contains it, at any depth.
///
/// Recursion can repeat a frame inside one stack; it is still one sample for
/// that method, so repeated occurrences are skipped per sample.
pub fn total_time(samples: &[Sample]) -> Vec<(String, u32)> {
    let mut totals = HashMap::new();
    for sample in samples {
        let mut seen = HashSet::new();
        for frame in &sample.stack {
            if seen.insert(frame.as_str()) {
                add(&mut totals, frame, sample.count);
            }
        }
    }
    ranked(totals)
}

/// `count` as a percentage of `total`, rounded to two decimals.
///
/// A zero total has no meaningful percentage, so it reports 0.0 instead of
/// dividing by zero.
pub fn percent(count: u32, total: u32) -> f32 {
    if total == 0 {
        return 0.0;
    }
    // f64 keeps the intermediate exact enough that rounding to two decimals
    // happens before the lossy cast to f32.
    let pct = f64::from(count) * 100.0 / f64::from(total);
    ((pct * 100.0).round() / 100.0) as f32
}

/// The `limit` hottest leaf frames, by self time.
pub fn top(samples: &[Sample], limit: usize) -> Vec<(String, u32)> {
    let mut entries = self_time(samples);
    entries.truncate(limit);
    entries
}

/// One node of the flame tree: every frame is a child of its caller.
#[derive(Default)]
struct Node {
    /// Samples whose stack passed through this frame (inclusive).
    count: u32,
    children: BTreeMap<String, Node>,
}

/// Indented text tree of the samples, e.g. `com.app.Main 100` followed by
/// two-space indented children with their own counts.
///
/// Counts are inclusive and match `total_time`; siblings are sorted by count
/// descending, then by name.
pub fn flame_lines(samples: &[Sample]) -> Vec<String> {
    let mut root = Node::default();
    for sample in samples {
        let mut node = &mut root;
        let mut seen = HashSet::new();
        for frame in &sample.stack {
            node = node.children.entry(frame.clone()).or_default();
            // Same recursion rule as `total_time`: one sample counts once per
            // method even when the method repeats in the stack.
            if seen.insert(frame.as_str()) {
                node.count = node.count.saturating_add(sample.count);
            }
        }
    }
    let mut lines = Vec::new();
    push_flame(&root, 0, &mut lines);
    lines
}

/// Depth-first walk emitting one line per frame, children after their parent.
fn push_flame(node: &Node, depth: usize, out: &mut Vec<String>) {
    let mut children: Vec<(&String, &Node)> = node.children.iter().collect();
    children.sort_by(|a, b| b.1.count.cmp(&a.1.count).then_with(|| a.0.cmp(b.0)));
    for (name, child) in children {
        // Two spaces per level: the tree is read as an outline, so indentation
        // is the only thing showing depth.
        out.push(format!("{}{} {}", "  ".repeat(depth), name, child.count));
        push_flame(child, depth + 1, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small constructor so tests read as stacks plus a count.
    fn sample(stack: &[&str], count: u32) -> Sample {
        Sample {
            stack: stack.iter().map(|frame| frame.to_string()).collect(),
            count,
        }
    }

    #[test]
    fn parses_two_stacks() {
        let samples = parse(
            "com.app.Main.foo;com.app.Main.bar 12\n\
             com.app.Main;com.app.Worker.run\n",
        );
        assert_eq!(samples.len(), 2);
        assert_eq!(
            samples[0],
            sample(&["com.app.Main.foo", "com.app.Main.bar"], 12)
        );
        assert_eq!(
            samples[1],
            sample(&["com.app.Main", "com.app.Worker.run"], 1)
        );
    }

    #[test]
    fn missing_count_defaults_to_one() {
        assert_eq!(parse("a;b"), vec![sample(&["a", "b"], 1)]);
    }

    #[test]
    fn duplicate_stacks_add_counts() {
        let samples = parse("a;b 2\na;b 3\nc 4\n");
        assert_eq!(samples, vec![sample(&["a", "b"], 5), sample(&["c"], 4)]);
    }

    #[test]
    fn self_time_counts_leaf_only() {
        let samples = parse("a;b 2\na;c 3\n");
        assert_eq!(
            self_time(&samples),
            vec![("c".to_string(), 3), ("b".to_string(), 2)]
        );
    }

    #[test]
    fn total_time_counts_every_frame() {
        let samples = parse("a;b;c 2\na;b 1\n");
        assert_eq!(
            total_time(&samples),
            vec![
                ("a".to_string(), 3),
                ("b".to_string(), 3),
                ("c".to_string(), 2),
            ]
        );
    }

    #[test]
    fn percent_rounds_to_two_decimals() {
        assert_eq!(percent(1, 4), 25.0);
        assert!((percent(1, 3) - 33.33).abs() < 0.001);
        assert!((percent(2, 3) - 66.67).abs() < 0.001);
    }

    #[test]
    fn percent_with_zero_total_is_zero() {
        assert_eq!(percent(7, 0), 0.0);
    }

    #[test]
    fn top_caps_self_time() {
        let samples = parse("a;x 3\na;y 2\na;z 1\n");
        assert_eq!(
            top(&samples, 2),
            vec![("x".to_string(), 3), ("y".to_string(), 2)]
        );
    }

    #[test]
    fn flame_lines_indent_children() {
        let samples = parse("com.app.Main;com.app.Main.foo 3\ncom.app.Main;com.app.Main.bar 1\n");
        assert_eq!(
            flame_lines(&samples),
            vec![
                "com.app.Main 4",
                "  com.app.Main.foo 3",
                "  com.app.Main.bar 1",
            ]
        );
    }

    #[test]
    fn empty_input_yields_empty_output() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n").is_empty());
        assert!(self_time(&[]).is_empty());
        assert!(total_time(&[]).is_empty());
        assert!(top(&[], 3).is_empty());
        assert!(flame_lines(&[]).is_empty());
    }
}
