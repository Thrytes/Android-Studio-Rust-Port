//! Quick Definition preview: read a declaration without leaving the caller.
//!
//! Android Studio opens a popup with the declaration of the symbol under the
//! caret (Quick Definition, Ctrl+Shift+I). A language server would answer this
//! exactly; this module keeps the same behaviour from a line scanner so the
//! popup still works offline. Offsets are character offsets, lines are 1-based,
//! and a declaration's snippet runs until its brace block closes.

use std::collections::HashSet;

/// How many lines a declaration snippet may span.
const MAX_SNIPPET_LINES: usize = 40;

/// Keywords that never name a type in a Java-style method declaration.
const CONTROL: &[&str] = &[
    "return", "new", "if", "for", "while", "when", "switch", "catch", "throw", "else", "do",
    "try", "assert", "super", "this",
];

/// Modifiers that may sit in front of a constructor name.
const MODIFIERS: &[&str] = &[
    "public",
    "private",
    "protected",
    "internal",
    "static",
    "final",
    "abstract",
    "sealed",
    "open",
    "data",
    "enum",
    "inline",
    "value",
    "inner",
    "companion",
    "const",
    "override",
    "suspend",
    "operator",
    "infix",
    "tailrec",
    "external",
    "actual",
    "expect",
    "annotation",
    "synchronized",
    "native",
    "strictfp",
];

/// A declaration found for the symbol under the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub path: String,
    pub line: usize,
    pub text: String,
}

/// Identifier word at `offset` and its 1-based line.
///
/// `offset` counts `char`s, matching the editor's caret positions, so a
/// multi-byte character earlier in the document does not shift the answer.
/// Offsets on whitespace, punctuation or past the end yield `None`.
pub fn declaration_at(text: &str, offset: usize) -> Option<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    if !is_word_char(*chars.get(offset)?) {
        return None;
    }
    let mut start = offset;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = offset + 1;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    let word: String = chars[start..end].iter().collect();
    let line = chars[..start].iter().filter(|&&ch| ch == '\n').count() + 1;
    Some((line, word))
}

/// Declaration of `symbol` in the first file that has one.
///
/// Files are searched in the order given and lines in file order, so the first
/// match wins. Comment lines are skipped. The snippet preserves indentation
/// and stops when the declaration's brace block closes, or after
/// [`MAX_SNIPPET_LINES`] lines for a runaway block.
pub fn find_declaration(files: &[(String, &str)], symbol: &str) -> Option<Preview> {
    if symbol.is_empty() {
        return None;
    }
    let classes = class_names(files);
    for (path, text) in files {
        let mut scan = ScanState::default();
        for (index, line) in text.lines().enumerate() {
            let code = code_only(line, &mut scan);
            if declares(&code, symbol, &classes) {
                return Some(Preview {
                    path: path.clone(),
                    line: index + 1,
                    text: snippet(text, index),
                });
            }
        }
    }
    None
}

/// Quick Definition for the caret at `offset` in `path`.
///
/// The word under the caret is resolved against every file, so a call in one
/// file previews the declaration in another.
pub fn preview_at(files: &[(String, &str)], path: &str, offset: usize) -> Option<Preview> {
    let text = files
        .iter()
        .find(|(file, _)| file.as_str() == path)
        .map(|(_, text)| *text)?;
    let (_, symbol) = declaration_at(text, offset)?;
    find_declaration(files, &symbol)
}

/// Letters, digits and `_` form the identifier words the caret can select.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Whether one comment-free line declares `symbol`.
fn declares(code: &str, symbol: &str, classes: &HashSet<String>) -> bool {
    let tokens = words(code);
    if tokens.is_empty() {
        return false;
    }
    keyword_declaration(code, &tokens, symbol)
        || typed_declaration(code, &tokens, symbol)
        || constructor_declaration(code, &tokens, symbol, classes)
}

