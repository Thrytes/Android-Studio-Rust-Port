//! Screen-reader announcements for the code editor.
//!
//! Narrator users need the same context a sighted user gets from the screen:
//! which line the caret is on, what is selected, and whether the line carries a
//! syntax diagnostic. This module keeps that data in [`LineInfo`] and turns it
//! into short spoken phrases.
//!
//! Lines are 1-based, like editor gutters and compiler messages, while
//! character offsets inside a line stay 0-based so they can be compared with
//! the editor's own offsets. Everything is `std`-only and odd input is treated
//! as empty metadata rather than a panic.

/// Marker that turns the rest of a line into a diagnostic message.
const DIAGNOSTIC_MARKER: &str = "// error:";

/// One source line as the screen reader sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineInfo {
    /// 1-based line number in the source file.
    pub line: usize,
    /// Line text without the newline and without a trailing diagnostic comment.
    pub text: String,
    /// Selected character range `(start, end)` within `text`, 0-based.
    pub selection: Option<(usize, usize)>,
    /// Message from a trailing `// error: ...` comment, if any.
    pub diagnostic: Option<String>,
}

/// Split source text into one [`LineInfo`] per line.
///
/// `str::lines` already discards `\n` and the `\r` of CRLF endings, so `text` is
/// exactly what the editor shows. A trailing `// error:` comment is moved into
/// `diagnostic` and removed from `text`; leaving it in both places would make
/// the screen reader read the message twice.
pub fn parse(text: &str) -> Vec<LineInfo> {
    text.lines()
        .enumerate()
        .map(|(index, line)| {
            let (text, diagnostic) = match line.find(DIAGNOSTIC_MARKER) {
                Some(offset) => {
                    let message = line[offset + DIAGNOSTIC_MARKER.len()..].trim();
                    // Drop the space before the comment so the spoken text
                    // does not end in a stray gap.
                    (line[..offset].trim_end(), Some(message.to_string()))
                }
                None => (line, None),
            };
            LineInfo {
                line: index + 1,
                text: text.to_string(),
                selection: None,
                diagnostic,
            }
        })
        .collect()
}

/// One-sentence description of a line for a screen reader.
///
/// Parts are separated by periods so Narrator pauses between the code, the
/// selection and the diagnostic instead of running them together.
pub fn describe(info: &LineInfo) -> String {
    let mut description = format!("line {}: {}", info.line, info.text);
    if let Some((start, end)) = info.selection {
        description.push_str(&format!(". selected characters {start}-{end}"));
    }
    if let Some(diagnostic) = &info.diagnostic {
        description.push_str(&format!(". error: {diagnostic}"));
    }
    description
}

/// Ordered spoken parts for a line.
///
/// Kept separate from [`describe`] so a caller can announce the parts one at a
/// time, interrupt between them, or reuse them on a braille display.
pub fn announce(info: &LineInfo) -> Vec<String> {
    let mut parts = vec![format!("line {}", info.line), info.text.clone()];
    if let Some((start, end)) = info.selection {
        parts.push(format!("selection {start} to {end}"));
    }
    if let Some(diagnostic) = &info.diagnostic {
        parts.push(format!("diagnostic: {diagnostic}"));
    }
    parts
}

/// Line that the caret is on, or `None` when `caret_line` is out of range.
///
/// The caret line is 1-based and may point past the end while a document is
/// being reloaded, so a miss is normal rather than an error.
pub fn current(lines: &[LineInfo], caret_line: usize) -> Option<&LineInfo> {
    lines.iter().find(|info| info.line == caret_line)
}

/// Short status line such as `2 line(s): 2 with diagnostics`.
///
/// Used when a file opens, so the number of problems is known before the user
/// starts navigating line by line.
pub fn summary(lines: &[LineInfo]) -> String {
    let with_diagnostics = lines
        .iter()
        .filter(|info| info.diagnostic.is_some())
        .count();
    format!(
        "{} line(s): {} with diagnostics",
        lines.len(),
        with_diagnostics
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_line(selection: Option<(usize, usize)>, diagnostic: Option<&str>) -> LineInfo {
        LineInfo {
            line: 12,
            text: "val x = 1".to_string(),
            selection,
            diagnostic: diagnostic.map(|message| message.to_string()),
        }
    }

    #[test]
    fn parse_moves_trailing_diagnostic_out_of_text() {
        let lines = parse("val x = 1 // error: unresolved reference\nval y = 2\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].line, 1);
        assert_eq!(lines[0].text, "val x = 1");
        assert_eq!(lines[0].selection, None);
        assert_eq!(lines[0].diagnostic.as_deref(), Some("unresolved reference"));
        assert_eq!(lines[1].line, 2);
        assert_eq!(lines[1].text, "val y = 2");
        assert_eq!(lines[1].diagnostic, None);
    }

    #[test]
    fn describe_includes_selection_and_diagnostic() {
        let info = sample_line(Some((4, 10)), Some("unresolved reference"));
        assert_eq!(
            describe(&info),
            "line 12: val x = 1. selected characters 4-10. error: unresolved reference"
        );
    }

    #[test]
    fn describe_without_selection_is_just_the_line() {
        let info = sample_line(None, None);
        assert_eq!(describe(&info), "line 12: val x = 1");
    }

    #[test]
    fn announce_keeps_parts_in_reading_order() {
        let info = sample_line(Some((4, 10)), Some("unresolved reference"));
        assert_eq!(
            announce(&info),
            vec![
                "line 12",
                "val x = 1",
                "selection 4 to 10",
                "diagnostic: unresolved reference",
            ]
        );
    }

    #[test]
    fn announce_omits_empty_parts() {
        let info = sample_line(None, None);
        assert_eq!(announce(&info), vec!["line 12", "val x = 1"]);
    }

    #[test]
    fn current_finds_the_caret_line_and_misses_cleanly() {
        let lines = parse("a\nb\n");
        assert_eq!(current(&lines, 2).map(|info| info.text.as_str()), Some("b"));
        assert!(current(&lines, 3).is_none());
        assert!(current(&[], 1).is_none());
    }

    #[test]
    fn summary_counts_lines_with_diagnostics() {
        let lines = parse("a // error: one\nb\nc // error: two\n");
        assert_eq!(summary(&lines), "3 line(s): 2 with diagnostics");
    }

    #[test]
    fn empty_text_has_no_lines() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 line(s): 0 with diagnostics");
        assert!(current(&[], 1).is_none());
    }
}
