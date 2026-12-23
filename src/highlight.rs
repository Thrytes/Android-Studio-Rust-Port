//! Minimal, original syntax colouring for the editor.
//!
//! Deliberately simple: a single pass that classifies comments, strings, numbers,
//! keywords and annotations for Java, and tags/attributes/strings for XML. It is
//! not a parser; it keeps the demo readable without pulling in a grammar engine.

use eframe::egui::text::LayoutJob;
use eframe::egui::{Color32, FontId, TextFormat};

const BASE: Color32 = Color32::from_rgb(0xA9, 0xB7, 0xC6);
const KEYWORD: Color32 = Color32::from_rgb(0xCF, 0x8E, 0x6D);
const STRING: Color32 = Color32::from_rgb(0x6A, 0x87, 0x59);
const COMMENT: Color32 = Color32::from_rgb(0x7A, 0x7E, 0x85);
const NUMBER: Color32 = Color32::from_rgb(0x2A, 0xAC, 0xB8);
const ANNOTATION: Color32 = Color32::from_rgb(0xB3, 0xAE, 0x60);
const TAG: Color32 = Color32::from_rgb(0xE8, 0xBF, 0x6A);
const ATTR: Color32 = Color32::from_rgb(0xBA, 0xBA, 0xBA);
const INJECTION: Color32 = Color32::from_rgb(0xC6, 0x7D, 0xB0);

const JAVA_KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "try",
    "void",
    "volatile",
    "while",
    "var",
    "record",
    "sealed",
    "yield",
    "true",
    "false",
    "null",
];

const RUST_KEYWORDS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "const",
    "continue",
    "crate",
    "dyn",
    "else",
    "enum",
    "extern",
    "false",
    "fn",
    "for",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "pub",
    "ref",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "trait",
    "true",
    "type",
    "unsafe",
    "use",
    "where",
    "while",
    "union",
    "macro_rules",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "f32",
    "f64",
    "bool",
    "char",
    "str",
    "String",
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "Vec",
    "Box",
];

fn format(font: &FontId, color: Color32) -> TextFormat {
    TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    }
}

/// Build a laid-out, coloured job for `text`.
pub fn layout(text: &str, extension: &str, font: FontId) -> LayoutJob {
    match extension {
        "xml" => xml(text, font),
        "java" | "kt" | "kts" | "gradle" => code(text, font, JAVA_KEYWORDS),
        "rs" => code(text, font, RUST_KEYWORDS),
        _ => {
            let mut job = LayoutJob::default();
            job.append(text, 0.0, format(&font, BASE));
            job
        }
    }
}

fn push(job: &mut LayoutJob, font: &FontId, text: &str, color: Color32) {
    if text.is_empty() {
        return;
    }
    job.append(text, 0.0, format(font, color));
}

fn code(text: &str, font: FontId, keywords: &[&str]) -> LayoutJob {
    let mut job = LayoutJob::default();
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;

    while i < bytes.len() {
        let c = bytes[i];

        // Line comment.
        if c == '/' && i + 1 < bytes.len() && bytes[i + 1] == '/' {
            let start = i;
            while i < bytes.len() && bytes[i] != '\n' {
                i += 1;
            }
            push(
                &mut job,
                &font,
                &bytes[start..i].iter().collect::<String>(),
                COMMENT,
            );
            continue;
        }
        // Block comment.
        if c == '/' && i + 1 < bytes.len() && bytes[i + 1] == '*' {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == '*' && bytes[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            push(
                &mut job,
                &font,
                &bytes[start..i].iter().collect::<String>(),
                COMMENT,
            );
            continue;
        }
        // String or char literal (single line, which is enough for the demo).
        if c == '"' || c == '\'' {
            let quote = c;
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != quote && bytes[i] != '\n' {
                if bytes[i] == '\\' && i + 1 < bytes.len() {
                    i += 1;
                }
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            push(&mut job, &font, &slice, STRING);
            continue;
        }
        // Annotation.
        if c == '@' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_alphanumeric() || bytes[i] == '_') {
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            push(&mut job, &font, &slice, ANNOTATION);
            continue;
        }
        // Number.
        if c.is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == '.' || bytes[i] == '_')
            {
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            push(&mut job, &font, &slice, NUMBER);
            continue;
        }
        // Identifier or keyword.
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_alphanumeric() || bytes[i] == '_') {
                i += 1;
            }
            let word: String = bytes[start..i].iter().collect();
            let color = if keywords.contains(&word.as_str()) {
                KEYWORD
            } else {
                BASE
            };
            push(&mut job, &font, &word, color);
            continue;
        }

        // Everything else, one character at a time.
        let mut buf = [0u8; 4];
        push(&mut job, &font, c.encode_utf8(&mut buf), BASE);
        i += 1;
    }

    job
}

/// Coloured job for `text` built from tokens maintained by
/// [`tokens_for_lines`]/[`incremental`].
///
/// Falls back to [`layout`] when the tokens do not reconstruct `text`, so a
/// one-frame-stale cache can never garble the editor.
pub fn layout_tokens(tokens: &[String], text: &str, extension: &str, font: FontId) -> LayoutJob {
    if tokens_text(tokens) != text {
        return layout(text, extension, font);
    }
    // SQL/JSON embedded in Kotlin strings is resolved to its own token kinds;
    // the token text stays identical, so the host string is never changed.
    let tokens = if matches!(extension, "kt" | "kts") {
        retag_injections(tokens, text)
    } else {
        tokens.to_vec()
    };
    match extension {
        "xml" => xml_tokens(&tokens, font),
        "java" | "kt" | "kts" | "gradle" => code_tokens(&tokens, font, JAVA_KEYWORDS),
        "rs" => code_tokens(&tokens, font, RUST_KEYWORDS),
        _ => {
            let mut job = LayoutJob::default();
            job.append(text, 0.0, format(&font, BASE));
            job
        }
    }
}

