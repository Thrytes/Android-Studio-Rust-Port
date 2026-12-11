//! Safe delete: prove a declaration is unused before removing it.
//!
//! Android Studio's Safe Delete refuses to remove a symbol while references
//! remain. This module is the headless half of that check: it scans open file
//! texts for whole-word references outside comments and string literals, and
//! can remove a declaration together with its brace block. Lines are 1-based.

/// One remaining reference to a symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage {
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    /// The source line, trimmed.
    pub context: String,
}

/// Keywords that can introduce a declaration.
const DECLARATION_KEYWORDS: &[&str] = &[
    "class",
    "fun",
    "val",
    "var",
    "interface",
    "object",
    "type",
];

/// Find whole-word uses of `symbol` outside comments and string literals.
///
/// The declaration itself is not a use. In `declaring_path` only the first
/// declaration line is skipped; another reference in that file still counts.
/// Results keep file order and line order, with one entry per matching line.
pub fn find_usages(
    files: &[(String, &str)],
    symbol: &str,
    declaring_path: &str,
) -> Vec<Usage> {
    if symbol.is_empty() {
        return Vec::new();
    }

    let mut usages = Vec::new();
    for (path, text) in files {
        let code_lines = code_lines(text);
        let declaration = if path == declaring_path {
            declaration_index(&code_lines, symbol)
        } else {
            None
        };

        for (index, raw) in text.lines().enumerate() {
            if declaration == Some(index) {
                continue;
            }
            if has_whole_word(&code_lines[index], symbol) {
                usages.push(Usage {
                    path: path.clone(),
                    line: index + 1,
                    context: raw.trim().to_string(),
                });
            }
        }
    }
    usages
}

/// Whether `symbol` has no remaining uses, so its declaration can be deleted.
pub fn can_delete(files: &[(String, &str)], symbol: &str, declaring_path: &str) -> bool {
    find_usages(files, symbol, declaring_path).is_empty()
}

/// Remove the declaration line of `symbol` from `text`.
///
/// When the declaration opens a brace block, the matching closing brace is
/// removed too. Returns the new text and the number of removed lines. A symbol
/// with no declaration leaves the text untouched.
pub fn delete_declaration(text: &str, symbol: &str) -> (String, usize) {
    let code = code_lines(text);
    let Some(start) = declaration_index(&code, symbol) else {
        return (text.to_string(), 0);
    };

    let mut depth = 0i32;
    let mut opened = false;
    let mut end = start;
    for (index, line) in code.iter().enumerate().skip(start) {
        for ch in line.chars() {
            match ch {
                '{' => {
                    depth += 1;
                    opened = true;
                }
                '}' => depth -= 1,
                _ => {}
            }
        }
        end = index;
        if opened && depth <= 0 {
            break;
        }
        if index == start && !opened {
            // No brace on the declaration line: this is a one-line declaration.
            break;
        }
    }

    let removed = end - start + 1;
    let mut out = String::with_capacity(text.len());
    for (index, segment) in text.split_inclusive('\n').enumerate() {
        if index < start || index > end {
            out.push_str(segment);
        }
    }
    (out, removed)
}

/// One line per usage as `path:line: context`, or `No usages.` when empty.
pub fn report(usages: &[Usage]) -> String {
    if usages.is_empty() {
        return "No usages.".to_string();
    }
    usages
        .iter()
        .map(|usage| format!("{}:{}: {}", usage.path, usage.line, usage.context))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What survives across lines while blanking comments and strings.
#[derive(Default)]
struct ScanState {
    block_comment: bool,
    triple_string: bool,
}

/// Blank out comments and string/char literal bodies, keeping code intact.
///
/// Block comments and triple-quoted strings continue across lines, so the
/// caller carries `state` from one line to the next. Other literals end at the
/// line end, matching the editor's recovery for an unterminated quote.
fn code_only(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if state.block_comment {
            if c == '*' && chars.get(i + 1) == Some(&'/') {
                state.block_comment = false;
                i += 2;
                out.push_str("  ");
            } else {
                i += 1;
                out.push(' ');
            }
            continue;
        }
        if state.triple_string {
            if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                state.triple_string = false;
                i += 3;
                out.push_str("   ");
            } else {
                i += 1;
                out.push(' ');
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            // The rest of the line is a comment.
            break;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            state.block_comment = true;
            i += 2;
            out.push_str("  ");
            continue;
        }
        if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
            state.triple_string = true;
            i += 3;
            out.push_str("   ");
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            out.push(' ');
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    // Keep escaped characters, including an escaped quote,
                    // inside the literal.
                    i += 2;
                    out.push_str("  ");
                } else if chars[i] == quote {
                    i += 1;
                    out.push(' ');
                    break;
                } else {
                    i += 1;
                    out.push(' ');
                }
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Code-only lines of `text`, in order.
fn code_lines(text: &str) -> Vec<String> {
    let mut state = ScanState::default();
    text.lines()
        .map(|line| code_only(line, &mut state))
        .collect()
}

/// Zero-based index of the first declaration line of `symbol`.
fn declaration_index(code: &[String], symbol: &str) -> Option<usize> {
    if symbol.is_empty() {
        return None;
    }
    code.iter().position(|line| declares(line, symbol))
}

/// Whether one comment-free line declares `symbol`.
fn declares(code: &str, symbol: &str) -> bool {
    let words = words(code);
    for (index, word) in words.iter().enumerate() {
        if !DECLARATION_KEYWORDS.contains(&word.text) {
            continue;
        }
        let name = match word.text {
            "fun" => function_name(code, &words, index),
            "val" | "var" => property_name(code, &words, index),
            _ => words.get(index + 1).map(|next| next.text),
        };
        if name == Some(symbol) {
            return true;
        }
    }
    false
}

/// Identifier-like word with its byte range in the code-only line.
#[derive(Clone, Copy)]
struct Word<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

/// Identifier words of `code`.
fn words(code: &str) -> Vec<Word<'_>> {
    let mut out = Vec::new();
    let mut start = None;
    for (index, ch) in code.char_indices() {
        if is_word_char(ch) {
            start.get_or_insert(index);
        } else if let Some(begin) = start.take() {
            out.push(Word {
                text: &code[begin..index],
                start: begin,
                end: index,
            });
        }
    }
    if let Some(begin) = start {
        out.push(Word {
            text: &code[begin..],
            start: begin,
            end: code.len(),
        });
    }
    out
}

