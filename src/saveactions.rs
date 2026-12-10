//! Save Actions: the cleanup IntelliJ runs when a file is saved.
//!
//! The actions are independent flags, so a caller can enable just trimming or
//! combine all three. Line endings are treated as data rather than normalized:
//! a CRLF document keeps its `\r\n` terminators.

/// Which cleanups to run when a file is saved.
pub struct SaveActions {
    /// Remove spaces and tabs before line breaks and at the end of the file.
    pub trim_trailing_whitespace: bool,
    /// Make a non-empty file end with a line feed.
    pub ensure_final_newline: bool,
    /// Reduce the blank lines at the end of the file to one line break.
    pub remove_trailing_blank_lines: bool,
}

impl Default for SaveActions {
    fn default() -> Self {
        // IntelliJ ensures a final newline by default; the other actions are
        // opt-in.
        Self {
            trim_trailing_whitespace: false,
            ensure_final_newline: true,
            remove_trailing_blank_lines: false,
        }
    }
}

/// Apply the enabled save actions to `text`.
pub fn apply(text: &str, actions: &SaveActions) -> String {
    let mut out = text.to_string();
    if actions.trim_trailing_whitespace {
        out = trim_trailing_whitespace(&out);
    }
    if actions.remove_trailing_blank_lines {
        out = remove_trailing_blank_lines(&out);
    }
    // Run this last so removing blank lines cannot leave a file without the
    // final newline the user asked for.
    if actions.ensure_final_newline && !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Remove spaces/tabs before every newline and at the very end of `text`.
fn trim_trailing_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (body, ending) = split_line_ending(line);
        out.push_str(body.trim_end_matches(is_space_or_tab));
        out.push_str(ending);
    }
    out
}

/// Drop blank lines at the end, keeping one line ending when there was one.
fn remove_trailing_blank_lines(text: &str) -> String {
    let mut keep = 0;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if !is_blank_line(line) {
            // Keep everything through the last non-blank line, including its
            // original terminator (LF or CRLF).
            keep = offset + line.len();
        }
        offset += line.len();
    }
    if keep > 0 {
        return text[..keep].to_string();
    }
    // The text was empty or entirely blank. Preserve one terminator when the
    // original ended with one, rather than deleting the newline completely.
    if text.ends_with("\r\n") {
        "\r\n".to_string()
    } else if text.ends_with('\n') {
        "\n".to_string()
    } else {
        String::new()
    }
}

/// Split a line into its body and its original line ending.
fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(body) = line.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = line.strip_suffix('\n') {
        (body, "\n")
    } else {
        (line, "")
    }
}

fn is_blank_line(line: &str) -> bool {
    let (body, _) = split_line_ending(line);
    body.chars().all(is_space_or_tab)
}

fn is_space_or_tab(c: char) -> bool {
    c == ' ' || c == '\t'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(trim: bool, final_newline: bool, blank_lines: bool) -> SaveActions {
        SaveActions {
            trim_trailing_whitespace: trim,
            ensure_final_newline: final_newline,
            remove_trailing_blank_lines: blank_lines,
        }
    }

    #[test]
    fn default_matches_intellij() {
        let actions = SaveActions::default();
        assert!(!actions.trim_trailing_whitespace);
        assert!(actions.ensure_final_newline);
        assert!(!actions.remove_trailing_blank_lines);
    }

    #[test]
    fn trim_alone_removes_spaces_and_tabs_before_newlines_and_at_end() {
        let actions = only(true, false, false);
        assert_eq!(apply("one  \ntwo\t\nthree  ", &actions), "one\ntwo\nthree");
        assert_eq!(apply("one \r\ntwo\t\r\n", &actions), "one\r\ntwo\r\n");
    }

    #[test]
    fn final_newline_alone_appends_only_when_missing() {
        let actions = only(false, true, false);
        assert_eq!(apply("one", &actions), "one\n");
        assert_eq!(apply("one\n", &actions), "one\n");
        assert_eq!(apply("one\r\n", &actions), "one\r\n");
        assert_eq!(apply("", &actions), "");
    }

    #[test]
    fn blank_line_removal_alone_collapses_the_end() {
        let actions = only(false, false, true);
        assert_eq!(apply("one\n\n\n", &actions), "one\n");
        assert_eq!(apply("one\n  \n\t\n", &actions), "one\n");
        assert_eq!(apply("one", &actions), "one");
    }

    #[test]
    fn all_actions_together() {
        let actions = only(true, true, true);
        assert_eq!(apply("one  \n\n\ntwo\t\n\n", &actions), "one\n\n\ntwo\n");
        assert_eq!(apply("one  ", &actions), "one\n");
    }

    #[test]
    fn crlf_is_preserved() {
        let actions = only(true, true, true);
        assert_eq!(apply("one  \r\n\r\n\r\n", &actions), "one\r\n");
    }

    #[test]
    fn empty_text_stays_empty() {
        assert_eq!(apply("", &SaveActions::default()), "");
        assert_eq!(apply("", &only(true, true, true)), "");
    }

    #[test]
    fn text_without_a_final_newline_gets_one_by_default() {
        assert_eq!(apply("one", &SaveActions::default()), "one\n");
    }

    #[test]
    fn multiple_blank_lines_at_the_end_collapse_to_one() {
        let actions = only(false, false, true);
        assert_eq!(apply("one\n\n\n\n", &actions), "one\n");
        assert_eq!(apply("one\r\n\r\n\r\n", &actions), "one\r\n");
    }
}