/// Colour a token stream from the incremental lexer.
fn code_tokens(tokens: &[String], font: FontId, keywords: &[&str]) -> LayoutJob {
    let mut job = LayoutJob::default();
    for token in tokens {
        let (kind, text) = token.split_once(':').unwrap_or(("raw", token));
        let color = match kind {
            "cmt" => COMMENT,
            "raw" | "str" => STRING,
            "ann" => ANNOTATION,
            "num" => NUMBER,
            "injkw" => INJECTION,
            "injnum" => NUMBER,
            "injstr" => STRING,
            "id" if keywords.contains(&text) => KEYWORD,
            _ => BASE,
        };
        push(&mut job, &font, text, color);
    }
    job
}

/// Overlay injected-language token kinds on a Kotlin token stream.
///
/// `tokens` must reconstruct `text` exactly (the caller checks). Characters
/// covered by a detected injection are re-tagged (`injkw`, `injnum`,
/// `injstr`, `inj`) so the layouter can colour the embedded language
/// differently. Only the tag changes; every token's text is preserved, so the
/// host string is never edited.
fn retag_injections(tokens: &[String], text: &str) -> Vec<String> {
    let ranges = crate::injections::highlight_ranges(text);
    if ranges.is_empty() {
        return tokens.to_vec();
    }
    let total = text.chars().count();
    let mut overrides: Vec<Option<&str>> = vec![None; total];
    for (start, end, kind) in ranges {
        let tag = match kind.as_str() {
            "keyword" => "injkw",
            "number" => "injnum",
            "string" => "injstr",
            _ => "inj",
        };
        for slot in overrides.iter_mut().take(end.min(total)).skip(start) {
            *slot = Some(tag);
        }
    }

    let mut out = Vec::with_capacity(tokens.len());
    let mut offset = 0;
    for token in tokens {
        let (kind, body) = token.split_once(':').unwrap_or(("raw", token.as_str()));
        let mut run = String::new();
        let mut run_kind: Option<String> = None;
        for ch in body.chars() {
            let tag = overrides.get(offset).copied().flatten().unwrap_or(kind);
            if run_kind.as_deref() != Some(tag) {
                if let Some(previous) = run_kind.take() {
                    out.push(format!("{previous}:{run}"));
                    run.clear();
                }
                run_kind = Some(tag.to_string());
            }
            run.push(ch);
            offset += 1;
        }
        if let Some(previous) = run_kind {
            out.push(format!("{previous}:{run}"));
        }
    }
    out
}

/// Colour an XML token stream: tags inside `<...>`, attribute names outside.
fn xml_tokens(tokens: &[String], font: FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut inside_tag = false;
    for token in tokens {
        let (kind, text) = token.split_once(':').unwrap_or(("raw", token));
        match kind {
            "cmt" => push(&mut job, &font, text, COMMENT),
            "str" => push(&mut job, &font, text, STRING),
            "punct" if text == "<" => {
                inside_tag = true;
                push(&mut job, &font, text, TAG);
            }
            "punct" if text == ">" => {
                inside_tag = false;
                push(&mut job, &font, text, TAG);
            }
            "id" | "num" => push(&mut job, &font, text, if inside_tag { TAG } else { ATTR }),
            _ => push(&mut job, &font, text, BASE),
        }
    }
    job
}

fn xml(text: &str, font: FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut inside_tag = false;

    while i < chars.len() {
        let c = chars[i];

        if c == '<' && chars.get(i + 1) == Some(&'!') && chars.get(i + 2) == Some(&'-') {
            let start = i;
            while i + 3 < chars.len()
                && !(chars[i] == '-' && chars[i + 1] == '-' && chars[i + 2] == '>')
            {
                i += 1;
            }
            i = (i + 3).min(chars.len());
            push(
                &mut job,
                &font,
                &chars[start..i].iter().collect::<String>(),
                COMMENT,
            );
            continue;
        }

        if c == '<' {
            inside_tag = true;
            push(&mut job, &font, "<", TAG);
            i += 1;
            continue;
        }
        if c == '>' {
            inside_tag = false;
            push(&mut job, &font, ">", TAG);
            i += 1;
            continue;
        }
        if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            push(
                &mut job,
                &font,
                &chars[start..i].iter().collect::<String>(),
                STRING,
            );
            continue;
        }
        if c.is_alphanumeric() || c == '_' || c == ':' || c == '.' || c == '-' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric()
                    || matches!(chars[i], '_' | ':' | '.' | '-' | '/' | '='))
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            push(&mut job, &font, &word, if inside_tag { TAG } else { ATTR });
            continue;
        }

        let mut buf = [0u8; 4];
        push(&mut job, &font, c.encode_utf8(&mut buf), BASE);
        i += 1;
    }

    job
}

// ---------------------------------------------------------------------------
// Incremental highlighting (std only)
// ---------------------------------------------------------------------------
//
// The GUI highlighter above builds an egui `LayoutJob`, so it cannot run
// without a render context. The incremental path works on plain tokens and is
// therefore std-only (and testable on its own).
//
// A token is the string `"<kind>:<text>"` where `<kind>` is one of `cmt`
// (comment), `raw` (raw string), `str` (string or char literal), `ann`
// (annotation), `num`, `id`, `ws` (a whitespace run, including the newline that
// terminates a line) or `punct`. Tokens are line local: no token contains a
// newline except the trailing `ws` newline token, so joining the text of one
// line's tokens reproduces that line exactly.
//
// ## Why multi-line tokens widen the dirty range
//
// A block comment or raw string spans several lines and the colour of a line
// inside it depends on the state left behind by the lines above. Editing a line
// that opens, closes or moves such a token changes the highlighting of every
// line up to the token's end even though only one line of text changed. If the
// splice only replaced the edited line it would keep stale `cmt`/`raw` tokens for
// the rest of the construct. `incremental` therefore widens the dirty range to
// the whole construct in both the old and the new text before splicing.

