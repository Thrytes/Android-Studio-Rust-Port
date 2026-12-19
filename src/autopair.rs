//! Auto-close quotes and brackets (parity catalog RS-035).
//!
//! Typing `(` in code produces `()` with the caret inside; typing `)` right
//! before an existing `)` steps over it instead of doubling it. Quotes are
//! context-sensitive: inside a string or a comment no new string is opened,
//! and an apostrophe after a word (`don't`) stays a single character.
//!
//! This is the editing model, not the UI. Given the buffer text and a
//! selection, [`AutoPair::plan`] returns an [`AutoPairAction`] describing what
//! the editor should do with one typed character, and
//! [`AutoPair::plan_backspace`] does the same for Backspace. Offsets are
//! character offsets, matching the editor's caret model; multi-byte text is
//! only sliced by byte index internally.
//!
//! # Behaviour
//!
//! | Input | Where | Result |
//! |---|---|---|
//! | `(` `[` `{` | code | insert the pair, caret between |
//! | `(` `[` `{` | string or comment | insert one character |
//! | `"` `'` | code, next to no word character | insert the pair, caret between |
//! | `"` `'` | code, after or before a word character | insert one character |
//! | `"` `'` | string or comment | insert one character |
//! | `)` `]` `}` or a quote | next character is the same | move the caret over it |
//! | any opener | non-empty selection | wrap the selection |
//! | Backspace | between an empty pair | delete both characters |
//!
//! # Context rules
//!
//! [`Syntax`] describes enough of a language to classify the caret: line and
//! block comment markers, quote characters, backslash escapes, triple-quoted
//! raw strings and whether ordinary strings may span lines. [`context_at`]
//! scans the text before the caret and reports whether it sits in code, a
//! string or a comment. A malformed buffer is recovered from, never rejected:
//! an unclosed string ends at the next line (unless the syntax allows
//! multi-line strings) and an unclosed comment simply stays a comment.
//!
//! Kotlin string templates (`"${x}"`) are treated as string text; a nested
//! expression inside a template is not re-classified as code.

use std::ops::Range;

/// One opener/closer pair.
///
/// Brackets use two different characters (`(` and `)`); quotes are pairs
/// where both characters are the same (`"` and `"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    /// The character typed to open the pair.
    pub open: char,
    /// The character inserted after the caret (or stepped over).
    pub close: char,
}

impl Pair {
    /// A bracket-like pair with distinct opener and closer.
    pub const fn new(open: char, close: char) -> Self {
        Self { open, close }
    }

    /// A quote pair whose opener and closer are the same character.
    pub const fn quote(ch: char) -> Self {
        Self { open: ch, close: ch }
    }

    /// True when both sides are the same character, i.e. this is a quote.
    pub const fn is_quote(&self) -> bool {
        self.open == self.close
    }
}

/// A caret with an anchor: `anchor == caret` means no selection.
///
/// The anchor is where the selection started; the caret is where it ends.
/// `anchor > caret` is a normal backwards selection and behaves exactly like
/// the same range in forward order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    /// Fixed end of the selection.
    pub anchor: usize,
    /// Moving end of the selection (the caret).
    pub caret: usize,
}

impl Selection {
    /// A collapsed selection at `at`.
    pub const fn caret(at: usize) -> Self {
        Self { anchor: at, caret: at }
    }

    /// A selection from `anchor` to `caret`, in either direction.
    pub const fn range(anchor: usize, caret: usize) -> Self {
        Self { anchor, caret }
    }

    /// True when nothing is selected.
    pub const fn is_empty(&self) -> bool {
        self.anchor == self.caret
    }

    /// Lower character offset of the range.
    pub fn start(&self) -> usize {
        self.anchor.min(self.caret)
    }

    /// Upper character offset of the range.
    pub fn end(&self) -> usize {
        self.anchor.max(self.caret)
    }
}

/// A text edit expressed in character offsets.
///
/// [`range`](Self::range) is replaced by [`text`](Self::text); the caret ends
/// up at [`caret`](Self::caret). Inserting a pair is an edit with an empty
/// range, wrapping a selection replaces the selected range, and deleting an
/// empty pair replaces it with nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoPairEdit {
    /// Character range of the old text that is replaced.
    pub range: Range<usize>,
    /// Replacement text.
    pub text: String,
    /// Caret position (character offset) after the edit is applied.
    pub caret: usize,
}

