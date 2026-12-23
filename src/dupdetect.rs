//! Language-aware duplicate detection.
//!
//! Two blocks can be the same code with different local names. The tokenizer
//! replaces every identifier with `$id` (numbers with `$num`, strings with
//! `$str`), so a renamed copy produces the same token stream; a sliding window
//! lines the streams up and the paired ranges point at both source locations.
//! Keywords and punctuation stay literal, so only the names are normalized.
//! Line numbers are 1-based throughout.

use std::collections::HashMap;

/// Words that keep their spelling instead of becoming `$id`.
const KEYWORDS: [&str; 11] = [
    "fun", "val", "var", "if", "else", "return", "class", "override", "for", "while", "when",
];

/// Token stream with local names normalized away.
pub fn tokenize(text: &str) -> Vec<String> {
    scan(text).0
}

/// 1-based source line of every token from [`tokenize`], in the same order.
pub fn token_lines(text: &str) -> Vec<usize> {
    scan(text).1
}

/// Every sliding window of `window` tokens as `(start index, joined key)`.
///
/// The joined key is what makes renamed copies comparable: equal keys mean
/// equal token sequences. Fewer tokens than `window` produce no windows.
pub fn windows(tokens: &[String], window: usize) -> Vec<(usize, String)> {
    if window == 0 || tokens.len() < window {
        return Vec::new();
    }
    (0..=tokens.len() - window)
        .map(|start| (start, tokens[start..start + window].join(" ")))
        .collect()
}

/// Windows shared by `a` and `b` as `(a index, b index, window length)`.
///
/// Every a-window is reported once, paired with the first equal window in
/// `b`; walking `a` in order keeps the result sorted by a index.
pub fn duplicates(a: &str, b: &str, window: usize) -> Vec<(usize, usize, usize)> {
    let a_tokens = tokenize(a);
    let b_tokens = tokenize(b);
    if window == 0 || a_tokens.len() < window || b_tokens.len() < window {
        return Vec::new();
    }

    // First occurrence per key: later repeats in `b` would only add noise.
    let mut first_in_b: HashMap<String, usize> = HashMap::new();
    for (start, key) in windows(&b_tokens, window) {
        first_in_b.entry(key).or_insert(start);
    }

    windows(&a_tokens, window)
        .into_iter()
        .filter_map(|(start, key)| {
            first_in_b
                .get(&key)
                .map(|&b_start| (start, b_start, window))
        })
        .collect()
}

/// Human-readable paired source ranges for every duplicate block.
///
/// Each side is `path:start-end` using the 1-based line of the first and last
/// token of the window, so a block spanning lines shows the whole span.
pub fn paired_ranges(a_path: &str, b_path: &str, a: &str, b: &str, window: usize) -> Vec<String> {
    paired_from_tokens(
        a_path,
        b_path,
        &tokenize(a),
        &token_lines(a),
        &tokenize(b),
        &token_lines(b),
        window,
    )
}

/// Paired ranges for one already-tokenized pair.
///
/// Shared by [`paired_ranges`] and [`compare_all`] so a project scan
/// tokenizes every file once instead of once per pair.
fn paired_from_tokens(
    a_path: &str,
    b_path: &str,
    a_tokens: &[String],
    a_lines: &[usize],
    b_tokens: &[String],
    b_lines: &[usize],
    window: usize,
) -> Vec<String> {
    if window == 0 || a_tokens.len() < window || b_tokens.len() < window {
        return Vec::new();
    }
    let mut first_in_b: HashMap<String, usize> = HashMap::new();
    for (start, key) in windows(b_tokens, window) {
        first_in_b.entry(key).or_insert(start);
    }
    windows(a_tokens, window)
        .into_iter()
        .filter_map(|(start, key)| {
            first_in_b.get(&key).map(|&b_start| {
                format!(
                    "{}:{}-{} <-> {}:{}-{}",
                    a_path,
                    a_lines[start],
                    a_lines[start + window - 1],
                    b_path,
                    b_lines[b_start],
                    b_lines[b_start + window - 1]
                )
            })
        })
        .collect()
}

/// Paired ranges for every file pair in `files` (`path`, `text`).
///
/// Every file is tokenized once. The scan is quadratic in the file count, so
/// callers cap the list they hand over; the order follows the input pairs.
pub fn compare_all(files: &[(String, String)], window: usize) -> Vec<String> {
    if window == 0 {
        return Vec::new();
    }
    let scanned: Vec<(String, Vec<String>, Vec<usize>)> = files
        .iter()
        .map(|(path, text)| {
            let (tokens, lines) = scan(text);
            (path.clone(), tokens, lines)
        })
        .collect();
    let mut out = Vec::new();
    for left in 0..scanned.len() {
        for right in left + 1..scanned.len() {
            let (a_path, a_tokens, a_lines) = &scanned[left];
            let (b_path, b_tokens, b_lines) = &scanned[right];
            out.extend(paired_from_tokens(
                a_path, b_path, a_tokens, a_lines, b_tokens, b_lines, window,
            ));
        }
    }
    out
}

