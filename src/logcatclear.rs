//! Clear-buffer support for the Logcat view.
//!
//! Clearing Logcat must not let lines that were already in flight reappear in
//! the fresh view. Every line therefore carries the generation of the buffer it
//! was received for, and a clear starts a new generation: only lines tagged
//! with the current generation survive.
//!
//! The generation travels with the buffer contents as a `[gN] ` prefix, so the
//! helpers here stay pure and need no global counter. An empty or untagged
//! buffer is generation 0, which is why the first clear returns 1.

/// Empty `lines` and return the generation fresh output should carry.
///
/// The next generation is one past the newest generation in the buffer, so a
/// buffer that was already cleared and refilled cannot reuse an old number.
pub fn clear(lines: &mut Vec<String>) -> u64 {
    let newest = lines
        .iter()
        .map(|line| generation_of(line))
        .max()
        .unwrap_or(0);
    lines.clear();
    newest + 1
}

/// Whether a line received for `line_generation` still belongs to the view.
///
/// A clear bumps `current`, so lines requested before it are stale. Lines from
/// a later generation are rejected too: they can only come from a second clear
/// whose output the caller has not adopted yet.
pub fn should_accept(line_generation: u64, current: u64) -> bool {
    line_generation == current
}

/// Split tagged lines into the ones belonging to `current` and the rest.
///
/// Each item is the raw line text plus the generation it was received for.
/// Returns the kept lines in order and the number of dropped lines.
pub fn partition(lines: &[(String, u64)], current: u64) -> (Vec<String>, usize) {
    let mut kept = Vec::new();
    let mut dropped = 0;
    for (line, generation) in lines {
        if should_accept(*generation, current) {
            kept.push(line.clone());
        } else {
            dropped += 1;
        }
    }
    (kept, dropped)
}

/// Prefix `line` with its generation so it can be filtered after a clear.
pub fn tag(line: &str, generation: u64) -> String {
    format!("[g{generation}] {line}")
}

/// Parse a tagged line back into its text and generation.
///
/// Returns `(tagged, None)` when `tagged` has no well-formed `[gN] ` prefix.
/// The space after the bracket is required: without it the boundary between
/// tag and line is ambiguous, so the text is not guessed at.
pub fn untag(tagged: &str) -> (&str, Option<u64>) {
    let Some(rest) = tagged.strip_prefix("[g") else {
        return (tagged, None);
    };
    let Some(close) = rest.find(']') else {
        return (tagged, None);
    };
    let (digits, after) = rest.split_at(close);
    // Reject signs, spaces and an empty number: `tag` only ever writes digits.
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return (tagged, None);
    }
    let Some(line) = after
        .strip_prefix(']')
        .and_then(|tail| tail.strip_prefix(' '))
    else {
        return (tagged, None);
    };
    match digits.parse::<u64>() {
        Ok(generation) => (line, Some(generation)),
        // An all-digit string can still overflow u64; that is not a tag we
        // could have produced.
        Err(_) => (tagged, None),
    }
}

/// Generation carried by `tagged`, or 0 when it is untagged.
pub fn generation_of(tagged: &str) -> u64 {
    untag(tagged).1.unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_starts_the_next_generation() {
        let mut lines = vec![tag("old", 0), tag("older", 0)];
        assert_eq!(clear(&mut lines), 1);
        assert!(lines.is_empty());

        // Fresh output is tagged with the generation clear returned, so the
        // next clear has to move past it instead of handing out 1 again.
        lines.push(tag("fresh", 1));
        assert_eq!(clear(&mut lines), 2);
        assert!(lines.is_empty());
    }

    #[test]
    fn clear_of_an_empty_buffer_returns_one() {
        let mut lines = Vec::new();
        assert_eq!(clear(&mut lines), 1);
        assert!(lines.is_empty());
    }

    #[test]
    fn should_accept_only_the_current_generation() {
        assert!(!should_accept(1, 2));
        assert!(should_accept(2, 2));
        assert!(!should_accept(3, 2));
    }

    #[test]
    fn partition_keeps_current_and_counts_dropped() {
        let lines = vec![
            ("old".to_string(), 1),
            ("current".to_string(), 2),
            ("stale".to_string(), 1),
            ("newer".to_string(), 3),
        ];
        let (kept, dropped) = partition(&lines, 2);
        assert_eq!(kept, ["current"]);
        assert_eq!(dropped, 3);
    }

    #[test]
    fn partition_of_an_empty_buffer_keeps_nothing() {
        let (kept, dropped) = partition(&[], 4);
        assert!(kept.is_empty());
        assert_eq!(dropped, 0);
    }

    #[test]
    fn tag_and_untag_roundtrip() {
        let tagged = tag("I/ActivityManager: start: done", 7);
        assert_eq!(tagged, "[g7] I/ActivityManager: start: done");
        assert_eq!(untag(&tagged), ("I/ActivityManager: start: done", Some(7)));
        assert_eq!(generation_of(&tagged), 7);
    }

    #[test]
    fn tag_roundtrips_multi_digit_generations() {
        let tagged = tag("line", 1234);
        assert_eq!(untag(&tagged), ("line", Some(1234)));
        assert_eq!(generation_of(&tagged), 1234);
    }

    #[test]
    fn untag_plain_line_is_none() {
        assert_eq!(untag("plain log line"), ("plain log line", None));
        assert_eq!(generation_of("plain log line"), 0);
    }

    #[test]
    fn untag_rejects_malformed_tags() {
        for line in ["[g] text", "[gx] text", "[g1]text", "[g+1] text", "[g1"] {
            assert_eq!(untag(line), (line, None), "line: {line}");
        }
    }
}