/// A changed line range reported by [`dirty_range`].
///
/// Both fields are 1-based and inclusive and both refer to lines of the OLD
/// text. For a pure insertion nothing is removed from the old text, so
/// `end_line == start_line` and the range denotes an empty old-side span at
/// that line; [`incremental`] detects that case from the texts themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRange {
    pub start_line: usize,
    pub end_line: usize,
}

/// Lexer state carried from one line to the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ScanState {
    Normal,
    BlockComment { depth: usize },
    RawString { hashes: usize },
}

/// Iterate `(1-based line number, line text without '\n', has newline)`.
fn lines(text: &str) -> impl Iterator<Item = (usize, &str, bool)> {
    let mut parts = text.split('\n').peekable();
    let mut number = 0usize;
    std::iter::from_fn(move || {
        let line = parts.next()?;
        number += 1;
        Some((number, line, parts.peek().is_some()))
    })
}

/// 1-based line number containing char position `index` (clamped to the text).
fn line_of(chars: &[char], index: usize) -> usize {
    let end = index.min(chars.len());
    1 + chars[..end].iter().filter(|c| **c == '\n').count()
}

/// Common prefix and suffix lengths, measured in chars.
fn common_prefix_suffix(old: &[char], new: &[char]) -> (usize, usize) {
    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    let max = old.len().min(new.len()) - prefix;
    while suffix < max && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix] {
        suffix += 1;
    }
    (prefix, suffix)
}

fn push_token(tokens: &mut Vec<String>, kind: &str, text: &[char]) {
    if text.is_empty() {
        return;
    }
    // Build "kind:text" in one allocation. `text.len()` is a char count, which
    // is exactly the byte length for ASCII; multibyte text may grow once.
    let mut token = String::with_capacity(kind.len() + 1 + text.len());
    token.push_str(kind);
    token.push(':');
    token.extend(text.iter());
    tokens.push(token);
}

/// The source text carried by a token (everything after the first ':').
fn token_text(token: &str) -> &str {
    token.split_once(':').map_or(token, |(_, text)| text)
}

fn tokens_text(tokens: &[String]) -> String {
    tokens.iter().map(|t| token_text(t)).collect()
}

/// Does the quote at `index` close a raw string with `hashes` '#' characters?
fn raw_closes(chars: &[char], index: usize, hashes: usize) -> bool {
    chars.get(index) == Some(&'"')
        && (0..hashes).all(|offset| chars.get(index + 1 + offset) == Some(&'#'))
}

/// Tokenise one line into `tokens`, carrying multi-line state in `state`.
fn scan_line(line: &str, state: &mut ScanState, tokens: &mut Vec<String>) {
    if line.is_ascii() {
        scan_line_ascii(line, state, tokens);
    } else {
        scan_line_chars(line, state, tokens);
    }
}

/// Tokenise one ASCII line with byte indexing.
///
/// ASCII characters are one byte each, so this is exactly [`scan_line_chars`]
/// without the per-line `Vec<char>` allocation and without Unicode table
/// lookups: every char predicate below reduces to its ASCII byte equivalent.
fn scan_line_ascii(line: &str, state: &mut ScanState, tokens: &mut Vec<String>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match *state {
            ScanState::BlockComment { mut depth } => {
                let start = i;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                push_token_str(tokens, "cmt", &line[start..i]);
                *state = if depth == 0 {
                    ScanState::Normal
                } else {
                    ScanState::BlockComment { depth }
                };
            }
            ScanState::RawString { hashes } => {
                let start = i;
                let mut closed = false;
                while i < bytes.len() {
                    if raw_closes_bytes(bytes, i, hashes) {
                        i += 1 + hashes;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                push_token_str(tokens, "raw", &line[start..i]);
                *state = if closed {
                    ScanState::Normal
                } else {
                    ScanState::RawString { hashes }
                };
            }
            ScanState::Normal => {
                let c = bytes[i];
                // Line comment.
                if c == b'/' && bytes.get(i + 1) == Some(&b'/') {
                    let start = i;
                    i = bytes.len();
                    push_token_str(tokens, "cmt", &line[start..i]);
                    continue;
                }
                // Block comment (nested).
                if c == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    let start = i;
                    i += 2;
                    let mut depth = 1usize;
                    while i < bytes.len() && depth > 0 {
                        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                            depth += 1;
                            i += 2;
                        } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                            depth -= 1;
                            i += 2;
                        } else {
                            i += 1;
                        }
                    }
                    push_token_str(tokens, "cmt", &line[start..i]);
                    if depth > 0 {
                        *state = ScanState::BlockComment { depth };
                    }
                    continue;
                }
                // Raw string: r"..." / r#"..."# (also br#"..."#).
                let raw_at = if c == b'r' {
                    Some(i)
                } else if c == b'b' && bytes.get(i + 1) == Some(&b'r') {
                    Some(i + 1)
                } else {
                    None
                };
                if let Some(raw_at) = raw_at {
                    let mut hashes_at = raw_at + 1;
                    while bytes.get(hashes_at) == Some(&b'#') {
                        hashes_at += 1;
                    }
                    if bytes.get(hashes_at) == Some(&b'"') {
                        let hashes = hashes_at - raw_at - 1;
                        let start = i;
                        i = hashes_at + 1;
                        let mut closed = false;
                        while i < bytes.len() {
                            if raw_closes_bytes(bytes, i, hashes) {
                                i += 1 + hashes;
                                closed = true;
                                break;
                            }
                            i += 1;
                        }
                        push_token_str(tokens, "raw", &line[start..i]);
                        if !closed {
                            *state = ScanState::RawString { hashes };
                        }
                        continue;
                    }
                }
                // String or char literal. Normal strings do not span lines.
                if c == b'"' || c == b'\'' {
                    let quote = c;
                    let start = i;
                    i += 1;
                    while i < bytes.len() && bytes[i] != quote {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            i += 1;
                        }
                        i += 1;
                    }
                    if i < bytes.len() {
                        i += 1;
                    }
                    push_token_str(tokens, "str", &line[start..i]);
                    continue;
                }
                // Annotation.
                if c == b'@' {
                    let start = i;
                    i += 1;
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    push_token_str(tokens, "ann", &line[start..i]);
                    continue;
                }
                // Number.
                if c.is_ascii_digit() {
                    let start = i;
                    while i < bytes.len()
                        && (bytes[i].is_ascii_alphanumeric()
                            || bytes[i] == b'.'
                            || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    push_token_str(tokens, "num", &line[start..i]);
                    continue;
                }
                // Identifier.
                if c.is_ascii_alphabetic() || c == b'_' {
                    let start = i;
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    push_token_str(tokens, "id", &line[start..i]);
                    continue;
                }
                // Horizontal whitespace.
                if ascii_whitespace(c) {
                    let start = i;
                    while i < bytes.len() && ascii_whitespace(bytes[i]) {
                        i += 1;
                    }
                    push_token_str(tokens, "ws", &line[start..i]);
                    continue;
                }
                // Punctuation.
                push_token_str(tokens, "punct", &line[i..i + 1]);
                i += 1;
            }
        }
    }
}

