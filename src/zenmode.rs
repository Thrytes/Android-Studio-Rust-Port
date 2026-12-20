//! Distraction-free ("zen") editing layout.
//!
//! Entering zen mode collapses the window to the editor alone; leaving it
//! restores the exact arrangement that was there before, including focus.
//! The state is plain `std` data, so the round trip can be tested without a
//! window: [`parse`] reads a layout description, [`enter`] returns both the
//! minimal layout and a snapshot of the previous one, and [`exit`] puts the
//! snapshot back.

/// The only panel that stays visible while editing distraction-free.
const EDITOR: &str = "editor";

/// A window arrangement: the visible panels and which one has focus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// Visible panel names, kept sorted.
    pub panels: Vec<String>,
    /// Panel that currently owns keyboard focus.
    pub focus: String,
}

/// Read a layout from `panels=a,b focus=c` text.
///
/// Unknown keys are ignored so callers can pass a larger settings string.
/// Missing keys leave that field empty rather than guessing a default.
pub fn parse(text: &str) -> Layout {
    let mut panels = Vec::new();
    let mut focus = String::new();
    for token in text.split_whitespace() {
        if let Some(value) = token.strip_prefix("panels=") {
            panels = value
                .split(',')
                .filter(|panel| !panel.is_empty())
                .map(str::to_string)
                .collect();
            // Callers compare layouts directly, so a stable order matters.
            panels.sort();
        } else if let Some(value) = token.strip_prefix("focus=") {
            focus = value.to_string();
        }
    }
    Layout { panels, focus }
}

/// Enter distraction-free editing.
///
/// Returns the minimal layout (editor only, editor focused) and the layout
/// that was showing, so the caller can hand it back to [`exit`].
pub fn enter(layout: &Layout) -> (Layout, Layout) {
    let minimal = Layout {
        panels: vec![EDITOR.to_string()],
        focus: EDITOR.to_string(),
    };
    (minimal, layout.clone())
}

/// Leave distraction-free editing and restore `previous`.
///
/// `minimal` is the fallback: if the saved arrangement has no panels at all,
/// restoring it would leave nothing to edit, so the editor-only layout wins.
pub fn exit(minimal: &Layout, previous: Layout) -> Layout {
    if previous.panels.is_empty() {
        return minimal.clone();
    }
    previous
}

/// Panels that are actually visible, in layout order.
///
/// Empty names are placeholders, not panels, so they are skipped.
pub fn visible(layout: &Layout) -> Vec<&String> {
    layout
        .panels
        .iter()
        .filter(|panel| !panel.is_empty())
        .collect()
}

/// Settings text for a layout: `panels=a,b focus=c`, the inverse of [`parse`].
///
/// Panels keep their stored order; [`parse`] sorts them again on read, so a
/// rendered layout always parses back to itself.
pub fn render(layout: &Layout) -> String {
    format!(
        "panels={} focus={}",
        layout.panels.join(","),
        layout.focus
    )
}

/// One-line description, such as `2 panel(s): build, editor (focus editor)`.
pub fn summary(layout: &Layout) -> String {
    let panels = layout.panels.join(", ");
    if panels.is_empty() {
        // Avoid a dangling ":" when there is nothing to list.
        format!("0 panel(s) (focus {})", layout.focus)
    } else {
        format!(
            "{} panel(s): {} (focus {})",
            layout.panels.len(),
            panels,
            layout.focus
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(panels: &[&str], focus: &str) -> Layout {
        Layout {
            panels: panels.iter().map(|panel| panel.to_string()).collect(),
            focus: focus.to_string(),
        }
    }

    #[test]
    fn parse_reads_and_sorts_panels() {
        let parsed = parse("panels=editor,build focus=editor");
        assert_eq!(parsed, layout(&["build", "editor"], "editor"));
    }

    #[test]
    fn parse_empty_text() {
        let parsed = parse("");
        assert_eq!(parsed, layout(&[], ""));
    }

    #[test]
    fn enter_is_minimal() {
        let before = layout(&["build", "editor", "logcat"], "build");
        let (minimal, _) = enter(&before);
        assert_eq!(minimal, layout(&["editor"], "editor"));
    }

    #[test]
    fn enter_keeps_previous() {
        let before = layout(&["build", "editor", "logcat"], "build");
        let (_, previous) = enter(&before);
        assert_eq!(previous, before);
    }

    #[test]
    fn exit_restores_previous() {
        let before = layout(&["build", "editor", "logcat"], "build");
        let (minimal, previous) = enter(&before);
        assert_eq!(exit(&minimal, previous), before);
    }

    #[test]
    fn visible_skips_empty_names() {
        let current = layout(&["build", "", "editor"], "editor");
        let names: Vec<&str> = visible(&current)
            .into_iter()
            .map(String::as_str)
            .collect();
        assert_eq!(names, ["build", "editor"]);
    }

    #[test]
    fn render_round_trips_through_parse() {
        let before = layout(&["build", "editor", "logcat"], "build");
        assert_eq!(render(&before), "panels=build,editor,logcat focus=build");
        assert_eq!(parse(&render(&before)), before);
        // The snapshot restored after zen mode persists the same way.
        let (minimal, previous) = enter(&before);
        assert_eq!(parse(&render(&exit(&minimal, previous))), before);
    }

    #[test]
    fn summary_lists_panels_and_focus() {
        let current = parse("panels=editor,build focus=editor");
        assert_eq!(
            summary(&current),
            "2 panel(s): build, editor (focus editor)"
        );
    }
}
