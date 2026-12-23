//! Commit sign-off trailers (RS-697).
//!
//! A sign-off is a trailer line at the end of a commit message:
//!
//! ```text
//! Fix the crash
//!
//! Signed-off-by: Alice <alice@example.com>
//! ```
//!
//! These helpers add one sign-off without duplicating an existing matching
//! trailer, parse the trailing trailer block, remove trailers by key, and
//! summarize what is present.

/// Trailer key used for a sign-off.
const SIGN_OFF: &str = "Signed-off-by";

/// Build the sign-off trailer for `signer`.
pub fn trailer(signer: &str) -> String {
    format!("{SIGN_OFF}: {signer}")
}

/// Whether `message` already has a sign-off trailer for `signer`.
///
/// The key is matched case-insensitively, but only at the start of a line;
/// a mention inside a body line is not a trailer.
pub fn has_trailer(message: &str, signer: &str) -> bool {
    let signer = signer.trim();
    message.lines().any(|line| {
        let Some((key, value)) = trailer_parts(line) else {
            return false;
        };
        key.eq_ignore_ascii_case(SIGN_OFF) && value == signer
    })
}

/// Append the sign-off trailer unless it is already present.
///
/// A blank line separates the trailer from the message body. Existing line
/// endings are kept, and an empty message starts directly with the trailer.
pub fn add(message: &str, signer: &str) -> String {
    if has_trailer(message, signer) {
        return message.to_string();
    }

    let mut out = String::with_capacity(message.len() + SIGN_OFF.len() + signer.len() + 4);
    out.push_str(message);
    if !message.is_empty() {
        // Why: a message ending in one newline has no blank line yet; a
        // message without any newline needs both the line break and the
        // blank separator.
        let newline = if message.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        if let Some(without_last) = message.strip_suffix('\n') {
            let before_last = without_last.trim_end_matches('\r');
            if !before_last.ends_with('\n') {
                out.push_str(newline);
            }
        } else {
            out.push_str(newline);
            out.push_str(newline);
        }
    }
    out.push_str(&trailer(signer));
    out
}

/// Parse the trailing trailer block, sorted by key then value.
///
/// Only the final run of `Key: value` lines is considered, so body lines
/// earlier in the message are ignored. Trailing blank lines are allowed.
pub fn parse_trailers(message: &str) -> Vec<(String, String)> {
    let mut trailers = trailing_trailers(message);
    trailers.sort();
    trailers
}

/// Drop every trailer line whose key matches `key` (case-insensitively).
///
/// Other lines keep their bytes and line endings unchanged.
pub fn remove(message: &str, key: &str) -> String {
    let key = key.trim();
    if key.is_empty() {
        return message.to_string();
    }

    let mut out = String::with_capacity(message.len());
    for chunk in message.split_inclusive('\n') {
        let line = chunk.strip_suffix('\n').unwrap_or(chunk);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let remove = matches!(
            trailer_parts(line),
            Some((found, _)) if found.eq_ignore_ascii_case(key)
        );
        if !remove {
            out.push_str(chunk);
        }
    }
    out
}

/// One-line trailer count, e.g. `2 trailer(s): Signed-off-by, Reviewed-by`.
pub fn summary(message: &str) -> String {
    let trailers = trailing_trailers(message);
    if trailers.is_empty() {
        // No trailing colon when there is nothing to list.
        return "0 trailer(s)".to_string();
    }
    let keys: Vec<&str> = trailers.iter().map(|(key, _)| key.as_str()).collect();
    format!("{} trailer(s): {}", keys.len(), keys.join(", "))
}

/// Split a line into a trailer key and value, or `None` when it is not one.
fn trailer_parts(line: &str) -> Option<(&str, &str)> {
    // Why: a trailer starts at column zero; indented text is a continuation
    // or a body line, not a new trailer.
    if matches!(line.chars().next(), Some(ch) if ch.is_whitespace()) {
        return None;
    }
    let (key, value) = line.split_once(':')?;
    let key = key.trim_end();
    if key.is_empty()
        || !key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return None;
    }
    Some((key, value.trim()))
}

/// Collect the final trailer block in message order.
fn trailing_trailers(message: &str) -> Vec<(String, String)> {
    let mut trailers = Vec::new();
    for line in message.lines().rev() {
        if line.trim().is_empty() {
            if trailers.is_empty() {
                // Ignore blank lines after the message.
                continue;
            }
            // A blank line before the block ends the trailer block.
            break;
        }
        let Some((key, value)) = trailer_parts(line) else {
            break;
        };
        trailers.push((key.to_string(), value.to_string()));
    }
    trailers.reverse();
    trailers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailer_has_the_git_key() {
        assert_eq!(trailer("Alice <a@b>"), "Signed-off-by: Alice <a@b>");
    }

    #[test]
    fn add_to_message_without_trailer() {
        assert_eq!(
            add("Fix the crash", "Alice"),
            "Fix the crash\n\nSigned-off-by: Alice"
        );
        assert_eq!(
            add("Fix the crash\n", "Alice"),
            "Fix the crash\n\nSigned-off-by: Alice"
        );
        assert_eq!(
            add("Fix the crash\n\n", "Alice"),
            "Fix the crash\n\nSigned-off-by: Alice"
        );
    }

    #[test]
    fn add_does_not_duplicate() {
        let message = "Fix the crash\n\nsigned-off-by: Alice\n";
        assert_eq!(add(message, "Alice"), message);
    }

    #[test]
    fn has_trailer_true_and_false() {
        assert!(has_trailer("Fix\n\nSIGNED-OFF-BY: Alice\n", "Alice"));
        assert!(!has_trailer("Fix\n\nSigned-off-by: Bob\n", "Alice"));
        assert!(!has_trailer(
            "Fix\n\nbody says Signed-off-by: Alice\n",
            "Alice"
        ));
    }

    #[test]
    fn parse_trailers_two_sorted() {
        let message = "Fix\n\nSigned-off-by: Alice\nReviewed-by: Bob\n";
        assert_eq!(
            parse_trailers(message),
            vec![
                ("Reviewed-by".to_string(), "Bob".to_string()),
                ("Signed-off-by".to_string(), "Alice".to_string()),
            ]
        );
    }

    #[test]
    fn parse_skips_body_lines() {
        let message = "Fix\n\nBody: not a trailer\n\nSigned-off-by: Alice\nReviewed-by: Bob\n";
        assert_eq!(parse_trailers(message).len(), 2);
    }

    #[test]
    fn remove_drops_every_matching_trailer() {
        let message = "Fix\n\nSigned-off-by: Alice\nReviewed-by: Bob\nSigned-off-by: Carol\n";
        assert_eq!(
            remove(message, "signed-off-by"),
            "Fix\n\nReviewed-by: Bob\n"
        );
    }

    #[test]
    fn summary_lists_keys() {
        let message = "Fix\n\nSigned-off-by: Alice\nReviewed-by: Bob\n";
        assert_eq!(summary(message), "2 trailer(s): Signed-off-by, Reviewed-by");
    }

    #[test]
    fn empty_message() {
        assert_eq!(add("", "Alice"), "Signed-off-by: Alice");
        assert!(!has_trailer("", "Alice"));
        assert!(parse_trailers("").is_empty());
        assert_eq!(remove("", SIGN_OFF), "");
        assert_eq!(summary(""), "0 trailer(s)");
    }
}
