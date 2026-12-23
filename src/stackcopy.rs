//! Copy thread stack: copy the selected thread's stack with frame order and
//! source positions intact.
//!
//! The debugger's Frames panel shows one thread's call stack, top frame first.
//! "Copy Stack" puts that list on the clipboard so it can be pasted into a bug
//! report or an editor. Two properties make the paste useful:
//!
//! - frame order is kept exactly as shown, because a reordered stack misleads
//!   a reader about the call chain, and
//! - source positions (`Main.kt:12`) survive, because they are what makes the
//!   pasted stack navigable.
//!
//! This module is the plain-text model behind that button: parse a dump into
//! frames, copy them, and verify the copy. Everything is std only: the module
//! is also verified standalone as its own crate root.

/// One stack frame line, numbered from the top of the selected thread (`0`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub index: usize,
    pub text: String,
}

/// Parse the frame lines of a thread stack, numbered from 0 in input order.
///
/// Only `at ...` lines are frames; thread headers, state lines, monitor lines
/// and `... N more` elision markers are skipped. Numbering counts frames, not
/// input lines, so a noisy dump still yields a contiguous `0..n` stack.
pub fn parse(text: &str) -> Vec<Frame> {
    let mut frames: Vec<Frame> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        // A bare `at ` names nothing; keeping it would add an empty frame.
        let Some(rest) = line.strip_prefix("at ") else {
            continue;
        };
        if rest.trim().is_empty() {
            continue;
        }
        frames.push(Frame {
            index: frames.len(),
            text: line.to_string(),
        });
    }
    frames
}

/// The stack as clipboard text: one frame per line, in frame order.
///
/// No sorting, filtering or dedup: a pasted stack must read exactly like the
/// panel it was copied from.
pub fn copy_text(frames: &[Frame]) -> String {
    frames
        .iter()
        .map(|frame| frame.text.as_str())
        .collect::<Vec<&str>>()
        .join("\n")
}

/// Frame texts that carry a source position, in frame order.
pub fn with_positions(frames: &[Frame]) -> Vec<String> {
    frames
        .iter()
        .filter(|frame| has_position(&frame.text))
        .map(|frame| frame.text.clone())
        .collect()
}

/// Whether `text` has a `:` inside its parentheses: `(Main.kt:12)`.
///
/// `(Native Method)` and `(Unknown Source)` have parens but no position, so
/// they are not counted even though they are real frames.
fn has_position(text: &str) -> bool {
    let Some(open) = text.find('(') else {
        return false;
    };
    let inside = &text[open + 1..];
    let Some(close) = inside.find(')') else {
        return false;
    };
    inside[..close].contains(':')
}

/// Whether `copied` lists the same frames as `original` in the same order.
///
/// `copy_text` is the expected producer; this guards that the copy button did
/// not sort, dedup or drop frames on the way to the clipboard.
pub fn reorder_check(copied: &str, original: &[Frame]) -> bool {
    // `lines` ignores a trailing newline, so a copied block that ends with one
    // still compares equal to the frames it came from.
    copied
        .lines()
        .eq(original.iter().map(|frame| frame.text.as_str()))
}

/// Whether `source` (a file name or path such as `Main.kt`) appears in the
/// copied stack.
pub fn contains_source(copied: &str, source: &str) -> bool {
    // An empty needle matches every line and would report a hit that is not
    // there, so it counts as "no specific file".
    if source.is_empty() {
        return false;
    }
    copied.lines().any(|line| line.contains(source))
}

/// One-line header: `3 frame(s), 2 with positions`.
pub fn summary(frames: &[Frame]) -> String {
    format!(
        "{} frame(s), {} with positions",
        frames.len(),
        with_positions(frames).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real-world shape: a thread header, a state line, frames with and
    /// without positions, a monitor line and an elided tail.
    const STACK: &str = "\"main\" #1 prio=5 tid=0x1
   java.lang.Thread.State: RUNNABLE
\tat com.app.Main.onClick(Main.kt:12)
\tat com.app.View.draw(View.kt:40)
\tat java.lang.reflect.Method.invoke(Native Method)
\t- locked <0x1> (a com.app.Lock)
\t... 3 more";

    fn frames() -> Vec<Frame> {
        parse(STACK)
    }

    #[test]
    fn parse_numbers_frames_in_input_order() {
        let frames = frames();
        assert_eq!(frames.len(), 3, "{frames:?}");
        assert_eq!(frames[0].index, 0);
        assert_eq!(frames[0].text, "at com.app.Main.onClick(Main.kt:12)");
        assert_eq!(frames[1].index, 1);
        assert_eq!(frames[1].text, "at com.app.View.draw(View.kt:40)");
        assert_eq!(frames[2].index, 2);
        assert_eq!(
            frames[2].text,
            "at java.lang.reflect.Method.invoke(Native Method)"
        );
    }

    #[test]
    fn parse_skips_noise_lines() {
        // Header, state, monitor and elision lines are all gone; numbering is
        // contiguous even though the frames were not adjacent in the dump.
        let frames = frames();
        let texts: Vec<&str> = frames.iter().map(|frame| frame.text.as_str()).collect();
        assert!(texts.iter().all(|text| text.starts_with("at ")));
        assert_eq!(
            frames
                .iter()
                .map(|frame| frame.index)
                .collect::<Vec<usize>>(),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn copy_keeps_frame_order() {
        let copied = copy_text(&frames());
        assert_eq!(
            copied,
            "at com.app.Main.onClick(Main.kt:12)\n\
             at com.app.View.draw(View.kt:40)\n\
             at java.lang.reflect.Method.invoke(Native Method)"
        );
        assert!(reorder_check(&copied, &frames()));
    }

    #[test]
    fn with_positions_filters_frames_without_source() {
        let positioned = with_positions(&frames());
        assert_eq!(
            positioned,
            vec![
                "at com.app.Main.onClick(Main.kt:12)".to_string(),
                "at com.app.View.draw(View.kt:40)".to_string(),
            ]
        );
    }

    #[test]
    fn reorder_check_true_and_false() {
        let original = frames();
        let copied = copy_text(&original);
        assert!(reorder_check(&copied, &original));

        // Same frames, swapped: the order no longer matches.
        let mut lines: Vec<&str> = copied.lines().collect();
        lines.swap(0, 1);
        assert!(!reorder_check(&lines.join("\n"), &original));

        // A dropped frame is also a mismatch.
        assert!(!reorder_check(
            &copied.lines().take(2).collect::<Vec<&str>>().join("\n"),
            &original
        ));
    }

    #[test]
    fn contains_source_true_and_false() {
        let copied = copy_text(&frames());
        assert!(contains_source(&copied, "Main.kt"));
        assert!(contains_source(&copied, "View.kt"));
        assert!(!contains_source(&copied, "Missing.kt"));
        // An empty source names no file.
        assert!(!contains_source(&copied, ""));
    }

    #[test]
    fn summary_counts_frames_and_positions() {
        assert_eq!(summary(&frames()), "3 frame(s), 2 with positions");
    }

    #[test]
    fn empty_input_is_empty() {
        let frames = parse("");
        assert!(frames.is_empty());
        assert_eq!(copy_text(&[]), "");
        assert!(with_positions(&[]).is_empty());
        assert!(reorder_check("", &[]));
        assert_eq!(summary(&[]), "0 frame(s), 0 with positions");
        assert!(!contains_source("", "Main.kt"));
    }
}
