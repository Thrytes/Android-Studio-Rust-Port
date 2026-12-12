//! Incremental editor search: the find bar updates while the user is still
//! typing, before Enter is pressed.
//!
//! Each keystroke extends or trims the query and immediately recomputes the
//! hit list, so the editor can highlight matches as they appear. Offsets are
//! character offsets, matching the editor buffer's positions, never bytes.
//! Hits never overlap: after an accepted match the scan resumes at its end.

/// Find-bar state: the live query, every hit and the one Enter would pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incremental {
    pub query: String,
    pub hits: Vec<usize>,
    pub active: usize,
}

/// Extend the query by `ch` and recompute the hits.
///
/// The active hit is kept when it still exists in the narrower result;
/// otherwise the selection falls back to the first hit.
pub fn type_char(state: &Incremental, text: &str, ch: char) -> Incremental {
    let mut query = state.query.clone();
    query.push(ch);
    rebuild(state.active, query, text)
}

/// Drop the last query character and recompute the hits.
///
/// A wider query can only add hits back, so the active index is kept when it
/// is still in range. Backspacing past the start leaves an empty query.
pub fn backspace(state: &Incremental, text: &str) -> Incremental {
    let mut query = state.query.clone();
    query.pop();
    rebuild(state.active, query, text)
}

/// Move the active hit forward or backward, wrapping at either end.
///
/// Wrapping is what makes Tab and Shift-Tab cycle through hits instead of
/// stopping at the last or first one.
pub fn step(state: &Incremental, forward: bool) -> Incremental {
    let mut next = state.clone();
    let count = next.hits.len();
    if count == 0 {
        return next;
    }
    // A hand-built state may carry an out-of-range index; normalize first.
    let current = next.active % count;
    next.active = if forward {
        (current + 1) % count
    } else {
        (current + count - 1) % count
    };
    next
}

/// Every hit, ready to be drawn as highlights before Enter is pressed.
pub fn highlight(state: &Incremental) -> Vec<usize> {
    state.hits.clone()
}

/// The active hit offset that Enter would jump to, if there is one.
pub fn commit(state: &Incremental) -> Option<usize> {
    state.hits.get(state.active).copied()
}

/// One-line status text: `"foo": 3 hit(s), active 2`.
///
/// `active` is the zero-based index into `hits`, the same value the struct
/// stores, so the summary and the selection can never disagree.
pub fn summary(state: &Incremental) -> String {
    format!(
        "\"{}\": {} hit(s), active {}",
        state.query,
        state.hits.len(),
        state.active
    )
}

/// Replace the query and hits, keeping `active` when it still points at a hit.
fn rebuild(active: usize, query: String, text: &str) -> Incremental {
    let hits = find_hits(text, &query);
    let active = if active < hits.len() { active } else { 0 };
    Incremental {
        query,
        hits,
        active,
    }
}

