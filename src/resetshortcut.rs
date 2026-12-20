//! Restore one action's default shortcut without touching its neighbors.
//!
//! The keymap editor shows each action as `close-tab = Ctrl+W (Ctrl+F4)`:
//! the chord in effect, with the shipped default in parentheses. "Restore
//! Default" rewrites only the selected action's chord; every other user
//! override in the keymap must survive. This module models that edit over
//! plain text, std only, so it can be verified on its own.

/// One keymap entry: the action id, its current chord and its default chord.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub action: String,
    pub chord: String,
    pub default: String,
}

/// Parse keymap text into bindings sorted by action.
///
/// Lines look like `close-tab = Ctrl+W (Ctrl+F4)`. Blank lines, comments and
/// lines without a `=` are skipped; a line without a parenthesized default is
/// treated as unmodified (`default == chord`) so it never counts as an
/// override.
pub fn parse(text: &str) -> Vec<Binding> {
    let mut bindings = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        // Keymap files carry `#` comments; they are not bindings even when
        // the comment text happens to contain an `=`.
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((action, rest)) = line.split_once('=') else {
            continue;
        };
        let action = action.trim();
        let rest = rest.trim();
        if action.is_empty() || rest.is_empty() {
            continue;
        }
        let (chord, default) = split_default(rest);
        bindings.push(Binding {
            action: action.to_string(),
            chord: chord.to_string(),
            default: default.to_string(),
        });
    }
    // Sorted by action so lists, diffs and tests get the same order no
    // matter how the keymap file happened to be written.
    bindings.sort_by(|a, b| a.action.cmp(&b.action));
    bindings
}

/// Split `Ctrl+W (Ctrl+F4)` into the current chord and its default.
fn split_default(rest: &str) -> (&str, &str) {
    // The default is the trailing parenthesized group; a chord itself never
    // contains parentheses.
    if let Some(open) = rest.rfind('(') {
        let tail = rest[open + 1..].trim_end();
        if let Some(default) = tail.strip_suffix(')') {
            let chord = rest[..open].trim();
            let default = default.trim();
            if !chord.is_empty() && !default.is_empty() {
                return (chord, default);
            }
        }
    }
    // No default recorded: the action is shown as unmodified.
    (rest, rest)
}

/// Restore `action`'s chord to its default, leaving every other binding as is.
pub fn reset(bindings: &[Binding], action: &str) -> Vec<Binding> {
    bindings
        .iter()
        .map(|binding| {
            let mut copy = binding.clone();
            if copy.action == action {
                copy.chord = copy.default.clone();
            }
            copy
        })
        .collect()
}

/// Actions whose current chord differs from their default, sorted.
pub fn overridden(bindings: &[Binding]) -> Vec<String> {
    let mut actions: Vec<String> = bindings
        .iter()
        .filter(|binding| binding.chord != binding.default)
        .map(|binding| binding.action.clone())
        .collect();
    // `parse` sorts already, but callers may build bindings by hand.
    actions.sort();
    actions
}

/// Whether `other`'s chord survived a reset unchanged.
pub fn neighbor_kept(before: &[Binding], after: &[Binding], other: &str) -> bool {
    let Some(old) = before.iter().find(|binding| binding.action == other) else {
        // The action was never there, so there is nothing to preserve.
        return false;
    };
    match after.iter().find(|binding| binding.action == other) {
        Some(new) => new.chord == old.chord,
        // The reset dropped the binding entirely: that is not "kept".
        None => false,
    }
}

/// Serialise bindings back to keymap text, one line per action.
///
/// An unmodified binding is written without the parenthesised default, so
/// `parse(render(bindings))` returns the same bindings and a reset action
/// becomes a plain line again.
pub fn render(bindings: &[Binding]) -> String {
    let mut lines: Vec<String> = bindings
        .iter()
        .map(|binding| {
            if binding.chord == binding.default {
                format!("{} = {}", binding.action, binding.chord)
            } else {
                format!(
                    "{} = {} ({})",
                    binding.action, binding.chord, binding.default
                )
            }
        })
        .collect();
    lines.sort();
    lines.join("\n")
}

/// Short status line: `3 action(s), 1 overridden`.
pub fn summary(bindings: &[Binding]) -> String {
    format!(
        "{} action(s), {} overridden",
        bindings.len(),
        overridden(bindings).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // close-tab and comment carry user overrides; build still has its default.
    const KEYMAP: &str = "\
close-tab = Ctrl+W (Ctrl+F4)
build = Ctrl+F9 (Ctrl+F9)
comment = Ctrl+/ (Ctrl+Shift+/)";

    #[test]
    fn parse_sorts_two_entries_by_action() {
        let bindings = parse("redo = Ctrl+Y (Ctrl+Shift+Z)\nclose-tab = Ctrl+W (Ctrl+F4)\n");
        assert_eq!(bindings.len(), 2);
        assert_eq!(bindings[0].action, "close-tab");
        assert_eq!(bindings[0].chord, "Ctrl+W");
        assert_eq!(bindings[0].default, "Ctrl+F4");
        assert_eq!(bindings[1].action, "redo");
        assert_eq!(bindings[1].chord, "Ctrl+Y");
        assert_eq!(bindings[1].default, "Ctrl+Shift+Z");
    }

    #[test]
    fn reset_restores_only_the_named_action() {
        let before = parse(KEYMAP);
        let after = reset(&before, "close-tab");
        let close = after.iter().find(|b| b.action == "close-tab").unwrap();
        assert_eq!(close.chord, "Ctrl+F4");
        // The neighboring override is untouched.
        let comment = after.iter().find(|b| b.action == "comment").unwrap();
        assert_eq!(comment.chord, "Ctrl+/");
        assert_eq!(after.len(), before.len());
    }

    #[test]
    fn reset_unknown_action_changes_nothing() {
        let bindings = parse(KEYMAP);
        assert_eq!(reset(&bindings, "does-not-exist"), bindings);
    }

    #[test]
    fn overridden_lists_changed_actions_sorted() {
        let bindings = parse(KEYMAP);
        assert_eq!(overridden(&bindings), vec!["close-tab", "comment"]);
    }

    #[test]
    fn neighbor_kept_compares_the_other_action() {
        let before = parse(KEYMAP);
        let after = reset(&before, "close-tab");
        assert!(neighbor_kept(&before, &after, "comment"));
        // The reset action itself changed, and a missing action was never kept.
        assert!(!neighbor_kept(&before, &after, "close-tab"));
        assert!(!neighbor_kept(&before, &after, "missing"));
    }

    #[test]
    fn render_round_trips_and_drops_a_reset_default() {
        let before = parse(KEYMAP);
        assert_eq!(parse(&render(&before)), before);
        let after = reset(&before, "close-tab");
        let text = render(&after);
        // The reset action is now a plain line; the neighbor keeps its default.
        assert!(text.contains("close-tab = Ctrl+F4"));
        assert!(!text.contains("close-tab = Ctrl+F4 (Ctrl+F4)"));
        assert!(text.contains("comment = Ctrl+/ (Ctrl+Shift+/)"));
    }

    #[test]
    fn summary_counts_actions_and_overrides() {
        assert_eq!(summary(&parse(KEYMAP)), "3 action(s), 2 overridden");
        assert_eq!(
            summary(&parse("a = X (Y)\nb = Z (Z)\nc = Q (Q)")),
            "3 action(s), 1 overridden"
        );
    }

    #[test]
    fn parse_empty_text_is_empty() {
        assert!(parse("").is_empty());
        assert!(parse("  \n\n").is_empty());
        assert_eq!(summary(&parse("")), "0 action(s), 0 overridden");
    }
}