/// `char::is_whitespace` for an ASCII byte (vertical tab included).
fn ascii_whitespace(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte == 0x0B
}

/// Does the quote at `index` close a raw string with `hashes` '#' characters?
fn raw_closes_bytes(bytes: &[u8], index: usize, hashes: usize) -> bool {
    bytes.get(index) == Some(&b'"')
        && (0..hashes).all(|offset| bytes.get(index + 1 + offset) == Some(&b'#'))
}

/// Push `kind:text` for an already-sliced `&str` (the ASCII path).
fn push_token_str(tokens: &mut Vec<String>, kind: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    let mut token = String::with_capacity(kind.len() + 1 + text.len());
    token.push_str(kind);
    token.push(':');
    token.push_str(text);
    tokens.push(token);
}

/// Tokenise one line into `tokens` using `char` indexing (nonzero-width
/// characters; the ASCII fast path is [`scan_line_ascii`]).
fn scan_line_chars(line: &str, state: &mut ScanState, tokens: &mut Vec<String>) {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match *state {
            ScanState::BlockComment { mut depth } => {
                let start = i;
                while i < chars.len() && depth > 0 {
                    if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                        depth += 1;
                        i += 2;
                    } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                push_token(tokens, "cmt", &chars[start..i]);
                *state = if depth == 0 {
                    ScanState::Normal
                } else {
                    ScanState::BlockComment { depth }
                };
            }
            ScanState::RawString { hashes } => {
                let start = i;
                let mut closed = false;
                while i < chars.len() {
                    if raw_closes(&chars, i, hashes) {
                        i += 1 + hashes;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                push_token(tokens, "raw", &chars[start..i]);
                *state = if closed {
                    ScanState::Normal
                } else {
                    ScanState::RawString { hashes }
                };
            }
            ScanState::Normal => {
                let c = chars[i];
                // Line comment.
                if c == '/' && chars.get(i + 1) == Some(&'/') {
                    let start = i;
                    i = chars.len();
                    push_token(tokens, "cmt", &chars[start..i]);
                    continue;
                }
                // Block comment (nested).
                if c == '/' && chars.get(i + 1) == Some(&'*') {
                    let start = i;
                    i += 2;
                    let mut depth = 1usize;
                    while i < chars.len() && depth > 0 {
                        if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                            depth += 1;
                            i += 2;
                        } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                            depth -= 1;
                            i += 2;
                        } else {
                            i += 1;
                        }
                    }
                    push_token(tokens, "cmt", &chars[start..i]);
                    if depth > 0 {
                        *state = ScanState::BlockComment { depth };
                    }
                    continue;
                }
                // Raw string: r"..." / r#"..."# (also br#"..."#).
                let raw_at = if c == 'r' {
                    Some(i)
                } else if c == 'b' && chars.get(i + 1) == Some(&'r') {
                    Some(i + 1)
                } else {
                    None
                };
                if let Some(raw_at) = raw_at {
                    let mut hashes_at = raw_at + 1;
                    while chars.get(hashes_at) == Some(&'#') {
                        hashes_at += 1;
                    }
                    if chars.get(hashes_at) == Some(&'"') {
                        let hashes = hashes_at - raw_at - 1;
                        let start = i;
                        i = hashes_at + 1;
                        let mut closed = false;
                        while i < chars.len() {
                            if raw_closes(&chars, i, hashes) {
                                i += 1 + hashes;
                                closed = true;
                                break;
                            }
                            i += 1;
                        }
                        push_token(tokens, "raw", &chars[start..i]);
                        if !closed {
                            *state = ScanState::RawString { hashes };
                        }
                        continue;
                    }
                }
                // String or char literal. Normal strings do not span lines.
                if c == '"' || c == '\'' {
                    let quote = c;
                    let start = i;
                    i += 1;
                    while i < chars.len() && chars[i] != quote {
                        if chars[i] == '\\' && i + 1 < chars.len() {
                            i += 1;
                        }
                        i += 1;
                    }
                    if i < chars.len() {
                        i += 1;
                    }
                    push_token(tokens, "str", &chars[start..i]);
                    continue;
                }
                // Annotation.
                if c == '@' {
                    let start = i;
                    i += 1;
                    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                        i += 1;
                    }
                    push_token(tokens, "ann", &chars[start..i]);
                    continue;
                }
                // Number.
                if c.is_ascii_digit() {
                    let start = i;
                    while i < chars.len()
                        && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_')
                    {
                        i += 1;
                    }
                    push_token(tokens, "num", &chars[start..i]);
                    continue;
                }
                // Identifier.
                if c.is_alphabetic() || c == '_' {
                    let start = i;
                    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                        i += 1;
                    }
                    push_token(tokens, "id", &chars[start..i]);
                    continue;
                }
                // Horizontal whitespace.
                if c.is_whitespace() {
                    let start = i;
                    while i < chars.len() && chars[i].is_whitespace() {
                        i += 1;
                    }
                    push_token(tokens, "ws", &chars[start..i]);
                    continue;
                }
                // Punctuation.
                push_token(tokens, "punct", &chars[i..i + 1]);
                i += 1;
            }
        }
    }
}

