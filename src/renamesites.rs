//! Cross-module rename: locate an identifier across files and rewrite it.
//!
//! The scanner is a small state machine over characters, so a match only
//! counts in ordinary code: never inside `//` comments, `/* */` comments or
//! quoted literals. Offsets are CHARACTER offsets within the file text and
//! lines are 1-based, matching what the editor reports. Renaming a dirty
//! editor buffer is refused because the caller's unsaved text would be
//! clobbered; the caller can still inspect it with [`find`].

/// One whole-word hit of the symbol in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub path: String,
    /// 1-based line.
    pub line: usize,
    /// Character offset of the first character.
    pub start: usize,
    /// Character offset just past the last character.
    pub end: usize,
}

/// Outcome of renaming one editor buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BufferResult {
    pub path: String,
    pub text: String,
    pub replaced: usize,
    /// Whether the buffer had unsaved changes when it was offered.
    pub dirty: bool,
}

/// Find whole-word occurrences of `symbol` in `files`, sorted and deduped.
///
/// `files` pairs a path with its text. Matching is literal and
/// case-sensitive; hits inside comments and string literals are ignored.
pub fn find(files: &[(String, &str)], symbol: &str) -> Vec<Occurrence> {
    let mut occurrences = Vec::new();
    for (path, text) in files {
        for hit in scan(text, symbol) {
            occurrences.push(Occurrence {
                path: path.clone(),
                line: hit.line,
                start: hit.start,
                end: hit.end,
            });
        }
    }
    // A caller may hand the same file over twice (e.g. open buffer plus disk),
    // so normalise the result: stable order first, then adjacent duplicates.
    occurrences.sort_by(|a, b| (&a.path, a.line, a.start).cmp(&(&b.path, b.line, b.start)));
    occurrences.dedup();
    occurrences
}

/// Replace whole-word occurrences of `symbol` outside comments and strings.
///
/// Returns the new text and the number of replacements.
pub fn rename_in_text(text: &str, symbol: &str, replacement: &str) -> (String, usize) {
    let hits = scan(text, symbol);
    if hits.is_empty() {
        return (text.to_owned(), 0);
    }

    let chars: Vec<char> = text.chars().collect();
    let mut renamed = String::with_capacity(text.len());
    let mut cursor = 0;
    for hit in &hits {
        for &c in &chars[cursor..hit.start] {
            renamed.push(c);
        }
        renamed.push_str(replacement);
        cursor = hit.end;
    }
    for &c in &chars[cursor..] {
        renamed.push(c);
    }
    (renamed, hits.len())
}

/// Rename clean buffers and leave dirty ones untouched.
///
/// Tuples are `(path, text, dirty)`. A dirty buffer keeps its text and reports
/// `replaced = 0`, because writing a rename into it would discard unsaved
/// work; the caller can still count its occurrences with [`find`].
pub fn rename_buffers(
    buffers: &[(String, String, bool)],
    symbol: &str,
    replacement: &str,
) -> Vec<BufferResult> {
    buffers
        .iter()
        .map(|(path, text, dirty)| {
            if *dirty {
                BufferResult {
                    path: path.clone(),
                    text: text.clone(),
                    replaced: 0,
                    dirty: true,
                }
            } else {
                let (renamed, replaced) = rename_in_text(text, symbol, replacement);
                BufferResult {
                    path: path.clone(),
                    text: renamed,
                    replaced,
                    dirty: false,
                }
            }
        })
        .collect()
}

/// `(files changed, total replacements)` for a batch of buffer results.
pub fn summary(results: &[BufferResult]) -> (usize, usize) {
    let files = results.iter().filter(|result| result.replaced > 0).count();
    let replacements = results.iter().map(|result| result.replaced).sum();
    (files, replacements)
}

/// A whole-word hit inside code, as character offsets on one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hit {
    line: usize,
    start: usize,
    end: usize,
}

/// Where the scanner currently is in the source text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Code,
    LineComment,
    BlockComment,
    DoubleQuoted,
    SingleQuoted,
}

