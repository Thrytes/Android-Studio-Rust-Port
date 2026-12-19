//! Smart indentation for a new line in a source file (catalog RS-036).
//!
//! When Enter is pressed the editor must decide what the next line looks like:
//! a bare newline, a newline plus indentation, or - between a bracket pair that
//! was just typed - two newlines with the caret left on the blank line between
//! them. This module is the pure text model behind that decision. It never
//! touches an editor, egui, the clipboard or the file system.
//!
//! # Positions
//!
//! Offsets are **byte** offsets into UTF-8 text. Out-of-range offsets are
//! clamped, and an offset that lands inside a multi-byte character moves back
//! to the previous character boundary, so no input can panic.
//!
//! # What the model looks at
//!
//! 1. The lexical state at the caret (code, string, text block, line comment,
//!    block comment) is found by scanning from the start of the document with
//!    the language's string and comment rules. Inside a string or line comment
//!    the current line's indentation is kept; inside a block comment a
//!    Javadoc-style ` * ` leader is added.
//! 2. In code, the indentation of the current line is the base.
//! 3. An opening `{`, `(` or `[` before the caret adds one level. If the
//!    matching closer is already after the caret, the edit inserts two lines
//!    and leaves the closer at the base indentation.
//! 4. A closer after the caret removes one level when code precedes it.
//! 5. Control headers (`if (...)`, `else`, `try`, ...), `case` labels, `->`
//!    branches and trailing operators continue one level deeper. List-like
//!    continuations (comma, binary operator, dot) align with the innermost
//!    open parenthesis when there is one.
//! 6. XML uses tag nesting instead of brackets: an opening tag adds a level,
//!    a closing tag after the caret removes one, and an unfinished tag
//!    continues its attributes one level deeper.
//! 7. A blank line is re-indented from the previous non-blank line before the
//!    rules above are applied.
//! 8. The file's dominant line ending (`\n` or `\r\n`) is reused for the
//!    inserted newline.
//!
//! The rules are deliberately conservative: this is a line-oriented model,
//! not a full parser, so unusual formatting keeps a sensible indentation
//! instead of trying to restructure the code.

/// A source language with its own indentation rules.
///
/// The language only changes how text is lexed (which comment and string
/// delimiters are honoured) and which continuation triggers are recognised.
/// [`Language::Plain`] uses C-style brackets, strings and comments, which is a
/// sensible default for files the catalog does not name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    /// Unknown language: C-style brackets, strings and comments.
    Plain,
    /// Java: `//`, `/* */`, `"..."` strings and `'...'` chars.
    Java,
    /// Kotlin: Java rules plus `"""` text blocks and backtick identifiers.
    Kotlin,
    /// Groovy (`.gradle`): Java rules plus `"""` text blocks and backticks.
    Groovy,
    /// XML: `<!-- -->` comments and quoted attribute values inside tags.
    Xml,
    /// JSON: `"..."` strings; braces, brackets and commas drive the layout.
    Json,
    /// C and C++: `//`, `/* */`, `"..."` strings and `'...'` chars.
    Cpp,
}

impl Language {
    /// Map a file extension (with or without the leading dot, any case) to a
    /// language. Unknown extensions map to [`Language::Plain`].
    pub fn from_extension(extension: &str) -> Self {
        let ext = extension.trim().trim_start_matches('.');
        if ext.eq_ignore_ascii_case("java") {
            return Self::Java;
        }
        if ext.eq_ignore_ascii_case("kt") || ext.eq_ignore_ascii_case("kts") {
            return Self::Kotlin;
        }
        if ext.eq_ignore_ascii_case("gradle") || ext.eq_ignore_ascii_case("groovy") {
            return Self::Groovy;
        }
        if ext.eq_ignore_ascii_case("xml")
            || ext.eq_ignore_ascii_case("xsd")
            || ext.eq_ignore_ascii_case("svg")
        {
            return Self::Xml;
        }
        if ext.eq_ignore_ascii_case("json") {
            return Self::Json;
        }
        if ["c", "h", "cc", "cpp", "cxx", "hpp", "hh", "hxx"]
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
        {
            return Self::Cpp;
        }
        Self::Plain
    }
}

impl Default for Language {
    fn default() -> Self {
        Self::Plain
    }
}

/// One indentation level: a fixed number of spaces or a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentUnit {
    /// One level is this many spaces. `Spaces(0)` means "no indentation".
    Spaces(usize),
    /// One level is one tab.
    Tabs,
}

/// Hard cap on indentation levels, so an absurd configuration cannot
/// exhaust memory.
const MAX_LEVELS: usize = 64;

/// Hard cap on the columns produced by [`IndentUnit::text`].
const MAX_COLUMNS: usize = 4096;

impl IndentUnit {
    /// Four spaces: the Android Studio default for Java, Kotlin and XML.
    pub const FOUR_SPACES: Self = Self::Spaces(4);

    /// Two spaces: common in JSON and some Kotlin style guides.
    pub const TWO_SPACES: Self = Self::Spaces(2);

    /// One tab.
    pub const TABS: Self = Self::Tabs;

