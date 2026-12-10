//! Edit > Convert Indents: rewrite leading indentation between tabs and spaces.
//!
//! Only the leading whitespace of a line is converted; a tab after the first
//! visible character is content (inside a string, an alignment pad) and must
//! survive untouched. Conversions work in columns at the editor's tab stops,
//! so a tab after one space still lands on column 4 with a tab size of 4.
//! Line endings are preserved byte for byte (CRLF included), and a zero tab
//! size clamps to one column instead of panicking on a modulo by zero.

/// Indent width assumed when nothing in the text is indented, and the tab
/// width used by [`detect`], which has no tab-size argument of its own.
const DEFAULT_INDENT: usize = 4;

/// One past the next tab stop at or after `column`.
///
/// `tab_size` must be non-zero; the public entry points clamp it.
fn next_stop(column: usize, tab_size: usize) -> usize {
    column + (tab_size - column % tab_size)
}

/// Convert leading indentation tabs to spaces, honouring tab stops.
///
/// A tab only fills the gap to the next stop, so the text after it keeps its
/// column no matter how the tab is rendered. Interior tabs are left alone.
pub fn tabs_to_spaces(text: &str, tab_size: usize) -> String {
    let tab_size = tab_size.max(1);
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    let mut in_indent = true;
    for ch in text.chars() {
        match ch {
            // Both endings reset the line: CRLF resets twice, harmlessly.
            '\r' | '\n' => {
                out.push(ch);
                column = 0;
                in_indent = true;
            }
            ' ' if in_indent => {
                out.push(' ');
                column += 1;
            }
            '\t' if in_indent => {
                let stop = next_stop(column, tab_size);
                for _ in column..stop {
                    out.push(' ');
                }
                column = stop;
            }
            _ => {
                out.push(ch);
                in_indent = false;
                column += 1;
            }
        }
    }
    out
}

/// Convert leading indentation spaces to the fewest tabs plus remainder spaces.
///
/// The widest column reached by the indent decides the split, so mixed
/// indentation (`"  \t"`) collapses to the same columns as pure spaces.
pub fn spaces_to_tabs(text: &str, tab_size: usize) -> String {
    let tab_size = tab_size.max(1);
    let mut out = String::with_capacity(text.len());
    let mut columns = 0;
    let mut in_indent = true;
    for ch in text.chars() {
        match ch {
            '\r' | '\n' => {
                if in_indent {
                    push_indent(&mut out, columns, tab_size);
                }
                columns = 0;
                in_indent = true;
                out.push(ch);
            }
            ' ' if in_indent => columns += 1,
            '\t' if in_indent => columns = next_stop(columns, tab_size),
            _ => {
                // Flush only once the indent is complete: the fewest tabs
                // depends on the final column, not on the running count.
                if in_indent {
                    push_indent(&mut out, columns, tab_size);
                    in_indent = false;
                }
                out.push(ch);
            }
        }
    }
    // Trailing whitespace on the last line has no visible character to end it.
    if in_indent {
        push_indent(&mut out, columns, tab_size);
    }
    out
}

/// Write `columns` of indent as whole tabs plus the remainder as spaces.
fn push_indent(out: &mut String, columns: usize, tab_size: usize) {
    for _ in 0..columns / tab_size {
        out.push('\t');
    }
    for _ in 0..columns % tab_size {
        out.push(' ');
    }
}