/// Name declared by `fun`: the word just before the parameter list.
fn function_name<'a>(code: &str, words: &[Word<'a>], keyword: usize) -> Option<&'a str> {
    let after = words[keyword].end;
    match code[after..].find('(') {
        Some(offset) => {
            let open = after + offset;
            words[keyword + 1..]
                .iter()
                .rev()
                .find(|word| word.end <= open)
                .map(|word| word.text)
        }
        None => words.get(keyword + 1).map(|word| word.text),
    }
}

/// Name declared by `val`/`var`, stopping before a type or initializer.
fn property_name<'a>(code: &str, words: &[Word<'a>], keyword: usize) -> Option<&'a str> {
    let first = words.get(keyword + 1)?;
    let tail = &code[first.start..];
    let stop = tail
        .find(|ch| ch == '=' || ch == ':')
        .map(|offset| first.start + offset)
        .or_else(|| {
            words[keyword + 1..]
                .iter()
                .find(|word| word.text == "by")
                .map(|word| word.start)
        })
        .unwrap_or(code.len());
    words[keyword + 1..]
        .iter()
        .rev()
        .find(|word| word.start < stop)
        .map(|word| word.text)
}

/// Letters, digits and `_` form the identifier words the scanner matches.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Whether `code` contains `symbol` as a whole word.
fn has_whole_word(code: &str, symbol: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
    let needle: Vec<char> = symbol.chars().collect();
    if needle.is_empty() || needle.len() > chars.len() {
        return false;
    }
    (0..=chars.len() - needle.len()).any(|start| {
        let end = start + needle.len();
        chars[start..end] == needle[..] && whole_word_at(&chars, start, end)
    })
}

/// Both sides of `[start, end)` are boundaries when neither is a word char.
fn whole_word_at(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|index| chars[index]);
    let after = chars.get(end).copied();
    !before.map_or(false, is_word_char) && !after.map_or(false, is_word_char)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unused_symbol_can_be_deleted() {
        let files = vec![("Main.kt".to_string(), "class Main\n")];
        assert!(can_delete(&files, "Main", "Main.kt"));
    }

    #[test]
    fn used_symbol_cannot_be_deleted() {
        let files = vec![(
            "Main.kt".to_string(),
            "class Main\nfun one() { Main() }\nfun two() = Main()\n",
        )];
        let usages = find_usages(&files, "Main", "Main.kt");
        assert_eq!(usages.len(), 2);
        assert!(!can_delete(&files, "Main", "Main.kt"));
    }

    #[test]
    fn comment_occurrence_is_ignored() {
        let files = vec![(
            "Main.kt".to_string(),
            "class Main\n// Main in a line comment\n/* Main in a block comment */\n",
        )];
        assert!(find_usages(&files, "Main", "Main.kt").is_empty());
    }

    #[test]
    fn string_occurrence_is_ignored() {
        let files = vec![(
            "Main.kt".to_string(),
            "class Main\nval text = \"Main\"\nval quote = 'Main'\n",
        )];
        assert!(find_usages(&files, "Main", "Main.kt").is_empty());
    }

    #[test]
    fn declaring_line_is_excluded_but_other_reference_counts() {
        let files = vec![(
            "Main.kt".to_string(),
            "class Main\nval other = Main()\n",
        )];
        let usages = find_usages(&files, "Main", "Main.kt");
        assert_eq!(usages.len(), 1);
        assert_eq!(usages[0].line, 2);
    }

    #[test]
    fn single_line_declaration_is_deleted() {
        let text = "val answer = 42\nval other = 1\n";
        assert_eq!(
            delete_declaration(text, "answer"),
            ("val other = 1\n".to_string(), 1)
        );
    }

    #[test]
    fn block_declaration_is_deleted_through_closing_brace() {
        let text = "class Box {\n    fun value() {\n        1\n    }\n}\nval after = 2\n";
        assert_eq!(
            delete_declaration(text, "Box"),
            ("val after = 2\n".to_string(), 5)
        );
    }

    #[test]
    fn report_formats_each_usage() {
        let usages = vec![
            Usage {
                path: "A.kt".to_string(),
                line: 2,
                context: "val x = foo()".to_string(),
            },
            Usage {
                path: "B.kt".to_string(),
                line: 9,
                context: "foo()".to_string(),
            },
        ];
        assert_eq!(
            report(&usages),
            "A.kt:2: val x = foo()\nB.kt:9: foo()"
        );
        assert_eq!(report(&[]), "No usages.");
    }

    #[test]
    fn missing_declaration_leaves_text_unchanged() {
        let text = "val answer = 42\n";
        assert_eq!(delete_declaration(text, "missing"), (text.to_string(), 0));
    }
}