/// Non-overlapping start offsets of `query` in `text`, as character offsets.
fn find_hits(text: &str, query: &str) -> Vec<usize> {
    if query.is_empty() {
        // An empty needle would match at every position; an empty query
        // means "nothing searched yet", not "everything".
        return Vec::new();
    }

    let text_chars: Vec<char> = text.chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    let mut hits = Vec::new();
    let mut start = 0;
    while start + query_chars.len() <= text_chars.len() {
        let end = start + query_chars.len();
        if text_chars[start..end] == query_chars[..] {
            hits.push(start);
            // Hits must not overlap, so resume after the accepted match.
            start = end;
        } else {
            // A rejected candidate can still contain the start of a valid hit.
            start += 1;
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> Incremental {
        Incremental {
            query: String::new(),
            hits: Vec::new(),
            active: 0,
        }
    }

    /// Build a state by typing `query` one character at a time.
    fn typed(text: &str, query: &str) -> Incremental {
        let mut state = fresh();
        for ch in query.chars() {
            state = type_char(&state, text, ch);
        }
        state
    }

    #[test]
    fn typing_one_char_finds_hits() {
        let state = type_char(&fresh(), "foo foo", 'f');
        assert_eq!(state.query, "f");
        assert_eq!(state.hits, vec![0, 4]);
        assert_eq!(state.active, 0);
    }

    #[test]
    fn typing_second_char_narrows_hits() {
        let text = "abc axc abxc";
        let first = type_char(&fresh(), text, 'a');
        assert_eq!(first.hits, vec![0, 4, 8]);
        let second = type_char(&first, text, 'b');
        assert_eq!(second.query, "ab");
        assert_eq!(second.hits, vec![0, 8]);
    }

    #[test]
    fn empty_query_clears_hits() {
        let text = "foo foo";
        let mut state = typed(text, "foo");
        assert_eq!(state.hits.len(), 2);
        for _ in 0..3 {
            state = backspace(&state, text);
        }
        assert_eq!(state.query, "");
        assert!(state.hits.is_empty());
        assert_eq!(state.active, 0);
    }

    #[test]
    fn backspace_restores_previous_hits() {
        let text = "abc axc abxc";
        let narrowed = typed(text, "ab");
        assert_eq!(narrowed.hits, vec![0, 8]);
        let restored = backspace(&narrowed, text);
        assert_eq!(restored.query, "a");
        assert_eq!(restored.hits, vec![0, 4, 8]);
    }

    #[test]
    fn step_forward_wraps_to_first_hit() {
        let text = "foo foo";
        let state = typed(text, "foo");
        let second = step(&state, true);
        assert_eq!(second.active, 1);
        let wrapped = step(&second, true);
        assert_eq!(wrapped.active, 0);
    }

    #[test]
    fn step_backward_wraps_to_last_hit() {
        let text = "foo foo";
        let state = typed(text, "foo");
        let wrapped = step(&state, false);
        assert_eq!(wrapped.active, 1);
        let back = step(&wrapped, false);
        assert_eq!(back.active, 0);
    }

    #[test]
    fn highlight_returns_every_hit() {
        let text = "foo foo foo";
        let state = typed(text, "foo");
        assert_eq!(highlight(&state), vec![0, 4, 8]);
        // Highlighting does not depend on having pressed Enter.
        assert_eq!(highlight(&state), state.hits);
    }

    #[test]
    fn commit_is_none_without_hits() {
        let state = typed("foo", "bar");
        assert!(state.hits.is_empty());
        assert_eq!(commit(&state), None);
    }

    #[test]
    fn commit_returns_active_hit() {
        let text = "foo foo";
        let state = step(&typed(text, "foo"), true);
        assert_eq!(state.active, 1);
        assert_eq!(commit(&state), Some(4));
    }

    #[test]
    fn summary_reports_query_hits_and_active() {
        let text = "foo foo foo";
        let state = step(&step(&typed(text, "foo"), true), true);
        assert_eq!(state.active, 2);
        assert_eq!(summary(&state), "\"foo\": 3 hit(s), active 2");
    }

    #[test]
    fn empty_text_has_no_hits() {
        let state = typed("", "a");
        assert_eq!(state.query, "a");
        assert!(state.hits.is_empty());
        assert_eq!(state.active, 0);
        assert_eq!(commit(&state), None);
    }

    #[test]
    fn hits_are_character_offsets() {
        // "é" is one character but two bytes; the second hit starts at char 6.
        let state = typed("héllo hé", "hé");
        assert_eq!(state.hits, vec![0, 6]);
    }

    #[test]
    fn hits_do_not_overlap() {
        let state = typed("aaa", "aa");
        assert_eq!(state.hits, vec![0]);
    }

    #[test]
    fn active_is_kept_while_still_in_range() {
        let text = "fo foo";
        let state = step(&typed(text, "f"), true);
        assert_eq!(state.active, 1);
        let narrowed = type_char(&state, text, 'o');
        assert_eq!(narrowed.hits, vec![0, 3]);
        assert_eq!(narrowed.active, 1);
        let gone = type_char(&narrowed, text, 'x');
        assert!(gone.hits.is_empty());
        assert_eq!(gone.active, 0);
    }
}