/// Collect whole-word hits of `symbol` that lie in ordinary code.
fn scan(text: &str, symbol: &str) -> Vec<Hit> {
    let chars: Vec<char> = text.chars().collect();
    let needle: Vec<char> = symbol.chars().collect();
    let mut hits = Vec::new();
    if needle.is_empty() {
        return hits;
    }

    let mut index = 0;
    let mut line = 1;
    let mut state = State::Code;
    while index < chars.len() {
        let c = chars[index];
        match state {
            State::Code => {
                if c == '/' && chars.get(index + 1) == Some(&'/') {
                    state = State::LineComment;
                    index += 2;
                    continue;
                }
                if c == '/' && chars.get(index + 1) == Some(&'*') {
                    state = State::BlockComment;
                    index += 2;
                    continue;
                }
                if c == '"' {
                    state = State::DoubleQuoted;
                    index += 1;
                    continue;
                }
                if c == '\'' {
                    state = State::SingleQuoted;
                    index += 1;
                    continue;
                }
                if matches_at(&chars, index, &needle)
                    && is_whole_word(&chars, index, index + needle.len())
                {
                    hits.push(Hit {
                        line,
                        start: index,
                        end: index + needle.len(),
                    });
                    // Hits never overlap, so resume after the accepted match.
                    index += needle.len();
                    continue;
                }
            }
            State::LineComment => {
                if c == '\n' {
                    state = State::Code;
                }
            }
            State::BlockComment => {
                if c == '*' && chars.get(index + 1) == Some(&'/') {
                    state = State::Code;
                    index += 2;
                    continue;
                }
            }
            State::DoubleQuoted => {
                if c == '\\' {
                    // Skip the escaped character so `\"` does not end the literal.
                    if chars.get(index + 1) == Some(&'\n') {
                        line += 1;
                    }
                    index += 2;
                    continue;
                }
                if c == '"' {
                    state = State::Code;
                }
            }
            State::SingleQuoted => {
                if c == '\\' {
                    if chars.get(index + 1) == Some(&'\n') {
                        line += 1;
                    }
                    index += 2;
                    continue;
                }
                if c == '\'' {
                    state = State::Code;
                } else if c == '\n' {
                    // Unterminated literal, or a lifetime like `'a`: stop at the
                    // line end instead of swallowing the rest of the file.
                    state = State::Code;
                }
            }
        }
        if c == '\n' {
            line += 1;
        }
        index += 1;
    }
    hits
}

/// Whether `needle` starts at `index`.
fn matches_at(chars: &[char], index: usize, needle: &[char]) -> bool {
    index + needle.len() <= chars.len() && &chars[index..index + needle.len()] == needle
}