    /// Approximate width of one level in columns. A tab is reported as one
    /// column because its rendered width belongs to the editor, not the model.
    pub fn width(&self) -> usize {
        match self {
            Self::Spaces(width) => *width,
            Self::Tabs => 1,
        }
    }

    /// The text of `levels` levels. Level counts and total width are capped
    /// (64 levels, 4096 columns) so a hostile configuration cannot allocate
    /// unbounded memory.
    pub fn text(&self, levels: usize) -> String {
        let levels = levels.min(MAX_LEVELS);
        match self {
            Self::Spaces(width) => {
                " ".repeat(
                    (*width)
                        .min(MAX_COLUMNS)
                        .saturating_mul(levels)
                        .min(MAX_COLUMNS),
                )
            }
            Self::Tabs => "\t".repeat(levels),
        }
    }
}

impl Default for IndentUnit {
    fn default() -> Self {
        Self::FOUR_SPACES
    }
}

/// Everything the model needs to know about the file being edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndentConfig {
    /// Text inserted per indentation level.
    pub unit: IndentUnit,
    /// Lexing and continuation rules for the file.
    pub language: Language,
    /// Levels added for a continued expression; clamped to 64 when applied.
    pub continuation_levels: usize,
}

impl IndentConfig {
    /// Four-space unit, one continuation level, for `language`.
    pub const fn new(language: Language, unit: IndentUnit) -> Self {
        Self {
            unit,
            language,
            continuation_levels: 1,
        }
    }

    /// Replace the indentation unit.
    pub const fn with_unit(mut self, unit: IndentUnit) -> Self {
        self.unit = unit;
        self
    }

    /// Replace the continuation level count.
    pub const fn with_continuation(mut self, levels: usize) -> Self {
        self.continuation_levels = levels;
        self
    }

    /// Four-space configuration for a file extension.
    pub fn for_extension(extension: &str) -> Self {
        Self::new(Language::from_extension(extension), IndentUnit::FOUR_SPACES)
    }
}

impl Default for IndentConfig {
    fn default() -> Self {
        Self::new(Language::Plain, IndentUnit::FOUR_SPACES)
    }
}

/// Lexical context at one offset, used to keep indentation out of strings and
/// comments where bracket rules do not apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LexState {
    /// Ordinary code.
    Code,
    /// After `//` (or inside an XML comment line) until the end of the line.
    LineComment,
    /// Inside `/* ... */` or an XML `<!-- ... -->`.
    BlockComment,
    /// Inside a quoted string or character literal.
    String,
    /// Inside a Java/Kotlin/Groovy `"""` text block.
    TextBlock,
}

/// The text to insert at the caret for one Enter press, and where the caret
/// lands inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewlineEdit {
    /// Exact text to insert at the caret, including the newline.
    pub insert: String,
    /// Caret position relative to the start of `insert`.
    pub caret: usize,
}

impl NewlineEdit {
    /// Apply the edit to `text` at `caret` and return the new text and caret.
    ///
    /// The caret is clamped to the text and to `insert`, and the result caret
    /// is always on a character boundary, even for a hand-built edit.
    pub fn apply(&self, text: &str, caret: usize) -> (String, usize) {
        let caret = clamp_offset(text, caret);
        let mut out = String::with_capacity(text.len().saturating_add(self.insert.len()));
        out.push_str(&text[..caret]);
        out.push_str(&self.insert);
        out.push_str(&text[caret..]);
        let mut new_caret = caret.saturating_add(self.caret.min(self.insert.len()));
        new_caret = new_caret.min(out.len());
        while !out.is_char_boundary(new_caret) {
            new_caret -= 1;
        }
        (out, new_caret)
    }
}

/// The leading spaces and tabs of `line`.
pub fn indent_of(line: &str) -> &str {
    let trimmed = line.trim_start_matches(|c| c == ' ' || c == '\t');
    &line[..line.len() - trimmed.len()]
}

/// The line ending used most often by `text`: `"\r\n"` when Windows endings
/// dominate, `"\n"` otherwise (including for text without any newline).
pub fn dominant_newline(text: &str) -> &'static str {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count().saturating_sub(crlf);
    if crlf > lf {
        "\r\n"
    } else {
        "\n"
    }
}