impl AutoPairEdit {
    /// Document length after applying this edit to a document of `old_len`
    /// characters, assuming the range lies inside the document.
    pub fn new_len(&self, old_len: usize) -> usize {
        old_len - (self.range.end - self.range.start) + self.text.chars().count()
    }
}

/// What the editor should do with one typed character or one Backspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoPairAction {
    /// Apply a text edit.
    Edit(AutoPairEdit),
    /// The character already exists: move the caret forward one character.
    Skip {
        /// Caret after stepping over the existing character.
        caret: usize,
    },
    /// Nothing special: let the editor insert (or delete) normally.
    PassThrough,
}

impl AutoPairAction {
    /// True for [`AutoPairAction::Edit`].
    pub fn is_edit(&self) -> bool {
        matches!(self, Self::Edit(_))
    }

    /// Caret position the action leaves behind, when it decides one.
    pub fn caret(&self) -> Option<usize> {
        match self {
            Self::Edit(edit) => Some(edit.caret),
            Self::Skip { caret } => Some(*caret),
            Self::PassThrough => None,
        }
    }
}

/// Lexical context at a caret, as far as auto-closing cares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// Quote character that opened the string the caret sits in, if any.
    pub string_quote: Option<char>,
    /// True inside a `"""` style raw string (`string_quote` still applies).
    pub triple_quoted: bool,
    /// True inside a line comment.
    pub in_line_comment: bool,
    /// True inside a block comment.
    pub in_block_comment: bool,
}

impl Context {
    /// True when the caret sits inside a string literal.
    pub fn in_string(&self) -> bool {
        self.string_quote.is_some()
    }

    /// True when the caret sits inside any comment.
    pub fn in_comment(&self) -> bool {
        self.in_line_comment || self.in_block_comment
    }

    /// True when the caret sits in ordinary code.
    pub fn is_code(&self) -> bool {
        !self.in_string() && !self.in_comment()
    }
}

/// Comment and string syntax the context scanner understands.
///
/// The named constructors cover the languages the editor handles; every field
/// is public so an unsupported language can be described without changing
/// this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Syntax {
    /// Marker that starts a comment running to the end of the line.
    pub line_comment: Option<&'static str>,
    /// Opening and closing marker of a block comment.
    pub block_comment: Option<(&'static str, &'static str)>,
    /// True when block comments nest (Kotlin) instead of ending at the first
    /// closing marker (Java, XML).
    pub nested_block_comments: bool,
    /// Characters that open (and close) string literals.
    pub quote_chars: &'static [char],
    /// True when a backslash escapes the next character inside a string.
    pub backslash_escapes: bool,
    /// True when three quote characters open a raw string.
    pub triple_quotes: bool,
    /// True when an ordinary string that reaches a line break is malformed
    /// and the scanner should recover as code on the next line.
    pub strings_end_at_newline: bool,
}

impl Syntax {
    /// No comments, both quote styles, no escapes.
    pub const fn plain() -> Self {
        Self {
            line_comment: None,
            block_comment: None,
            nested_block_comments: false,
            quote_chars: &['"', '\''],
            backslash_escapes: false,
            triple_quotes: false,
            strings_end_at_newline: true,
        }
    }

    /// Java: `//`, non-nesting `/* */`, both quotes, escapes, text blocks.
    pub const fn java() -> Self {
        Self {
            line_comment: Some("//"),
            block_comment: Some(("/*", "*/")),
            nested_block_comments: false,
            quote_chars: &['"', '\''],
            backslash_escapes: true,
            triple_quotes: true,
            strings_end_at_newline: true,
        }
    }

    /// Kotlin: like Java, but block comments nest and raw strings are `"""`.
    pub const fn kotlin() -> Self {
        Self {
            line_comment: Some("//"),
            block_comment: Some(("/*", "*/")),
            nested_block_comments: true,
            quote_chars: &['"', '\''],
            backslash_escapes: true,
            triple_quotes: true,
            strings_end_at_newline: true,
        }
    }

    /// XML: `<!-- -->` comments, both quotes; attribute values may span lines.
    pub const fn xml() -> Self {
        Self {
            line_comment: None,
            block_comment: Some(("<!--", "-->")),
            nested_block_comments: false,
            quote_chars: &['"', '\''],
            backslash_escapes: false,
            triple_quotes: false,
            strings_end_at_newline: false,
        }
    }
}