/// Detect indentation habits: `(uses_tabs, indent_width)`.
///
/// Only leading whitespace is evidence. The width is the narrowest indented
/// line, measured in columns with tabs at the default tab stops; blank lines
/// are ignored so trailing whitespace cannot shrink the result. Falls back to
/// [`DEFAULT_INDENT`] when no line is indented.
pub fn detect(text: &str) -> (bool, usize) {
    let mut uses_tabs = false;
    let mut narrowest = usize::MAX;
    for line in text.split(|c| c == '\n' || c == '\r') {
        let line = line.trim_end_matches(|c| c == ' ' || c == '\t');
        if line.is_empty() {
            continue;
        }
        let mut column = 0;
        let mut indented = false;
        for ch in line.chars() {
            match ch {
                ' ' => {
                    column += 1;
                    indented = true;
                }
                '\t' => {
                    uses_tabs = true;
                    indented = true;
                    column = next_stop(column, DEFAULT_INDENT);
                }
                _ => break,
            }
        }
        if indented {
            narrowest = narrowest.min(column);
        }
    }
    let width = if narrowest == usize::MAX {
        DEFAULT_INDENT
    } else {
        narrowest
    };
    (uses_tabs, width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_to_spaces_honours_tab_stops() {
        // A tab after one space only spans columns 1..4.
        assert_eq!(tabs_to_spaces(" \tx", 4), "    x");
        assert_eq!(tabs_to_spaces("\tx", 4), "    x");
        assert_eq!(tabs_to_spaces("\t\tx", 4), "        x");
        assert_eq!(tabs_to_spaces("\tx", 8), "        x");
    }

    #[test]
    fn tabs_to_spaces_leaves_interior_tabs_alone() {
        assert_eq!(
            tabs_to_spaces("\tlet s = \"a\tb\";\t// note\n", 4),
            "    let s = \"a\tb\";\t// note\n"
        );
    }

    #[test]
    fn tabs_to_spaces_handles_mixed_indentation() {
        assert_eq!(
            tabs_to_spaces("  \tif x {\n\t  return;\n}\n", 4),
            "    if x {\n      return;\n}\n"
        );
    }

    #[test]
    fn tabs_to_spaces_preserves_crlf() {
        assert_eq!(
            tabs_to_spaces("\tone\r\n\t\ttwo\r\n", 4),
            "    one\r\n        two\r\n"
        );
    }

    #[test]
    fn spaces_to_tabs_uses_fewest_tabs() {
        assert_eq!(spaces_to_tabs("    x", 4), "\tx");
        assert_eq!(spaces_to_tabs("      x", 4), "\t  x");
        assert_eq!(spaces_to_tabs("        x", 4), "\t\tx");
        // Under a full tab stop there is nothing to gain.
        assert_eq!(spaces_to_tabs("   x", 4), "   x");
    }

    #[test]
    fn spaces_to_tabs_normalises_mixed_indentation() {
        // Two spaces plus a tab already reach column 4: one tab.
        assert_eq!(spaces_to_tabs("  \tif x {\n", 4), "\tif x {\n");
        assert_eq!(spaces_to_tabs(" \t\tx", 4), "\t\tx");
    }

    #[test]
    fn spaces_to_tabs_preserves_crlf() {
        assert_eq!(
            spaces_to_tabs("    one\r\n        two\r\n", 4),
            "\tone\r\n\t\ttwo\r\n"
        );
    }

    #[test]
    fn zero_tab_size_clamps_to_one() {
        assert_eq!(tabs_to_spaces("\t\tx", 0), "  x");
        assert_eq!(spaces_to_tabs("  x", 0), "\t\tx");
    }

    #[test]
    fn empty_input_stays_empty() {
        assert_eq!(tabs_to_spaces("", 4), "");
        assert_eq!(spaces_to_tabs("", 4), "");
        assert_eq!(detect(""), (false, 4));
    }

    #[test]
    fn conversions_round_trip() {
        let text = "\tone\n\t\ttwo\n\t  three\n";
        assert_eq!(spaces_to_tabs(&tabs_to_spaces(text, 4), 4), text);
    }

    #[test]
    fn detect_space_indented_file() {
        let text = "fn main() {\n  let x = 1;\n    let y = 2;\n}\n";
        assert_eq!(detect(text), (false, 2));
    }

    #[test]
    fn detect_tab_indented_file() {
        let text = "fn main() {\n\tlet x = 1;\n\t\tlet y = 2;\n}\n";
        assert_eq!(detect(text), (true, 4));
    }

    #[test]
    fn detect_mixed_file_flags_tabs_but_keeps_narrowest_width() {
        assert_eq!(detect("  a\n\tb\n"), (true, 2));
    }

    #[test]
    fn detect_defaults_and_ignores_blank_lines() {
        assert_eq!(detect("a\nb\n"), (false, 4));
        // The spaces-only line is not indented content.
        assert_eq!(detect("    a\n   \n"), (false, 4));
    }
}
