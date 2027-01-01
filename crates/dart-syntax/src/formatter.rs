//! Lightweight indentation- and whitespace-aware Dart formatter.
//!
//! Preserves comments, strings, raw strings, and interpolated strings verbatim
//! while normalizing indentation (2 spaces per nesting level matching `dart format`),
//! trailing whitespace outside string literals, and final newline.

use crate::lexer::{lex, TokenKind};

/// Split source on LF, CRLF, or lone CR, returning `(line_text, terminator)` pairs.
fn split_lines_preserve_term(source: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                out.push((&source[start..i], "\n"));
                i += 1;
                start = i;
            }
            b'\r' => {
                if bytes.get(i + 1) == Some(&b'\n') {
                    out.push((&source[start..i], "\r\n"));
                    i += 2;
                } else {
                    out.push((&source[start..i], "\r"));
                    i += 1;
                }
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < source.len() || out.is_empty() {
        out.push((&source[start..], ""));
    }
    out
}

/// Indentation configuration for [`format_dart_with_options`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions {
    pub indent_size: usize,
    pub insert_spaces: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            indent_size: 2,
            insert_spaces: true,
        }
    }
}

/// Format a Dart source buffer using default 2-space block indentation.
pub fn format_dart(source: &str) -> String {
    format_dart_with_options(source, FormatOptions::default())
}

/// Format a Dart source buffer using the provided [`FormatOptions`].
pub fn format_dart_with_options(source: &str, options: FormatOptions) -> String {
    let indent_unit = if options.insert_spaces {
        " ".repeat(options.indent_size.clamp(1, 16))
    } else {
        "\t".to_string()
    };
    let tokens = lex(source);
    let raw_lines = split_lines_preserve_term(source);
    let n_lines = raw_lines.len();
    let mut lines: Vec<(String, bool)> = Vec::new();
    let mut current = String::new();
    let mut indent: usize = 0;

    // Track brace/paren depth at the end of each line using lexer tokens so
    // braces inside comments/strings never affect indentation.
    let mut line_delta: Vec<i32> = vec![0; n_lines];
    let mut cur_line = 0usize;
    let mut line_starts_with_close = vec![false; n_lines];
    let mut seen_code_on_line = vec![false; n_lines];
    // Continuation lines inside multiline strings or block/doc comments.
    let mut in_multiline_cont = vec![false; n_lines];
    // Lines whose ending falls inside a multiline string (must NOT trim trailing whitespace or `\r`).
    let mut ends_in_string = vec![false; n_lines];

    for tok in &tokens {
        if tok.kind == TokenKind::Eof {
            break;
        }
        let slice = tok.text(source);
        let nl_count = count_line_breaks(slice);
        if tok.kind == TokenKind::Whitespace {
            cur_line = (cur_line + nl_count).min(n_lines.saturating_sub(1));
            continue;
        }
        let is_str = matches!(
            tok.kind,
            TokenKind::StringLit
                | TokenKind::StringStart
                | TokenKind::StringMid
                | TokenKind::StringEnd
        );
        let is_multiline_protected =
            is_str || matches!(tok.kind, TokenKind::BlockComment | TokenKind::DocComment);
        if is_multiline_protected && nl_count > 0 {
            if is_str && cur_line < n_lines {
                ends_in_string[cur_line] = true;
            }
            for offset in 1..=nl_count {
                let target = cur_line + offset;
                if target < n_lines {
                    in_multiline_cont[target] = true;
                    if is_str && offset < nl_count {
                        ends_in_string[target] = true;
                    }
                }
            }
        }
        if !tok.kind.is_trivia() {
            if !seen_code_on_line[cur_line] {
                seen_code_on_line[cur_line] = true;
                if matches!(tok.kind, TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket) {
                    line_starts_with_close[cur_line] = true;
                }
            }
            match tok.kind {
                TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket => {
                    line_delta[cur_line] += 1;
                }
                TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket => {
                    line_delta[cur_line] -= 1;
                }
                _ => {}
            }
        }
        if nl_count > 0 {
            cur_line = (cur_line + nl_count).min(n_lines.saturating_sub(1));
        }
    }

    for (idx, &(raw, term)) in raw_lines.iter().enumerate() {
        let protected = in_multiline_cont[idx];
        let keep_trailing = ends_in_string[idx];
        let line_text = if keep_trailing {
            // Preserve exact trailing spaces/tabs and CRLF terminator inside multiline strings.
            if term == "\r\n" {
                format!("{raw}\r")
            } else {
                raw.to_string()
            }
        } else {
            raw.trim_end_matches(&[' ', '\t'][..]).to_string()
        };

        if protected {
            lines.push((line_text, true));
            indent = ((indent as i32) + line_delta[idx]).max(0) as usize;
            continue;
        }
        let content = line_text.trim_start_matches(&[' ', '\t'][..]);
        if content.is_empty() {
            // Collapse multiple consecutive blank lines to one outside protected regions.
            if lines.last().is_some_and(|(l, _)| !l.is_empty()) {
                lines.push((String::new(), false));
            }
            continue;
        }

        let line_indent = if line_starts_with_close[idx] {
            indent.saturating_sub(1)
        } else {
            indent
        };
        current.clear();
        for _ in 0..line_indent {
            current.push_str(&indent_unit);
        }
        current.push_str(content);
        lines.push((current.clone(), false));

        let next = (indent as i32) + line_delta[idx];
        indent = next.max(0) as usize;
    }

    // Trim trailing blank lines only outside multiline strings/comments.
    while lines
        .last()
        .is_some_and(|(l, protected)| l.is_empty() && !*protected)
    {
        lines.pop();
    }
    if lines.is_empty() {
        String::new()
    } else {
        let mut out = lines
            .into_iter()
            .map(|(l, _)| l)
            .collect::<Vec<_>>()
            .join("\n");
        out.push('\n');
        out
    }
}