/// The auto-close model: a pair table plus the syntax used for context.
///
/// ```
/// use rstudio::autopair::{AutoPair, Selection};
/// let app = AutoPair::java();
/// let action = app.plan("int x = ", Selection::caret(8), '(');
/// ```
///
/// The example above is illustrative; the module is deliberately free of
/// editor and UI types so it can be driven by any front end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoPair {
    pairs: Vec<Pair>,
    syntax: Syntax,
}

impl AutoPair {
    /// Build a model from an explicit pair table and syntax.
    pub fn new(pairs: Vec<Pair>, syntax: Syntax) -> Self {
        Self { pairs, syntax }
    }

    /// Java defaults: `()`, `[]`, `{}`, `""`, `''`.
    pub fn java() -> Self {
        Self::editor(Syntax::java())
    }

    /// Kotlin defaults, with the same pair table as Java.
    pub fn kotlin() -> Self {
        Self::editor(Syntax::kotlin())
    }

    /// Plain-text defaults: brackets and quotes, no comments.
    pub fn plain_text() -> Self {
        Self::editor(Syntax::plain())
    }

    /// XML defaults: quote pairs only. Tag completion is a separate feature,
    /// so `<` is deliberately not auto-closed here.
    pub fn xml() -> Self {
        Self {
            pairs: vec![Pair::quote('"'), Pair::quote('\'')],
            syntax: Syntax::xml(),
        }
    }

    /// The pair table shared by the code editors.
    fn editor(syntax: Syntax) -> Self {
        Self {
            pairs: vec![
                Pair::new('(', ')'),
                Pair::new('[', ']'),
                Pair::new('{', '}'),
                Pair::quote('"'),
                Pair::quote('\''),
            ],
            syntax,
        }
    }

    /// Replace the pair table.
    pub fn with_pairs(mut self, pairs: Vec<Pair>) -> Self {
        self.pairs = pairs;
        self
    }

    /// Replace the syntax description.
    pub fn with_syntax(mut self, syntax: Syntax) -> Self {
        self.syntax = syntax;
        self
    }

    /// The active pair table.
    pub fn pairs(&self) -> &[Pair] {
        &self.pairs
    }

    /// The active syntax description.
    pub fn syntax(&self) -> &Syntax {
        &self.syntax
    }

    /// The first pair opened by `open`, if any.
    pub fn pair_for(&self, open: char) -> Option<Pair> {
        self.pairs.iter().copied().find(|pair| pair.open == open)
    }

    /// True when `open` starts a pair in this table.
    pub fn has_pair(&self, open: char) -> bool {
        self.pair_for(open).is_some()
    }

    /// Lexical context at `caret` (a character offset).
    pub fn context_at(&self, text: &str, caret: usize) -> Context {
        context_at(text, caret, &self.syntax)
    }

    /// Decide what typing `typed` should do at `selection`.
    ///
    /// Wraps a non-empty selection with any opener, inserts an empty pair in
    /// code, steps over an existing closer, and otherwise returns
    /// [`AutoPairAction::PassThrough`] so the editor inserts one character.
    pub fn plan(&self, text: &str, selection: Selection, typed: char) -> AutoPairAction {
        let len = text.chars().count();
        let start = selection.start().min(len);
        let end = selection.end().min(len);
        let caret = selection.caret.min(len);

        // A selection is wrapped, never auto-closed: `(bar)` instead of `()`.
        if start < end {
            let Some(pair) = self.pair_for(typed) else {
                return AutoPairAction::PassThrough;
            };
            let selected: String = text.chars().skip(start).take(end - start).collect();
            let inserted = format!("{}{}{}", pair.open, selected, pair.close);
            let caret = start + inserted.chars().count();
            return AutoPairAction::Edit(AutoPairEdit {
                range: start..end,
                text: inserted,
                caret,
            });
        }

        let next = char_at(text, caret);
        let prev = caret.checked_sub(1).and_then(|index| char_at(text, index));
        let typed_is_quote = self
            .pairs
            .iter()
            .any(|pair| pair.is_quote() && pair.open == typed);
        let typed_is_closer = self
            .pairs
            .iter()
            .any(|pair| !pair.is_quote() && pair.close == typed);

        // Overtype: the character we would insert is already at the caret, so
        // step over it. This is what closes `"|"` and `(|)` cleanly and lets
        // three quotes walk out of a raw string.
        if next == Some(typed) && (typed_is_quote || typed_is_closer) {
            return AutoPairAction::Skip { caret: caret + 1 };
        }

        let Some(pair) = self.pair_for(typed) else {
            return AutoPairAction::PassThrough;
        };
        let context = self.context_at(text, caret);
        if !should_close(&context, pair, prev, next) {
            return AutoPairAction::PassThrough;
        }
        let inserted = format!("{}{}", pair.open, pair.close);
        AutoPairAction::Edit(AutoPairEdit {
            range: caret..caret,
            text: inserted,
            caret: caret + 1,
        })
    }

