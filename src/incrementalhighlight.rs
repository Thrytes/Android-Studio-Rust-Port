//! Incremental syntax highlighting model (catalog RS-021).
//!
//! The editor keeps one [`Highlighter`] per document. The text is split into
//! lines and each line is lexed by a small state machine. The state at a line
//! boundary ([`LexState`]) carries everything that can continue across lines:
//! an open block comment (with its nesting depth for Kotlin), a Kotlin raw
//! string or Java text block, an XML comment, a CDATA section, or an unfinished
//! XML tag.
//!
//! That property is what makes updates incremental. After [`Highlighter::set_text`]
//! the unchanged prefix keeps its cached tokens, the changed middle is lexed
//! again, and the unchanged suffix is reused as soon as the state entering it
//! matches the cached state. Editing one line near the top of a large file
//! therefore re-lexes only the few lines whose highlighting can actually change,
//! never the whole document.
//!
//! Offsets in [`Token`] are character offsets (Unicode scalar values), not
//! bytes, matching the rest of the IDE's document model. Lines are split on
//! `\n`; a trailing `\r` from Windows line endings is dropped before lexing, so
//! the model is line-ending independent.
//!
//! Supported languages: Java, Kotlin, XML and plain text.

/// A language the highlighter can lex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Java,
    Kotlin,
    Xml,
    Plain,
}

/// What a token is, so the UI can choose a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// A language keyword, including `true`, `false` and `null`.
    Keyword,
    /// A name that is not a keyword.
    Identifier,
    /// A numeric literal with its radix prefix, separators and suffix.
    Number,
    /// A string or raw string fragment, including its quotes.
    String,
    /// A character literal fragment, including its quotes.
    Char,
    /// A line, block, XML or documentation comment fragment.
    Comment,
    /// An annotation such as `@Override`.
    Annotation,
    /// An XML element name.
    Tag,
    /// An XML attribute name.
    Attribute,
    /// An XML entity reference such as `&amp;`.
    Entity,
    /// Any other single character: brackets, operators, `=`, quotes of XML
    /// attributes are folded into the surrounding token, and so on.
    Punctuation,
}

/// One highlighted span inside a line.
///
/// `start` and `end` are half-open character offsets within the line, in
/// ascending order (`start <= end`). Tokens never overlap and are stored in
/// order; whitespace between tokens is simply not covered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

impl Token {
    /// Build a token. Callers that build tokens from a lexer position always
    /// pass `start <= end`; the constructor keeps the values as given.
    pub fn new(start: usize, end: usize, kind: TokenKind) -> Self {
        Self { start, end, kind }
    }

    /// Number of characters covered.
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether the token covers no characters.
    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }

    /// The text this token covers in `line`.
    ///
    /// Character offsets are converted back to byte offsets, so this is safe
    /// for multi-byte text. An out-of-range token clamps to the line's end.
    pub fn slice<'a>(&self, line: &'a str) -> &'a str {
        let start = byte_index(line, self.start);
        let end = byte_index(line, self.end);
        &line[start..end]
    }
}

/// The lexer state at a line boundary.
///
/// Opaque on purpose: callers only need to compare states (or ask whether a
/// line starts fresh) and should not depend on the internal encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LexState {
    mode: Mode,
    /// Block-comment nesting depth, or the XML "tag name seen" flag.
    depth: u8,
    /// XML: whether the element name of the open tag has been emitted.
    flag: bool,
}

impl LexState {
    /// The state at the start of a document: nothing is open.
    pub fn is_initial(&self) -> bool {
        *self == LexState::default()
    }

    /// Whether the line starts inside a multi-line comment, string or tag.
    pub fn is_continued(&self) -> bool {
        self.mode != Mode::Normal
    }
}

/// Cross-line lexer modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Normal,
    BlockComment,
    RawString,
    XmlTag,
    XmlComment,
    XmlCdata,
}

/// What the last update did, for tests and diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpdateStats {
    /// Lines that were lexed during the last update.
    pub lines_lexed: usize,
    /// Lines whose cached tokens were reused during the last update.
    pub lines_reused: usize,
    /// Total lines in the document after the update.
    pub lines_total: usize,
    /// Total tokens in the document after the update.
    pub tokens_total: usize,
}

/// Cached lexing result for one line.
#[derive(Debug, Clone)]
struct LineCache {
    text: String,
    start_state: LexState,
    end_state: LexState,
    tokens: Vec<Token>,
}

/// Incremental highlighter for one document.
///
/// In the editor it is used like this:
///
/// ```text
/// let mut highlighter = Highlighter::from_text(Language::Java, "int x = 1;");
/// assert_eq!(highlighter.tokens_for_line(0)[0].kind, TokenKind::Keyword);
/// highlighter.set_text("int y = 2;");
/// assert_eq!(highlighter.tokens_for_line(0)[1].kind, TokenKind::Identifier);
/// ```
#[derive(Debug, Clone)]
pub struct Highlighter {
    language: Language,
    lines: Vec<LineCache>,
    stats: UpdateStats,
}

