//! Step Into: enter a called method when source and debug information are
//! available.
//!
//! The paused stack is innermost frame first, so the method called by frame
//! `n` is frame `n + 1`. Stepping into is only offered when that callee has a
//! source file the IDE can open; otherwise the debugger would land on bytecode
//! with nothing to show. This module answers that question and spells out the
//! JDWP command the IDE sends.

/// One frame of a paused call stack, innermost first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Fully qualified class, e.g. `com.app.Main`.
    pub class: String,
    /// Method currently executing in the frame, e.g. `onClick`.
    pub method: String,
    /// Source path as shown in the stack view, e.g. `src/main/Main.kt`.
    pub path: String,
    /// 1-based line number in `path`.
    pub line: usize,
}

/// Last component of a path.
///
/// The debugger may report either separator depending on where the path came
/// from (device, Windows host, build cache), so both are recognized.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or("")
}

/// One-line frame label: `com.app.Main.onClick (Main.kt:42)`.
///
/// Only the file name is shown; the full path would make the stack view wide
/// without adding information the user needs at a glance.
pub fn describe(frame: &Frame) -> String {
    format!(
        "{}.{} ({}:{})",
        frame.class,
        frame.method,
        file_name(&frame.path),
        frame.line
    )
}

/// Whether `frame` has a source file among `known_files`.
///
/// Matching is by file name, case-insensitively: a known entry may be a bare
/// name (`Main.kt`) or a full path (`C:\app\Main.kt`), and Windows and the
/// device disagree about case.
pub fn has_source(frame: &Frame, known_files: &[String]) -> bool {
    let name = file_name(&frame.path);
    if name.is_empty() {
        return false;
    }
    known_files
        .iter()
        .any(|known| name.eq_ignore_ascii_case(file_name(known)))
}

fn is_ident(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Whether `line` calls `method`.
///
/// The name must be a whole identifier followed by `(`: `click(` inside
/// `onClick(` is a suffix of a longer name, not a call to `click`.
fn mentions_call(line: &str, method: &str) -> bool {
    if method.is_empty() {
        return false;
    }
    let needle = format!("{method}(");
    let mut search = 0;
    while let Some(offset) = line[search..].find(&needle) {
        let start = search + offset;
        let before = line[..start].chars().next_back();
        if before.is_none_or(|ch| !is_ident(ch)) {
            return true;
        }
        search = start + needle.len();
    }
    false
}

/// Index of the first frame whose method is called on `line`.
pub fn target_index(line: &str, frames: &[Frame]) -> Option<usize> {
    frames
        .iter()
        .position(|frame| mentions_call(line, &frame.method))
}

/// The frame called by frame `index`, or `None` at the bottom of the stack.
fn callee(frames: &[Frame], index: usize) -> Option<&Frame> {
    // `checked_add` keeps a stale index from overflowing instead of panicking.
    let next = index.checked_add(1)?;
    frames.get(next)
}

/// Whether frame `index` can be stepped into.
pub fn can_step_into(frames: &[Frame], index: usize, known_files: &[String]) -> bool {
    callee(frames, index).is_some_and(|frame| has_source(frame, known_files))
}

/// Debugger arguments for stepping into `thread_id`.
///
/// `size` is the stack depth the request was built against, so the debugger
/// can reject a reply that no longer matches the paused thread.
pub fn step_args(thread_id: u64, size: usize) -> Vec<String> {
    [
        "Step",
        "thread",
        &thread_id.to_string(),
        "size",
        &size.to_string(),
        "depth",
        "into",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// Why Step Into is unavailable, or `None` when the callee has source.
pub fn blocked_reason(frames: &[Frame], index: usize, known_files: &[String]) -> Option<String> {
    match callee(frames, index) {
        None => Some("no callee frame".to_string()),
        Some(frame) if has_source(frame, known_files) => None,
        Some(frame) => Some(format!("no source for {}", describe(frame))),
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

    /// Three frames: an app method, the method it calls, and the platform entry.
    fn stack() -> Vec<Frame> {
        vec![
            frame("com.app.Main", "onClick", "Main.kt", 42),
            frame("com.app.Main", "openDetail", "Detail.kt", 7),
            frame(
                "android.app.Activity",
                "performLaunch",
                "Activity.java",
                800,
            ),
        ]
    }

    #[test]
    fn describe_shows_only_the_file_name() {
        assert_eq!(
            describe(&frame("com.app.Main", "onClick", "src/main/Main.kt", 42)),
            "com.app.Main.onClick (Main.kt:42)"
        );
        assert_eq!(
            describe(&frame("com.app.Main", "onClick", r"C:\app\Main.kt", 42)),
            "com.app.Main.onClick (Main.kt:42)"
        );
    }

    #[test]
    fn has_source_matches_known_files_by_name() {
        let target = frame("com.app.Main", "onClick", "src/main/Main.kt", 42);
        assert!(has_source(&target, &["Main.kt".to_string()]));
        assert!(has_source(&target, &[r"C:\project\Main.kt".to_string()]));
        // Windows and the device disagree about case.
        assert!(has_source(&target, &["main.kt".to_string()]));
    }

    #[test]
    fn has_source_misses_unknown_files() {
        let target = frame("com.app.Main", "onClick", "Main.kt", 42);
        assert!(!has_source(&target, &["Detail.kt".to_string()]));
        assert!(!has_source(&target, &[]));
    }

    #[test]
    fn target_index_finds_the_called_method() {
        let frames = stack();
        assert_eq!(target_index("openDetail(id)", &frames), Some(1));
        assert_eq!(target_index("onClick(view)", &frames), Some(0));
    }

    #[test]
    fn target_index_rejects_a_suffix_of_a_longer_method() {
        let frames = vec![
            frame("com.app.Main", "click", "Main.kt", 1),
            frame("com.app.Main", "onClick", "Main.kt", 2),
        ];
        assert_eq!(target_index("onClick(view)", &frames), Some(1));
    }

    #[test]
    fn target_index_is_none_without_a_call() {
        assert_eq!(target_index("val x = 1", &stack()), None);
        assert_eq!(target_index("", &[]), None);
    }

    #[test]
    fn can_step_into_requires_a_callee_with_source() {
        let frames = stack();
        assert!(can_step_into(&frames, 0, &["Detail.kt".to_string()]));
        assert!(!can_step_into(&frames, 0, &["Main.kt".to_string()]));
        // The bottom frame has no callee even when its source is known.
        assert!(!can_step_into(
            &frames,
            frames.len() - 1,
            &["Activity.java".to_string()]
        ));
    }

    #[test]
    fn blocked_reason_names_the_missing_source() {
        let frames = stack();
        assert_eq!(blocked_reason(&frames, 0, &["Detail.kt".to_string()]), None);
        assert_eq!(
            blocked_reason(&frames, 0, &["Main.kt".to_string()]).as_deref(),
            Some("no source for com.app.Main.openDetail (Detail.kt:7)")
        );
    }

    #[test]
    fn blocked_reason_reports_no_callee() {
        let frames = stack();
        assert_eq!(
            blocked_reason(&frames, frames.len() - 1, &[]).as_deref(),
            Some("no callee frame")
        );
        assert_eq!(
            blocked_reason(&[], 0, &[]).as_deref(),
            Some("no callee frame")
        );
    }

    #[test]
    fn step_args_spell_out_the_debugger_command() {
        assert_eq!(
            step_args(7, 3),
            ["Step", "thread", "7", "size", "3", "depth", "into"]
        );
    }
}
