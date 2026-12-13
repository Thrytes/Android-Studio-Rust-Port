//! Code-folding region detection for the editor.
//!
//! A fold region is a 1-based, inclusive line range: the editor hides
//! `start_line + 1 ..= end_line - 1` and draws the fold marker at `end_line`.
//! Regions come from four sources, combined and deduplicated:
//!
//! - brace pairs in C-style languages (`java`, `kt`, `kts`, `gradle`, `rs`),
//! - XML elements whose opening and closing tags sit on different lines,
//! - `/* ... */` block comments spanning more than one line, in every language,
//! - runs of consecutive import lines in Java and Kotlin files.
//!
//! Everything is `char` based and every lookahead goes through `slice::get`, so
//! no input - CRLF text, unbalanced braces, unterminated strings - can panic.

/// One foldable line range.
///
/// Both lines are 1-based and inclusive, and `start_line` is always less than
/// `end_line`, so there is always at least one hidden line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldRegion {
    pub start_line: usize,
    pub end_line: usize,
}

/// Fold regions for `text`, classified by the bare file `extension`.
///
/// The result is sorted by start line and contains no duplicate ranges. An
/// unknown extension yields only block-comment regions, and empty text yields
/// nothing at all.
pub fn regions(text: &str, extension: &str) -> Vec<FoldRegion> {
    let mut found = Vec::new();
    let folds_braces = matches!(extension, "java" | "kt" | "kts" | "gradle" | "rs");
    found.extend(scan_code(text, folds_braces));
    if extension == "xml" {
        found.extend(xml_regions(text));
    }
    if matches!(extension, "java" | "kt") {
        found.extend(import_regions(text));
    }
    found.sort_by_key(|region| (region.start_line, region.end_line));
    found.dedup();
    found
}

/// Record a region only when it actually hides a line.
fn push_region(found: &mut Vec<FoldRegion>, start_line: usize, end_line: usize) {
    if start_line < end_line {
        found.push(FoldRegion {
            start_line,
            end_line,
        });
    }
}

/// Lexer state for the brace/comment/string scan.
#[derive(Clone, Copy)]
enum ScanState {
    Normal,
    LineComment,
    BlockComment,
    Str,
    Char,
}

/// Scan code for brace pairs and multi-line block comments.
///
/// `fold_braces` gates only the brace regions; block comments fold in every
/// language, so callers for non-brace formats still get comment regions.
fn scan_code(text: &str, fold_braces: bool) -> Vec<FoldRegion> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut open_braces: Vec<usize> = Vec::new();
    let mut state = ScanState::Normal;
    let mut line = 1usize;
    let mut block_start = 1usize;
    let mut index = 0usize;
    while let Some(&ch) = chars.get(index) {
        match state {
            ScanState::Normal => match ch {
                '\n' => line += 1,
                '/' if chars.get(index + 1) == Some(&'/') => {
                    state = ScanState::LineComment;
                    index += 1;
                }
                '/' if chars.get(index + 1) == Some(&'*') => {
                    state = ScanState::BlockComment;
                    block_start = line;
                    index += 1;
                }
                '"' => state = ScanState::Str,
                '\'' if starts_char_literal(&chars, index) => state = ScanState::Char,
                '{' if fold_braces => open_braces.push(line),
                '}' if fold_braces => {
                    if let Some(start) = open_braces.pop() {
                        push_region(&mut found, start, line);
                    }
                }
                _ => {}
            },
            ScanState::LineComment => {
                if ch == '\n' {
                    line += 1;
                    state = ScanState::Normal;
                }
            }
            ScanState::BlockComment => {
                if ch == '\n' {
                    line += 1;
                } else if ch == '*' && chars.get(index + 1) == Some(&'/') {
                    index += 1;
                    state = ScanState::Normal;
                    push_region(&mut found, block_start, line);
                }
            }
            ScanState::Str => match ch {
                '\n' => {
                    // Ordinary string literals do not span lines.
                    line += 1;
                    state = ScanState::Normal;
                }
                '\\' => {
                    if let Some(&next) = chars.get(index + 1) {
                        if next == '\n' {
                            line += 1;
                        }
                        index += 1;
                    }
                }
                '"' => state = ScanState::Normal,
                _ => {}
            },
            ScanState::Char => match ch {
                '\n' => {
                    line += 1;
                    state = ScanState::Normal;
                }
                '\\' => {
                    if let Some(&next) = chars.get(index + 1) {
                        if next == '\n' {
                            line += 1;
                        }
                        index += 1;
                    }
                }
                '\'' => state = ScanState::Normal,
                _ => {}
            },
        }
        index += 1;
    }
    found
}

