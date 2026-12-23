//! Stack frame: show the locals of the selected caller.
//!
//! Android Studio's debugger Frames panel lists the call stack and, for the
//! frame you select, shows that frame's local variables. The stack is only a
//! snapshot: resuming the app rebuilds it, so a previously selected index can
//! disappear. This module keeps that small model (frames, locals, selection)
//! separate from the debugger transport so it can be tested on its own.

/// One entry in the call stack, numbered from the top (`index` 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub index: usize,
    pub class: String,
    pub method: String,
    pub path: String,
    pub line: usize,
}

/// One local variable, tagged with the [`Frame::index`] that declared it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub name: String,
    pub value: String,
    pub frame: usize,
}

/// The frame with `index`, or `None` when the stack no longer has it.
pub fn select(frames: &[Frame], index: usize) -> Option<&Frame> {
    // Match on the frame's own index rather than its position: a filtered
    // stack may not be contiguous.
    frames.iter().find(|frame| frame.index == index)
}

/// Locals declared by `frame`, in declaration order.
pub fn locals_for(locals: &[Local], frame: usize) -> Vec<&Local> {
    // Filtering with `iter` keeps the original order; no sort is needed
    // because the debugger reports locals top to bottom.
    locals.iter().filter(|local| local.frame == frame).collect()
}

/// One-line label: `#2 com.app.Main.onClick (Main.kt:42)`.
pub fn describe(frame: &Frame) -> String {
    format!(
        "#{} {}.{} ({}:{})",
        frame.index, frame.class, frame.method, frame.path, frame.line
    )
}

/// Whether `selected` points at a frame that no longer exists after a resume.
pub fn invalid_after_resume(selected: usize, frames: &[Frame]) -> bool {
    select(frames, selected).is_none()
}

/// Move the selection by `delta` frames, clamped to the stack.
///
/// Returns the new selected index. An empty stack has nothing to select, and a
/// stale `current` starts from the nearest end instead of panicking.
pub fn switch(frames: &[Frame], current: usize, delta: isize) -> usize {
    if frames.is_empty() {
        return 0;
    }
    let last = (frames.len() - 1) as isize;
    let start = current.min(frames.len() - 1) as isize;
    start.saturating_add(delta).clamp(0, last) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_finds_a_frame_by_index_and_reports_missing_ones() {
        let frames = stack();
        assert_eq!(
            select(&frames, 1).map(|frame| frame.method.as_str()),
            Some("onClick")
        );
        assert!(select(&frames, 7).is_none());
    }

    #[test]
    fn locals_are_filtered_by_frame_in_declaration_order() {
        let locals = vec![
            local("count", "1", 0),
            local("title", "\"Hi\"", 1),
            local("visible", "true", 0),
        ];
        let names: Vec<&str> = locals_for(&locals, 0)
            .iter()
            .map(|local| local.name.as_str())
            .collect();
        assert_eq!(names, vec!["count", "visible"]);
        assert!(locals_for(&locals, 2).is_empty());
    }

    #[test]
    fn describe_renders_the_frames_panel_label() {
        let frame = Frame {
            index: 2,
            class: "com.app.Main".to_string(),
            method: "onClick".to_string(),
            path: "Main.kt".to_string(),
            line: 42,
        };
        assert_eq!(describe(&frame), "#2 com.app.Main.onClick (Main.kt:42)");
    }

    #[test]
    fn a_resume_that_shrinks_the_stack_invalidates_the_selection() {
        let frames = stack();
        assert!(!invalid_after_resume(1, &frames));
        assert!(invalid_after_resume(3, &frames));
        assert!(invalid_after_resume(0, &[]));
    }

    #[test]
    fn switch_moves_the_selection() {
        let frames = stack();
        assert_eq!(switch(&frames, 0, 1), 1);
        assert_eq!(switch(&frames, 2, -1), 1);
    }

    #[test]
    fn switch_clamps_at_both_ends() {
        let frames = stack();
        assert_eq!(switch(&frames, 0, -5), 0);
        assert_eq!(switch(&frames, 2, 9), 2);
        assert_eq!(switch(&frames, 99, 0), 2);
    }

    /// Three-frame stack: Main -> onClick -> draw.
    fn stack() -> Vec<Frame> {
        vec![
            Frame {
                index: 0,
                class: "com.app.Main".to_string(),
                method: "main".to_string(),
                path: "Main.kt".to_string(),
                line: 10,
            },
            Frame {
                index: 1,
                class: "com.app.Main".to_string(),
                method: "onClick".to_string(),
                path: "Main.kt".to_string(),
                line: 42,
            },
            Frame {
                index: 2,
                class: "com.app.View".to_string(),
                method: "draw".to_string(),
                path: "View.kt".to_string(),
                line: 7,
            },
        ]
    }

    fn local(name: &str, value: &str, frame: usize) -> Local {
        Local {
            name: name.to_string(),
            value: value.to_string(),
            frame,
        }
    }
}