impl Default for Highlighter {
    fn default() -> Self {
        Self::new(Language::Plain)
    }
}

impl Highlighter {
    /// An empty highlighter. Until text is supplied it has zero lines.
    pub fn new(language: Language) -> Self {
        Self {
            language,
            lines: Vec::new(),
            stats: UpdateStats::default(),
        }
    }

    /// Build a highlighter and lex `text` in one call.
    pub fn from_text(language: Language, text: &str) -> Self {
        let mut highlighter = Self::new(language);
        highlighter.set_text(text);
        highlighter
    }

    /// The language currently being lexed.
    pub fn language(&self) -> Language {
        self.language
    }

    /// Statistics from the most recent update.
    pub fn stats(&self) -> UpdateStats {
        self.stats
    }

    /// Number of lines. An empty document that has been set has one empty line,
    /// matching `"".split('\n')` and editor line numbering.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Text of one line (without its newline, and without a trailing `\r`).
    pub fn line(&self, index: usize) -> Option<&str> {
        self.lines.get(index).map(|line| line.text.as_str())
    }

    /// Reconstructed document text, joined with `\n`.
    ///
    /// Windows line endings are normalised, so this can differ from the text
    /// passed to [`set_text`] only in `\r\n` versus `\n`.
    pub fn text(&self) -> String {
        let parts: Vec<&str> = self.lines.iter().map(|line| line.text.as_str()).collect();
        parts.join("\n")
    }

    /// Tokens of one line, or an empty slice when the index is out of range.
    pub fn tokens_for_line(&self, index: usize) -> &[Token] {
        self.lines
            .get(index)
            .map(|line| line.tokens.as_slice())
            .unwrap_or(&[])
    }

    /// State at the start of a line, or `None` when the index is out of range.
    pub fn start_state(&self, index: usize) -> Option<LexState> {
        self.lines.get(index).map(|line| line.start_state)
    }

    /// State after the last line (the start state of a line appended next).
    pub fn end_state(&self) -> LexState {
        self.lines
            .last()
            .map(|line| line.end_state)
            .unwrap_or_default()
    }

    /// Every token in the document as `(line index, token)`.
    pub fn tokens(&self) -> impl Iterator<Item = (usize, &Token)> + '_ {
        self.lines
            .iter()
            .enumerate()
            .flat_map(|(index, line)| line.tokens.iter().map(move |token| (index, token)))
    }

    /// Switch language, re-lexing every cached line.
    ///
    /// Returns the latest statistics. Switching to the current language is a
    /// no-op that returns the previous statistics unchanged.
    pub fn set_language(&mut self, language: Language) -> UpdateStats {
        if language == self.language {
            return self.stats;
        }
        self.language = language;
        let mut state = LexState::default();
        let mut tokens_total = 0;
        for line in &mut self.lines {
            let (tokens, end_state) = lex_line(language, &line.text, state);
            tokens_total += tokens.len();
            line.tokens = tokens;
            line.start_state = state;
            line.end_state = end_state;
            state = end_state;
        }
        self.stats = UpdateStats {
            lines_lexed: self.lines.len(),
            lines_reused: 0,
            lines_total: self.lines.len(),
            tokens_total,
        };
        self.stats
    }

    /// Replace the document text, re-lexing only the lines that can change.
    ///
    /// The unchanged prefix and suffix are detected line by line. The middle is
    /// lexed from the cached state of the line before it; the suffix is reused
    /// when the state entering it is unchanged. Statistics report how much work
    /// the update actually did.
    pub fn set_text(&mut self, text: &str) -> UpdateStats {
        let new_lines = split_lines(text);
        let old_len = self.lines.len();
        let new_len = new_lines.len();

        // Common prefix: these lines are byte-identical and keep their tokens.
        let mut prefix = 0;
        while prefix < old_len
            && prefix < new_len
            && self.lines[prefix].text == new_lines[prefix]
        {
            prefix += 1;
        }

        // Common suffix: identical lines at the end, bounded so it cannot
        // overlap the prefix.
        let mut suffix = 0;
        while suffix < old_len - prefix
            && suffix < new_len - prefix
            && self.lines[old_len - 1 - suffix].text == new_lines[new_len - 1 - suffix]
        {
            suffix += 1;
        }

        let mut state = if prefix == 0 {
            LexState::default()
        } else {
            self.lines[prefix - 1].end_state
        };

        let mut merged: Vec<LineCache> = Vec::with_capacity(new_len);
        merged.extend(self.lines[..prefix].iter().cloned());

        let middle_end = new_len - suffix;
        let mut lexed = 0usize;
        for line_text in &new_lines[prefix..middle_end] {
            let (tokens, end_state) = lex_line(self.language, line_text, state);
            merged.push(LineCache {
                text: line_text.clone(),
                start_state: state,
                end_state,
                tokens,
            });
            state = end_state;
            lexed += 1;
        }

        let old_suffix_start = old_len - suffix;
        let reuse_suffix = suffix > 0 && state == self.lines[old_suffix_start].start_state;
        if reuse_suffix {
            merged.extend(self.lines[old_suffix_start..].iter().cloned());
        } else {
            for line_text in &new_lines[middle_end..] {
                let (tokens, end_state) = lex_line(self.language, line_text, state);
                merged.push(LineCache {
                    text: line_text.clone(),
                    start_state: state,
                    end_state,
                    tokens,
                });
                state = end_state;
                lexed += 1;
            }
        }

        debug_assert_eq!(merged.len(), new_len);
        self.lines = merged;
        let tokens_total = self.lines.iter().map(|line| line.tokens.len()).sum();
        self.stats = UpdateStats {
            lines_lexed: lexed,
            lines_reused: new_len.saturating_sub(lexed),
            lines_total: new_len,
            tokens_total,
        };
        self.stats
    }
}