/// One-line count for the UI, for example `2 duplicate block(s)`.
pub fn summary(pairs: &[(usize, usize, usize)]) -> String {
    format!("{} duplicate block(s)", pairs.len())
}

/// Tokens plus their 1-based lines, produced in one pass over the text.
fn scan(text: &str) -> (Vec<String>, Vec<usize>) {
    let mut tokens = Vec::new();
    let mut lines = Vec::new();
    let mut line = 1usize;
    let mut index = 0usize;

    while index < text.len() {
        let ch = next_char(text, index);
        match ch {
            '\n' => {
                line += 1;
                index += 1;
            }
            c if c.is_whitespace() => index += c.len_utf8(),
            '/' if text[index..].starts_with("//") => {
                index = skip_line_comment(text, index);
            }
            '/' if text[index..].starts_with("/*") => {
                index = skip_block_comment(text, index, &mut line);
            }
            '"' | '\'' => {
                // Report the literal where it starts; a multi-line raw string
                // still advances the line counter while it is skipped.
                tokens.push("$str".to_string());
                lines.push(line);
                index = skip_literal(text, index, ch, &mut line);
            }
            c if is_ident_start(c) => {
                let start = index;
                index += c.len_utf8();
                while index < text.len() && is_ident_continue(next_char(text, index)) {
                    index += next_char(text, index).len_utf8();
                }
                let word = text[start..index].to_ascii_lowercase();
                // Only the listed keywords survive; every other name is local
                // enough that a rename must not break the match.
                if KEYWORDS.contains(&word.as_str()) {
                    tokens.push(word);
                } else {
                    tokens.push("$id".to_string());
                }
                lines.push(line);
            }
            c if c.is_ascii_digit() => {
                index = skip_number(text, index);
                tokens.push("$num".to_string());
                lines.push(line);
            }
            c => {
                // Operators and punctuation stay single characters so the
                // window still has to agree on structure.
                tokens.push(c.to_string());
                lines.push(line);
                index += c.len_utf8();
            }
        }
    }

    (tokens, lines)
}