    /// Decide what Backspace should do at `caret`.
    ///
    /// Between an empty pair (`(|)`, `"|"`) both characters are deleted as one
    /// edit; anywhere else the editor deletes normally.
    pub fn plan_backspace(&self, text: &str, caret: usize) -> AutoPairAction {
        let len = text.chars().count();
        let caret = caret.min(len);
        let Some(next) = char_at(text, caret) else {
            return AutoPairAction::PassThrough;
        };
        let Some(prev) = caret.checked_sub(1).and_then(|index| char_at(text, index)) else {
            return AutoPairAction::PassThrough;
        };
        match self.pair_for(prev) {
            Some(pair) if pair.close == next => AutoPairAction::Edit(AutoPairEdit {
                range: caret - 1..caret + 1,
                text: String::new(),
                caret: caret - 1,
            }),
            _ => AutoPairAction::PassThrough,
        }
    }
}

/// Decide whether `pair` may be auto-closed at a caret with the given
/// context, previous character and next character.
fn should_close(context: &Context, pair: Pair, prev: Option<char>, next: Option<char>) -> bool {
    if context.in_comment() {
        return false;
    }
    if pair.is_quote() {
        // Inside a string a quote either closes it or is literal text; the
        // editor inserts exactly one character, never a new pair.
        if context.in_string() {
            return false;
        }
        // `don't`, `5"`: a quote glued to a word is an apostrophe or inches.
        if prev.is_some_and(is_word_char) {
            return false;
        }
        // `"foo` would become `""foo`; never swallow the word that follows.
        if next.is_some_and(|ch| ch.is_alphanumeric()) {
            return false;
        }
        true
    } else {
        context.is_code()
    }
}

/// Letters, digits and underscore: the characters a quote can stick to
/// without starting a string.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The character at character offset `index`.
fn char_at(text: &str, index: usize) -> Option<char> {
    text.chars().nth(index)
}

