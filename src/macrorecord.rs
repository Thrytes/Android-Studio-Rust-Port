//! Editor macro recording and replay.
//!
//! A macro is a list of [`MacroAction`]s captured while the user edits: typed
//! text, deletions, caret moves and newlines. Recording first compacts the raw
//! stream ([`record`]), the compact stream can be saved as text
//! ([`serialize`]/[`parse`]), and replaying it against another document is the
//! same operation as replaying it against the one it came from
//! ([`replay_with_caret`]).
//!
//! Every offset in this module is a CHARACTER offset, not a byte offset, so a
//! macro recorded on ASCII text still lands on the right place in a document
//! containing multi-byte characters.

/// One recorded editing step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroAction {
    /// Type `text` at the caret.
    Insert(String),
    /// Remove `len` characters starting at character offset `from`.
    Delete { from: usize, len: usize },
    /// Jump the caret to a character offset.
    MoveCaret(usize),
    /// Insert a line break at the caret.
    Newline,
}

/// Number of characters in `text`; the unit every offset in this module uses.
fn char_count(text: &str) -> usize {
    text.chars().count()
}

/// Byte index for a character offset.
///
/// `str` slicing needs byte indices, but recorded offsets are characters.
/// An offset past the end maps to the end of the string, which is also how
/// callers clamp stale offsets.
fn byte_index(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// Compact a raw recording: merge consecutive inserts and drop empty ones.
///
/// The recorder emits one `Insert` per keystroke; merging turns them into one
/// action per typed run, which keeps saved macros short. Empty inserts carry
/// no information and would otherwise split a run in two, so they are dropped
/// before merging.
pub fn record(actions: &[MacroAction]) -> Vec<MacroAction> {
    let mut out: Vec<MacroAction> = Vec::new();
    for action in actions {
        match action {
            MacroAction::Insert(text) => {
                if text.is_empty() {
                    continue;
                }
                if let Some(MacroAction::Insert(previous)) = out.last_mut() {
                    previous.push_str(text);
                } else {
                    out.push(action.clone());
                }
            }
            other => out.push(other.clone()),
        }
    }
    out
}

/// Apply `actions` in order and return the edited text and the final caret.
///
/// The caret starts at character offset 0, like a fresh recording. Insert and
/// Newline advance it by what they wrote; MoveCaret sets it. Delete never moves
/// the caret (only clamps it into the shortened text) because a recorded macro
/// should reproduce the same edit regardless of where the replay document's
/// caret happened to be.
pub fn replay_with_caret(text: &str, actions: &[MacroAction]) -> (String, usize) {
    let mut out = text.to_string();
    let mut caret = 0usize;

    for action in actions {
        match action {
            MacroAction::Insert(fragment) => {
                out.insert_str(byte_index(&out, caret), fragment);
                caret += char_count(fragment);
            }
            MacroAction::Delete { from, len } => {
                // Recorded offsets can be stale after earlier actions, so
                // clamp instead of panicking on a range that no longer exists.
                let total = char_count(&out);
                let from = (*from).min(total);
                let len = (*len).min(total - from);
                let start = byte_index(&out, from);
                let end = byte_index(&out, from + len);
                out.replace_range(start..end, "");
                caret = caret.min(total - len);
            }
            MacroAction::MoveCaret(position) => {
                caret = (*position).min(char_count(&out));
            }
            MacroAction::Newline => {
                out.insert(byte_index(&out, caret), '\n');
                caret += 1;
            }
        }
    }

    (out, caret)
}

/// Replay `actions` and keep only the edited text.
pub fn replay(text: &str, actions: &[MacroAction]) -> String {
    replay_with_caret(text, actions).0
}

/// Render a macro as space-separated tokens: `i:hello d:12:3 c:5 n`.
///
/// Inserted text is stored verbatim, so a macro that types whitespace does not
/// round-trip through [`parse`] - the token format is for ordinary typed runs.
pub fn serialize(actions: &[MacroAction]) -> String {
    let tokens: Vec<String> = actions
        .iter()
        .map(|action| match action {
            MacroAction::Insert(text) => format!("i:{text}"),
            MacroAction::Delete { from, len } => format!("d:{from}:{len}"),
            MacroAction::MoveCaret(position) => format!("c:{position}"),
            MacroAction::Newline => "n".to_string(),
        })
        .collect();
    tokens.join(" ")
}

/// Parse one serialized token, or `None` when it is unknown or malformed.
fn parse_token(token: &str) -> Option<MacroAction> {
    if token == "n" {
        return Some(MacroAction::Newline);
    }
    let (tag, rest) = token.split_once(':')?;
    match tag {
        // `i:` is a valid empty insert; `record` is what drops empties.
        "i" => Some(MacroAction::Insert(rest.to_string())),
        "d" => {
            let (from, len) = rest.split_once(':')?;
            Some(MacroAction::Delete {
                from: from.parse().ok()?,
                len: len.parse().ok()?,
            })
        }
        "c" => Some(MacroAction::MoveCaret(rest.parse().ok()?)),
        _ => None,
    }
}

/// Rebuild a macro from [`serialize`] output; unknown tokens are skipped.
///
/// Skipping rather than failing keeps a macro loadable when a newer editor
/// wrote an action this build does not know about.
pub fn parse(text: &str) -> Vec<MacroAction> {
    text.split_whitespace().filter_map(parse_token).collect()
}

/// One-line summary: total actions plus a per-kind breakdown.
pub fn summary(actions: &[MacroAction]) -> String {
    let insert = actions
        .iter()
        .filter(|action| matches!(action, MacroAction::Insert(_)))
        .count();
    let delete = actions
        .iter()
        .filter(|action| matches!(action, MacroAction::Delete { .. }))
        .count();
    let caret = actions
        .iter()
        .filter(|action| matches!(action, MacroAction::MoveCaret(_)))
        .count();
    let newline = actions
        .iter()
        .filter(|action| matches!(action, MacroAction::Newline))
        .count();

    let mut out = format!("{} action(s)", actions.len());
    let mut parts: Vec<String> = Vec::new();
    for (count, name) in [
        (insert, "insert"),
        (delete, "delete"),
        (caret, "caret"),
        (newline, "newline"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {name}"));
        }
    }
    if !parts.is_empty() {
        out.push_str(": ");
        out.push_str(&parts.join(", "));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert(text: &str) -> MacroAction {
        MacroAction::Insert(text.to_string())
    }

    #[test]
    fn record_merges_consecutive_inserts() {
        let actions = vec![
            insert("a"),
            insert("b"),
            MacroAction::MoveCaret(1),
            insert("c"),
            insert("d"),
        ];
        assert_eq!(
            record(&actions),
            vec![
                insert("ab"),
                MacroAction::MoveCaret(1),
                insert("cd"),
            ]
        );
    }

    #[test]
    fn record_drops_empty_inserts() {
        let actions = vec![
            insert(""),
            insert("a"),
            insert(""),
            MacroAction::Delete { from: 0, len: 1 },
            insert(""),
        ];
        assert_eq!(
            record(&actions),
            vec![insert("a"), MacroAction::Delete { from: 0, len: 1 }]
        );
        // An empty insert between two runs must not split the merge.
        assert_eq!(record(&[insert("a"), insert(""), insert("b")]), vec![insert("ab")]);
        assert_eq!(record(&[]), Vec::<MacroAction>::new());
    }

    #[test]
    fn replay_insert_and_delete() {
        let actions = vec![
            MacroAction::MoveCaret(5),
            insert(", world"),
            MacroAction::Delete { from: 0, len: 5 },
        ];
        let (text, caret) = replay_with_caret("hello", &actions);
        assert_eq!(text, ", world");
        assert_eq!(caret, 7);
        // `replay` is the same run without the caret.
        assert_eq!(replay("hello", &actions), text);
    }

    #[test]
    fn replay_caret() {
        let actions = vec![MacroAction::MoveCaret(2), insert("X")];
        assert_eq!(replay_with_caret("abcd", &actions), ("abXcd".to_string(), 3));
    }

    #[test]
    fn replay_newline() {
        let actions = vec![MacroAction::MoveCaret(2), MacroAction::Newline, insert("> ")];
        assert_eq!(
            replay_with_caret("abcd", &actions),
            ("ab\n> cd".to_string(), 5)
        );
    }

    #[test]
    fn replay_clamps() {
        // Stale caret and delete offsets are clamped, never panics.
        let actions = vec![
            MacroAction::MoveCaret(999),
            MacroAction::Delete { from: 999, len: 999 },
            insert("!"),
        ];
        assert_eq!(replay("abc", &actions), "abc!");

        // Delete past the end removes the rest of the text.
        assert_eq!(
            replay(
                "hello",
                &[MacroAction::Delete { from: 2, len: 999 }]
            ),
            "he"
        );

        // Character offsets, not bytes: "é" is two bytes but one character.
        let actions = vec![MacroAction::MoveCaret(2), MacroAction::Delete { from: 1, len: 2 }];
        assert_eq!(replay("héllo", &actions), "hlo");
    }

    #[test]
    fn serialize_roundtrip() {
        let actions = vec![
            insert("hello"),
            MacroAction::Delete { from: 12, len: 3 },
            MacroAction::MoveCaret(5),
            MacroAction::Newline,
        ];
        let text = serialize(&actions);
        assert_eq!(text, "i:hello d:12:3 c:5 n");
        assert_eq!(parse(&text), actions);
    }

    #[test]
    fn parse_unknown() {
        assert_eq!(
            parse("i:hi x:1 d:2:3 bogus c:4 n"),
            vec![
                insert("hi"),
                MacroAction::Delete { from: 2, len: 3 },
                MacroAction::MoveCaret(4),
                MacroAction::Newline,
            ]
        );
        // Malformed numeric fields are skipped too.
        assert_eq!(parse("d:a:b c:x i"), Vec::<MacroAction>::new());
    }

    #[test]
    fn summary_counts_by_kind() {
        let actions = vec![
            insert("a"),
            insert("b"),
            MacroAction::Delete { from: 0, len: 1 },
            MacroAction::MoveCaret(1),
        ];
        assert_eq!(summary(&actions), "4 action(s): 2 insert, 1 delete, 1 caret");
        assert_eq!(
            summary(&[MacroAction::Newline]),
            "1 action(s): 1 newline"
        );
        assert_eq!(summary(&[]), "0 action(s)");
    }

    #[test]
    fn empty() {
        assert_eq!(replay("", &[]), "");
        assert_eq!(replay_with_caret("abc", &[]), ("abc".to_string(), 0));
        assert_eq!(serialize(&[]), "");
        assert_eq!(parse(""), Vec::<MacroAction>::new());
    }

    #[test]
    fn recorded_macro_replays_in_a_second_file() {
        // Record two edits and a cursor move on one document...
        let raw = vec![
            MacroAction::MoveCaret(5),
            insert("!"),
            MacroAction::MoveCaret(0),
            insert("> "),
        ];
        let macro_actions = record(&raw);
        assert_eq!(macro_actions.len(), 4);

        // ...then replay the same macro against a different document.
        assert_eq!(replay("hello world", &macro_actions), "> hello! world");
        assert_eq!(replay("HELLO WORLD", &macro_actions), "> HELLO! WORLD");
    }
}