/// Kotlin-style `class X`, `fun x(`, `val x`, `enum class X`, ...
fn keyword_declaration(code: &str, tokens: &[Word<'_>], symbol: &str) -> bool {
    for (index, token) in tokens.iter().enumerate() {
        // `Foo::class` and `receiver.val` are member accesses, not declarations.
        if after_member_access(code, token) {
            continue;
        }
        match token.text {
            "class" | "interface" | "object" | "enum" | "record" | "type" => {
                if tokens.get(index + 1).map(|word| word.text) == Some(symbol) {
                    return true;
                }
            }
            "fun" => {
                if function_name(code, tokens, index) == Some(symbol) {
                    return true;
                }
            }
            "val" | "var" => {
                if tokens.get(index + 1).map(|word| word.text) == Some(symbol) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Name declared by a `fun` token: the identifier just before the first `(`.
///
/// Taking the nearest identifier before the parameter list also handles
/// receivers (`fun String.shout(`) and generics (`fun <T> id(`).
fn function_name<'a>(code: &str, tokens: &'a [Word<'a>], keyword: usize) -> Option<&'a str> {
    let relative = code[tokens[keyword].end..].find('(')?;
    let open = tokens[keyword].end + relative;
    tokens[keyword + 1..]
        .iter()
        .rev()
        .find(|word| word.end <= open)
        .map(|word| word.text)
}

/// Java-style `void x(`, `int x(` or `List<String> x(`.
fn typed_declaration(code: &str, tokens: &[Word<'_>], symbol: &str) -> bool {
    for (index, token) in tokens.iter().enumerate() {
        if token.text != symbol || !followed_by(code, token, '(') {
            continue;
        }
        let Some(previous) = index.checked_sub(1).map(|before| &tokens[before]) else {
            continue;
        };
        if is_type_word(previous.text) && adjacent(code, previous, token) {
            return true;
        }
    }
    false
}

/// `X(` when a class named X exists and only modifiers precede it.
fn constructor_declaration(
    code: &str,
    tokens: &[Word<'_>],
    symbol: &str,
    classes: &HashSet<String>,
) -> bool {
    if !classes.contains(symbol) {
        return false;
    }
    let Some(token) = tokens.iter().find(|word| word.text == symbol) else {
        return false;
    };
    // A bare `Widget()` without a body is a call, not a constructor.
    if !followed_by(code, token, '(') || !code[token.end..].contains('{') {
        return false;
    }
    tokens
        .iter()
        .take_while(|word| word.start < token.start)
        .all(|word| MODIFIERS.contains(&word.text) || is_annotation(code, word))
}

/// Names declared with `class`, used to recognise constructor declarations.
fn class_names(files: &[(String, &str)]) -> HashSet<String> {
    let mut names = HashSet::new();
    for (_, text) in files {
        let mut scan = ScanState::default();
        for line in text.lines() {
            let code = code_only(line, &mut scan);
            let tokens = words(&code);
            for pair in tokens.windows(2) {
                if pair[0].text == "class" && !after_member_access(&code, &pair[0]) {
                    names.insert(pair[1].text.to_string());
                }
            }
        }
    }
    names
}

/// The declaration line plus its body, preserving indentation.
///
/// Braces are counted on comment-free code, so a `}` inside a string does not
/// end the snippet early. A declaration without a brace block (`val x = 1`, an
/// abstract `fun`) is a single line; continuation lines such as a multi-line
/// parameter list or an Allman-style `{` are kept until the block opens.
fn snippet(text: &str, start: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut opened = false;
    let mut scan = ScanState::default();
    for (index, line) in lines
        .iter()
        .enumerate()
        .skip(start)
        .take(MAX_SNIPPET_LINES)
    {
        out.push(*line);
        let code = code_only(line, &mut scan);
        depth += brace_delta(&code);
        if code.contains('{') {
            opened = true;
        }
        if opened && depth <= 0 {
            break;
        }
        if !opened {
            let next = lines.get(index + 1).copied().unwrap_or("");
            if !continues(line, next) {
                break;
            }
        }
    }
    out.join("\n")
}

/// Count `{` minus `}` on comment-free code.
fn brace_delta(code: &str) -> i32 {
    code.chars().fold(0, |delta, ch| match ch {
        '{' => delta + 1,
        '}' => delta - 1,
        _ => delta,
    })
}

/// Whether a brace-less line clearly continues on the next line.
///
/// Parameter lists end in `(` or `,`, expression bodies in `=`, inheritance in
/// `:`, and Java code often puts the opening brace on its own line.
fn continues(line: &str, next: &str) -> bool {
    let hangs = line.trim_end().chars().last().is_some_and(|ch| {
        matches!(
            ch,
            '(' | ',' | ':' | '=' | '+' | '-' | '*' | '/' | '&' | '|' | '?' | '>'
        )
    });
    let next = next.trim_start();
    hangs
        || next.starts_with('{')
        || next.starts_with('.')
        || next.starts_with(')')
        || next.starts_with(':')
}

/// Whether `word` follows `.` or `:` (a member access such as `Foo::class`).
fn after_member_access(code: &str, word: &Word<'_>) -> bool {
    code[..word.start]
        .trim_end()
        .chars()
        .last()
        .is_some_and(|ch| ch == '.' || ch == ':')
}

/// Whether the next non-space character after `word` is `ch`.
fn followed_by(code: &str, word: &Word<'_>, ch: char) -> bool {
    code[word.end..].trim_start().starts_with(ch)
}

/// Whether `word` is an annotation name such as `Inject` in `@Inject`.
fn is_annotation(code: &str, word: &Word<'_>) -> bool {
    code[..word.start].trim_end().ends_with('@')
}

/// A word that can be a return type in front of a method name.
fn is_type_word(word: &str) -> bool {
    !CONTROL.contains(&word)
}

/// Whether only type punctuation (generics, arrays, nullability) sits between
/// two tokens. `x.foo(` and `val y = foo(` are calls, not declarations.
fn adjacent(code: &str, previous: &Word<'_>, word: &Word<'_>) -> bool {
    code[previous.end..word.start]
        .chars()
        .all(|ch| ch.is_whitespace() || matches!(ch, '>' | ']' | '[' | '?' | '*' | '&'))
}

/// One identifier-like token and its byte range in the scanned line.
struct Word<'a> {
    start: usize,
    end: usize,
    text: &'a str,
}

/// Split comment-free code into identifier words.
fn words(code: &str) -> Vec<Word<'_>> {
    let chars: Vec<(usize, char)> = code.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (start, ch) = chars[i];
        if ch.is_alphabetic() || ch == '_' {
            let mut next = i + 1;
            while next < chars.len() && (chars[next].1.is_alphanumeric() || chars[next].1 == '_') {
                next += 1;
            }
            let end = chars
                .get(next)
                .map(|(offset, _)| *offset)
                .unwrap_or(code.len());
            out.push(Word {
                start,
                end,
                text: &code[start..end],
            });
            i = next;
        } else {
            i += 1;
        }
    }
    out
}

/// What survives across lines while blanking comments and strings.
#[derive(Default)]
struct ScanState {
    block_comment: bool,
}

/// Blank out comments and string/char literal bodies.
///
/// Keywords inside comments or strings must not look like declarations, so
/// each such character becomes a space before the line is tokenized. Block
/// comments span lines, so the state is carried from one line to the next.
fn code_only(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if state.block_comment {
            if ch == '*' && chars.get(i + 1) == Some(&'/') {
                state.block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            state.block_comment = true;
            i += 2;
            out.push(' ');
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(' ');
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a file entry the way the workspace index passes them in.
    fn file<'a>(path: &str, text: &'a str) -> (String, &'a str) {
        (path.to_string(), text)
    }

    /// Character offset of `needle`, matching the editor's caret units.
    fn offset_of(text: &str, needle: &str) -> usize {
        text[..text.find(needle).expect("needle present")]
            .chars()
            .count()
    }

    #[test]
    fn identifier_at_offset_expands_to_the_whole_word() {
        let text = "val answer = compute(41)";
        assert_eq!(declaration_at(text, 5), Some((1, "answer".to_string())));
        assert_eq!(declaration_at(text, 0), Some((1, "val".to_string())));
        assert_eq!(
            declaration_at(text, offset_of(text, "compute")),
            Some((1, "compute".to_string()))
        );
    }

    #[test]
    fn offset_on_whitespace_or_punctuation_is_not_a_word() {
        let text = "val answer = 1";
        assert_eq!(declaration_at(text, 3), None); // space
        assert_eq!(declaration_at(text, 11), None); // '='
        assert_eq!(declaration_at(text, text.chars().count()), None); // past the end
        assert_eq!(declaration_at("", 0), None);
    }

    #[test]
    fn line_numbers_are_one_based() {
        let text = "class Foo {\n    val bar = 1\n}";
        assert_eq!(
            declaration_at(text, offset_of(text, "bar")),
            Some((2, "bar".to_string()))
        );
    }

    #[test]
    fn unicode_before_the_caret_keeps_character_offsets() {
        // Byte offsets would land elsewhere after the two-byte é.
        let text = "// é\nval café = 1";
        assert_eq!(
            declaration_at(text, offset_of(text, "café")),
            Some((2, "café".to_string()))
        );
    }

    #[test]
    fn class_snippet_stops_at_the_closing_brace() {
        let source = "\
class Greeter {
    fun greet() {
        println(\"hi\")
    }
}

val after = 1
";
        let files = [file("Greeter.kt", source)];
        let preview = find_declaration(&files, "Greeter").expect("declaration");
        assert_eq!(preview.path, "Greeter.kt");
        assert_eq!(preview.line, 1);
        assert_eq!(
            preview.text,
            "class Greeter {\n    fun greet() {\n        println(\"hi\")\n    }\n}"
        );
    }

    #[test]
    fn fun_snippet_includes_the_body() {
        let source = "fun add(a: Int, b: Int): Int {\n    return a + b\n}\n";
        let files = [file("Math.kt", source)];
        let preview = find_declaration(&files, "add").expect("declaration");
        assert_eq!(preview.line, 1);
        assert_eq!(
            preview.text,
            "fun add(a: Int, b: Int): Int {\n    return a + b\n}"
        );
    }

    #[test]
    fn val_declaration_is_a_single_line() {
        let files = [file("Config.kt", "val answer = 42\nval other = 1\n")];
        let preview = find_declaration(&files, "answer").expect("declaration");
        assert_eq!(preview.text, "val answer = 42");
    }

    #[test]
    fn comment_lines_do_not_declare() {
        let source = "// fun hidden() {\n/*\n * class Hidden {\n */\nfun hidden() {\n}\n";
        let files = [file("Comments.kt", source)];
        let preview = find_declaration(&files, "hidden").expect("declaration");
        assert_eq!(preview.line, 5);
        assert_eq!(preview.text, "fun hidden() {\n}");
    }

    #[test]
    fn first_match_wins_in_file_order() {
        let files = [
            file("A.kt", "class Shape {\n}\n"),
            file("B.kt", "class Shape {\n    val sides = 0\n}\n"),
        ];
        let preview = find_declaration(&files, "Shape").expect("declaration");
        assert_eq!(preview.path, "A.kt");
        assert_eq!(preview.line, 1);
        assert_eq!(preview.text, "class Shape {\n}");
    }

    #[test]
    fn preview_at_resolves_through_another_file() {
        let caller = "fun main() {\n    greet()\n}\n";
        let target = "fun greet() {\n    println(\"hello\")\n}\n";
        let files = [file("Main.kt", caller), file("Greeter.kt", target)];
        let preview = preview_at(&files, "Main.kt", offset_of(caller, "greet")).expect("preview");
        assert_eq!(preview.path, "Greeter.kt");
        assert_eq!(preview.line, 1);
        assert_eq!(preview.text, "fun greet() {\n    println(\"hello\")\n}");
    }

    #[test]
    fn missing_symbol_returns_none() {
        let files = [file("A.kt", "class Foo {\n}\n")];
        assert_eq!(find_declaration(&files, "Bar"), None);
        assert_eq!(find_declaration(&[], "Foo"), None);
        assert_eq!(preview_at(&files, "Missing.kt", 0), None);
    }

    #[test]
    fn java_style_method_is_a_declaration() {
        let source = "public class Service {\n    public void start() {\n        run();\n    }\n}\n";
        let files = [file("Service.java", source)];
        let preview = find_declaration(&files, "start").expect("declaration");
        assert_eq!(preview.line, 2);
        assert_eq!(
            preview.text,
            "    public void start() {\n        run();\n    }"
        );
    }

    #[test]
    fn extension_function_declares_the_name_after_the_receiver() {
        let source = "fun String.shout(): String {\n    return uppercase()\n}\n";
        let files = [file("Extensions.kt", source)];
        let preview = find_declaration(&files, "shout").expect("declaration");
        assert_eq!(preview.line, 1);
        assert_eq!(preview.text, "fun String.shout(): String {\n    return uppercase()\n}");
    }

    #[test]
    fn enum_class_declares_the_class_name() {
        let files = [file("Color.kt", "enum class Color {\n    RED\n}\n")];
        let preview = find_declaration(&files, "Color").expect("declaration");
        assert_eq!(preview.line, 1);
    }

    #[test]
    fn constructor_requires_a_known_class() {
        let classes: HashSet<String> = ["Widget".to_string()].into_iter().collect();
        let code = "public Widget(int size) {";
        let tokens = words(code);
        assert!(constructor_declaration(code, &tokens, "Widget", &classes));
        assert!(!constructor_declaration(code, &tokens, "Gadget", &classes));
    }

    #[test]
    fn multi_line_parameter_list_stays_in_the_snippet() {
        let source = "\
fun join(
    left: String,
    right: String,
): String {
    return left + right
}
";
        let files = [file("Join.kt", source)];
        let preview = find_declaration(&files, "join").expect("declaration");
        assert_eq!(preview.text.lines().count(), 6);
        assert!(preview.text.ends_with('}'));
    }

    #[test]
    fn brace_on_its_own_line_still_opens_the_snippet() {
        let source = "class Open\n{\n    val x = 1\n}\n";
        let files = [file("Open.kt", source)];
        let preview = find_declaration(&files, "Open").expect("declaration");
        assert_eq!(preview.text, "class Open\n{\n    val x = 1\n}");
    }

    #[test]
    fn runaway_blocks_are_capped() {
        let mut source = String::from("class Big {\n");
        for index in 0..60 {
            source.push_str(&format!("    val item{index} = {index}\n"));
        }
        source.push_str("}\n");
        let files = [file("Big.kt", source.as_str())];
        let preview = find_declaration(&files, "Big").expect("declaration");
        assert_eq!(preview.text.lines().count(), MAX_SNIPPET_LINES);
    }
}