/// Whether the `'` at `index` opens a char literal rather than being a Rust
/// lifetime or a stray apostrophe.
///
/// A literal is an escaped one (`'\n'`, `'\''`) or a single character followed
/// by the closing quote (`'x'`). `'a` in `&'a str` matches neither and is left
/// as ordinary text.
fn starts_char_literal(chars: &[char], index: usize) -> bool {
    match chars.get(index + 1) {
        Some(&'\\') => true,
        Some(&next) if next != '\'' => chars.get(index + 2) == Some(&'\''),
        _ => false,
    }
}

/// Run of consecutive `import ` lines, folded from first to last.
fn import_regions(text: &str) -> Vec<FoldRegion> {
    let mut found = Vec::new();
    let mut run_start: Option<usize> = None;
    let mut run_end = 0usize;
    for (index, raw) in text.split('\n').enumerate() {
        let line_number = index + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("import ") {
            if run_start.is_none() {
                run_start = Some(line_number);
            }
            run_end = line_number;
        } else if let Some(start) = run_start.take() {
            push_region(&mut found, start, run_end);
        }
    }
    if let Some(start) = run_start {
        push_region(&mut found, start, run_end);
    }
    found
}

/// XML scanner state.
#[derive(Clone, Copy)]
enum XmlState {
    Normal,
    Comment,
    Cdata,
    Pi,
    Tag,
}

/// Fold XML elements whose opening and closing tags are on different lines.
///
/// Tags are matched by name with a depth stack, so nested same-name elements
/// pair innermost first. Self-closing tags, comments, CDATA sections and
/// declarations never open a region.
fn xml_regions(text: &str) -> Vec<FoldRegion> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut state = XmlState::Normal;
    let mut line = 1usize;
    let mut tag_start = 1usize;
    let mut tag = String::new();
    let mut quote: Option<char> = None;
    let mut index = 0usize;
    while let Some(&ch) = chars.get(index) {
        match state {
            XmlState::Normal => match ch {
                '\n' => line += 1,
                '<' => {
                    if starts_with(&chars, index, "<!--") {
                        state = XmlState::Comment;
                        index += 3;
                    } else if starts_with(&chars, index, "<![CDATA[") {
                        state = XmlState::Cdata;
                        index += 8;
                    } else if starts_with(&chars, index, "<?") {
                        state = XmlState::Pi;
                        index += 1;
                    } else {
                        state = XmlState::Tag;
                        tag_start = line;
                        tag.clear();
                        quote = None;
                    }
                }
                _ => {}
            },
            XmlState::Comment => {
                if ch == '\n' {
                    line += 1;
                } else if ch == '-' && starts_with(&chars, index, "-->") {
                    state = XmlState::Normal;
                    index += 2;
                }
            }
            XmlState::Cdata => {
                if ch == '\n' {
                    line += 1;
                } else if ch == ']' && starts_with(&chars, index, "]]>") {
                    state = XmlState::Normal;
                    index += 2;
                }
            }
            XmlState::Pi => {
                if ch == '\n' {
                    line += 1;
                } else if ch == '?' && starts_with(&chars, index, "?>") {
                    state = XmlState::Normal;
                    index += 1;
                }
            }
            XmlState::Tag => {
                if ch == '\n' {
                    line += 1;
                }
                match quote {
                    Some(open) => {
                        tag.push(ch);
                        if ch == open {
                            quote = None;
                        }
                    }
                    None => match ch {
                        '"' | '\'' => {
                            quote = Some(ch);
                            tag.push(ch);
                        }
                        '>' => {
                            handle_tag(&tag, tag_start, &mut stack, &mut found);
                            state = XmlState::Normal;
                        }
                        _ => tag.push(ch),
                    },
                }
            }
        }
        index += 1;
    }
    found
}

/// Whether `chars[index..]` begins with `needle`.
fn starts_with(chars: &[char], index: usize, needle: &str) -> bool {
    needle
        .chars()
        .enumerate()
        .all(|(offset, expected)| chars.get(index + offset) == Some(&expected))
}

/// Apply one completed XML tag (the text between `<` and `>`) to the stack.
fn handle_tag(
    tag: &str,
    line: usize,
    stack: &mut Vec<(String, usize)>,
    found: &mut Vec<FoldRegion>,
) {
    let inner = tag.trim();
    if inner.is_empty() || inner.starts_with('!') || inner.starts_with('?') {
        return;
    }
    if let Some(rest) = inner.strip_prefix('/') {
        let name = xml_tag_name(rest);
        if name.is_empty() {
            return;
        }
        if let Some(position) = stack.iter().rposition(|(open, _)| open == name) {
            let (_, open_line) = stack.remove(position);
            push_region(found, open_line, line);
            // Anything still open inside the closed element is unclosed.
            stack.truncate(position);
        }
        return;
    }
    if inner.ends_with('/') {
        return;
    }
    let name = xml_tag_name(inner);
    if !name.is_empty() {
        stack.push((name.to_string(), line));
    }
}