/// Byte offset of a character offset, clamped to the end of `text`.
fn byte_index(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// True when `rest` starts with three copies of `quote`.
fn opens_triple(rest: &str, quote: char) -> bool {
    let mut chars = rest.chars();
    (0..3).all(|_| chars.next() == Some(quote))
}

/// Lexical context at `caret` (a character offset) for `syntax`.
///
/// The scan only looks backwards from the caret; text after it is ignored.
/// Offsets past the end are clamped, and any malformed input (unclosed
/// string, unclosed comment, stray backslash) is classified rather than
/// rejected.
pub fn context_at(text: &str, caret: usize, syntax: &Syntax) -> Context {
    let byte = byte_index(text, caret);
    scan_context(&text[..byte], syntax)
}

/// Scanner state carried across the text before the caret.
#[derive(Clone, Copy)]
enum Scan {
    Code,
    LineComment,
    BlockComment { depth: usize },
    Str { quote: char, triple: bool },
}

/// Classify the end of `prefix`.
fn scan_context(prefix: &str, syntax: &Syntax) -> Context {
    let mut state = Scan::Code;
    let mut pos = 0;
    while pos < prefix.len() {
        let rest = &prefix[pos..];
        match state {
            Scan::Code => {
                if let Some(marker) = syntax.line_comment {
                    if rest.starts_with(marker) {
                        state = Scan::LineComment;
                        pos += marker.len();
                        continue;
                    }
                }
                if let Some((open, _)) = syntax.block_comment {
                    if rest.starts_with(open) {
                        state = Scan::BlockComment { depth: 1 };
                        pos += open.len();
                        continue;
                    }
                }
                let ch = rest.chars().next().unwrap();
                if syntax.quote_chars.contains(&ch) {
                    if syntax.triple_quotes && opens_triple(rest, ch) {
                        state = Scan::Str { quote: ch, triple: true };
                        pos += 3 * ch.len_utf8();
                        continue;
                    }
                    state = Scan::Str { quote: ch, triple: false };
                }
                pos += ch.len_utf8();
            }
            Scan::LineComment => {
                let ch = rest.chars().next().unwrap();
                if ch == '\n' {
                    state = Scan::Code;
                }
                pos += ch.len_utf8();
            }
            Scan::BlockComment { depth } => {
                if let Some((open, close)) = syntax.block_comment {
                    if rest.starts_with(close) {
                        state = if depth == 1 {
                            Scan::Code
                        } else {
                            Scan::BlockComment { depth: depth - 1 }
                        };
                        pos += close.len();
                        continue;
                    }
                    if syntax.nested_block_comments && rest.starts_with(open) {
                        state = Scan::BlockComment { depth: depth + 1 };
                        pos += open.len();
                        continue;
                    }
                }
                pos += rest.chars().next().unwrap().len_utf8();
            }
            Scan::Str { quote, triple } => {
                let ch = rest.chars().next().unwrap();
                // Escapes only apply to ordinary strings; a raw string keeps
                // every backslash literally.
                if !triple && syntax.backslash_escapes && ch == '\\' {
                    pos += ch.len_utf8();
                    if pos < prefix.len() {
                        pos += prefix[pos..].chars().next().unwrap().len_utf8();
                    }
                    continue;
                }
                if ch == quote {
                    if triple {
                        if opens_triple(rest, quote) {
                            state = Scan::Code;
                            pos += 3 * quote.len_utf8();
                            continue;
                        }
                    } else {
                        state = Scan::Code;
                        pos += ch.len_utf8();
                        continue;
                    }
                }
                if ch == '\n' && !triple && syntax.strings_end_at_newline {
                    // Malformed single-line string: recover so the rest of the
                    // file is classified as code again.
                    state = Scan::Code;
                }
                pos += ch.len_utf8();
            }
        }
    }
    match state {
        Scan::Code => Context::default(),
        Scan::LineComment => Context {
            in_line_comment: true,
            ..Context::default()
        },
        Scan::BlockComment { .. } => Context {
            in_block_comment: true,
            ..Context::default()
        },
        Scan::Str { quote, triple } => Context {
            string_quote: Some(quote),
            triple_quoted: triple,
            ..Context::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Split a sample on `|`, returning the text without the marker and the
    /// caret offset it marked. Samples must contain exactly one marker and no
    /// literal `|`.
    fn marked(sample: &str) -> (String, usize) {
        let caret = sample
            .chars()
            .position(|ch| ch == '|')
            .expect("sample needs one | caret marker");
        let text = sample.chars().filter(|ch| *ch != '|').collect();
        (text, caret)
    }

    /// Apply an edit to `text`, returning the new text and caret.
    fn apply(text: &str, edit: &AutoPairEdit) -> (String, usize) {
        let start = byte_index(text, edit.range.start);
        let end = byte_index(text, edit.range.end);
        let mut out = String::with_capacity(text.len() + edit.text.len());
        out.push_str(&text[..start]);
        out.push_str(&edit.text);
        out.push_str(&text[end..]);
        (out, edit.caret)
    }

    /// Type one character the way an editor would: apply the model's action,
    /// or insert the character on `PassThrough`.
    fn type_char(app: &AutoPair, text: &str, caret: usize, typed: char) -> (String, usize) {
        match app.plan(text, Selection::caret(caret), typed) {
            AutoPairAction::Edit(edit) => apply(text, &edit),
            AutoPairAction::Skip { caret } => (text.to_string(), caret),
            AutoPairAction::PassThrough => {
                let byte = byte_index(text, caret);
                let mut out = String::with_capacity(text.len() + typed.len_utf8());
                out.push_str(&text[..byte]);
                out.push(typed);
                out.push_str(&text[byte..]);
                (out, caret + 1)
            }
        }
    }

    /// Type into a `|`-marked sample, returning text and caret.
    fn type_marked(app: &AutoPair, sample: &str, typed: char) -> (String, usize) {
        let (text, caret) = marked(sample);
        type_char(app, &text, caret, typed)
    }

    /// Type into a `|`-marked sample, returning only the resulting text.
    fn type_text(app: &AutoPair, sample: &str, typed: char) -> String {
        type_marked(app, sample, typed).0
    }

    // ---------------------------------------------------------------- brackets

    #[test]
    fn bracket_in_code_inserts_pair_and_places_caret_inside() {
        let app = AutoPair::java();
        assert_eq!(
            type_marked(&app, "int x = |", '('),
            ("int x = ()".to_string(), 9)
        );
        assert_eq!(type_marked(&app, "call|", '{'), ("call{}".to_string(), 5));
        assert_eq!(type_marked(&app, "a|", '['), ("a[]".to_string(), 2));
    }

    #[test]
    fn bracket_in_empty_buffer_inserts_pair() {
        let app = AutoPair::java();
        assert_eq!(type_char(&app, "", 0, '('), ("()".to_string(), 1));
    }

    #[test]
    fn bracket_inside_double_quoted_string_is_literal() {
        let app = AutoPair::java();
        assert_eq!(
            type_marked(&app, "String s = \"ab|c\";", '('),
            ("String s = \"ab(c\";".to_string(), 15)
        );
    }

    #[test]
    fn bracket_inside_char_literal_is_literal() {
        let app = AutoPair::java();
        assert_eq!(type_text(&app, "char c = '|';", '('), "char c = '(';");
    }

    #[test]
    fn bracket_inside_line_comment_is_literal() {
        let app = AutoPair::java();
        assert_eq!(type_text(&app, "// note |", '('), "// note (");
    }

    #[test]
    fn bracket_inside_block_comment_is_literal() {
        let app = AutoPair::java();
        assert_eq!(type_text(&app, "/* a| */", '('), "/* a( */");
    }

    #[test]
    fn bracket_after_line_comment_newline_is_code_again() {
        let app = AutoPair::java();
        assert_eq!(type_text(&app, "// x\n|", '('), "// x\n()");
    }

    #[test]
    fn nested_kotlin_block_comment_stays_a_comment() {
        let app = AutoPair::kotlin();
        // Java would end the comment at the first `*/`; Kotlin nests.
        assert_eq!(type_text(&app, "/* a /* b */ |", '('), "/* a /* b */ (");
        let java = AutoPair::java();
        assert_eq!(type_text(&java, "/* a /* b */ |", '('), "/* a /* b */ ()");
    }

    #[test]
    fn closing_bracket_steps_over_existing_closer() {
        let app = AutoPair::java();
        assert_eq!(type_marked(&app, "foo(|)", ')'), ("foo()".to_string(), 5));
        assert_eq!(type_marked(&app, "a[|]", ']'), ("a[]".to_string(), 3));
    }

    #[test]
    fn closing_bracket_without_existing_closer_is_plain() {
        let app = AutoPair::java();
        assert_eq!(type_marked(&app, "foo(|", ')'), ("foo()".to_string(), 5));
    }

    // ------------------------------------------------------------------ quotes

    #[test]
    fn double_quote_after_assignment_inserts_pair() {
        let app = AutoPair::kotlin();
        assert_eq!(
            type_marked(&app, "val s = |", '"'),
            ("val s = \"\"".to_string(), 9)
        );
    }

    #[test]
    fn apostrophe_after_word_is_literal() {
        let app = AutoPair::kotlin();
        assert_eq!(type_marked(&app, "don|", '\''), ("don'".to_string(), 4));
        assert_eq!(type_text(&app, "rock |", '\''), "rock ''");
    }

    #[test]
    fn quote_before_word_is_literal() {
        let app = AutoPair::java();
        assert_eq!(type_marked(&app, "|foo", '"'), ("\"foo".to_string(), 1));
    }

    #[test]
    fn quote_inside_string_is_literal() {
        let app = AutoPair::java();
        assert_eq!(
            type_marked(&app, "\"a|b\"", '"'),
            ("\"a\"b\"".to_string(), 3)
        );
    }

    #[test]
    fn quote_before_closing_quote_steps_over_it() {
        let app = AutoPair::java();
        assert_eq!(type_marked(&app, "\"|\"", '"'), ("\"\"".to_string(), 2));
    }

    #[test]
    fn quote_inside_comment_is_literal() {
        let app = AutoPair::java();
        assert_eq!(type_marked(&app, "// |", '"'), ("// \"".to_string(), 4));
    }

    #[test]
    fn escaped_quote_keeps_the_string_open() {
        let app = AutoPair::java();
        // Text is `"a\"b"`; the escape must not be mistaken for a close.
        assert_eq!(
            type_text(&app, "\"a\\\"|b\"", '('),
            "\"a\\\"(b\""
        );
    }

    #[test]
    fn kotlin_raw_string_hides_brackets_and_escapes() {
        let app = AutoPair::kotlin();
        assert_eq!(type_text(&app, "\"\"\"a|b\"\"\"", '('), "\"\"\"a(b\"\"\"");
        // Backslash is literal in a raw string, so the quote after it closes.
        assert_eq!(
            type_text(&app, "\"\"\"a\\|", '('),
            "\"\"\"a\\("
        );
    }

    #[test]
    fn typing_quote_in_raw_string_steps_over_existing_quote() {
        let app = AutoPair::kotlin();
        // Three quotes typed at the end walk out of `"""…"""` one at a time.
        let mut text = "\"\"\"abc\"\"\"".to_string();
        let mut caret = 6;
        for _ in 0..3 {
            let (next_text, next_caret) = type_char(&app, &text, caret, '"');
            text = next_text;
            caret = next_caret;
        }
        assert_eq!((text, caret), ("\"\"\"abc\"\"\"".to_string(), 9));
    }

    // --------------------------------------------------------------- selection

    #[test]
    fn selection_is_wrapped_in_brackets() {
        let app = AutoPair::java();
        let action = app.plan("foo bar", Selection::range(4, 7), '(');
        assert_eq!(
            action,
            AutoPairAction::Edit(AutoPairEdit {
                range: 4..7,
                text: "(bar)".to_string(),
                caret: 9,
            })
        );
    }

    #[test]
    fn selection_is_wrapped_in_quotes() {
        let app = AutoPair::java();
        let action = app.plan("foo", Selection::range(0, 3), '"');
        assert_eq!(
            action,
            AutoPairAction::Edit(AutoPairEdit {
                range: 0..3,
                text: "\"foo\"".to_string(),
                caret: 5,
            })
        );
    }

    #[test]
    fn reversed_selection_wraps_the_same_range() {
        let app = AutoPair::java();
        assert_eq!(
            app.plan("foo", Selection::range(3, 0), '('),
            app.plan("foo", Selection::range(0, 3), '(')
        );
    }

    #[test]
    fn selection_with_a_closer_passes_through() {
        let app = AutoPair::java();
        assert_eq!(
            app.plan("foo", Selection::range(0, 3), ')'),
            AutoPairAction::PassThrough
        );
    }

    #[test]
    fn unicode_selection_is_wrapped_by_character_offset() {
        let app = AutoPair::java();
        let action = app.plan("😀 hi", Selection::range(0, 1), '"');
        let AutoPairAction::Edit(edit) = action else {
            panic!("expected an edit");
        };
        assert_eq!(edit, AutoPairEdit {
            range: 0..1,
            text: "\"😀\"".to_string(),
            caret: 3,
        });
    }

    // --------------------------------------------------------------- backspace

    #[test]
    fn backspace_between_brackets_deletes_both() {
        let app = AutoPair::java();
        let action = app.plan_backspace("a()", 2);
        let AutoPairAction::Edit(edit) = action else {
            panic!("expected an edit");
        };
        assert_eq!(edit.range, 1..3);
        assert_eq!(apply("a()", &edit), ("a".to_string(), 1));
    }

    #[test]
    fn backspace_between_quotes_deletes_both() {
        let app = AutoPair::java();
        let action = app.plan_backspace("\"\"", 1);
        let AutoPairAction::Edit(edit) = action else {
            panic!("expected an edit");
        };
        assert_eq!(apply("\"\"", &edit), (String::new(), 0));
    }

    #[test]
    fn backspace_between_mismatched_characters_is_plain() {
        let app = AutoPair::java();
        assert_eq!(app.plan_backspace("(]", 1), AutoPairAction::PassThrough);
    }

    #[test]
    fn backspace_outside_a_pair_is_plain() {
        let app = AutoPair::java();
        assert_eq!(app.plan_backspace("ab", 1), AutoPairAction::PassThrough);
        assert_eq!(app.plan_backspace("ab", 0), AutoPairAction::PassThrough);
        assert_eq!(app.plan_backspace("ab", 2), AutoPairAction::PassThrough);
    }

    // ----------------------------------------------------------------- context

    #[test]
    fn context_boundaries_around_a_string() {
        let syntax = Syntax::java();
        let text = "a \"b\" c";
        assert!(context_at(text, 2, &syntax).is_code());
        assert!(context_at(text, 3, &syntax).in_string());
        assert!(context_at(text, 4, &syntax).in_string());
        assert!(context_at(text, 5, &syntax).is_code());
        assert!(context_at(text, 7, &syntax).is_code());
    }

    #[test]
    fn triple_quote_context_is_reported() {
        let syntax = Syntax::kotlin();
        let context = context_at("\"\"\"abc", 5, &syntax);
        assert_eq!(context.string_quote, Some('"'));
        assert!(context.triple_quoted);
        assert!(context.in_string());

        let single = context_at("\"abc", 3, &syntax);
        assert_eq!(single.string_quote, Some('"'));
        assert!(!single.triple_quoted);
    }

    #[test]
    fn xml_attribute_quote_steps_over() {
        let app = AutoPair::xml();
        assert_eq!(
            type_marked(&app, "<item name=\"|\">", '"'),
            ("<item name=\"\">".to_string(), 13)
        );
    }

    #[test]
    fn xml_attribute_value_opens_a_pair_after_equals() {
        let app = AutoPair::xml();
        assert_eq!(
            type_text(&app, "<item name=|>", '"'),
            "<item name=\"\">"
        );
    }

    #[test]
    fn xml_comment_hides_pairs() {
        let app = AutoPair::xml();
        assert_eq!(type_text(&app, "<!-- note |-->", '('), "<!-- note (-->");
    }

    #[test]
    fn xml_strings_may_span_lines() {
        let syntax = Syntax::xml();
        let text = "<a b=\"one\ntwo\">";
        // Inside the attribute value across the line break.
        assert!(context_at(text, 12, &syntax).in_string());
    }

    #[test]
    fn unclosed_string_recovers_at_newline() {
        let app = AutoPair::java();
        assert_eq!(type_text(&app, "\"abc\nint x|", '('), "\"abc\nint x()");
    }

    #[test]
    fn unclosed_block_comment_stays_a_comment() {
        let app = AutoPair::java();
        assert_eq!(type_text(&app, "/* note|", '('), "/* note(");
    }

    #[test]
    fn stray_backslash_at_end_never_panics() {
        let app = AutoPair::java();
        assert_eq!(type_text(&app, "\"abc\\|", '('), "\"abc\\(");
    }

    // ------------------------------------------------------------------- misc

    #[test]
    fn caret_past_end_is_clamped() {
        let app = AutoPair::java();
        assert_eq!(type_char(&app, "x", 99, '('), ("x()".to_string(), 2));
    }

    #[test]
    fn unicode_offsets_are_character_based() {
        let app = AutoPair::java();
        assert_eq!(type_char(&app, "😀 ", 2, '('), ("😀 ()".to_string(), 3));
    }

    #[test]
    fn custom_pair_table_replaces_defaults() {
        let app = AutoPair::java().with_pairs(vec![Pair::new('<', '>')]);
        assert!(app.has_pair('<'));
        assert!(!app.has_pair('"'));
        assert_eq!(type_text(&app, "List<|", '<'), "List<<>");
        assert_eq!(type_text(&app, "|", '"'), "\"");
        assert_eq!(app.pair_for('<'), Some(Pair::new('<', '>')));
    }

    #[test]
    fn edit_new_len_tracks_replacement_length() {
        let wrap = AutoPairEdit {
            range: 4..7,
            text: "(bar)".to_string(),
            caret: 9,
        };
        assert_eq!(wrap.new_len(7), 9);
        let delete = AutoPairEdit {
            range: 1..3,
            text: String::new(),
            caret: 1,
        };
        assert_eq!(delete.new_len(3), 1);
    }

    #[test]
    fn action_accessors() {
        let edit = AutoPairAction::Edit(AutoPairEdit {
            range: 0..0,
            text: "()".to_string(),
            caret: 1,
        });
        assert!(edit.is_edit());
        assert_eq!(edit.caret(), Some(1));
        assert_eq!(AutoPairAction::Skip { caret: 4 }.caret(), Some(4));
        assert_eq!(AutoPairAction::PassThrough.caret(), None);
        assert!(!AutoPairAction::PassThrough.is_edit());
    }

    #[test]
    fn malformed_input_never_panics() {
        let app = AutoPair::kotlin();
        let samples = [
            "",
            "\"",
            "'",
            "/*",
            "//",
            "\\",
            "\"\"\"",
            "(",
            ")",
            "😀\"('",
            "/* /* */",
            "<",
        ];
        for sample in samples {
            let len = sample.chars().count();
            for caret in 0..=len + 2 {
                for typed in ['(', ')', '[', ']', '{', '}', '"', '\'', 'x', '😀'] {
                    let _ = app.plan(sample, Selection::caret(caret), typed);
                    let _ = app.plan(sample, Selection::range(caret, 0), typed);
                    let _ = app.plan(sample, Selection::range(0, caret), typed);
                    let _ = app.plan_backspace(sample, caret);
                }
            }
        }
    }
}