/// Lexical state at `offset`, found by scanning from the start of `text`.
///
/// Unterminated strings and comments simply report the state they are in at
/// `offset`; they never panic.
pub fn lex_state(text: &str, offset: usize, language: Language) -> LexState {
    let offset = clamp_offset(text, offset);
    let bytes = text.as_bytes();
    let mut state = LexState::Code;
    let mut quote = b'"';
    let mut escaped = false;
    let mut in_tag = false;
    let mut i = 0;
    while i < offset {
        let b = bytes[i];
        match state {
            LexState::Code => {
                if language == Language::Xml {
                    if bytes[i..].starts_with(b"<!--") {
                        state = LexState::BlockComment;
                        i += 4;
                        continue;
                    }
                    if bytes[i..].starts_with(b"<![CDATA[") {
                        match text[i + 9..].find("]]>") {
                            Some(end) if i + 9 + end + 3 <= offset => {
                                i = i + 9 + end + 3;
                                continue;
                            }
                            _ => return LexState::String,
                        }
                    }
                    match b {
                        b'<' => {
                            in_tag = true;
                            i += 1;
                        }
                        b'>' => {
                            in_tag = false;
                            i += 1;
                        }
                        b'"' | b'\'' if in_tag => {
                            state = LexState::String;
                            quote = b;
                            i += 1;
                        }
                        _ => i += 1,
                    }
                    continue;
                }
                match b {
                    b'/' if bytes.get(i + 1) == Some(&b'/') => {
                        state = LexState::LineComment;
                        i += 2;
                    }
                    b'/' if bytes.get(i + 1) == Some(&b'*') => {
                        state = LexState::BlockComment;
                        i += 2;
                    }
                    b'"' => {
                        if matches!(language, Language::Java | Language::Kotlin | Language::Groovy)
                            && bytes[i..].starts_with(b"\"\"\"")
                        {
                            state = LexState::TextBlock;
                            i += 3;
                        } else {
                            state = LexState::String;
                            quote = b'"';
                            i += 1;
                        }
                    }
                    b'\'' => {
                        state = LexState::String;
                        quote = b'\'';
                        i += 1;
                    }
                    b'`' if matches!(language, Language::Kotlin | Language::Groovy) => {
                        state = LexState::String;
                        quote = b'`';
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
            LexState::LineComment => {
                if b == b'\n' {
                    state = LexState::Code;
                }
                i += 1;
            }
            LexState::BlockComment => {
                if language == Language::Xml {
                    if bytes[i..].starts_with(b"-->") {
                        state = LexState::Code;
                        i += 3;
                        continue;
                    }
                } else if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    state = LexState::Code;
                    i += 2;
                    continue;
                }
                i += 1;
            }
            LexState::String => {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == quote {
                    state = LexState::Code;
                }
                i += 1;
            }
            LexState::TextBlock => {
                if bytes[i..].starts_with(b"\"\"\"") {
                    state = LexState::Code;
                    i += 3;
                    continue;
                }
                i += 1;
            }
        }
    }
    state
}

/// The indentation for the line created by Enter at `caret`, as leading
/// whitespace only.
///
/// This is [`newline_edit`] reduced to the first inserted line; use
/// [`newline_edit`] or [`apply_newline`] when the caret position or the
/// Javadoc ` * ` leader matters.
pub fn indent_for_newline(text: &str, caret: usize, config: &IndentConfig) -> String {
    let edit = newline_edit(text, caret, config);
    first_inserted_indent(&edit.insert)
}

/// Decide what Enter at `caret` inserts.
///
/// The returned [`NewlineEdit`] always starts with a newline (`\n` or `\r\n`,
/// matching the document). Between a just-typed pair such as `{}` it contains
/// two newlines and puts the caret on the indented blank line between them.
pub fn newline_edit(text: &str, caret: usize, config: &IndentConfig) -> NewlineEdit {
    let caret = clamp_offset(text, caret);
    let newline = dominant_newline(text);
    let start = line_start(text, caret);
    let end = line_end(text, caret);
    let line = &text[start..end];
    let base = if line.trim().is_empty() {
        reindent_base(text, start, config)
    } else {
        indent_of(line).to_string()
    };
    compose_edit(
        text,
        caret,
        &text[start..caret],
        &text[caret..end],
        base,
        newline,
        config,
    )
}

/// Apply Enter at `caret`: returns the new document text and the new caret.
///
/// Shorthand for [`newline_edit`] followed by [`NewlineEdit::apply`].
pub fn apply_newline(text: &str, caret: usize, config: &IndentConfig) -> (String, usize) {
    newline_edit(text, caret, config).apply(text, caret)
}

// ---------------------------------------------------------------------------
// Internals
// ---------------------------------------------------------------------------

/// Clamp `offset` to the text and back to a character boundary.
fn clamp_offset(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Byte offset of the start of the line containing `offset`.
fn line_start(text: &str, offset: usize) -> usize {
    text[..offset].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

/// Byte offset of the end of the line containing `offset` (the `\n`, or the
/// end of the text).
fn line_end(text: &str, offset: usize) -> usize {
    text[offset..].find('\n').map(|i| offset + i).unwrap_or(text.len())
}

/// The indentation a blank line should have, taken from the previous
/// non-blank line and the edit Enter would produce at its end.
fn reindent_base(text: &str, blank_start: usize, config: &IndentConfig) -> String {
    let Some((_, end)) = previous_non_blank_line(text, blank_start) else {
        return String::new();
    };
    let edit = newline_edit(text, end, config);
    first_inserted_indent(&edit.insert)
}

/// (start, end) of the nearest non-blank line strictly before `before`.
fn previous_non_blank_line(text: &str, before: usize) -> Option<(usize, usize)> {
    let mut probe = before;
    while probe > 0 {
        let mut end = probe;
        if text[..end].ends_with('\n') {
            end -= 1;
            if text[..end].ends_with('\r') {
                end -= 1;
            }
        }
        let start = line_start(text, end);
        if !text[start..end].trim().is_empty() {
            return Some((start, end));
        }
        probe = start;
    }
    None
}

/// Leading whitespace of the first line inserted by a newline edit.
fn first_inserted_indent(insert: &str) -> String {
    let rest = insert
        .strip_prefix("\r\n")
        .or_else(|| insert.strip_prefix('\n'))
        .unwrap_or(insert);
    let line = rest.split('\n').next().unwrap_or("");
    indent_of(line).to_string()
}

/// The main decision, split out so [`reindent_base`] can call it on a
/// non-blank line without recursing.
fn compose_edit(
    text: &str,
    caret: usize,
    prefix: &str,
    suffix: &str,
    base: String,
    newline: &str,
    config: &IndentConfig,
) -> NewlineEdit {
    let language = config.language;
    let state = lex_state(text, caret, language);
    let mut prefix = prefix;
    let mut suffix = suffix;
    match state {
        LexState::String | LexState::TextBlock => return simple_edit(&base, newline),
        LexState::LineComment => {
            // A trailing comment must not hide the code before it. A comment
            // that starts the line keeps the line's indentation.
            let code = code_prefix(prefix, language);
            if code.trim().is_empty() {
                return simple_edit(&base, newline);
            }
            prefix = code;
            suffix = "";
        }
        LexState::BlockComment => {
            if language == Language::Xml {
                return simple_edit(&base, newline);
            }
            let comment_start = prefix.rfind("/*");
            let starts_line = comment_start
                .map(|i| prefix[..i].trim().is_empty())
                .unwrap_or(true);
            if !starts_line {
                return simple_edit(&base, newline);
            }
            let trimmed = prefix.trim_start();
            let leader = if trimmed.starts_with('*') {
                format!("{base}* ")
            } else {
                format!("{base} * ")
            };
            let caret = newline.len() + leader.len();
            return NewlineEdit {
                insert: format!("{newline}{leader}"),
                caret,
            };
        }
        LexState::Code => {}
    }

    let before = prefix.trim_end();
    let after = suffix.trim_start();

    let mut delta: isize = 0;
    let mut pair = false;
    let mut continuation: Option<String> = None;

    if language == Language::Xml {
        let decision = xml_decision(before, after);
        delta = decision.delta;
        pair = decision.expand;
    } else {
        if let Some(open) = before.chars().last() {
            if let Some(close) = matching_close(open) {
                delta += 1;
                if after.starts_with(close) {
                    pair = true;
                }
            }
        }
        if delta == 0 {
            if control_header(before) {
                delta += 1;
            } else if let Some(kind) = continuation_kind(before, language) {
                continuation = Some(match kind {
                    Continuation::Assignment => indent_after(&base, config.unit, 1),
                    Continuation::List => list_continuation(text, caret, &base, config),
                    Continuation::JsonComma => base.clone(),
                });
            }
        }
        if !before.is_empty() && after.starts_with(|c: char| matches!(c, '}' | ')' | ']')) {
            delta -= 1;
        }
    }

    if pair {
        let inner = indent_after(&base, config.unit, 1);
        let insert = format!("{newline}{inner}{newline}{base}");
        let caret = newline.len() + inner.len();
        return NewlineEdit { insert, caret };
    }

    let indent = continuation.unwrap_or_else(|| indent_after(&base, config.unit, delta));
    let caret = newline.len() + indent.len();
    NewlineEdit {
        insert: format!("{newline}{indent}"),
        caret,
    }
}

/// A plain newline plus fixed indentation.
fn simple_edit(indent: &str, newline: &str) -> NewlineEdit {
    NewlineEdit {
        insert: format!("{newline}{indent}"),
        caret: newline.len() + indent.len(),
    }
}

/// Add (or remove) `delta` levels of `unit` to `base`.
fn indent_after(base: &str, unit: IndentUnit, delta: isize) -> String {
    let mut out = base.to_string();
    let one = unit.text(1);
    if delta >= 0 {
        for _ in 0..delta as usize {
            out.push_str(&one);
        }
        return out;
    }
    for _ in 0..(-delta) as usize {
        if out.ends_with(&one) && !one.is_empty() {
            out.truncate(out.len() - one.len());
        } else {
            let mut removed = 0;
            while removed < one.len() && out.ends_with(|c: char| c == ' ' || c == '\t') {
                out.pop();
                removed += 1;
            }
        }
    }
    out
}

/// The closer matching an opener, if `open` is one.
fn matching_close(open: char) -> Option<char> {
    match open {
        '{' => Some('}'),
        '(' => Some(')'),
        '[' => Some(']'),
        _ => None,
    }
}

/// Width of `indent` in columns, counting a tab as the unit width (or four
/// columns for a tab unit). Used only to compare two indents.
fn columns(indent: &str, unit: IndentUnit) -> usize {
    let tab = match unit {
        IndentUnit::Spaces(width) => width.max(1),
        IndentUnit::Tabs => 4,
    };
    indent
        .chars()
        .map(|c| if c == '\t' { tab } else { 1 })
        .sum()
}

/// `prefix` with a trailing line comment removed, so bracket analysis sees
/// only code. String literals are skipped while looking for the `//`.
fn code_prefix(prefix: &str, language: Language) -> &str {
    let bytes = prefix.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut in_block = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_block {
            if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                in_block = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"'
                if matches!(language, Language::Java | Language::Kotlin | Language::Groovy)
                    && bytes[i..].starts_with(b"\"\"\"") =>
            {
                match prefix[i + 3..].find("\"\"\"") {
                    Some(end) => i = i + 3 + end + 3,
                    None => return &prefix[..i],
                }
            }
            b'"' | b'\'' => {
                quote = Some(b);
                i += 1;
            }
            b'`' if matches!(language, Language::Kotlin | Language::Groovy) => {
                quote = Some(b);
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => return &prefix[..i],
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                in_block = true;
                i += 2;
            }
            _ => i += 1,
        }
    }
    prefix
}

/// Whether `line` opens a block without a brace on the same line.
fn control_header(line: &str) -> bool {
    let t = line.trim_end();
    if matches!(t, "else" | "do" | "try" | "finally") {
        return true;
    }
    let Some(head) = t.strip_suffix(')') else {
        return false;
    };
    let head = head.trim_start().trim_start_matches('}').trim_start();
    let keyword_end = head
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(head.len());
    let (keyword, rest) = head.split_at(keyword_end);
    let rest = rest.trim_start();
    if keyword == "else" {
        return rest.starts_with("if");
    }
    matches!(
        keyword,
        "if" | "for" | "while" | "switch" | "catch" | "synchronized" | "when"
    ) && rest.starts_with('(')
}

/// Whether `line` is a Java `case`/`default` label.
fn is_case_label(line: &str) -> bool {
    let t = line.trim();
    t == "default:" || (t.starts_with("case ") && t.ends_with(':'))
}

/// How a continued expression is anchored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Continuation {
    /// After `=`: one level below the current line.
    Assignment,
    /// After a comma, binary operator, dot or arrow: align with the innermost
    /// open parenthesis, or one level below the line when there is none.
    List,
    /// After a comma in JSON: stay at the current level.
    JsonComma,
}

/// Classify a line that ends in the middle of an expression.
fn continuation_kind(line: &str, language: Language) -> Option<Continuation> {
    let t = line.trim_end();
    if t.is_empty() {
        return None;
    }
    if t.ends_with("->") || is_case_label(t) {
        return Some(Continuation::List);
    }
    if t.ends_with('=')
        && !t.ends_with("==")
        && !t.ends_with("!=")
        && !t.ends_with("<=")
        && !t.ends_with(">=")
    {
        return Some(Continuation::Assignment);
    }
    if t.ends_with(',') {
        return Some(if language == Language::Json {
            Continuation::JsonComma
        } else {
            Continuation::List
        });
    }
    const OPERATORS: &[&str] = &[
        "+", "-", "*", "/", "%", "&&", "||", "&", "|", "^", "?", ":", "==", "!=", "<=", ">=", "<",
        ">", ".", "=>",
    ];
    if OPERATORS.iter().any(|op| t.ends_with(op)) {
        return Some(Continuation::List);
    }
    None
}

/// Indentation for a list-like continuation: one level under the line that
/// opened the innermost `(` or `[`, never shallower than the current line.
fn list_continuation(
    text: &str,
    caret: usize,
    base: &str,
    config: &IndentConfig,
) -> String {
    let expected = match enclosing_paren_offset(text, caret) {
        Some(offset) => {
            let start = line_start(text, offset);
            let end = line_end(text, offset);
            indent_after(indent_of(&text[start..end]), config.unit, 1)
        }
        None => indent_after(base, config.unit, 1),
    };
    if columns(&expected, config.unit) >= columns(base, config.unit) {
        expected
    } else {
        base.to_string()
    }
}

/// Offset of the innermost unmatched `(` or `[` before `offset`, ignoring
/// strings and comments. `{` is deliberately not tracked: block braces are
/// not a continuation anchor.
fn enclosing_paren_offset(text: &str, offset: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut stack: Vec<usize> = Vec::new();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut in_line = false;
    let mut in_block = false;
    while i < offset {
        let b = bytes[i];
        if in_line {
            if b == b'\n' {
                in_line = false;
            }
            i += 1;
            continue;
        }
        if in_block {
            if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                in_block = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                in_line = true;
                i += 2;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                in_block = true;
                i += 2;
            }
            b'"' | b'\'' => {
                quote = Some(b);
                i += 1;
            }
            b'(' | b'[' => {
                stack.push(i);
                i += 1;
            }
            b')' | b']' => {
                stack.pop();
                i += 1;
            }
            _ => i += 1,
        }
    }
    stack.last().copied()
}

/// Result of the XML-specific analysis of one line.
struct XmlDecision {
    /// Levels to add (positive) or remove (negative).
    delta: isize,
    /// The caret sits between an opening tag and its closing tag, so the edit
    /// should split them onto separate lines.
    expand: bool,
}

/// XML indentation: tag nesting plus attribute continuation.
fn xml_decision(before: &str, after: &str) -> XmlDecision {
    let b = before.trim_end();
    let a = after.trim_start();
    let (inside_tag, last_tag) = xml_scan(b);
    let mut decision = XmlDecision {
        delta: 0,
        expand: false,
    };
    if inside_tag {
        if !(a.starts_with('>') || a.starts_with("/>")) {
            decision.delta = 1;
        }
        return decision;
    }
    let mut opened = false;
    if let Some((start, end)) = last_tag {
        let tail = &b[start..end];
        let closing = tail.starts_with("</");
        let special = tail.starts_with("<!") || tail.starts_with("<?");
        let self_closing = tail.ends_with("/>");
        if !closing && !special && !self_closing {
            opened = true;
            if b.ends_with('>') {
                decision.delta += 1;
                if a.starts_with("</") {
                    decision.expand = true;
                }
            }
        }
    }
    // A closing tag outdents only when the line itself did not just open the
    // element it closes; `<TextView>text</TextView>` keeps its own indent.
    if a.starts_with("</") && !opened {
        decision.delta -= 1;
    }
    decision
}

/// Scan one line of XML for tag boundaries: `(inside an unfinished tag,
/// range of the last complete tag)`. Quoted attribute values are skipped.
fn xml_scan(line: &str) -> (bool, Option<(usize, usize)>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_tag = false;
    let mut tag_start = 0;
    let mut last_tag = None;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' if in_tag => {
                quote = Some(b);
                i += 1;
            }
            b'<' => {
                in_tag = true;
                tag_start = i;
                i += 1;
            }
            b'>' => {
                if in_tag {
                    last_tag = Some((tag_start, i + 1));
                }
                in_tag = false;
                i += 1;
            }
            _ => i += 1,
        }
    }
    (in_tag, last_tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(language: Language) -> IndentConfig {
        IndentConfig::new(language, IndentUnit::FOUR_SPACES)
    }

    fn at(text: &str, needle: &str) -> usize {
        text.find(needle).expect("needle in text") + needle.len()
    }

    fn indent_at(text: &str, needle: &str, config: &IndentConfig) -> String {
        indent_for_newline(text, at(text, needle), config)
    }

    // ------------------------------------------------------------ units

    #[test]
    fn indent_of_reads_spaces_and_tabs() {
        assert_eq!(indent_of("    foo"), "    ");
        assert_eq!(indent_of("\t\tfoo"), "\t\t");
        assert_eq!(indent_of("foo"), "");
        assert_eq!(indent_of("   "), "   ");
        assert_eq!(indent_of(""), "");
    }

    #[test]
    fn unit_text_repeats_and_caps() {
        assert_eq!(IndentUnit::FOUR_SPACES.text(2), "        ");
        assert_eq!(IndentUnit::TWO_SPACES.text(3), "      ");
        assert_eq!(IndentUnit::TABS.text(2), "\t\t");
        assert_eq!(IndentUnit::Spaces(0).text(5), "");
        assert!(IndentUnit::Spaces(usize::MAX).text(usize::MAX).len() <= MAX_COLUMNS);
    }

    #[test]
    fn from_extension_maps_known_languages() {
        assert_eq!(Language::from_extension("java"), Language::Java);
        assert_eq!(Language::from_extension(".KT"), Language::Kotlin);
        assert_eq!(Language::from_extension("kts"), Language::Kotlin);
        assert_eq!(Language::from_extension("gradle"), Language::Groovy);
        assert_eq!(Language::from_extension("xml"), Language::Xml);
        assert_eq!(Language::from_extension("svg"), Language::Xml);
        assert_eq!(Language::from_extension("json"), Language::Json);
        assert_eq!(Language::from_extension("cpp"), Language::Cpp);
        assert_eq!(Language::from_extension("h"), Language::Cpp);
        assert_eq!(Language::from_extension("md"), Language::Plain);
        assert_eq!(Language::from_extension(""), Language::Plain);
    }

    #[test]
    fn config_for_extension_uses_four_spaces() {
        let config = IndentConfig::for_extension("kt");
        assert_eq!(config.language, Language::Kotlin);
        assert_eq!(config.unit, IndentUnit::FOUR_SPACES);
        assert_eq!(config.continuation_levels, 1);
        assert_eq!(IndentConfig::default().language, Language::Plain);
    }

    #[test]
    fn dominant_newline_picks_the_majority() {
        assert_eq!(dominant_newline("a\nb\nc"), "\n");
        assert_eq!(dominant_newline("a\r\nb\r\nc"), "\r\n");
        assert_eq!(dominant_newline("a\r\nb\n"), "\n");
        assert_eq!(dominant_newline("no newline"), "\n");
    }

    // ------------------------------------------------------- Java/Kotlin

    #[test]
    fn java_statement_keeps_the_method_indent() {
        let text = "class Main {\n    void run() {\n        int x = 1;\n    }\n}\n";
        assert_eq!(
            indent_at(text, "int x = 1;", &cfg(Language::Java)),
            "        "
        );
    }

    #[test]
    fn java_opening_brace_adds_a_level() {
        let text = "class Main {\n    void run() {\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Java)),
            "        "
        );
    }

    #[test]
    fn java_closing_brace_after_caret_outdents() {
        let text = "    if (x) {\n        foo(); }";
        let caret = at(text, "foo();");
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Java)),
            "    "
        );
    }

    #[test]
    fn empty_brace_pair_splits_into_three_lines() {
        let text = "    if (ready) {}";
        let caret = at(text, "{}") - 1;
        let edit = newline_edit(text, caret, &cfg(Language::Java));
        assert_eq!(edit.insert, "\n        \n    ");
        assert_eq!(edit.caret, 9);
    }

    #[test]
    fn empty_paren_pair_splits_and_keeps_the_closer() {
        let text = "foo()";
        let caret = at(text, "()") - 1;
        let edit = newline_edit(text, caret, &cfg(Language::Java));
        assert_eq!(edit.insert, "\n    \n");
        assert_eq!(edit.caret, 5);
    }

    #[test]
    fn kotlin_arrow_branch_continues() {
        let text = "fun label(x: Int) = when (x) {\n    1 ->\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Kotlin)),
            "        "
        );
    }

    #[test]
    fn kotlin_assignment_continues() {
        let text = "    val x =\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Kotlin)),
            "        "
        );
    }

    #[test]
    fn java_case_label_continues() {
        let text = "switch (x) {\n    case 1:\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Java)),
            "        "
        );
    }

    #[test]
    fn control_header_without_brace_continues() {
        let text = "    if (ready)\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Java)),
            "        "
        );
    }

    #[test]
    fn else_after_closing_brace_continues() {
        let text = "    } else if (other)\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Java)),
            "        "
        );
    }

    #[test]
    fn argument_list_stays_at_the_argument_level() {
        let text = "foo(\n    a,\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Java)),
            "    "
        );
    }

    #[test]
    fn comma_after_statement_continues_under_the_paren() {
        let text = "    something(a,\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Java)),
            "        "
        );
    }

    #[test]
    fn trailing_line_comment_does_not_hide_the_brace() {
        let text = "    if (x) { // open\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Java)),
            "        "
        );
    }

    // ------------------------------------------------------------- JSON

    #[test]
    fn json_object_member_stays_after_comma() {
        let text = "{\n    \"a\": 1,\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Json)),
            "    "
        );
    }

    #[test]
    fn json_value_after_colon_continues() {
        let text = "{\n    \"a\":\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Json)),
            "        "
        );
    }

    #[test]
    fn json_array_opener_indents() {
        let text = "{\n    \"items\": [\n";
        let caret = text.len() - 1;
        assert_eq!(
            indent_for_newline(text, caret, &cfg(Language::Json)),
            "        "
        );
    }

    // -------------------------------------------------------------- XML

    #[test]
    fn xml_opening_tag_indents() {
        let text = "<LinearLayout>\n    <TextView>\n";
        let caret = text.len() - 1;
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Xml)), "        ");
    }

    #[test]
    fn xml_closing_tag_after_caret_outdents() {
        let text = "<LinearLayout>\n    <TextView>text</TextView>\n";
        let caret = at(text, "text");
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Xml)), "    ");
    }

    #[test]
    fn xml_unfinished_tag_continues_attributes() {
        let text = "<TextView\n";
        let caret = text.len() - 1;
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Xml)), "    ");
    }

    #[test]
    fn xml_self_closing_tag_does_not_indent() {
        let text = "<TextView />\n";
        let caret = text.len() - 1;
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Xml)), "");
    }

    #[test]
    fn xml_empty_pair_expands() {
        let text = "<TextView></TextView>";
        let caret = at(text, "<TextView>");
        let edit = newline_edit(text, caret, &cfg(Language::Xml));
        assert_eq!(edit.insert, "\n    \n");
        assert_eq!(edit.caret, 5);
    }

    #[test]
    fn xml_comment_keeps_the_line_indent() {
        let text = "    <!-- note\n";
        let caret = text.len() - 1;
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Xml)), "    ");
    }

    #[test]
    fn xml_attribute_quote_does_not_confuse_the_lexer() {
        // The apostrophe in the text content is not a string delimiter.
        let text = "<item>It's fine</item>\n";
        assert_eq!(lex_state(text, text.len(), Language::Xml), LexState::Code);
        // A quote inside a tag is a string delimiter; check inside the value.
        let tag = "<item android:label=\"a>b\"";
        let inside = tag.find("a>b").expect("attribute value") + 1;
        assert_eq!(lex_state(tag, inside, Language::Xml), LexState::String);
    }

    // ------------------------------------------------- comments, strings

    #[test]
    fn javadoc_star_leader_is_continued() {
        let text = "    /**\n     * foo\n";
        let caret = text.len() - 1;
        let edit = newline_edit(text, caret, &cfg(Language::Java));
        assert_eq!(edit.insert, "\n     * ");
        assert_eq!(edit.caret, 8);
    }

    #[test]
    fn line_comment_keeps_the_indent() {
        let text = "    // note\n";
        let caret = text.len() - 1;
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Java)), "    ");
    }

    #[test]
    fn unterminated_string_keeps_the_indent() {
        let text = "    val s = \"abc\n";
        let caret = text.len() - 1;
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Kotlin)), "    ");
    }

    #[test]
    fn unterminated_block_comment_never_panics() {
        let text = "/* {";
        let edit = newline_edit(text, text.len(), &cfg(Language::Java));
        assert_eq!(edit.insert, "\n * ");
    }

    #[test]
    fn kotlin_text_block_keeps_the_indent() {
        let text = "    val s = \"\"\"abc\n";
        let caret = text.len() - 1;
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Kotlin)), "    ");
    }

    #[test]
    fn lex_state_resets_after_a_line_comment() {
        let text = "// note\nfoo";
        assert_eq!(lex_state(text, text.len(), Language::Java), LexState::Code);
        assert_eq!(lex_state(text, 4, Language::Java), LexState::LineComment);
    }

    // ---------------------------------------------------- blank lines

    #[test]
    fn blank_line_is_reindented_from_the_previous_line() {
        let text = "    if (x) {\n\n    }";
        let caret = text.find("\n\n").expect("blank line") + 1;
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Java)), "        ");
    }

    #[test]
    fn blank_line_after_xml_opening_tag_gets_inner_indent() {
        let text = "<root>\n\n</root>";
        let caret = text.find("\n\n").expect("blank line") + 1;
        assert_eq!(indent_for_newline(text, caret, &cfg(Language::Xml)), "    ");
    }

    // ------------------------------------------------- units, endings

    #[test]
    fn tab_unit_uses_one_tab_per_level() {
        let text = "if (x) {\n";
        let caret = text.len() - 1;
        let config = IndentConfig::new(Language::Java, IndentUnit::Tabs);
        assert_eq!(indent_for_newline(text, caret, &config), "\t");
    }

    #[test]
    fn two_space_unit_is_honoured() {
        let text = "if (x) {\n";
        let caret = text.len() - 1;
        let config = IndentConfig::new(Language::Java, IndentUnit::TWO_SPACES);
        assert_eq!(indent_for_newline(text, caret, &config), "  ");
    }

    #[test]
    fn crlf_documents_get_crlf_newlines() {
        let text = "if (x) {\r\n    foo();\r\n";
        let caret = at(text, "foo();");
        let edit = newline_edit(text, caret, &cfg(Language::Java));
        assert_eq!(edit.insert, "\r\n    ");
    }

    #[test]
    fn pair_inside_crlf_document() {
        let text = "a {}\r\n";
        let caret = at(text, "{}") - 1;
        let edit = newline_edit(text, caret, &cfg(Language::Plain));
        assert_eq!(edit.insert, "\r\n    \r\n");
        assert_eq!(edit.caret, 6);
    }

    // ------------------------------------------------------------- apply

    #[test]
    fn apply_newline_writes_the_indent_and_moves_the_caret() {
        let text = "if (x) {";
        let (out, caret) = apply_newline(text, text.len(), &cfg(Language::Java));
        assert_eq!(out, "if (x) {\n    ");
        assert_eq!(caret, out.len());
    }

    #[test]
    fn apply_newline_on_empty_document() {
        let (out, caret) = apply_newline("", 0, &cfg(Language::Plain));
        assert_eq!(out, "\n");
        assert_eq!(caret, 1);
    }

    #[test]
    fn caret_past_the_end_is_clamped() {
        let edit = newline_edit("{}", usize::MAX, &cfg(Language::Plain));
        assert_eq!(edit.insert, "\n");
        let (out, caret) = edit.apply("{}", usize::MAX);
        assert_eq!(out, "{}\n");
        assert_eq!(caret, 3);
    }

    #[test]
    fn caret_inside_a_multibyte_character_is_clamped() {
        // "é" is two bytes; offset 1 is not a character boundary.
        let edit = newline_edit("é{", 1, &cfg(Language::Plain));
        assert_eq!(edit.insert, "\n");
        let (out, caret) = edit.apply("é{", 1);
        assert_eq!(out, "\né{");
        assert_eq!(caret, 1);
    }

    #[test]
    fn hand_built_edit_with_a_bad_caret_never_panics() {
        let edit = NewlineEdit {
            insert: "\n  ".to_string(),
            caret: usize::MAX,
        };
        let (out, caret) = edit.apply("abc", 1);
        assert_eq!(out, "a\n  bc");
        assert_eq!(caret, 4);
    }

    #[test]
    fn malformed_xml_never_panics() {
        for text in ["<", "</>", "<a><b", "<!--", "<![CDATA[", "<a b='", ">>>>"] {
            let edit = newline_edit(text, text.len(), &cfg(Language::Xml));
            assert!(edit.insert.starts_with('\n'));
        }
    }

    #[test]
    fn unmatched_closers_never_go_negative() {
        let text = "}";
        let edit = newline_edit(text, text.len(), &cfg(Language::Plain));
        assert_eq!(edit.insert, "\n");
    }
}