/// Split into lines on `\n`, dropping a trailing `\r` from each line so the
/// lexer sees the same text on Windows and Unix.
fn split_lines(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect()
}

/// Byte offset of a character offset in `line`, clamped to the line length.
fn byte_index(line: &str, char_index: usize) -> usize {
    line.char_indices()
        .nth(char_index)
        .map(|(byte, _)| byte)
        .unwrap_or(line.len())
}

/// Lex one line starting in `start` and return its tokens plus the state left
/// at the end of the line.
fn lex_line(language: Language, line: &str, start: LexState) -> (Vec<Token>, LexState) {
    let chars: Vec<char> = line.chars().collect();
    let mut lexer = Lexer {
        language,
        chars: &chars,
        i: 0,
        tokens: Vec::new(),
    };
    let end = match language {
        Language::Java | Language::Kotlin => lexer.lex_code(start),
        Language::Xml => lexer.lex_xml(start),
        Language::Plain => {
            lexer.i = chars.len();
            start
        }
    };
    (lexer.tokens, end)
}

/// Character-level scanner shared by all languages.
struct Lexer<'a> {
    language: Language,
    chars: &'a [char],
    i: usize,
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    fn len(&self) -> usize {
        self.chars.len()
    }

    /// Whether the input at the cursor starts with `pattern` (ASCII/charwise).
    fn looking_at(&self, pattern: &str) -> bool {
        let mut j = self.i;
        for wanted in pattern.chars() {
            match self.chars.get(j) {
                Some(actual) if *actual == wanted => j += 1,
                _ => return false,
            }
        }
        true
    }

    /// Consume up to and including `end`. Returns whether it was found.
    fn scan_until(&mut self, end: &str) -> bool {
        while self.i < self.len() {
            if self.looking_at(end) {
                self.i += end.chars().count();
                return true;
            }
            self.i += 1;
        }
        false
    }

    fn push(&mut self, start: usize, kind: TokenKind) {
        if self.i > start {
            self.tokens.push(Token::new(start, self.i, kind));
        }
    }

    // ----- Java / Kotlin -------------------------------------------------

    fn lex_code(&mut self, mut state: LexState) -> LexState {
        while self.i < self.len() {
            match state.mode {
                Mode::BlockComment => {
                    let start = self.i;
                    self.scan_block_comment(&mut state);
                    self.push(start, TokenKind::Comment);
                }
                Mode::RawString => {
                    let start = self.i;
                    self.scan_raw_string(&mut state);
                    self.push(start, TokenKind::String);
                }
                _ => {
                    state.mode = Mode::Normal;
                    self.lex_code_normal(&mut state);
                }
            }
        }
        state
    }

    /// Scan the rest of a block comment. Kotlin block comments nest; Java ones
    /// do not. The depth saturates so malformed input cannot overflow.
    fn scan_block_comment(&mut self, state: &mut LexState) {
        let nested = self.language == Language::Kotlin;
        while self.i < self.len() {
            if nested && self.looking_at("/*") {
                state.depth = state.depth.saturating_add(1);
                self.i += 2;
            } else if self.looking_at("*/") {
                state.depth = state.depth.saturating_sub(1);
                self.i += 2;
                if state.depth == 0 {
                    state.mode = Mode::Normal;
                    return;
                }
            } else {
                self.i += 1;
            }
        }
    }

    /// Scan the rest of a triple-quoted string (`"""`). Used for Kotlin raw
    /// strings and Java text blocks, which may both span lines.
    fn scan_raw_string(&mut self, state: &mut LexState) {
        while self.i < self.len() {
            if self.looking_at("\"\"\"") {
                self.i += 3;
                state.mode = Mode::Normal;
                return;
            }
            self.i += 1;
        }
    }

    fn lex_code_normal(&mut self, state: &mut LexState) {
        let c = self.chars[self.i];

        if c.is_whitespace() {
            self.i += 1;
            return;
        }
        // Line comment: runs to the end of the line.
        if self.looking_at("//") {
            let start = self.i;
            self.i = self.len();
            self.push(start, TokenKind::Comment);
            return;
        }
        // Block comment: may close on this line or continue.
        if self.looking_at("/*") {
            let start = self.i;
            self.i += 2;
            state.mode = Mode::BlockComment;
            state.depth = 1;
            self.scan_block_comment(state);
            self.push(start, TokenKind::Comment);
            return;
        }
        // Triple-quoted string.
        if self.looking_at("\"\"\"") {
            let start = self.i;
            self.i += 3;
            state.mode = Mode::RawString;
            self.scan_raw_string(state);
            self.push(start, TokenKind::String);
            return;
        }
        // Ordinary string literal, single line.
        if c == '"' {
            let start = self.i;
            self.i += 1;
            while self.i < self.len() && self.chars[self.i] != '"' {
                if self.chars[self.i] == '\\' && self.i + 1 < self.len() {
                    self.i += 2;
                } else {
                    self.i += 1;
                }
            }
            if self.i < self.len() {
                self.i += 1;
            }
            self.push(start, TokenKind::String);
            return;
        }
        // Character literal, single line.
        if c == '\'' {
            let start = self.i;
            self.i += 1;
            while self.i < self.len() && self.chars[self.i] != '\'' {
                if self.chars[self.i] == '\\' && self.i + 1 < self.len() {
                    self.i += 2;
                } else {
                    self.i += 1;
                }
            }
            if self.i < self.len() {
                self.i += 1;
            }
            self.push(start, TokenKind::Char);
            return;
        }
        // Annotation.
        if c == '@' {
            let start = self.i;
            self.i += 1;
            while self.i < self.len() && is_ident_continue(self.chars[self.i]) {
                self.i += 1;
            }
            self.push(start, TokenKind::Annotation);
            return;
        }
        // Number: digits, letters (radix prefixes and suffixes), `_`, and a
        // decimal point only when a digit follows it.
        if c.is_ascii_digit() {
            let start = self.i;
            self.i += 1;
            while self.i < self.len() {
                let ch = self.chars[self.i];
                if ch.is_ascii_alphanumeric() || ch == '_' {
                    self.i += 1;
                } else if ch == '.'
                    && self.i + 1 < self.len()
                    && self.chars[self.i + 1].is_ascii_digit()
                {
                    self.i += 1;
                } else {
                    break;
                }
            }
            self.push(start, TokenKind::Number);
            return;
        }
        // Identifier or keyword.
        if is_ident_start(c) {
            let start = self.i;
            while self.i < self.len() && is_ident_continue(self.chars[self.i]) {
                self.i += 1;
            }
            let word: String = self.chars[start..self.i].iter().collect();
            let kind = if is_keyword(self.language, &word) {
                TokenKind::Keyword
            } else {
                TokenKind::Identifier
            };
            self.push(start, kind);
            return;
        }
        // Anything else: one punctuation character.
        let start = self.i;
        self.i += 1;
        self.push(start, TokenKind::Punctuation);
    }

    // ----- XML ----------------------------------------------------------

    fn lex_xml(&mut self, mut state: LexState) -> LexState {
        while self.i < self.len() {
            match state.mode {
                Mode::XmlComment => {
                    let start = self.i;
                    if self.scan_until("-->") {
                        state.mode = Mode::Normal;
                    }
                    self.push(start, TokenKind::Comment);
                }
                Mode::XmlCdata => {
                    let start = self.i;
                    if self.scan_until("]]>") {
                        state.mode = Mode::Normal;
                    }
                    self.push(start, TokenKind::String);
                }
                Mode::XmlTag => self.lex_xml_tag(&mut state),
                _ => self.lex_xml_text(&mut state),
            }
        }
        state
    }

    fn lex_xml_text(&mut self, state: &mut LexState) {
        if self.looking_at("<!--") {
            let start = self.i;
            self.i += 4;
            state.mode = Mode::XmlComment;
            if self.scan_until("-->") {
                state.mode = Mode::Normal;
            }
            self.push(start, TokenKind::Comment);
        } else if self.looking_at("<![CDATA[") {
            let start = self.i;
            self.i += 9;
            state.mode = Mode::XmlCdata;
            if self.scan_until("]]>") {
                state.mode = Mode::Normal;
            }
            self.push(start, TokenKind::String);
        } else if self.chars[self.i] == '<' {
            let start = self.i;
            self.i += 1;
            state.mode = Mode::XmlTag;
            state.flag = false;
            self.push(start, TokenKind::Punctuation);
        } else if self.chars[self.i] == '&' {
            let start = self.i;
            self.i += 1;
            let name_start = self.i;
            while self.i < self.len()
                && (self.chars[self.i].is_alphanumeric() || self.chars[self.i] == '#')
            {
                self.i += 1;
            }
            if self.i > name_start && self.i < self.len() && self.chars[self.i] == ';' {
                self.i += 1;
                self.push(start, TokenKind::Entity);
            } else {
                // Malformed reference: consume only the `&`.
                self.i = start + 1;
            }
        } else {
            // Element content is not tokenised.
            self.i += 1;
        }
    }

    fn lex_xml_tag(&mut self, state: &mut LexState) {
        let c = self.chars[self.i];

        if c.is_whitespace() {
            self.i += 1;
            return;
        }
        if c == '>' {
            let start = self.i;
            self.i += 1;
            state.mode = Mode::Normal;
            state.flag = false;
            self.push(start, TokenKind::Punctuation);
            return;
        }
        if c == '/' || c == '=' || c == '?' || c == '!' {
            let start = self.i;
            self.i += 1;
            self.push(start, TokenKind::Punctuation);
            return;
        }
        // Attribute value.
        if c == '"' || c == '\'' {
            let quote = c;
            let start = self.i;
            self.i += 1;
            while self.i < self.len() && self.chars[self.i] != quote {
                self.i += 1;
            }
            if self.i < self.len() {
                self.i += 1;
            }
            self.push(start, TokenKind::String);
            return;
        }
        // Element name first, then attribute names.
        if is_xml_name_char(c) {
            let start = self.i;
            while self.i < self.len() && is_xml_name_char(self.chars[self.i]) {
                self.i += 1;
            }
            if state.flag {
                self.push(start, TokenKind::Attribute);
            } else {
                self.push(start, TokenKind::Tag);
                state.flag = true;
            }
            return;
        }
        // Unknown character inside a tag.
        let start = self.i;
        self.i += 1;
        self.push(start, TokenKind::Punctuation);
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn is_xml_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-' || c == ':' || c == '.'
}

