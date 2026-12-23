//! Step Out: resume in the frame that called the current one.
//!
//! Stepping out is only possible while the debugger sits somewhere that has a
//! caller. The stack is kept innermost frame first, so the caller of frame
//! `n` is frame `n + 1`; the last frame is the bottom of the stack and has
//! nowhere to return to. This module answers that question for the IDE's
//! Step Out action and spells out the debugger command it sends.

/// One frame of a paused call stack, innermost first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Fully qualified class, e.g. `com.app.Main`.
    pub class: String,
    /// Method currently executing in the frame, e.g. `onClick`.
    pub method: String,
    /// Source path as shown in the stack view, e.g. `Main.kt`.
    pub path: String,
    /// 1-based line number in `path`.
    pub line: usize,
}

/// The frame that called `current`, or `None` at the bottom of the stack.
pub fn caller(frames: &[Frame], current: usize) -> Option<&Frame> {
    // Innermost-first means the caller is the next entry outwards. `checked_add`
    // keeps a stale index from overflowing instead of panicking.
    let next = current.checked_add(1)?;
    frames.get(next)
}

/// Description of the caller of `current`; `None` when there is none.
pub fn returns_to(frames: &[Frame], current: usize) -> Option<String> {
    caller(frames, current).map(describe)
}

/// One-line frame label: `com.app.Main.onClick (Main.kt:42)`.
pub fn describe(frame: &Frame) -> String {
    format!(
        "{}.{} ({}:{})",
        frame.class, frame.method, frame.path, frame.line
    )
}

/// Number of frames on the stack.
pub fn depth(frames: &[Frame]) -> usize {
    frames.len()
}

/// Debugger arguments for stepping out of `thread_id`.
///
/// `size` is the stack depth the request was built against, so the debugger can
/// reject a reply that no longer matches the paused thread.
pub fn step_args(thread_id: u64, size: usize) -> Vec<String> {
    [
        "Step",
        "thread",
        &thread_id.to_string(),
        "size",
        &size.to_string(),
        "depth",
        "out",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// Why Step Out is unavailable, or `None` when a caller exists.
pub fn blocked_reason(frames: &[Frame], current: usize) -> Option<String> {
    if caller(frames, current).is_some() {
        None
    } else {
        Some("already at the bottom of the stack".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(class: &str, method: &str, path: &str, line: usize) -> Frame {
        Frame {
            class: class.to_string(),
            method: method.to_string(),
            path: path.to_string(),
            line,
        }
    }

    /// Three frames: an app method, its caller, and the platform entry point.
    fn stack() -> Vec<Frame> {
        vec![
            frame("com.app.Main", "onClick", "Main.kt", 42),
            frame("com.app.Main", "onCreate", "Main.kt", 10),
            frame(
                "android.app.Activity",
                "performLaunch",
                "Activity.java",
                800,
            ),
        ]
    }

    #[test]
    fn caller_is_the_next_frame_out() {
        let frames = stack();
        let caller = caller(&frames, 0).expect("caller exists");
        assert_eq!(caller.method, "onCreate");
        assert_eq!(caller.line, 10);
    }

    #[test]
    fn top_level_frame_has_no_caller() {
        let frames = stack();
        assert!(caller(&frames, frames.len() - 1).is_none());
        // An index past the stack is treated like the bottom, not a panic.
        assert!(caller(&frames, 99).is_none());
    }

    #[test]
    fn returns_to_describes_the_caller() {
        let frames = stack();
        assert_eq!(
            returns_to(&frames, 0).as_deref(),
            Some("com.app.Main.onCreate (Main.kt:10)")
        );
        assert_eq!(returns_to(&frames, frames.len() - 1), None);
    }

    #[test]
    fn describe_joins_class_method_path_and_line() {
        assert_eq!(
            describe(&frame("com.app.Main", "onClick", "Main.kt", 42)),
            "com.app.Main.onClick (Main.kt:42)"
        );
    }

    #[test]
    fn depth_counts_frames() {
        assert_eq!(depth(&stack()), 3);
        assert_eq!(depth(&[]), 0);
    }

    #[test]
    fn step_args_spell_out_the_debugger_command() {
        assert_eq!(
            step_args(7, 3),
            ["Step", "thread", "7", "size", "3", "depth", "out"]
        );
    }

    #[test]
    fn blocked_reason_is_none_when_a_caller_exists() {
        let frames = stack();
        assert_eq!(blocked_reason(&frames, 0), None);
    }

    #[test]
    fn blocked_reason_reports_the_bottom_of_the_stack() {
        let frames = stack();
        assert_eq!(
            blocked_reason(&frames, frames.len() - 1).as_deref(),
            Some("already at the bottom of the stack")
        );
    }

    #[test]
    fn empty_stack_has_no_caller() {
        assert!(caller(&[], 0).is_none());
        assert_eq!(returns_to(&[], 0), None);
        assert_eq!(depth(&[]), 0);
        assert_eq!(
            blocked_reason(&[], 0).as_deref(),
            Some("already at the bottom of the stack")
        );
    }
}