/// Tokenise lines `start_line..=end_line` (1-based, inclusive, clamped).
///
/// Earlier lines are still scanned so a requested line that begins inside a
/// block comment or raw string gets the correct token kind; only the requested
/// lines are collected. The trailing newline of a line is returned as a `ws`
/// token, so joining the tokens of a range reproduces that range exactly.
pub fn tokens_for_lines(text: &str, start_line: usize, end_line: usize) -> Vec<String> {
    let mut tokens = Vec::new();
    if start_line == 0 || end_line < start_line {
        return tokens;
    }
    let mut state = ScanState::Normal;
    if start_line == 1 {
        // The range starts at the first line, so every scanned token belongs to
        // the result: scan straight into `tokens` instead of collecting each
        // line into a scratch vector and moving it over.
        for (number, line, has_newline) in lines(text) {
            scan_line(line, &mut state, &mut tokens);
            if has_newline {
                tokens.push("ws:\n".to_string());
            }
            if number >= end_line {
                break;
            }
        }
        return tokens;
    }
    let mut line_tokens = Vec::new();
    for (number, line, has_newline) in lines(text) {
        line_tokens.clear();
        scan_line(line, &mut state, &mut line_tokens);
        if has_newline {
            line_tokens.push("ws:\n".to_string());
        }
        if number >= start_line && number <= end_line {
            tokens.append(&mut line_tokens);
        }
        if number >= end_line {
            break;
        }
    }
    tokens
}

/// Grow `start..=end` until it fully contains every multi-line token it touches.
///
/// Scans only until the range is settled: once past `end` with no open token
/// the remaining lines cannot affect the answer, so a one-line edit at the top
/// of a large file costs one line, not the whole document.
fn widen_range(text: &str, start: usize, end: usize) -> (usize, usize) {
    let mut start = start.max(1);
    let mut end = end.max(start);
    let mut state = ScanState::Normal;
    let mut open: Option<usize> = None;
    let mut sink = Vec::new();
    let mut last = 1;

    for (number, line, _) in lines(text) {
        last = number;
        let before = state;
        sink.clear();
        scan_line(line, &mut state, &mut sink);
        let inside = before != ScanState::Normal || state != ScanState::Normal;
        if inside {
            if open.is_none() {
                open = Some(number);
            }
        } else if let Some(span_start) = open.take() {
            // Only spans overlapping the requested range can widen it.
            if span_start <= end && number > start {
                start = start.min(span_start);
                end = end.max(number - 1);
            }
        }
        if number > end && state == ScanState::Normal && open.is_none() {
            break;
        }
    }
    if let Some(span_start) = open {
        if span_start <= end && last >= start {
            start = start.min(span_start);
            end = end.max(last);
        }
    }
    (start, end)
}

/// Line range touched by the edit that turns `old` into `new`.
///
/// Prefix and suffix are compared as CHARS (multi-byte text is never split)
/// and then converted to 1-based line numbers. `end_line` is the last touched
/// line of the OLD text; when nothing was removed it equals `start_line` and
/// denotes an empty old-side span.
pub fn dirty_range(old: &str, new: &str) -> Option<DirtyRange> {
    if old == new {
        return None;
    }
    let old_chars: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();
    let (prefix, suffix) = common_prefix_suffix(&old_chars, &new_chars);
    let start_line = line_of(&old_chars, prefix);
    let old_changed = old_chars.len() - suffix - prefix;
    let end_line = if old_changed == 0 {
        start_line
    } else {
        line_of(&old_chars, old_chars.len() - suffix - 1)
    };
    Some(DirtyRange {
        start_line,
        end_line,
    })
}

/// Index of the first token of 1-based `line`, or `None` if the token stream
/// does not have a clean line boundary there (for example a token spanning it).
fn token_index_at_line(tokens: &[String], line: usize) -> Option<usize> {
    if line <= 1 {
        return Some(0);
    }
    let target = line - 1;
    let mut newlines = 0;
    for (index, token) in tokens.iter().enumerate() {
        let count = token.matches('\n').count();
        if count > 0 {
            let before = newlines;
            newlines += count;
            if target > before && target < newlines {
                return None;
            }
            if newlines >= target {
                return Some(index + 1);
            }
        }
    }
    None
}