const JAVA_KEYWORDS: &[&str] = &[
    "abstract", "assert", "boolean", "break", "byte", "case", "catch", "char", "class", "const",
    "continue", "default", "do", "double", "else", "enum", "extends", "final", "finally", "float",
    "for", "goto", "if", "implements", "import", "instanceof", "int", "interface", "long", "native",
    "new", "package", "private", "protected", "public", "return", "short", "static", "strictfp",
    "super", "switch", "synchronized", "this", "throw", "throws", "transient", "try", "void",
    "volatile", "while", "var", "record", "sealed", "permits", "yield", "true", "false", "null",
];

const KOTLIN_KEYWORDS: &[&str] = &[
    "as", "break", "class", "continue", "do", "else", "false", "for", "fun", "if", "in",
    "interface", "is", "null", "object", "package", "return", "super", "this", "throw", "true",
    "try", "typealias", "typeof", "val", "var", "when", "while", "by", "catch", "constructor",
    "delegate", "dynamic", "field", "file", "finally", "get", "import", "init", "param", "property",
    "receiver", "set", "setparam", "where", "actual", "abstract", "annotation", "companion",
    "const", "crossinline", "data", "enum", "expect", "external", "final", "infix", "inline",
    "inner", "internal", "lateinit", "noinline", "open", "operator", "out", "override", "private",
    "protected", "public", "reified", "sealed", "suspend", "tailrec", "vararg", "value", "it",
];

