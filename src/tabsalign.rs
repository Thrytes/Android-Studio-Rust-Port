//! Column alignment for assignments, property files and annotations.
//!
//! Alignment is done line by line and line endings are copied through, so the
//! helper is safe on CRLF files. Display width is approximated by character
//! count; see [`display_width`].

/// Align the first `separator` on every line that contains one.
///
/// The first separator on each participating line is moved to
/// `max(prefix width) + padding`. Existing prefix text is kept, so `padding == 0`
/// on a single line is a no-op apart from trimming the line end. Lines without
/// the separator are copied through unchanged.
pub fn align(text: &str, separator: char, padding: usize) -> String {
    align_lines(text, padding, |line| {
        line.char_indices()
            .find(|(_, ch)| *ch == separator)
            .map(|(index, _)| index)
    })
}

/// Align the first assignment `=` on each line, ignoring `=` inside quotes.
///
/// Both single and double quotes are recognised. Inside a quoted string a
/// backslash escapes the next character, so an escaped quote does not end the
/// string. No extra padding is added.
pub fn align_assignments(text: &str) -> String {
    align_lines(text, 0, first_assignment)
}

/// Shared two-pass aligner.
///
/// The first pass finds the widest prefix because no line can be written until
/// the target column is known. The second pass keeps the original separator and
/// suffix, inserting only the missing spaces before the separator.
fn align_lines<F>(text: &str, padding: usize, find_separator: F) -> String
where
    F: Fn(&str) -> Option<usize>,
{
    let mut max_prefix = 0;
    for line in text.split_inclusive('\n') {
        let (content, _) = split_line_ending(line);
        if let Some(index) = find_separator(content) {
            max_prefix = max_prefix.max(display_width(&content[..index]));
        }
    }
    let target = max_prefix.saturating_add(padding);

    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (content, ending) = split_line_ending(line);
        if let Some(index) = find_separator(content) {
            let (prefix, suffix) = content.split_at(index);
            out.push_str(prefix);
            for _ in display_width(prefix)..target {
                out.push(' ');
            }
            // Alignment padding must never leave whitespace hanging at the end.
            out.push_str(suffix.trim_end());
        } else {
            out.push_str(content);
        }
        out.push_str(ending);
    }
    out
}

/// Split a line from `split_inclusive('\n')` into content and line ending.
///
/// Keeping the ending separate lets the caller trim content without eating the
/// file's CRLF or LF bytes.
fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(content) = line.strip_suffix("\r\n") {
        (content, "\r\n")
    } else if let Some(content) = line.strip_suffix('\n') {
        (content, "\n")
    } else {
        (line, "")
    }
}

/// Byte index of the first `=` outside a quoted string.
///
/// Backslash escapes are honoured inside quotes, where they decide whether a
/// quote closes. Outside quotes a backslash is ordinary text, so a Windows path
/// does not hide an assignment.
fn first_assignment(line: &str) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '=' => return Some(index),
            _ => {}
        }
    }
    None
}

/// Approximate the number of terminal columns `text` occupies.
///
/// This is exact for ASCII and always safe for UTF-8. A combining mark and a
/// wide CJK glyph both count as one column, and a tab also counts as one
/// character. That is acceptable for a dependency-free aligner: std has no
/// Unicode width tables, and exact ASCII alignment is the common editor case.
fn display_width(text: &str) -> usize {
    text.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_mixed_prefix_widths() {
        assert_eq!(align("a=1\nlonger=2\n", '=', 0), "a     =1\nlonger=2\n");
    }

    #[test]
    fn padding_is_added_after_the_widest_prefix() {
        assert_eq!(
            align("a=1\nlonger=2", '=', 2),
            "a       =1\nlonger  =2"
        );
    }

    #[test]
    fn leaves_lines_without_separator_alone() {
        assert_eq!(
            align("a=1\n# comment\nlonger=2", '=', 0),
            "a     =1\n# comment\nlonger=2"
        );
    }

    #[test]
    fn keeps_empty_lines() {
        assert_eq!(
            align("a=1\n\nlonger=2\n", '=', 0),
            "a     =1\n\nlonger=2\n"
        );
    }

    #[test]
    fn single_line_is_unchanged_without_work_to_do() {
        assert_eq!(align("key = value", '=', 0), "key = value");
        assert_eq!(align("no separator", '=', 2), "no separator");
    }

    #[test]
    fn trims_trailing_whitespace() {
        assert_eq!(
            align("a=1   \nlonger=2\t", '=', 0),
            "a     =1\nlonger=2"
        );
    }

    #[test]
    fn counts_prefix_width_in_chars_not_bytes() {
        assert_eq!(align("é=1\nlonger=2", '=', 0), "é     =1\nlonger=2");
    }

    #[test]
    fn preserves_line_endings() {
        assert_eq!(
            align("a=1\r\nlonger=2\r\n", '=', 0),
            "a     =1\r\nlonger=2\r\n"
        );
    }

    #[test]
    fn align_assignments_ignores_equals_inside_quotes() {
        let input = "println!(\"a = b\"); let x = 1;\nlet yy = 2;";
        let output = align_assignments(input);

        // Both chosen separators land in the same column. If the '=' inside the
        // string had been used, the second line would stop well short of it.
        let columns: Vec<usize> = output
            .lines()
            .map(|line| {
                let index = first_assignment(line).expect("assignment outside quotes");
                display_width(&line[..index])
            })
            .collect();
        assert_eq!(columns, vec![25, 25]);
    }

    #[test]
    fn align_assignments_leaves_fully_quoted_equals_alone() {
        let input = "\"a = b\"\n'c = d'";
        assert_eq!(align_assignments(input), input);
    }

    #[test]
    fn escaped_quote_does_not_hide_assignment() {
        let line = r#"println!("a \" = b"); let x = 1;"#;
        let index = first_assignment(line).expect("assignment");
        assert!(index > line.find("let x").unwrap());
    }
}