fn count_line_breaks(s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                count += 1;
                i += 1;
            }
            b'\r' => {
                count += 1;
                i += if bytes.get(i + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
            }
            _ => i += 1,
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_indentation_and_blank_lines() {
        let input = "class Foo {\nfinal int x = 1;\n\n\nvoid bar() {\nprint('hi');\n}\n}\n";
        let expected = "class Foo {\n  final int x = 1;\n\n  void bar() {\n    print('hi');\n  }\n}\n";
        assert_eq!(format_dart(input), expected);
    }

    #[test]
    fn preserves_multiline_string_contents_and_ignores_braces_in_strings() {
        let input = "void main() {\nfinal s = '{{{';\nfinal m = '''line1   \n  keep indent''';\n}\n";
        let formatted = format_dart(input);
        assert!(formatted.contains("  final s = '{{{';\n"));
        assert!(formatted.contains("  final m = '''line1   \n"), "{formatted:?}");
        assert!(formatted.contains("  keep indent''';\n"));
        assert!(formatted.ends_with("}\n"));
    }

    #[test]
    fn preserves_multiline_doc_comment_and_cr_only_lines() {
        let doc = "class A {\n/**\n * Line 1\n *\n * Line 2\n */\nint x = 1;\n}\n";
        let formatted = format_dart(doc);
        assert!(formatted.contains(" * Line 1\n"), "{formatted:?}");
        assert!(formatted.contains(" */\n"), "{formatted:?}");

        let cr = "class Foo {\r  // c\r  int x = 1;\r}\r";
        let cr_fmt = format_dart(cr);
        assert!(cr_fmt.contains("// c\n"), "{cr_fmt:?}");
        assert!(cr_fmt.contains("  int x = 1;\n"), "{cr_fmt:?}");
    }

    #[test]
    fn empty_input_stays_empty() {
        assert_eq!(format_dart("   \n\n  "), "");
    }

    #[test]
    fn respects_custom_indent_options() {
        let input = "void main() {\nprint('hi');\n}\n";
        let four = format_dart_with_options(
            input,
            FormatOptions {
                indent_size: 4,
                insert_spaces: true,
            },
        );
        assert_eq!(four, "void main() {\n    print('hi');\n}\n");
        let tabs = format_dart_with_options(
            input,
            FormatOptions {
                indent_size: 4,
                insert_spaces: false,
            },
        );
        assert_eq!(tabs, "void main() {\n\tprint('hi');\n}\n");
    }
}
