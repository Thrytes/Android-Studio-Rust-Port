//! Refresh the Compose preview after compilation errors (RS-160).
//!
//! A failed compile must not leave the last successful render on screen: the
//! error list is shown and the preview is marked stale. Once the source is
//! repaired, a successful compile clears the errors and refreshes the preview.
//! This module holds that small state machine for the preview dialog.

/// Compiler errors and whether the preview was refreshed after them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompileState {
    pub errors: Vec<String>,
    pub refreshed: bool,
}

/// State after a compile failed.
///
/// The errors are kept and `refreshed` is cleared even if the previous compile
/// was clean, because the new error invalidates whatever the preview shows.
pub fn after_error(state: &CompileState) -> CompileState {
    CompileState {
        errors: state.errors.clone(),
        refreshed: false,
    }
}

/// State after the source was repaired and compiled again.
///
/// A successful compile clears the old errors and marks the preview fresh;
/// keeping them would leave the dialog stuck in its error state.
pub fn after_repair(_state: &CompileState) -> CompileState {
    CompileState {
        errors: Vec::new(),
        refreshed: true,
    }
}

/// Whether the preview is showing a successful, error-free render.
pub fn is_clean(state: &CompileState) -> bool {
    state.errors.is_empty() && state.refreshed
}

/// One-line status for the preview dialog header.
pub fn summary(state: &CompileState) -> String {
    let preview = if state.refreshed {
        "refreshed"
    } else {
        "stale"
    };
    match state.errors.len() {
        0 => format!("no errors, preview {preview}"),
        1 => format!("1 error, preview {preview}: {}", state.errors[0]),
        count => format!(
            "{count} errors, preview {preview}: {} (+{} more)",
            state.errors[0],
            count - 1
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(errors: &[&str], refreshed: bool) -> CompileState {
        CompileState {
            errors: errors.iter().map(|error| error.to_string()).collect(),
            refreshed,
        }
    }

    #[test]
    fn error_marks_the_preview_stale_and_keeps_messages() {
        let before = state(&["Unresolved reference: Foo"], true);
        let after = after_error(&before);
        assert_eq!(after.errors, before.errors);
        assert!(!after.refreshed);
    }

    #[test]
    fn repair_clears_errors_and_refreshes() {
        let broken = state(&["Unexpected token", "Missing }"], false);
        let fixed = after_repair(&broken);
        assert!(fixed.errors.is_empty());
        assert!(fixed.refreshed);
        assert!(is_clean(&fixed));
    }

    #[test]
    fn clean_requires_both_no_errors_and_a_refresh() {
        assert!(!is_clean(&state(&[], false)));
        assert!(!is_clean(&state(&["boom"], true)));
        assert!(is_clean(&state(&[], true)));
    }

    #[test]
    fn summary_reports_stale_and_refreshed_states() {
        assert_eq!(
            summary(&state(&[], true)),
            "no errors, preview refreshed"
        );
        assert_eq!(summary(&state(&[], false)), "no errors, preview stale");
        assert_eq!(
            summary(&state(&["Unresolved reference: Foo"], false)),
            "1 error, preview stale: Unresolved reference: Foo"
        );
        assert_eq!(
            summary(&state(&["a", "b", "c"], true)),
            "3 errors, preview refreshed: a (+2 more)"
        );
    }

    #[test]
    fn error_then_repair_recovers_the_preview() {
        let clean = state(&[], true);
        let broken = after_error(&CompileState {
            errors: vec!["Type mismatch".to_string()],
            ..clean
        });
        assert!(!is_clean(&broken));
        assert!(summary(&broken).starts_with("1 error, preview stale"));
        assert!(is_clean(&after_repair(&broken)));
    }
}