fn is_keyword(language: Language, word: &str) -> bool {
    match language {
        Language::Java => JAVA_KEYWORDS.contains(&word),
        Language::Kotlin => KOTLIN_KEYWORDS.contains(&word),
        Language::Xml | Language::Plain => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(highlighter: &Highlighter, line: usize) -> Vec<String> {
        let text = highlighter.line(line).unwrap_or("");
        highlighter
            .tokens_for_line(line)
            .iter()
            .map(|token| token.slice(text).to_string())
            .collect()
    }

    fn kinds(highlighter: &Highlighter, line: usize) -> Vec<TokenKind> {
        highlighter
            .tokens_for_line(line)
            .iter()
            .map(|token| token.kind)
            .collect()
    }

    /// Assert that the incremental result equals a fresh full lex, line by
    /// line, after every edit.
    fn assert_matches_fresh(highlighter: &Highlighter, language: Language, text: &str) {
        let fresh = Highlighter::from_text(language, text);
        assert_eq!(highlighter.line_count(), fresh.line_count(), "text: {text:?}");
        for index in 0..fresh.line_count() {
            assert_eq!(
                highlighter.tokens_for_line(index),
                fresh.tokens_for_line(index),
                "tokens on line {index} of {text:?}"
            );
            assert_eq!(
                highlighter.start_state(index),
                fresh.start_state(index),
                "state on line {index} of {text:?}"
            );
        }
    }

    #[test]
    fn java_line_tokens() {
        let highlighter = Highlighter::from_text(Language::Java, "public class Main { // hi");
        assert_eq!(
            texts(&highlighter, 0),
            vec!["public", "class", "Main", "{", "// hi"]
        );
        assert_eq!(
            kinds(&highlighter, 0),
            vec![
                TokenKind::Keyword,
                TokenKind::Keyword,
                TokenKind::Identifier,
                TokenKind::Punctuation,
                TokenKind::Comment,
            ]
        );
    }

    #[test]
    fn annotations_and_generics() {
        let highlighter =
            Highlighter::from_text(Language::Java, "@Override public void run() {}");
        assert_eq!(
            kinds(&highlighter, 0),
            vec![
                TokenKind::Annotation,
                TokenKind::Keyword,
                TokenKind::Keyword,
                TokenKind::Identifier,
                TokenKind::Punctuation,
                TokenKind::Punctuation,
                TokenKind::Punctuation,
                TokenKind::Punctuation,
            ]
        );
    }

    #[test]
    fn numbers_keep_separators_and_suffixes() {
        let highlighter =
            Highlighter::from_text(Language::Java, "int x = 0xFF_00; long y = 1_000L; double d = 3.14;");
        let numbers: Vec<String> = texts(&highlighter, 0)
            .into_iter()
            .filter(|text| text.starts_with(|c: char| c.is_ascii_digit()))
            .collect();
        assert_eq!(numbers, vec!["0xFF_00", "1_000L", "3.14"]);
    }

    #[test]
    fn block_comment_closes_and_code_continues() {
        let highlighter = Highlighter::from_text(Language::Java, "/* c */ int x;");
        assert_eq!(
            texts(&highlighter, 0),
            vec!["/* c */", "int", "x", ";"]
        );
    }

    #[test]
    fn kotlin_nested_block_comment_spans_lines() {
        let text = "/* outer\n   /* inner */\n   still */ val x = 1";
        let highlighter = Highlighter::from_text(Language::Kotlin, text);
        assert_eq!(highlighter.tokens_for_line(0)[0].kind, TokenKind::Comment);
        assert!(highlighter.start_state(1).unwrap().is_continued());
        assert!(highlighter.start_state(2).unwrap().is_continued());
        assert_eq!(
            texts(&highlighter, 2),
            vec!["   still */", "val", "x", "=", "1"]
        );
        assert!(!highlighter.end_state().is_continued());
    }

    #[test]
    fn java_block_comments_do_not_nest() {
        // The first `*/` closes a Java comment, so `b = 2` is ordinary code.
        let highlighter =
            Highlighter::from_text(Language::Java, "/* a /* b */ int c = 1;");
        assert_eq!(texts(&highlighter, 0)[0], "/* a /* b */");
        assert_eq!(texts(&highlighter, 0)[1], "int");
        assert!(!highlighter.end_state().is_continued());
    }

    #[test]
    fn kotlin_raw_string_spans_lines() {
        let text = "val s = \"\"\"\nhello \"world\"\n\"\"\"\nval n = 2";
        let highlighter = Highlighter::from_text(Language::Kotlin, text);
        assert_eq!(highlighter.tokens_for_line(0).last().unwrap().kind, TokenKind::String);
        assert!(highlighter.start_state(1).unwrap().is_continued());
        assert_eq!(texts(&highlighter, 1), vec!["hello \"world\""]);
        assert_eq!(texts(&highlighter, 2), vec!["\"\"\""]);
        assert_eq!(texts(&highlighter, 3), vec!["val", "n", "=", "2"]);
        assert!(!highlighter.end_state().is_continued());
    }

    #[test]
    fn java_text_block_spans_lines() {
        let text = "String s = \"\"\"\n  text\n  \"\"\";";
        let highlighter = Highlighter::from_text(Language::Java, text);
        assert!(highlighter.start_state(1).unwrap().is_continued());
        assert_eq!(texts(&highlighter, 2), vec!["  \"\"\"", ";"]);
    }

    #[test]
    fn ordinary_string_stops_at_line_end() {
        let highlighter = Highlighter::from_text(Language::Java, "\"unterminated\nint x = 1;");
        assert!(!highlighter.start_state(1).unwrap().is_continued());
        assert_eq!(texts(&highlighter, 1), vec!["int", "x", "=", "1", ";"]);
    }

    #[test]
    fn incremental_edit_reuses_the_suffix() {
        let lines: Vec<String> = (0..200).map(|i| format!("int value{i} = {i};")).collect();
        let mut highlighter = Highlighter::from_text(Language::Java, &lines.join("\n"));
        assert_eq!(highlighter.stats().lines_lexed, 200);

        let mut edited = lines.clone();
        edited[2] = "int changed = 42;".to_string();
        let text = edited.join("\n");
        let stats = highlighter.set_text(&text);

        assert_eq!(stats.lines_total, 200);
        assert_eq!(stats.lines_lexed, 1, "only the edited line changed");
        assert_eq!(stats.lines_reused, 199);
        assert_matches_fresh(&highlighter, Language::Java, &text);
    }

    #[test]
    fn opening_a_comment_relexes_the_tail() {
        let mut highlighter =
            Highlighter::from_text(Language::Java, "int a = 1;\nint b = 2;\nint c = 3;");
        let text = "int a = 1; /* open\nint b = 2;\nint c = 3;";
        let stats = highlighter.set_text(text);
        // The suffix text is unchanged but now starts inside a comment, so it
        // must be lexed again.
        assert_eq!(stats.lines_lexed, 3);
        assert_matches_fresh(&highlighter, Language::Java, text);
    }

    #[test]
    fn deleting_a_line_can_relex_nothing() {
        let mut highlighter = Highlighter::from_text(Language::Xml, "<a>\n<b/>\n</a>");
        let stats = highlighter.set_text("<a>\n</a>");
        assert_eq!(stats.lines_lexed, 0);
        assert_eq!(stats.lines_reused, 2);
        assert_matches_fresh(&highlighter, Language::Xml, "<a>\n</a>");
    }

    #[test]
    fn edit_sequence_stays_equal_to_a_fresh_lex() {
        let edits = [
            "fun main() {\n    println(\"hi\")\n}",
            "fun main() {\n    println(\"hello\")\n}",
            "fun main() {\n    println(\"hello\")\n}\n// trailing",
            "fun main() {\n    println(\"hello\")\n}\n// trailing\nval x = 1",
            "fun main() {\n\n}\n// trailing\nval x = 1",
            "fun main() {\n\n}\nval x = 1",
            "",
            "class A { /* open\nstill comment */ val y = 2 }",
            "class A { val y = 2 }",
        ];
        let mut highlighter = Highlighter::new(Language::Kotlin);
        for text in edits {
            let stats = highlighter.set_text(text);
            assert_eq!(
                stats.lines_lexed + stats.lines_reused,
                stats.lines_total,
                "stats must account for every line"
            );
            assert_matches_fresh(&highlighter, Language::Kotlin, text);
        }
    }

    #[test]
    fn identical_text_relexes_nothing() {
        let mut highlighter = Highlighter::from_text(Language::Kotlin, "val a = 1\nval b = 2");
        let stats = highlighter.set_text("val a = 1\nval b = 2");
        assert_eq!(stats.lines_lexed, 0);
        assert_eq!(stats.lines_reused, 2);
    }

    #[test]
    fn xml_element_and_attributes() {
        let text = "<LinearLayout xmlns:android=\"http://schemas.android.com/apk/res/android\"\n    android:layout_width=\"match_parent\">";
        let highlighter = Highlighter::from_text(Language::Xml, text);
        assert_eq!(
            texts(&highlighter, 0),
            vec![
                "<",
                "LinearLayout",
                "xmlns:android",
                "=",
                "\"http://schemas.android.com/apk/res/android\""
            ]
        );
        assert_eq!(
            kinds(&highlighter, 0),
            vec![
                TokenKind::Punctuation,
                TokenKind::Tag,
                TokenKind::Attribute,
                TokenKind::Punctuation,
                TokenKind::String,
            ]
        );
        assert_eq!(texts(&highlighter, 1)[0], "android:layout_width");
    }

    #[test]
    fn xml_self_closing_tag() {
        let highlighter = Highlighter::from_text(Language::Xml, "  <TextView />");
        assert_eq!(
            texts(&highlighter, 0),
            vec!["<", "TextView", "/", ">"]
        );
        assert_eq!(
            kinds(&highlighter, 0),
            vec![
                TokenKind::Punctuation,
                TokenKind::Tag,
                TokenKind::Punctuation,
                TokenKind::Punctuation,
            ]
        );
        assert!(!highlighter.end_state().is_continued());
    }

    #[test]
    fn xml_comment_spans_lines() {
        let text = "<!-- a\n b -->\n<tag/>";
        let highlighter = Highlighter::from_text(Language::Xml, text);
        assert_eq!(texts(&highlighter, 0), vec!["<!-- a"]);
        assert_eq!(texts(&highlighter, 1), vec![" b -->"]);
        assert_eq!(highlighter.tokens_for_line(1)[0].kind, TokenKind::Comment);
        assert_eq!(texts(&highlighter, 2), vec!["<", "tag", "/", ">"]);
    }

    #[test]
    fn xml_cdata_spans_lines() {
        let text = "<![CDATA[ a\n<b>not a tag</b>\n]]>\n<real/>";
        let highlighter = Highlighter::from_text(Language::Xml, text);
        assert_eq!(highlighter.tokens_for_line(1)[0].kind, TokenKind::String);
        assert_eq!(texts(&highlighter, 2), vec!["]]>"]);
        assert_eq!(texts(&highlighter, 3), vec!["<", "real", "/", ">"]);
    }

    #[test]
    fn xml_tag_open_across_lines_keeps_attribute_mode() {
        let text = "<tag\n  attr=\"value\">text</tag>";
        let highlighter = Highlighter::from_text(Language::Xml, text);
        assert_eq!(texts(&highlighter, 1)[0], "attr");
        assert_eq!(highlighter.tokens_for_line(1)[0].kind, TokenKind::Attribute);
    }

    #[test]
    fn xml_entity_is_its_own_token() {
        let highlighter = Highlighter::from_text(Language::Xml, "a &amp; b &#33;");
        assert_eq!(
            kinds(&highlighter, 0),
            vec![TokenKind::Entity, TokenKind::Entity]
        );
        assert_eq!(texts(&highlighter, 0), vec!["&amp;", "&#33;"]);
    }

    #[test]
    fn malformed_entity_is_skipped_without_panicking() {
        let highlighter = Highlighter::from_text(Language::Xml, "a & b &; c");
        assert!(highlighter.tokens_for_line(0).is_empty());
    }

    #[test]
    fn unicode_offsets_are_character_offsets() {
        let highlighter =
            Highlighter::from_text(Language::Kotlin, "val café = \"héllo 😀\" // ünïcode");
        let line = highlighter.line(0).unwrap();
        let tokens = highlighter.tokens_for_line(0);
        assert_eq!(tokens[0].slice(line), "val");
        assert_eq!(tokens[1].slice(line), "café");
        let string = tokens.iter().find(|t| t.kind == TokenKind::String).unwrap();
        assert_eq!(string.slice(line), "\"héllo 😀\"");
        let comment = tokens.iter().find(|t| t.kind == TokenKind::Comment).unwrap();
        assert_eq!(comment.slice(line), "// ünïcode");
    }

    #[test]
    fn crlf_is_normalised_before_lexing() {
        let highlighter = Highlighter::from_text(Language::Java, "int a = 1;\r\n// note\r\n");
        assert_eq!(highlighter.line(0), Some("int a = 1;"));
        assert_eq!(highlighter.line(1), Some("// note"));
        assert_eq!(highlighter.line_count(), 3);
        assert_eq!(texts(&highlighter, 1), vec!["// note"]);
    }

    #[test]
    fn empty_document_has_one_empty_line() {
        let highlighter = Highlighter::from_text(Language::Java, "");
        assert_eq!(highlighter.line_count(), 1);
        assert_eq!(highlighter.line(0), Some(""));
        assert!(highlighter.tokens_for_line(0).is_empty());
        assert!(highlighter.end_state().is_initial());
    }

    #[test]
    fn unset_highlighter_has_no_lines() {
        let highlighter = Highlighter::new(Language::Java);
        assert_eq!(highlighter.line_count(), 0);
        assert_eq!(highlighter.line(0), None);
        assert!(highlighter.tokens_for_line(9).is_empty());
        assert_eq!(highlighter.start_state(0), None);
        assert!(highlighter.end_state().is_initial());
        assert_eq!(highlighter.text(), "");
    }

    #[test]
    fn plain_text_produces_no_tokens() {
        let highlighter = Highlighter::from_text(Language::Plain, "anything 😀\nmore");
        assert_eq!(highlighter.line_count(), 2);
        assert_eq!(highlighter.tokens().count(), 0);
        assert!(highlighter.end_state().is_initial());
    }

    #[test]
    fn set_language_relexes_and_noop_keeps_stats() {
        let mut highlighter = Highlighter::from_text(Language::Plain, "class A\nval b = 1");
        assert_eq!(highlighter.tokens().count(), 0);

        let stats = highlighter.set_language(Language::Java);
        assert_eq!(stats.lines_lexed, 2);
        assert_eq!(highlighter.tokens_for_line(0)[0].kind, TokenKind::Keyword);

        let same = highlighter.set_language(Language::Java);
        assert_eq!(same, stats);
    }

    #[test]
    fn stats_token_total_matches_iterator() {
        let highlighter = Highlighter::from_text(
            Language::Kotlin,
            "fun main() {\n    val x = \"hi\"\n}",
        );
        assert_eq!(highlighter.stats().tokens_total, highlighter.tokens().count());
        assert_eq!(highlighter.stats().lines_total, highlighter.line_count());
    }

    #[test]
    fn text_round_trips_with_lf() {
        let text = "a\nb\nc";
        let highlighter = Highlighter::from_text(Language::Plain, text);
        assert_eq!(highlighter.text(), text);
        let crlf = Highlighter::from_text(Language::Plain, "a\r\nb\r\nc");
        assert_eq!(crlf.text(), text);
    }

    #[test]
    fn token_slice_clamps_out_of_range_offsets() {
        let token = Token::new(1, 99, TokenKind::Identifier);
        assert_eq!(token.slice("abc"), "bc");
        assert_eq!(token.len(), 98);
        assert!(!token.is_empty());
        assert!(Token::new(2, 2, TokenKind::Punctuation).is_empty());
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "/* unterminated",
            "\"unterminated",
            "\"\"\"unterminated raw",
            "<!-- unterminated",
            "<![CDATA[ unterminated",
            "<tag attr=\"unterminated",
            "@",
            "'",
            "\\",
            "😀 /* 😀",
            "&",
            "</>",
            "\"\"\"\"\"\"",
        ];
        for language in [Language::Java, Language::Kotlin, Language::Xml, Language::Plain] {
            for sample in samples {
                let text = format!("{sample}\nnext line");
                let mut highlighter = Highlighter::from_text(language, &text);
                highlighter.set_text(&format!("{text}\n{sample}"));
                for (line, token) in highlighter.tokens() {
                    let line_text = highlighter.line(line).unwrap();
                    // Slicing also proves every token stays inside its line.
                    let _ = token.slice(line_text);
                    assert!(token.end <= line_text.chars().count());
                }
            }
        }
    }
}
