//! Facts about an open file that the status bar shows: line separator,
//! indentation style and indentation size.
//!
//! These are heuristics: real files mix line endings and indentation. Each rule
//! below is explicit so the status bar is predictable, and every input
//! (including empty text) gets a definite answer instead of an `Option` the
//! caller would have to render.

use std::collections::BTreeMap;

/// Facts the status bar shows for the open document.
pub struct FileFacts {
    pub eol: &'static str,
    pub indent: &'static str,
    pub indent_size: usize,
}

/// Inspect `text` once and report line endings plus indentation habits.
pub fn detect(text: &str) -> FileFacts {
    let mut tab_lines = 0usize;
    let mut space_lines = 0usize;
    let mut space_widths = Vec::new();

    for line in lines(text) {
        if leading(line, b'\t') > 0 {
            tab_lines += 1;
        } else {
            let spaces = leading(line, b' ');
            if spaces > 0 {
                space_lines += 1;
                space_widths.push(spaces);
            }
        }
    }

    // Strict `>` means a tie stays on spaces, the common case and the less
    // surprising one to show.
    let (indent, indent_size) = if tab_lines > space_lines {
        // A tab is one unit regardless of how it renders, so its size is 1.
        ("Tab", 1)
    } else {
        ("Spaces", most_common_width(&space_widths))
    };

    FileFacts {
        eol: detect_eol(text),
        indent,
        indent_size,
    }
}

/// Line separator of the file.
///
/// CRLF is checked before CR because every CRLF file also contains `\r`.
fn detect_eol(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "CRLF"
    } else if text.contains('\r') {
        "CR"
    } else {
        "LF"
    }
}

/// Most frequent positive leading-space count, defaulting to 4.
///
/// Ties keep the smaller width: when 2- and 4-space lines both occur equally,
/// 2 is the more likely real unit (4 is often 2 repeated).
fn most_common_width(widths: &[usize]) -> usize {
    let mut tally: BTreeMap<usize, usize> = BTreeMap::new();
    for &width in widths {
        *tally.entry(width).or_insert(0) += 1;
    }

    // The map iterates ascending, so a strict `>` keeps the smaller width on
    // ties. The seed is the default used when no line is indented.
    let mut best = (4usize, 0usize);
    for (&width, &count) in &tally {
        if count > best.1 {
            best = (width, count);
        }
    }
    best.0
}

/// Split on any line ending so indentation is measured per line for LF, CRLF
/// and old-Mac CR files alike.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c| c == '\n' || c == '\r')
        .filter(|line| !line.is_empty())
}

/// Count the indentation characters at the start of `line`.
fn leading(line: &str, unit: u8) -> usize {
    line.bytes().take_while(|&b| b == unit).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eol_crlf() {
        assert_eq!(detect("one\r\ntwo\r\n").eol, "CRLF");
    }

    #[test]
    fn eol_lf() {
        assert_eq!(detect("one\ntwo\n").eol, "LF");
    }

    #[test]
    fn eol_cr() {
        assert_eq!(detect("one\rtwo\r").eol, "CR");
    }

    #[test]
    fn empty_text() {
        let facts = detect("");
        assert_eq!(facts.eol, "LF");
        assert_eq!(facts.indent, "Spaces");
        assert_eq!(facts.indent_size, 4);
    }

    #[test]
    fn spaces_majority() {
        let text = "fn main() {\n    let x = 1;\n    let y = 2;\n}\n";
        let facts = detect(text);
        assert_eq!(facts.indent, "Spaces");
        assert_eq!(facts.indent_size, 4);
    }

    #[test]
    fn tabs_majority() {
        let text = "fn main() {\n\tlet x = 1;\n\tlet y = 2;\n}\n";
        let facts = detect(text);
        assert_eq!(facts.indent, "Tab");
        assert_eq!(facts.indent_size, 1);
    }

    #[test]
    fn mixed_indentation_clear_winner() {
        let text = "  two\n  two\n  two\n\tone\n";
        let facts = detect(text);
        assert_eq!(facts.indent, "Spaces");
        assert_eq!(facts.indent_size, 2);
    }

    #[test]
    fn most_common_width_wins() {
        // 8 appears twice, 4 once: frequency beats the smaller width.
        let facts = detect("        a\n        b\n    c\n");
        assert_eq!(facts.indent_size, 8);
    }

    #[test]
    fn width_tie_picks_smaller() {
        // 2 and 6 both appear twice.
        let facts = detect("  a\n  b\n      c\n      d\n");
        assert_eq!(facts.indent_size, 2);
    }

    #[test]
    fn no_indented_line_defaults_to_four() {
        let facts = detect("a\nb\nc\n");
        assert_eq!(facts.indent, "Spaces");
        assert_eq!(facts.indent_size, 4);
    }

    #[test]
    fn space_and_tab_tie_stays_spaces() {
        let facts = detect("  a\n\tb\n");
        assert_eq!(facts.indent, "Spaces");
        assert_eq!(facts.indent_size, 2);
    }
}
