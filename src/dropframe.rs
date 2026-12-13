//! Drop stack frame: re-enter an earlier method on a JVM that supports it.
//!
//! A debugger can pop frames only when the target JVM advertises
//! `canPopFrames` (JDWP `PopFrames`). Dropping to frame #N discards the frames
//! above it, so execution resumes in #N and the code that already ran above
//! that point runs again: the side effects are real and worth a warning.
//! This module keeps the stack model, the re-entry plan and the warning text
//! separate from the debugger transport so they can be tested on their own.

/// One entry in the call stack, numbered from the top (`index` 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub index: usize,
    pub class: String,
    pub method: String,
}

/// Parse `at com.app.Main.onClick(Main.kt:12)` trace lines into frames
/// numbered from 0, sorted by index.
///
/// Lines that are not `at ...` entries (exception headers, `Caused by:`
/// chains, blank lines) are skipped. The source location in parentheses is
/// not part of the frame identity, so it is dropped.
pub fn parse(text: &str) -> Vec<Frame> {
    let mut frames = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        // Why: every JVM frame line starts with "at "; anything else is a
        // message or an exception header, not a frame.
        let rest = match line.strip_prefix("at ") {
            Some(rest) => rest,
            None => continue,
        };
        // The location varies between builds and source maps; keep only the
        // stable class.method part.
        let signature = rest.split('(').next().unwrap_or(rest).trim();
        if signature.is_empty() {
            continue;
        }
        // A frame without a package has no dot: keep the method and an empty
        // class rather than dropping the frame.
        let (class, method) = match signature.rsplit_once('.') {
            Some((class, method)) => (class.to_string(), method.to_string()),
            None => (String::new(), signature.to_string()),
        };
        frames.push(Frame {
            index: frames.len(),
            class,
            method,
        });
    }
    // Numbering already follows the trace order, but sort so a future parser
    // that emits frames out of order still hands callers an index-ordered
    // stack.
    frames.sort_by_key(|frame| frame.index);
    frames
}

/// Remove the frames above `index` (keeping `index` and below) and renumber
/// the survivors from 0.
///
/// Returns `Err` when no frame has that index; an empty stack has none.
pub fn drop(frames: &[Frame], index: usize) -> Result<Vec<Frame>, String> {
    // Why membership instead of `index >= frames.len()`: a filtered stack may
    // be non-contiguous, and the length check would reject a frame that really
    // exists.
    if !frames.iter().any(|frame| frame.index == index) {
        return Err(format!(
            "frame #{index} is not on a stack of {} frame(s)",
            frames.len()
        ));
    }
    let mut kept: Vec<Frame> = frames
        .iter()
        .filter(|frame| frame.index <= index)
        .cloned()
        .collect();
    // Renumber from the top so the survivors look like a fresh stack again.
    kept.sort_by_key(|frame| frame.index);
    for (new_index, frame) in kept.iter_mut().enumerate() {
        frame.index = new_index;
    }
    Ok(kept)
}

/// The one-line warning shown before a drop: the popped frames already ran,
/// so their code will run again when the method is re-entered.
pub fn side_effects(index: usize) -> &'static str {
    // Why static: the debugger banner shows this verbatim and must not
    // allocate; `index` is accepted to keep call sites symmetric with the
    // helpers that use it.
    let _ = index;
    "already-executed code above the dropped frame will run again"
}

/// The steps to re-enter frame `index`: pop what is above it, resume, and
/// break where the method starts again.
///
/// Empty when the index is not on the stack.
pub fn reenter_plan(frames: &[Frame], index: usize) -> Vec<String> {
    let frame = match frames.iter().find(|frame| frame.index == index) {
        Some(frame) => frame,
        None => return Vec::new(),
    };
    vec![
        format!("pop frames above #{index}"),
        "resume".to_string(),
        format!("break at {}.{}", frame.class, frame.method),
    ]
}