/// Index just past the last token of 1-based `line`.
fn token_index_after_line(tokens: &[String], line: usize) -> Option<usize> {
    let mut newlines = 0;
    for (index, token) in tokens.iter().enumerate() {
        let count = token.matches('\n').count();
        if count > 0 {
            let before = newlines;
            newlines += count;
            if line > before && line < newlines {
                return None;
            }
            if newlines >= line {
                return Some(index + 1);
            }
        }
    }
    if line > newlines {
        Some(tokens.len())
    } else {
        None
    }
}

/// Re-highlight only the lines changed between `old_text` and `new_text`.
///
/// `old_tokens` must be the tokens of `old_text` as produced by
/// [`tokens_for_lines`] (or by an earlier [`incremental`] call). Tokens outside
/// the dirty range are reused unchanged; the dirty lines are tokenised again
/// from `new_text`. If the kept tokens cannot be aligned with `new_text` -- for
/// example when the edit added or removed lines inside a multi-line token --
/// the function falls back to tokenising all of `new_text`, so the result is
/// always the full tokenisation of `new_text`.
pub fn incremental(old_tokens: &[String], new_text: &str, old_text: &str) -> Vec<String> {
    if old_text == new_text {
        return old_tokens.to_vec();
    }
    let old_chars: Vec<char> = old_text.chars().collect();
    let new_chars: Vec<char> = new_text.chars().collect();
    let (prefix, suffix) = common_prefix_suffix(&old_chars, &new_chars);
    let Some(dirty) = dirty_range(old_text, new_text) else {
        return old_tokens.to_vec();
    };
    let start_line = dirty.start_line;
    let at_line_start = prefix == 0 || old_chars[prefix - 1] == '\n';
    let old_changed = old_chars.len() - suffix - prefix;
    let new_changed = new_chars.len() - suffix - prefix;

    // Old-side and new-side dirty lines. An insertion at a line start removes
    // nothing; an insertion inside a line must re-highlight that whole line.
    let mut old_end = if old_changed == 0 {
        if at_line_start {
            start_line - 1
        } else {
            start_line
        }
    } else {
        line_of(&old_chars, old_chars.len() - suffix - 1)
    };
    let mut new_end = if new_changed == 0 {
        if at_line_start {
            start_line - 1
        } else {
            start_line
        }
    } else {
        line_of(&new_chars, new_chars.len() - suffix - 1)
    };
    let mut start = start_line;

    // Multi-line tokens: widen to the whole construct in both texts.
    let probe_end = old_end.max(new_end).max(start_line);
    let (span_start_old, span_end_old) = widen_range(old_text, start_line, probe_end);
    let (span_start_new, span_end_new) = widen_range(new_text, start_line, probe_end);
    if span_start_old < start_line
        || span_start_new < start_line
        || span_end_old > probe_end
        || span_end_new > probe_end
    {
        start = span_start_old.min(span_start_new);
        old_end = old_end.max(span_end_old);
        new_end = new_end.max(span_end_new);
    }

    let old_line_count = old_chars.iter().filter(|c| **c == '\n').count() + 1;
    let new_line_count = new_chars.iter().filter(|c| **c == '\n').count() + 1;
    old_end = old_end.min(old_line_count);
    new_end = new_end.min(new_line_count);
    if old_end < start {
        old_end = start - 1;
    }
    if new_end < start {
        new_end = start - 1;
    }

    // With equal line counts the suffix lines line up, so both sides can be
    // re-highlighted up to the same line even if only one construct moved.
    if old_line_count == new_line_count {
        let end = old_end.max(new_end);
        old_end = end;
        new_end = end;
    }

    let Some(old_start_index) = token_index_at_line(old_tokens, start) else {
        return tokens_for_lines(new_text, 1, new_line_count);
    };
    let old_end_index = if old_end >= start {
        match token_index_after_line(old_tokens, old_end) {
            Some(index) => index,
            None => return tokens_for_lines(new_text, 1, new_line_count),
        }
    } else {
        old_start_index
    };

    let mut result = Vec::with_capacity(old_tokens.len());
    result.extend_from_slice(&old_tokens[..old_start_index]);
    result.extend(tokens_for_lines(new_text, start, new_end));
    result.extend_from_slice(&old_tokens[old_end_index..]);

    // The splice is only kept when it reproduces the new text exactly.
    if tokens_text(&result) == new_text {
        result
    } else {
        tokens_for_lines(new_text, 1, new_line_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(job: &LayoutJob) -> Vec<Color32> {
        job.sections.iter().map(|s| s.format.color).collect()
    }

    fn all_tokens(text: &str) -> Vec<String> {
        tokens_for_lines(text, 1, text.split('\n').count())
    }

    #[test]
    fn java_keywords_and_strings_are_coloured() {
        let job = code(
            "public class A { String s = \"hi\"; // note",
            FontId::monospace(13.0),
            JAVA_KEYWORDS,
        );
        let colors = colors(&job);
        assert!(colors.contains(&KEYWORD));
        assert!(colors.contains(&STRING));
        assert!(colors.contains(&COMMENT));
    }

    #[test]
    fn rust_files_are_highlighted_through_the_layout_entry_point() {
        let job = layout(
            "fn main() { let s = \"hi\"; // note",
            "rs",
            FontId::monospace(13.0),
        );
        let colors = colors(&job);
        assert!(colors.contains(&KEYWORD));
        assert!(colors.contains(&STRING));
        assert!(colors.contains(&COMMENT));
    }

    #[test]
    fn xml_tags_and_strings_are_coloured() {
        let job = xml(
            "<string name=\"greeting\">Hello</string>",
            FontId::monospace(13.0),
        );
        let colors = colors(&job);
        assert!(colors.contains(&TAG));
        assert!(colors.contains(&STRING));
    }

    #[test]
    fn unknown_extensions_stay_plain() {
        let job = layout("hello", "txt", FontId::monospace(13.0));
        assert_eq!(colors(&job), vec![BASE]);
    }

    #[test]
    fn dirty_range_is_none_for_identical_text() {
        assert_eq!(dirty_range("a\nb", "a\nb"), None);
    }

    #[test]
    fn dirty_range_reports_the_edited_line() {
        let range = dirty_range("one\ntwo\nthree", "one\nTWO\nthree").unwrap();
        assert_eq!(
            range,
            DirtyRange {
                start_line: 2,
                end_line: 2
            }
        );
    }

    #[test]
    fn dirty_range_spans_a_multiline_replacement() {
        let range = dirty_range("a\nb\nc\nd\ne", "a\nX\nY\nZ\ne").unwrap();
        assert_eq!(
            range,
            DirtyRange {
                start_line: 2,
                end_line: 4
            }
        );
    }

    #[test]
    fn dirty_range_handles_insertion_and_deletion() {
        let insertion = dirty_range("a\nb", "a\nX\nb").unwrap();
        assert_eq!(insertion.start_line, 2);
        assert_eq!(insertion.end_line, 2); // empty old-side span at line 2
        let deletion = dirty_range("a\nX\nb", "a\nb").unwrap();
        assert_eq!(
            deletion,
            DirtyRange {
                start_line: 2,
                end_line: 2
            }
        );
    }

    #[test]
    fn dirty_range_counts_chars_not_bytes() {
        let range = dirty_range("hÃƒÂ©llo\nwÃƒÂ¶rld", "hÃƒÂ©llo\nwXrld").unwrap();
        assert_eq!(
            range,
            DirtyRange {
                start_line: 2,
                end_line: 2
            }
        );
    }

    #[test]
    fn tokens_for_lines_rebuilds_only_the_requested_lines() {
        let text = "fn a() {}\nlet b = 2;\n// done";
        let tokens = tokens_for_lines(text, 2, 2);
        assert_eq!(tokens_text(&tokens), "let b = 2;\n");
    }

    #[test]
    fn tokens_for_lines_keeps_comment_state_from_earlier_lines() {
        let text = "/* start\nmiddle\nend */\nlet x = 1;";
        let tokens = tokens_for_lines(text, 2, 2);
        assert_eq!(tokens, vec!["cmt:middle".to_string(), "ws:\n".to_string()]);
    }

    #[test]
    fn tokens_for_lines_clamps_out_of_range_requests() {
        assert!(tokens_for_lines("a\nb", 3, 5).is_empty());
        assert!(tokens_for_lines("a\nb", 0, 1).is_empty());
        assert!(tokens_for_lines("a\nb", 2, 1).is_empty());
    }

    #[test]
    fn tokens_reconstruct_the_text() {
        let text = "let s = r#\"raw\nstring\"#; // tail\n";
        assert_eq!(tokens_text(&all_tokens(text)), text);
    }

    #[test]
    fn block_comment_content_is_not_reinterpreted() {
        let tokens = tokens_for_lines("/* \"not a string\" // no */\nlet x = 1;", 1, 1);
        assert_eq!(tokens_text(&tokens), "/* \"not a string\" // no */\n");
        assert!(tokens.iter().all(|t| t.starts_with("cmt:") || t == "ws:\n"));
    }

    #[test]
    fn raw_strings_respect_hash_counts() {
        let text = "let s = r#\"a \" b\"#;\nlet t = 1;";
        let tokens = tokens_for_lines(text, 1, 1);
        assert_eq!(tokens_text(&tokens), "let s = r#\"a \" b\"#;\n");
        assert!(tokens.iter().any(|t| t.starts_with("raw:")));
    }

    #[test]
    fn layout_tokens_colours_cached_keywords_and_strings() {
        let text = "public class A { String s = \"hi\"; }";
        let tokens = all_tokens(text);
        let job = layout_tokens(&tokens, text, "java", FontId::monospace(13.0));
        let colors = colors(&job);
        assert!(colors.contains(&KEYWORD));
        assert!(colors.contains(&STRING));
    }

    #[test]
    fn layout_tokens_falls_back_when_the_cache_is_stale() {
        let tokens = all_tokens("let a = 1;");
        let job = layout_tokens(&tokens, "let b = 2;", "rs", FontId::monospace(13.0));
        // The job always covers exactly the text it was asked to lay out.
        assert_eq!(job.text, "let b = 2;");
    }

    #[test]
    fn layout_tokens_colours_xml_tags_and_attributes() {
        let text = "<string name=\"greeting\">Hello</string>";
        let tokens = all_tokens(text);
        let job = layout_tokens(&tokens, text, "xml", FontId::monospace(13.0));
        let colors = colors(&job);
        assert!(colors.contains(&TAG));
        assert!(colors.contains(&STRING));
    }

    #[test]
    fn incremental_returns_the_old_tokens_when_nothing_changed() {
        let text = "let a = 1;\n";
        let tokens = all_tokens(text);
        assert_eq!(incremental(&tokens, text, text), tokens);
    }

    #[test]
    fn incremental_matches_full_tokenisation_for_common_edits() {
        let old_text = "class A {\n    int x = 1;\n    // note\n    String s = \"hi\";\n}\n";
        let old_tokens = all_tokens(old_text);
        let cases = [
            "class A {\n    int x = 2;\n    // note\n    String s = \"hi\";\n}\n",
            "class A {\n    int x = 1;\n    // note\n    String s = \"hi\";\n    void f() {}\n}\n",
            "class A {\n    // note\n    String s = \"hi\";\n}\n",
            "class A {\n    int x = 1;\n    // note changed\n    String s = \"hi\";\n}\n",
            "class A {\n    int x = 1;\n    String s = \"hi\";\n",
        ];
        for new_text in cases {
            assert_eq!(
                incremental(&old_tokens, new_text, old_text),
                all_tokens(new_text),
                "case: {new_text:?}"
            );
        }
    }

    #[test]
    fn incremental_handles_empty_documents() {
        assert_eq!(incremental(&[], "hello", ""), all_tokens("hello"));
        assert_eq!(
            incremental(&all_tokens("hello"), "", "hello"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn incremental_reuses_tokens_outside_the_edit() {
        let old_text: String = (1..=40)
            .map(|i| format!("let value_{i} = {i};\n"))
            .collect();
        let old_tokens = all_tokens(&old_text);
        let new_text = old_text.replacen("let value_2 = 2;", "let value_2 = 22;", 1);
        let new_tokens = incremental(&old_tokens, &new_text, &old_text);
        assert_eq!(new_tokens, all_tokens(&new_text));

        let dirty = dirty_range(&old_text, &new_text).unwrap();
        let start = token_index_at_line(&old_tokens, dirty.start_line).unwrap();
        let end = token_index_after_line(&old_tokens, dirty.end_line).unwrap();
        assert_eq!(&new_tokens[..start], &old_tokens[..start]);
        assert_eq!(
            &new_tokens[new_tokens.len() - (old_tokens.len() - end)..],
            &old_tokens[end..]
        );
    }

    #[test]
    fn editing_near_the_top_of_a_large_file_only_rebuilds_that_line() {
        let old_text: String = (0..200).map(|i| format!("let v{i} = {i};\n")).collect();
        let old_tokens = all_tokens(&old_text);
        let new_text = old_text.replacen("let v3 = 3;", "let v3 = 300;", 1);
        let new_tokens = incremental(&old_tokens, &new_text, &old_text);
        assert_eq!(new_tokens, all_tokens(&new_text));

        let dirty = dirty_range(&old_text, &new_text).unwrap();
        assert_eq!(dirty.start_line, 4);
        let start = token_index_at_line(&old_tokens, dirty.start_line).unwrap();
        let end = token_index_after_line(&old_tokens, dirty.end_line).unwrap();
        assert_eq!(&new_tokens[..start], &old_tokens[..start]);
        assert_eq!(
            &new_tokens[new_tokens.len() - (old_tokens.len() - end)..],
            &old_tokens[end..]
        );
        // Only the edited line's number token changed; the token count is stable.
        assert_eq!(new_tokens.len(), old_tokens.len());
    }

    #[test]
    fn incremental_widens_across_a_block_comment() {
        let old_text = "let a = 1;\n/* start\nmiddle\nend */\nlet b = 2;\n";
        let old_tokens = all_tokens(old_text);
        // Closing the comment early re-colours every following line.
        let new_text = "let a = 1;\n// start\nmiddle\nend */\nlet b = 2;\n";
        let new_tokens = incremental(&old_tokens, new_text, old_text);
        assert_eq!(new_tokens, all_tokens(new_text));
        assert!(new_tokens.iter().any(|t| t == "id:middle"));
        assert!(!new_tokens.iter().any(|t| t == "cmt:middle"));
    }

    #[test]
    fn incremental_widens_across_a_raw_string() {
        let old_text = "let s = r#\"\nraw\nlines\n\"#;\nlet t = 1;\n";
        let old_tokens = all_tokens(old_text);
        // Dropping the hash turns the raw string into a one-line string.
        let new_text = "let s = \"\nraw\nlines\n\";\nlet t = 1;\n";
        let new_tokens = incremental(&old_tokens, new_text, old_text);
        assert_eq!(new_tokens, all_tokens(new_text));
        assert!(new_tokens.iter().any(|t| t == "id:raw"));
        assert!(!new_tokens.iter().any(|t| t == "raw:raw"));
    }

    #[test]
    fn incremental_falls_back_when_old_tokens_do_not_match() {
        let old_tokens = vec!["id:zzz".to_string(), "ws:\n".to_string()];
        let result = incremental(&old_tokens, "abc\nXef", "abc\ndef");
        assert_eq!(result, all_tokens("abc\nXef"));
    }

    #[test]
    fn kotlin_sql_injection_is_retagged_without_changing_text() {
        let text = "val q = \"\"\"SELECT id FROM users\"\"\"\n";
        let tokens = all_tokens(text);
        let retagged = retag_injections(&tokens, text);
        // Only the tags around the SQL change; every character is preserved.
        assert_eq!(tokens_text(&retagged), text);
        assert!(retagged.iter().any(|t| t == "injkw:SELECT"), "{retagged:?}");
        assert!(retagged.iter().any(|t| t == "injkw:FROM"), "{retagged:?}");
        assert!(retagged.iter().any(|t| t == "inj:id"), "{retagged:?}");

        let job = layout_tokens(&tokens, text, "kt", FontId::monospace(13.0));
        assert!(colors(&job).contains(&INJECTION));
    }

    #[test]
    fn sql_in_strings_is_only_retagged_for_kotlin() {
        let text = "val q = \"SELECT id\"\n";
        let tokens = all_tokens(text);
        let kotlin = layout_tokens(&tokens, text, "kt", FontId::monospace(13.0));
        assert!(colors(&kotlin).contains(&INJECTION));
        let java = layout_tokens(&tokens, text, "java", FontId::monospace(13.0));
        assert!(!colors(&java).contains(&INJECTION));
    }

    #[test]
    fn retag_preserves_text_with_multibyte_chars() {
        let text = "val ÃƒÂ© = \"\"\"\nSELECT 'ÃƒÂ¼' FROM t\n\"\"\"\n";
        let tokens = all_tokens(text);
        let retagged = retag_injections(&tokens, text);
        assert_eq!(tokens_text(&retagged), text);
        assert!(retagged.iter().any(|t| t.starts_with("injkw:SELECT")));
    }
}