/// True for characters that can be part of an identifier.
fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whole-word check: neither neighbour may continue an identifier.
fn is_whole_word(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|index| chars[index]);
    let after = chars.get(end).copied();
    !before.is_some_and(is_identifier_char) && !after.is_some_and(is_identifier_char)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build the `(path, text)` slice that `find` expects.
    fn files<'a>(entries: &[(&str, &'a str)]) -> Vec<(String, &'a str)> {
        entries
            .iter()
            .map(|&(path, text)| (path.to_string(), text))
            .collect()
    }

    #[test]
    fn renames_two_files() {
        let buffers = vec![
            (
                "a.kt".to_string(),
                "fun symbol() = symbol".to_string(),
                false,
            ),
            ("b.kt".to_string(), "val x = symbol".to_string(), false),
        ];
        let results = rename_buffers(&buffers, "symbol", "renamed");
        assert_eq!(results[0].text, "fun renamed() = renamed");
        assert_eq!(results[0].replaced, 2);
        assert_eq!(results[1].text, "val x = renamed");
        assert_eq!(results[1].replaced, 1);
        assert_eq!(summary(&results), (2, 3));
    }

    #[test]
    fn unrelated_longer_identifier_untouched() {
        let (text, count) = rename_in_text(
            "symbol symbolLong my_symbol symbol_1 symbol",
            "symbol",
            "renamed",
        );
        assert_eq!(text, "renamed symbolLong my_symbol symbol_1 renamed");
        assert_eq!(count, 2);
    }

    #[test]
    fn comment_occurrence_skipped() {
        let text = "let symbol = 1; // symbol here\n/* symbol */ symbol";
        let (renamed, count) = rename_in_text(text, "symbol", "renamed");
        assert_eq!(
            renamed,
            "let renamed = 1; // symbol here\n/* symbol */ renamed"
        );
        assert_eq!(count, 2);
    }

    #[test]
    fn string_occurrence_skipped() {
        let text = r#"val a = "symbol"; val b = 'symbol'; val symbol = 1"#;
        let (renamed, count) = rename_in_text(text, "symbol", "renamed");
        assert_eq!(
            renamed,
            r#"val a = "symbol"; val b = 'symbol'; val renamed = 1"#
        );
        assert_eq!(count, 1);
    }

    #[test]
    fn dirty_buffer_preserved() {
        let buffers = vec![
            ("dirty.kt".to_string(), "symbol".to_string(), true),
            ("clean.kt".to_string(), "symbol".to_string(), false),
        ];
        let results = rename_buffers(&buffers, "symbol", "renamed");
        assert_eq!(results[0].text, "symbol");
        assert_eq!(results[0].replaced, 0);
        assert!(results[0].dirty);
        assert_eq!(results[1].text, "renamed");
        assert_eq!(results[1].replaced, 1);
        assert_eq!(summary(&results), (1, 1));
    }

    #[test]
    fn count_and_summary_agree() {
        let buffers = vec![
            ("a.kt".to_string(), "symbol symbol".to_string(), false),
            ("b.kt".to_string(), "// symbol".to_string(), false),
            ("c.kt".to_string(), "symbol".to_string(), false),
        ];
        let results = rename_buffers(&buffers, "symbol", "renamed");
        assert_eq!(
            results.iter().map(|r| r.replaced).collect::<Vec<_>>(),
            vec![2, 0, 1]
        );
        assert_eq!(summary(&results), (2, 3));
    }

    #[test]
    fn no_matches_leave_text_alone() {
        let (text, count) = rename_in_text("nothing here", "symbol", "renamed");
        assert_eq!(text, "nothing here");
        assert_eq!(count, 0);
        assert!(find(&files(&[("a.kt", "nothing here")]), "symbol").is_empty());
        assert_eq!(summary(&[]), (0, 0));
    }

    #[test]
    fn block_comment_across_lines_is_skipped() {
        let text = "symbol\n/*\nsymbol\nsymbol\n*/\nsymbol";
        let occurrences = find(&files(&[("a.kt", text)]), "symbol");
        assert_eq!(occurrences.len(), 2);
        assert_eq!(occurrences[0].line, 1);
        assert_eq!(occurrences[1].line, 6);
    }

    #[test]
    fn duplicate_files_are_deduped() {
        let entries = [("a.kt", "symbol"), ("a.kt", "symbol")];
        let occurrences = find(&files(&entries), "symbol");
        assert_eq!(occurrences.len(), 1);
    }

    #[test]
    fn occurrences_sorted_by_path_line_and_start() {
        let entries = [("b.kt", "symbol symbol"), ("a.kt", "x\nsymbol")];
        let occurrences = find(&files(&entries), "symbol");
        assert_eq!(occurrences.len(), 3);
        assert_eq!(occurrences[0].path, "a.kt");
        assert_eq!(occurrences[0].line, 2);
        // File offset, not column: `x` and the newline come first.
        assert_eq!(occurrences[0].start, 2);
        assert_eq!(occurrences[1].path, "b.kt");
        assert_eq!(occurrences[1].start, 0);
        assert_eq!(occurrences[2].start, 7);
    }

    #[test]
    fn offsets_are_character_based() {
        // `é` is one character but two bytes.
        let occurrences = find(&files(&[("a.kt", "é symbol")]), "symbol");
        assert_eq!(occurrences[0].start, 2);
        assert_eq!(occurrences[0].end, 8);
    }

    #[test]
    fn empty_symbol_has_no_matches() {
        assert!(find(&files(&[("a.kt", "anything")]), "").is_empty());
        let (text, count) = rename_in_text("anything", "", "x");
        assert_eq!(text, "anything");
        assert_eq!(count, 0);
    }
}
