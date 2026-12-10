//! Parsing for Android Studio's "Go to File" query syntax.
//!
//! The dialog accepts a file name with an optional line and column suffix:
//! `Main.kt`, `Main.kt:12` and `Main.kt:12:5`. Parsing is independent of the
//! filesystem: [`matches_file`] only looks at the last path segment, and
//! [`reveal_offset`] converts the 1-based line:column into a char offset in an
//! already-loaded buffer.

/// A parsed Go to File query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GotoQuery {
    /// File name, or whatever was typed when no numeric suffix was found.
    pub name: String,
    /// 1-based line number, when one was typed.
    pub line: Option<usize>,
    /// 1-based column number, when one was typed.
    pub column: Option<usize>,
}

/// Parse a Go to File query such as `Main.kt:12:5`.
///
/// Whitespace around the whole query is ignored. Line and column suffixes are
/// only recognised when they are numeric and at the end, so `Main.kt:draft` and
/// `Main.kt:12:oops` keep the whole text as the name. Both numbers are clamped
/// to at least 1.
pub fn parse(text: &str) -> GotoQuery {
    let text = text.trim();

    // The location sits at the end, so peel numeric segments from the right.
    // Whatever remains is the name, including a Windows drive colon or a
    // non-numeric suffix.
    let mut name = text;
    let mut numbers: Vec<usize> = Vec::new();
    while numbers.len() < 2 {
        match name.rsplit_once(':') {
            Some((head, tail)) => match parse_number(tail) {
                Some(number) => {
                    numbers.push(number);
                    name = head;
                }
                None => break,
            },
            None => break,
        }
    }

    // Numbers were collected right to left: the first is the column and the
    // second is the line in `Name:line:column`.
    let (line, column) = match numbers.as_slice() {
        [] => (None, None),
        [line] => (Some((*line).max(1)), None),
        [column, line, ..] => (Some((*line).max(1)), Some((*column).max(1))),
    };

    GotoQuery {
        name: name.to_string(),
        line,
        column,
    }
}

/// Whether `relative_path` is the file the query points at.
///
/// Only the last path segment is compared, case-insensitively. A query without
/// an extension also matches by substring, which mirrors Go to File while the
/// user is still typing a bare name.
pub fn matches_file(query: &GotoQuery, relative_path: &str) -> bool {
    let file_name = relative_path
        .rsplit(|c: char| c == '/' || c == '\\')
        .next()
        .unwrap_or(relative_path)
        .to_lowercase();
    let query_name = query.name.to_lowercase();

    if file_name == query_name {
        return true;
    }

    // Once the query has an extension the user means a specific file, so a
    // prefix like `Main.kt` must not match `Main.kt.bak`.
    !has_extension(&query.name) && file_name.contains(&query_name)
}

/// Char offset of the query's 1-based line:column in `text`.
///
/// Returns `None` when the query has no line or the line is past the end. A
/// column past the end of an existing line is clamped to that line's end so a
/// remembered caret position still reveals the right line.
pub fn reveal_offset(text: &str, query: &GotoQuery) -> Option<usize> {
    let line = query.line?;
    let column = query.column.unwrap_or(1).max(1);

    // Count characters rather than bytes: the editor caret works on char
    // offsets and source files may contain non-ASCII text.
    let mut line_start = 0;
    for (index, raw_line) in text.split('\n').enumerate() {
        if index + 1 == line {
            // `\r` belongs to the line terminator, not to the line content.
            let content = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            let column_in_line = column.min(content.chars().count() + 1);
            return Some(line_start + column_in_line - 1);
        }
        line_start += raw_line.chars().count() + 1;
    }

    None
}

/// Parse a purely numeric segment, rejecting empty text and overflow.
fn parse_number(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Whether the last path segment of `name` has an extension.
///
/// A leading dot marks a hidden file (`.gitignore`) and a trailing dot is not
/// an extension, matching how the file icons module treats names.
fn has_extension(name: &str) -> bool {
    let name = name
        .rsplit(|c: char| c == '/' || c == '\\')
        .next()
        .unwrap_or(name);
    match name.rfind('.') {
        Some(dot) => dot > 0 && dot + 1 < name.len(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_name_line_and_column() {
        let query = parse("Main.kt");
        assert_eq!(query.name, "Main.kt");
        assert_eq!(query.line, None);
        assert_eq!(query.column, None);

        let query = parse("Main.kt:12");
        assert_eq!(query.name, "Main.kt");
        assert_eq!(query.line, Some(12));
        assert_eq!(query.column, None);

        let query = parse("Main.kt:12:5");
        assert_eq!(query.name, "Main.kt");
        assert_eq!(query.line, Some(12));
        assert_eq!(query.column, Some(5));
    }

    #[test]
    fn trims_surrounding_whitespace() {
        let query = parse("  Main.kt:12:5  ");
        assert_eq!(query.name, "Main.kt");
        assert_eq!(query.line, Some(12));
        assert_eq!(query.column, Some(5));
    }

    #[test]
    fn keeps_non_numeric_suffixes_in_the_name() {
        let query = parse("Main.kt:draft");
        assert_eq!(query.name, "Main.kt:draft");
        assert_eq!(query.line, None);
        assert_eq!(query.column, None);

        // A number followed by text is not a location either.
        let query = parse("Main.kt:12:oops");
        assert_eq!(query.name, "Main.kt:12:oops");
        assert_eq!(query.line, None);
        assert_eq!(query.column, None);
    }

    #[test]
    fn clamps_zero_to_one() {
        let query = parse("Main.kt:0");
        assert_eq!(query.line, Some(1));

        let query = parse("Main.kt:0:0");
        assert_eq!(query.line, Some(1));
        assert_eq!(query.column, Some(1));
    }

    #[test]
    fn matches_file_name_case_insensitively() {
        assert!(matches_file(&parse("Main.kt"), "src/ui/Main.kt"));
        assert!(matches_file(&parse("main.KT"), "src/ui/Main.kt"));
        assert!(matches_file(&parse("Main.kt"), r"src\ui\Main.kt"));
    }

    #[test]
    fn matches_substring_when_query_has_no_extension() {
        assert!(matches_file(&parse("Main"), "src/MainActivity.kt"));
        assert!(matches_file(&parse("activity"), "src/MainActivity.kt"));
    }

    #[test]
    fn rejects_wrong_extension() {
        assert!(!matches_file(&parse("Main.kt"), "src/Main.java"));
        // With an extension the name must be exact, not a prefix.
        assert!(!matches_file(&parse("Main.kt"), "src/Main.kt.bak"));
    }

    #[test]
    fn reveals_line_and_column() {
        let text = "first\nsecond\nthird";

        assert_eq!(reveal_offset(text, &parse("X:2:3")), Some(8));
        assert_eq!(reveal_offset(text, &parse("X:3:1")), Some(13));
    }

    #[test]
    fn reveal_is_none_without_line_or_past_the_end() {
        let text = "first\nsecond";

        assert_eq!(reveal_offset(text, &parse("X")), None);
        assert_eq!(reveal_offset(text, &parse("X:3:1")), None);
    }
}
