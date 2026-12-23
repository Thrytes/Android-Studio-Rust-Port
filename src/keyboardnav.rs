//! Keyboard-only workbench navigation (parity item RS-762).
//!
//! A keyboard user should get from launch to the first build error without
//! touching the mouse: open the project, focus an editor, start a build, then
//! jump to the first diagnostic. The workflow lives here as one small table so
//! shortcuts, reached states and tests cannot drift apart.

/// Workflow actions in the order a keyboard-only user performs them.
const WORKFLOW: [&str; 4] = ["open-project", "new-file", "build", "first-error"];

/// Shortcut for a workflow action, matched case-insensitively.
///
/// `None` means the action is outside this workflow, which is also how
/// [`keyboard_only`] decides whether a sequence is fully keyboard reachable.
pub fn shortcut(action: &str) -> Option<&'static str> {
    // Action ids are ASCII; normalizing once keeps the match arms readable
    // while accepting the same casing the IDE keymap accepts.
    match action.to_ascii_lowercase().as_str() {
        "open-project" => Some("Ctrl+O"),
        "new-file" => Some("Alt+Insert"),
        "build" => Some("Ctrl+F9"),
        "first-error" => Some("F2"),
        _ => None,
    }
}

/// The keyboard workflow in order.
pub fn steps() -> Vec<String> {
    WORKFLOW.iter().map(|action| action.to_string()).collect()
}

/// State reached after one action.
fn state(action: &str) -> String {
    match action {
        "open-project" => "project open".to_string(),
        "new-file" => "editor focused".to_string(),
        "build" => "build started".to_string(),
        "first-error" => "error focused".to_string(),
        // Keep the original spelling so a typo in a command sequence stays
        // visible in the output.
        _ => format!("unknown: {action}"),
    }
}

/// States reached by each action, in order.
pub fn execute(actions: &[String]) -> Vec<String> {
    actions.iter().map(|action| state(action)).collect()
}

/// Whether every action has a shortcut.
pub fn keyboard_only(actions: &[String]) -> bool {
    // `all` is true for an empty sequence: doing nothing needs no mouse.
    actions.iter().all(|action| shortcut(action).is_some())
}

/// Parse a comma-separated command sequence, trimming each action.
pub fn parse(sequence: &str) -> Vec<String> {
    sequence
        .split(',')
        .map(str::trim)
        // Empty fields come from leading, trailing or repeated commas; they
        // are separators, not actions.
        .filter(|action| !action.is_empty())
        .map(str::to_string)
        .collect()
}

/// One-line overview such as `3 action(s): open-project, build, first-error`.
pub fn summary(actions: &[String]) -> String {
    if actions.is_empty() {
        // No dangling separator when there is nothing to list.
        return "0 action(s):".to_string();
    }
    format!("{} action(s): {}", actions.len(), actions.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actions(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn shortcuts_cover_each_workflow_action_and_reject_unknown() {
        assert_eq!(shortcut("open-project"), Some("Ctrl+O"));
        assert_eq!(shortcut("new-file"), Some("Alt+Insert"));
        assert_eq!(shortcut("build"), Some("Ctrl+F9"));
        assert_eq!(shortcut("first-error"), Some("F2"));
        // Lookup is case-insensitive.
        assert_eq!(shortcut("BUILD"), Some("Ctrl+F9"));
        assert_eq!(shortcut("deploy"), None);
    }

    #[test]
    fn steps_follow_the_workflow_order() {
        assert_eq!(
            steps(),
            actions(&["open-project", "new-file", "build", "first-error"])
        );
    }

    #[test]
    fn execute_reports_the_state_after_each_action() {
        assert_eq!(
            execute(&actions(&[
                "open-project",
                "new-file",
                "build",
                "first-error"
            ])),
            actions(&[
                "project open",
                "editor focused",
                "build started",
                "error focused",
            ])
        );
    }

    #[test]
    fn execute_marks_unknown_actions() {
        assert_eq!(
            execute(&actions(&["open-project", "deploy"])),
            actions(&["project open", "unknown: deploy"])
        );
    }

    #[test]
    fn keyboard_only_requires_a_shortcut_for_every_action() {
        assert!(keyboard_only(&actions(&[
            "open-project",
            "build",
            "first-error"
        ])));
        assert!(!keyboard_only(&actions(&["open-project", "deploy"])));
    }

    #[test]
    fn parse_trims_comma_separated_actions() {
        assert_eq!(
            parse(" open-project , build,first-error "),
            actions(&["open-project", "build", "first-error"])
        );
        // Repeated separators do not create empty actions.
        assert_eq!(
            parse("build,,first-error"),
            actions(&["build", "first-error"])
        );
    }

    #[test]
    fn summary_lists_the_actions() {
        assert_eq!(
            summary(&actions(&["open-project", "build", "first-error"])),
            "3 action(s): open-project, build, first-error"
        );
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(execute(&[]).is_empty());
        assert!(parse("").is_empty());
        assert!(keyboard_only(&[]));
        assert_eq!(summary(&[]), "0 action(s):");
    }
}