/// Leading tag name: letters, digits, `_`, `-`, `:`, `.`.
fn xml_tag_name(s: &str) -> &str {
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.')))
        .unwrap_or(s.len());
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(start_line: usize, end_line: usize) -> FoldRegion {
        FoldRegion {
            start_line,
            end_line,
        }
    }

    #[test]
    fn nested_braces_fold_innermost_first() {
        let text = "class A {\n    void f() {\n        if (x) {\n        }\n    }\n}\n";
        assert_eq!(
            regions(text, "java"),
            vec![region(1, 6), region(2, 5), region(3, 4)]
        );
    }

    #[test]
    fn braces_in_strings_and_comments_are_ignored() {
        let text = concat!(
            "fn main() {\n",
            "    let s = \"{ not a brace\";\n",
            "    let c = '{';\n",
            "    // { line comment\n",
            "    /* { block comment */\n",
            "}\n",
        );
        assert_eq!(regions(text, "rs"), vec![region(1, 6)]);
    }

    #[test]
    fn escaped_quotes_do_not_end_strings() {
        let text = "fn main() {\n    let s = \"a \\\" {\";\n}\n";
        assert_eq!(regions(text, "rs"), vec![region(1, 3)]);
    }

    #[test]
    fn unbalanced_braces_yield_no_region_for_unclosed_opener() {
        let text = "fn main() {\n    if x {\n}\n";
        assert_eq!(regions(text, "rs"), vec![region(2, 3)]);
    }

    #[test]
    fn same_line_braces_do_not_fold() {
        assert!(regions("fn f() { let x = 1; }\n", "rs").is_empty());
    }

    #[test]
    fn xml_nested_same_name_tags_pair() {
        let text = "<root>\n  <item>\n    <item>\n    </item>\n  </item>\n</root>\n";
        assert_eq!(
            regions(text, "xml"),
            vec![region(1, 6), region(2, 5), region(3, 4)]
        );
    }

    #[test]
    fn xml_self_closing_tags_and_comments_are_ignored() {
        let text =
            "<root>\n  <!-- <fake> -->\n  <leaf/>\n  <leaf attr=\"1\">\n  </leaf>\n</root>\n";
        assert_eq!(regions(text, "xml"), vec![region(1, 6), region(4, 5)]);
    }

    #[test]
    fn multiline_block_comment_folds_in_any_language() {
        let text = "hello\n/* start\n   middle\n   end */\nafter\n";
        assert_eq!(regions(text, "txt"), vec![region(2, 4)]);
    }

    #[test]
    fn multiline_block_comment_hides_braces() {
        let text = "fn main() {\n    /* {\n       } */\n}\n";
        assert_eq!(regions(text, "rs"), vec![region(1, 4), region(2, 3)]);
    }

    #[test]
    fn import_run_folds_from_first_to_last() {
        let text = "package a;\n\nimport b;\nimport c;\n\nimport d;\nimport e;\nimport f;\n";
        assert_eq!(regions(text, "java"), vec![region(3, 4), region(6, 8)]);
    }

    #[test]
    fn single_import_does_not_fold() {
        assert!(regions("import a;\n", "java").is_empty());
    }

    #[test]
    fn crlf_input() {
        let text =
            "class A {\r\n    void f() {\r\n    }\r\n}\r\nimport a;\r\nimport b;\r\n";
        assert_eq!(
            regions(text, "java"),
            vec![region(1, 4), region(2, 3), region(5, 6)]
        );
    }

    #[test]
    fn empty_input() {
        assert!(regions("", "java").is_empty());
        assert!(regions("", "").is_empty());
        assert!(regions("\r\n\r\n", "xml").is_empty());
    }

    #[test]
    fn unrelated_extension_only_folds_comments() {
        assert!(regions("{\n}\n", "txt").is_empty());
        assert_eq!(regions("a\n/*\nb */\n", "txt"), vec![region(2, 3)]);
    }

    #[test]
    fn odd_input_never_panics() {
        let inputs = [
            "{{{ }}} \" ' /* // <a> <! </",
            "\r\n{\r\n/*\r\n",
            "'{",
            "<a><a></a>",
            "import",
        ];
        for extension in ["java", "kt", "kts", "gradle", "rs", "xml", "txt", ""] {
            for input in inputs {
                let _ = regions(input, extension);
            }
        }
    }
}