/// One-line status: `4 frame(s), dropping 2 above #1`.
pub fn summary(frames: &[Frame], index: usize) -> String {
    let dropping = frames.iter().filter(|frame| frame.index > index).count();
    format!(
        "{} frame(s), dropping {dropping} above #{index}",
        frames.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(index: usize, class: &str, method: &str) -> Frame {
        Frame {
            index,
            class: class.to_string(),
            method: method.to_string(),
        }
    }

    fn stack() -> Vec<Frame> {
        vec![
            frame(0, "android.os.Handler", "dispatchMessage"),
            frame(1, "android.app.Activity", "performCreate"),
            frame(2, "com.app.Main", "onClick"),
            frame(3, "com.app.Main", "onCreate"),
        ]
    }

    const TRACE: &str = "\
java.lang.IllegalStateException: boom
\tat com.app.Main.onClick(Main.kt:12)
\tat com.app.Main.onCreate(Main.kt:5)
";

    #[test]
    fn parse_reads_two_frames_and_skips_noise() {
        let frames = parse(TRACE);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0], frame(0, "com.app.Main", "onClick"));
        assert_eq!(frames[1], frame(1, "com.app.Main", "onCreate"));
    }

    #[test]
    fn parse_numbers_frames_in_stack_order() {
        let frames = parse(TRACE);
        let indices: Vec<usize> = frames.iter().map(|frame| frame.index).collect();
        assert_eq!(indices, vec![0, 1]);
        assert!(frames.windows(2).all(|pair| pair[0].index < pair[1].index));
    }

    #[test]
    fn drop_keeps_the_selected_frame_and_the_ones_below() {
        let kept = drop(&stack(), 1).unwrap();
        let methods: Vec<&str> = kept.iter().map(|frame| frame.method.as_str()).collect();
        assert_eq!(methods, vec!["dispatchMessage", "performCreate"]);
    }

    #[test]
    fn drop_renumbers_what_survives() {
        let frames = vec![
            frame(5, "android.os.Handler", "dispatchMessage"),
            frame(6, "com.app.Main", "onClick"),
            frame(7, "com.app.Main", "onCreate"),
        ];
        let kept = drop(&frames, 6).unwrap();
        assert_eq!(
            kept,
            vec![
                frame(0, "android.os.Handler", "dispatchMessage"),
                frame(1, "com.app.Main", "onClick"),
            ]
        );
    }

    #[test]
    fn drop_rejects_an_index_that_is_not_on_the_stack() {
        assert!(drop(&stack(), 4).is_err());
        assert!(drop(&[], 0).is_err());
    }

    #[test]
    fn drop_at_the_last_frame_changes_nothing() {
        let frames = stack();
        let last = frames.len() - 1;
        assert_eq!(drop(&frames, last).unwrap(), frames);
    }

    #[test]
    fn side_effects_warn_about_rerunning_code() {
        assert_eq!(
            side_effects(1),
            "already-executed code above the dropped frame will run again"
        );
        assert!(side_effects(2).contains("run again"));
    }

    #[test]
    fn reenter_plan_pops_resumes_and_breaks() {
        assert_eq!(
            reenter_plan(&stack(), 2),
            vec![
                "pop frames above #2".to_string(),
                "resume".to_string(),
                "break at com.app.Main.onClick".to_string(),
            ]
        );
        assert!(reenter_plan(&stack(), 9).is_empty());
    }

    #[test]
    fn summary_counts_frames_and_what_a_drop_removes() {
        assert_eq!(summary(&stack(), 1), "4 frame(s), dropping 2 above #1");
    }

    #[test]
    fn empty_stack_has_nothing_to_drop() {
        assert!(parse("").is_empty());
        assert!(drop(&[], 0).is_err());
        assert!(reenter_plan(&[], 0).is_empty());
        assert_eq!(summary(&[], 0), "0 frame(s), dropping 0 above #0");
    }
}