/// Character at `index`; callers only pass indices inside the text.
fn next_char(text: &str, index: usize) -> char {
    text[index..].chars().next().unwrap_or('\0')
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Skip `// ...` up to, but not including, the newline.
fn skip_line_comment(text: &str, index: usize) -> usize {
    match text[index..].find('\n') {
        Some(offset) => index + offset,
        None => text.len(),
    }
}

/// Skip a `/* ... */` comment; Kotlin block comments nest, so count depth.
fn skip_block_comment(text: &str, mut index: usize, line: &mut usize) -> usize {
    index += 2; // past the opening `/*`
    let mut depth = 1usize;
    while index < text.len() && depth > 0 {
        if text[index..].starts_with("/*") {
            depth += 1;
            index += 2;
        } else if text[index..].starts_with("*/") {
            depth -= 1;
            index += 2;
        } else {
            let ch = next_char(text, index);
            if ch == '\n' {
                *line += 1;
            }
            index += ch.len_utf8();
        }
    }
    index
}

/// Skip a quoted literal, counting newlines inside raw strings.
fn skip_literal(text: &str, mut index: usize, quote: char, line: &mut usize) -> usize {
    index += quote.len_utf8();
    // Kotlin raw strings open with three quotes and run to the next three.
    let triple = quote == '"' && text[index..].starts_with("\"\"");
    if triple {
        index += 2;
    }
    while index < text.len() {
        let ch = next_char(text, index);
        if ch == '\n' {
            *line += 1;
        }
        if triple {
            if text[index..].starts_with("\"\"\"") {
                return index + 3;
            }
        } else if ch == '\\' {
            // An escaped quote or newline must not end the literal.
            index += 1;
            if index < text.len() {
                let escaped = next_char(text, index);
                if escaped == '\n' {
                    *line += 1;
                }
                index += escaped.len_utf8();
            }
            continue;
        } else if ch == quote {
            return index + ch.len_utf8();
        }
        index += ch.len_utf8();
    }
    index
}

/// Skip a numeric literal: digits, hex letters, suffixes and decimal dots.
fn skip_number(text: &str, mut index: usize) -> usize {
    index += 1; // the caller saw an ASCII digit
    while index < text.len() {
        let ch = next_char(text, index);
        if ch.is_ascii_alphanumeric() || ch == '_' {
            index += ch.len_utf8();
        } else if ch == '.' {
            // A dot only belongs to the number when a digit follows, so a
            // range like `1..2` keeps its two punctuation dots.
            match text[index + 1..].chars().next() {
                Some(next) if next.is_ascii_digit() => index += 1,
                _ => break,
            }
        } else {
            break;
        }
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenize_normalizes_identifiers() {
        assert_eq!(
            tokenize("fun add(first: Int, second: Int): Int { return first }"),
            vec![
                "fun", "$id", "(", "$id", ":", "$id", ",", "$id", ":", "$id", ")", ":", "$id", "{",
                "return", "$id", "}",
            ]
        );
        // Keywords are kept, but any other word becomes the same placeholder.
        assert_eq!(
            tokenize("if while iff fun"),
            vec!["if", "while", "$id", "fun"]
        );
    }

    #[test]
    fn tokenize_numbers_and_strings() {
        assert_eq!(
            tokenize("val x = 0x1F + 42L; val s = \"hi\\\"there\"; val c = 'z'"),
            vec![
                "val", "$id", "=", "$num", "+", "$num", ";", "val", "$id", "=", "$str", ";", "val",
                "$id", "=", "$str",
            ]
        );
    }

    #[test]
    fn tokenize_skips_comments() {
        let text = "// line\nval x = 1 /* block\n still block */ return x";
        assert_eq!(
            tokenize(text),
            vec!["val", "$id", "=", "$num", "return", "$id"]
        );
        // The block comment's newline still moves the following tokens down.
        assert_eq!(token_lines(text), vec![2, 2, 2, 2, 3, 3]);
    }

    #[test]
    fn token_lines_count_from_one() {
        let text = "fun a() {\n  val x = 1\n}\n";
        assert_eq!(token_lines(text), vec![1, 1, 1, 1, 1, 2, 2, 2, 2, 3]);
    }

    #[test]
    fn windows_match_renamed_code() {
        let original = "fun add(a: Int): Int { return a + 1 }";
        let renamed = "fun sum(b: Int): Int { return b + 2 }";
        let original_windows = windows(&tokenize(original), 5);
        assert_eq!(original_windows, windows(&tokenize(renamed), 5));
        assert!(original_windows.iter().all(|(_, key)| !key.is_empty()));
        assert!(windows(&tokenize(original), 100).is_empty());
        assert!(windows(&tokenize(original), 0).is_empty());
        assert!(windows(&[], 1).is_empty());
    }

    #[test]
    fn duplicates_finds_equivalent_blocks() {
        let a = "fun one() {\n    val total = 0\n    return total\n}";
        let b =
            "class Box {\n    fun two() {\n        val count = 0\n        return count\n    }\n}";
        let found = duplicates(a, b, 4);
        assert!(!found.is_empty());
        // First a-window `fun $id ( )` first appears in b at token 3.
        assert_eq!(found[0], (0, 3, 4));
        assert!(found.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    }

    #[test]
    fn duplicates_none_for_different_code() {
        assert!(duplicates("val a = 1", "class B { fun c() = 2 }", 3).is_empty());
        assert!(duplicates("", "", 3).is_empty());
    }

    #[test]
    fn paired_ranges_show_both_sides() {
        let a = "fun first() {\n    val x = 1\n    return x\n}\n";
        let b =
            "class Holder {\n    fun second() {\n        val y = 2\n        return y\n    }\n}\n";
        let ranges = paired_ranges("Main.kt", "Util.kt", a, b, 4);
        // The `{ val $id =` window starts on line 1 in a but line 2 in b.
        assert!(
            ranges.contains(&"Main.kt:1-2 <-> Util.kt:2-3".to_string()),
            "{ranges:?}"
        );
        assert!(ranges.iter().all(|range| range.contains(" <-> ")));
        assert!(paired_ranges("Main.kt", "Util.kt", a, b, 0).is_empty());
    }

    #[test]
    fn compare_all_pairs_renamed_files_once() {
        let files = vec![
            (
                "A.kt".to_string(),
                "fun one() {\n    val total = 0\n    return total\n}".to_string(),
            ),
            (
                "B.kt".to_string(),
                "fun two() {\n    val count = 0\n    return count\n}".to_string(),
            ),
            ("C.kt".to_string(), "package org.other".to_string()),
        ];
        let found = compare_all(&files, 4);
        assert!(!found.is_empty());
        assert!(
            found
                .iter()
                .any(|range| range.starts_with("A.kt:") && range.contains("<-> B.kt:")),
            "{found:?}"
        );
        // Only the renamed pair is reported; the unrelated file never appears.
        assert!(
            found.iter().all(|range| !range.contains("C.kt")),
            "{found:?}"
        );
        assert!(compare_all(&files, 0).is_empty());
        assert!(compare_all(&[], 4).is_empty());
    }

    #[test]
    fn summary_counts_blocks() {
        assert_eq!(summary(&[]), "0 duplicate block(s)");
        assert_eq!(summary(&[(0, 0, 5), (8, 9, 5)]), "2 duplicate block(s)");
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(tokenize("").is_empty());
        assert!(token_lines("").is_empty());
        assert!(windows(&tokenize(""), 3).is_empty());
        assert!(duplicates("", "", 3).is_empty());
        assert!(paired_ranges("A.kt", "B.kt", "", "", 3).is_empty());
        assert_eq!(summary(&[]), "0 duplicate block(s)");
        assert!(tokenize("   \n\t // only a comment\n").is_empty());
    }
}
