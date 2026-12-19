//! Available intentions for the Alt+Enter popup (parity catalog RS-297).
//!
//! Alt+Enter offers two kinds of context actions at the caret:
//!
//! - **Quick fixes** that repair a diagnostic covering the caret - a compiler
//!   error or an inspection warning.
//! - **Intentions** - optional transformations of the construct under the
//!   caret that apply even when the code is valid.
//!
//! This module is the pure model behind that popup. It classifies the token at
//! the caret, matches the built-in rules against the context, merges the quick
//! fixes of the diagnostics at the caret, orders the result the way the popup
//! shows it (quick fixes first, then by descending priority and title), groups
//! it into sections, and marks actions that cannot run on a read-only document
//! with the reason instead of hiding them.
//!
//! Everything is `std` only and self-contained, so it compiles on its own:
//! `rustc --edition 2021 --test src/intentions.rs`.

use std::collections::BTreeSet;

/// Reason attached to an action that would edit a read-only document.
pub const READ_ONLY_REASON: &str = "The file is read-only";

/// A half-open byte range `[start, end)` into a document.
///
/// Offsets are bytes, like every offset this module exchanges, but all public
/// entry points clamp them to char boundaries before slicing text, so a range
/// built from a UTF-16 column or a stale buffer length can never panic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub start: usize,
    pub end: usize,
}

impl Range {
    /// Range with the endpoints in order; a reversed pair is normalized.
    pub fn new(start: usize, end: usize) -> Range {
        if start <= end {
            Range { start, end }
        } else {
            Range {
                start: end,
                end: start,
            }
        }
    }

    /// Empty range at `offset`.
    pub fn empty(offset: usize) -> Range {
        Range {
            start: offset,
            end: offset,
        }
    }

    /// Number of bytes covered.
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether the range covers no bytes.
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// Whether `offset` lies inside, endpoints included.
    ///
    /// Both endpoints count so a caret sitting exactly at the edge of a
    /// diagnostic still offers that diagnostic's quick fixes.
    pub fn covers(&self, offset: usize) -> bool {
        self.start <= offset && offset <= self.end
    }

    /// Whether the two ranges share at least one byte (half-open semantics).
    ///
    /// An empty range never intersects anything.
    pub fn intersects(&self, other: &Range) -> bool {
        !self.is_empty() && !other.is_empty() && self.start < other.end && other.start < self.end
    }
}

/// Severity of a diagnostic, ordered from worst (`Error`) to mildest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    /// Short label used by the problems view.
    pub fn label(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

/// One diagnostic (compiler or inspection) anchored at a source range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range,
    pub severity: Severity,
    /// Stable rule code, e.g. `UNUSED_IMPORT` or `AndroidLintUnusedResources`.
    pub code: String,
    pub message: String,
}

impl Diagnostic {
    /// Diagnostic from its parts.
    pub fn new(range: Range, severity: Severity, code: &str, message: &str) -> Diagnostic {
        Diagnostic {
            range,
            severity,
            code: code.to_string(),
            message: message.to_string(),
        }
    }
}

/// Language of the document, inferred from its file name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    Kotlin,
    Java,
    Xml,
    /// Kotlin build script (`.kts`), including `build.gradle.kts`.
    GradleKotlin,
    Other,
}

impl Language {
    /// Infer the language from a file name or path.
    ///
    /// Only the extension matters and the comparison is ASCII
    /// case-insensitive, so Windows paths such as `C:\src\Main.KT` work.
    pub fn from_path(path: &str) -> Language {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".kts") {
            Language::GradleKotlin
        } else if lower.ends_with(".kt") {
            Language::Kotlin
        } else if lower.ends_with(".java") {
            Language::Java
        } else if lower.ends_with(".xml") {
            Language::Xml
        } else {
            Language::Other
        }
    }

    /// Whether this is one of the Kotlin dialects.
    pub fn is_kotlin(self) -> bool {
        matches!(self, Language::Kotlin | Language::GradleKotlin)
    }

    /// Whether source in this language runs on the JVM.
    ///
    /// Kotlin dialects and Java qualify; XML and unknown files do not.
    pub fn is_jvm(self) -> bool {
        self.is_kotlin() || self == Language::Java
    }
}

/// What kind of token sits at the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    /// Letters, digits, `_` or `$`.
    Identifier,
    /// Inside a quoted string, raw string or character literal.
    String,
    /// Inside a line, block or XML comment.
    Comment,
    Whitespace,
    /// Everything else: operators, brackets, punctuation.
    Punctuation,
}

/// Lexer state while scanning for the token at the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Normal,
    Line,
    Block,
    XmlComment,
    String,
    RawString,
    Char,
}

impl Token {
    /// Classify the token at `caret` with the generic rules.
    ///
    /// Equivalent to [`Token::at_in`] with [`Language::Kotlin`]: single quotes
    /// open character literals. `caret` is clamped to the document.
    pub fn at(text: &str, caret: usize) -> Token {
        Token::at_in(text, caret, Language::Kotlin)
    }

    /// Classify the token at `caret` for a specific language.
    ///
    /// The scanner understands `//` line comments, `/* */` block comments,
    /// double-quoted strings with backslash escapes, Kotlin `"""` raw strings,
    /// character literals, and - for XML - `<!-- -->` comments and attribute
    /// values. In XML a single quote is ordinary text.
    ///
    /// This is a single-pass approximation, not a full lexer: it does not know
    /// about nested block comments, Rust lifetimes or language-specific
    /// interpolations. It never panics; an out-of-range caret is clamped.
    pub fn at_in(text: &str, caret: usize, language: Language) -> Token {
        let caret = floor_boundary(text, caret);
        let xml = language == Language::Xml;
        let mut i = 0usize;
        let mut state = State::Normal;
        while i < text.len() {
            let before = state;
            let rest = &text[i..];
            let c = rest.chars().next().expect("non-empty slice");
            let width = c.len_utf8();
            let start = i;
            match state {
                State::Normal => {
                    if rest.starts_with("//") {
                        state = State::Line;
                        i += 2;
                    } else if rest.starts_with("/*") {
                        state = State::Block;
                        i += 2;
                    } else if xml && rest.starts_with("<!--") {
                        state = State::XmlComment;
                        i += 4;
                    } else if rest.starts_with("\"\"\"") {
                        state = State::RawString;
                        i += 3;
                    } else if c == '"' {
                        state = State::String;
                        i += width;
                    } else if c == '\'' && !xml {
                        state = State::Char;
                        i += width;
                    } else {
                        i += width;
                    }
                }
                State::Line => {
                    i += width;
                    if c == '\n' {
                        state = State::Normal;
                    }
                }
                State::Block => {
                    if rest.starts_with("*/") {
                        state = State::Normal;
                        i += 2;
                    } else {
                        i += width;
                    }
                }
                State::XmlComment => {
                    if rest.starts_with("-->") {
                        state = State::Normal;
                        i += 3;
                    } else {
                        i += width;
                    }
                }
                State::String => {
                    if c == '"' && !escaped(text, i) {
                        state = State::Normal;
                    }
                    i += width;
                }
                State::Char => {
                    if c == '\'' && !escaped(text, i) {
                        state = State::Normal;
                    }
                    i += width;
                }
                State::RawString => {
                    if rest.starts_with("\"\"\"") {
                        state = State::Normal;
                        i += 3;
                    } else {
                        i += width;
                    }
                }
            }
            if caret >= start && caret < i {
                return match (before, state) {
                    (State::String, _)
                    | (_, State::String)
                    | (State::RawString, _)
                    | (_, State::RawString)
                    | (State::Char, _)
                    | (_, State::Char) => Token::String,
                    (State::Line, _)
                    | (_, State::Line)
                    | (State::Block, _)
                    | (_, State::Block)
                    | (State::XmlComment, _)
                    | (_, State::XmlComment) => Token::Comment,
                    _ => plain_token(text, caret),
                };
            }
        }
        match state {
            State::String | State::RawString | State::Char => Token::String,
            State::Line | State::Block | State::XmlComment => Token::Comment,
            State::Normal => plain_token(text, caret),
        }
    }
}

/// Whether the character at `index` is escaped by an odd backslash run.
fn escaped(text: &str, index: usize) -> bool {
    let mut backslashes = 0;
    for c in text[..index].chars().rev() {
        if c == '\\' {
            backslashes += 1;
        } else {
            break;
        }
    }
    backslashes % 2 == 1
}

/// Whether `c` can appear in an identifier.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Largest char boundary at or below `offset` (clamped to the text length).
fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Smallest char boundary at or above `offset` (clamped to the text length).
fn ceil_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while offset < text.len() && !text.is_char_boundary(offset) {
        offset += 1;
    }
    offset
}

/// Token for text outside any string or comment.
fn plain_token(text: &str, caret: usize) -> Token {
    let before = text[..caret].chars().next_back();
    let after = text[caret..].chars().next();
    // Prefer the char before the caret: a caret at the end of `count` is
    // still on the identifier, not on the following space.
    let ch = match before {
        Some(c) if is_word(c) => Some(c),
        _ => after,
    };
    match ch {
        Some(c) if is_word(c) => Token::Identifier,
        Some(c) if c.is_whitespace() => Token::Whitespace,
        Some(_) => Token::Punctuation,
        None => Token::Whitespace,
    }
}

/// The document plus everything the intention matchers may look at.
///
/// Fields are public so a caller can adjust a context in place, but every
/// accessor clamps the raw offsets first: an out-of-date caret or a selection
/// from a stale buffer is harmless.
#[derive(Clone, Debug)]
pub struct Context<'a> {
    pub text: &'a str,
    /// Raw caret byte offset; use [`Context::caret`] for the clamped value.
    pub caret: usize,
    /// Raw selection; use [`Context::selection`] for the clamped value.
    pub selection: Option<Range>,
    pub path: &'a str,
    pub diagnostics: &'a [Diagnostic],
    pub read_only: bool,
}

impl<'a> Context<'a> {
    /// Context for a caret in a document; no selection, diagnostics or
    /// read-only flag.
    pub fn new(text: &'a str, caret: usize, path: &'a str) -> Context<'a> {
        Context {
            text,
            caret,
            selection: None,
            path,
            diagnostics: &[],
            read_only: false,
        }
    }

    /// Attach a selection (clamped on use).
    pub fn with_selection(mut self, selection: Range) -> Self {
        self.selection = Some(selection);
        self
    }

    /// Attach the diagnostics currently known for the document.
    pub fn with_diagnostics(mut self, diagnostics: &'a [Diagnostic]) -> Self {
        self.diagnostics = diagnostics;
        self
    }

    /// Mark the document as read-only, which disables editing actions.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Caret clamped to the document and moved back to a char boundary.
    pub fn caret(&self) -> usize {
        floor_boundary(self.text, self.caret)
    }

    /// Language inferred from [`Context::path`].
    pub fn language(&self) -> Language {
        Language::from_path(self.path)
    }

    /// Token at the caret, using the language's string rules.
    pub fn token(&self) -> Token {
        Token::at_in(self.text, self.caret(), self.language())
    }

    /// Selection clamped to the document, or `None` when it is empty.
    pub fn selection(&self) -> Option<Range> {
        let selection = self.selection?;
        let start = floor_boundary(self.text, selection.start.min(selection.end));
        let end = ceil_boundary(self.text, selection.start.max(selection.end));
        if start >= end {
            None
        } else {
            Some(Range { start, end })
        }
    }

    /// Selected text, or `""` when nothing is selected.
    pub fn selected_text(&self) -> &'a str {
        let text = self.text;
        match self.selection() {
            Some(range) => &text[range.start..range.end],
            None => "",
        }
    }

    /// Byte range of the identifier-like word around the caret, if any.
    pub fn word_at_caret(&self) -> Option<Range> {
        let caret = self.caret();
        if self.token() != Token::Identifier {
            return None;
        }
        let text = self.text;
        let mut start = caret;
        while start > 0 {
            let prev = text[..start].chars().next_back().expect("non-empty prefix");
            if is_word(prev) {
                start -= prev.len_utf8();
            } else {
                break;
            }
        }
        let mut end = caret;
        while end < text.len() {
            let next = text[end..].chars().next().expect("non-empty suffix");
            if is_word(next) {
                end += next.len_utf8();
            } else {
                break;
            }
        }
        Some(Range { start, end })
    }

    /// Text of the identifier at the caret.
    pub fn word_text(&self) -> Option<&'a str> {
        let text = self.text;
        self.word_at_caret().map(|range| &text[range.start..range.end])
    }

    /// The current line without its terminator (`\n` or `\r\n`).
    pub fn line_at_caret(&self) -> Range {
        let caret = self.caret();
        let start = self.text[..caret].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let mut end = self.text[caret..]
            .find('\n')
            .map(|i| caret + i)
            .unwrap_or(self.text.len());
        if end > start && self.text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        Range::new(start, end)
    }

    /// Diagnostics covering the caret, worst severity first.
    ///
    /// Equal severities are ordered by code so the popup is deterministic.
    pub fn diagnostics_at_caret(&self) -> Vec<&'a Diagnostic> {
        let caret = self.caret();
        let mut found: Vec<&'a Diagnostic> = self
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.range.covers(caret))
            .collect();
        found.sort_by(|a, b| {
            a.severity
                .cmp(&b.severity)
                .then_with(|| a.code.cmp(&b.code))
        });
        found
    }
}

/// Which section of the popup an action belongs to.
///
/// The declaration order is the display order: quick fixes come first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    QuickFix,
    Intention,
}

impl Family {
    /// Section heading shown in the popup.
    pub fn title(self) -> &'static str {
        match self {
            Family::QuickFix => "Quick fixes",
            Family::Intention => "Intentions",
        }
    }
}

/// Predicate over a [`Context`] that decides whether an intention applies.
///
/// The combinators make a rule declarative data instead of a closure, so a
/// rule set can be inspected, compared and tested like any other value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Matcher {
    /// Always applies.
    Always,
    /// Exactly this language.
    Language(Language),
    /// Kotlin (either dialect) or Java.
    Jvm,
    /// A non-empty selection exists.
    WithSelection,
    /// Nothing is selected.
    NoSelection,
    /// The token at the caret is this kind.
    Token(Token),
    /// The identifier at the caret is exactly this word.
    Word(&'static str),
    /// The current line, after leading whitespace, starts with this prefix.
    LineStarts(&'static str),
    /// The document is read-only.
    ReadOnly,
    /// A diagnostic with this exact code covers the caret.
    Diagnostic(String),
    /// At least one diagnostic covers the caret.
    HasDiagnostic,
    /// Every child matches; an empty list always matches.
    All(Vec<Matcher>),
    /// At least one child matches; an empty list never matches.
    Any(Vec<Matcher>),
    /// Inverts the child.
    Not(Box<Matcher>),
}

impl Matcher {
    /// Whether the matcher accepts `context`.
    pub fn matches(&self, context: &Context<'_>) -> bool {
        match self {
            Matcher::Always => true,
            Matcher::Language(language) => context.language() == *language,
            Matcher::Jvm => context.language().is_jvm(),
            Matcher::WithSelection => context.selection().is_some(),
            Matcher::NoSelection => context.selection().is_none(),
            Matcher::Token(token) => context.token() == *token,
            Matcher::Word(word) => context.word_text() == Some(*word),
            Matcher::LineStarts(prefix) => {
                let line = context.line_at_caret();
                context.text[line.start..line.end]
                    .trim_start()
                    .starts_with(prefix)
            }
            Matcher::ReadOnly => context.read_only,
            Matcher::Diagnostic(code) => context
                .diagnostics_at_caret()
                .iter()
                .any(|diagnostic| diagnostic.code == *code),
            Matcher::HasDiagnostic => !context.diagnostics_at_caret().is_empty(),
            Matcher::All(children) => children.iter().all(|child| child.matches(context)),
            Matcher::Any(children) => children.iter().any(|child| child.matches(context)),
            Matcher::Not(child) => !child.matches(context),
        }
    }
}

/// One built-in intention: what it offers and when it applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Stable identifier, also used to deduplicate actions.
    pub id: &'static str,
    pub title: &'static str,
    pub family: Family,
    /// Higher numbers are listed first inside a family.
    pub priority: i32,
    pub matcher: Matcher,
    /// Optional submenu, e.g. `Android`.
    pub submenu: Option<&'static str>,
    /// Optional keyboard shortcut shown next to the title.
    pub shortcut: Option<&'static str>,
    /// Whether running it edits the document.
    pub modifies: bool,
}

/// The intention rules shipped for the editor.
///
/// The list is intentionally small and honest: each rule is something the
/// surrounding Rust Studio modules can actually carry out, and ids are stable
/// so a keymap or a settings file can refer to them.
pub fn builtin_rules() -> Vec<Rule> {
    vec![
        Rule {
            id: "editor.optimize-imports",
            title: "Optimize imports",
            family: Family::Intention,
            priority: 30,
            matcher: Matcher::All(vec![
                Matcher::Jvm,
                Matcher::LineStarts("import "),
            ]),
            submenu: None,
            shortcut: Some("Ctrl+Alt+O"),
            modifies: true,
        },
        Rule {
            id: "editor.surround-with",
            title: "Surround with...",
            family: Family::Intention,
            priority: 25,
            matcher: Matcher::WithSelection,
            submenu: None,
            shortcut: Some("Ctrl+Alt+T"),
            modifies: true,
        },
        Rule {
            id: "editor.extract-method",
            title: "Extract method",
            family: Family::Intention,
            priority: 24,
            matcher: Matcher::All(vec![Matcher::Jvm, Matcher::WithSelection]),
            submenu: None,
            shortcut: Some("Ctrl+Alt+M"),
            modifies: true,
        },
        Rule {
            id: "editor.introduce-variable",
            title: "Introduce variable",
            family: Family::Intention,
            priority: 23,
            matcher: Matcher::All(vec![Matcher::Jvm, Matcher::WithSelection]),
            submenu: None,
            shortcut: Some("Ctrl+Alt+V"),
            modifies: true,
        },
        Rule {
            id: "android.replace-with-resource",
            title: "Replace with resource",
            family: Family::Intention,
            priority: 22,
            matcher: Matcher::All(vec![
                Matcher::Any(vec![Matcher::Language(Language::Kotlin), Matcher::Language(Language::Xml)]),
                Matcher::Token(Token::String),
            ]),
            submenu: Some("Android"),
            shortcut: None,
            modifies: true,
        },
        Rule {
            id: "kotlin.convert-to-raw-string",
            title: "Convert to raw string",
            family: Family::Intention,
            priority: 20,
            matcher: Matcher::All(vec![
                Matcher::Language(Language::Kotlin),
                Matcher::Token(Token::String),
            ]),
            submenu: None,
            shortcut: None,
            modifies: true,
        },
        Rule {
            id: "editor.invert-condition",
            title: "Invert condition",
            family: Family::Intention,
            priority: 18,
            matcher: Matcher::All(vec![Matcher::Jvm, Matcher::Word("if")]),
            submenu: None,
            shortcut: None,
            modifies: true,
        },
        Rule {
            id: "xml.extract-style",
            title: "Extract style",
            family: Family::Intention,
            priority: 16,
            matcher: Matcher::Language(Language::Xml),
            submenu: Some("Android"),
            shortcut: None,
            modifies: true,
        },
        Rule {
            id: "editor.suppress-warning",
            title: "Suppress inspection",
            family: Family::Intention,
            priority: 15,
            matcher: Matcher::HasDiagnostic,
            submenu: None,
            shortcut: None,
            modifies: true,
        },
        Rule {
            id: "editor.comment-line-to-block",
            title: "Convert line comment to block comment",
            family: Family::Intention,
            priority: 12,
            matcher: Matcher::All(vec![
                Matcher::Token(Token::Comment),
                Matcher::LineStarts("//"),
            ]),
            submenu: None,
            shortcut: None,
            modifies: true,
        },
        Rule {
            id: "editor.comment-block-to-line",
            title: "Convert block comment to line comment",
            family: Family::Intention,
            priority: 11,
            matcher: Matcher::All(vec![
                Matcher::Token(Token::Comment),
                Matcher::LineStarts("/*"),
            ]),
            submenu: None,
            shortcut: None,
            modifies: true,
        },
        Rule {
            id: "gradle.add-dependency",
            title: "Add dependency",
            family: Family::Intention,
            priority: 10,
            matcher: Matcher::All(vec![
                Matcher::Language(Language::GradleKotlin),
                Matcher::Word("dependencies"),
            ]),
            submenu: None,
            shortcut: None,
            modifies: true,
        },
        Rule {
            id: "editor.show-documentation",
            title: "Show quick documentation",
            family: Family::Intention,
            priority: 6,
            matcher: Matcher::All(vec![Matcher::Jvm, Matcher::Token(Token::Identifier)]),
            submenu: None,
            shortcut: Some("Ctrl+Q"),
            modifies: false,
        },
        Rule {
            id: "editor.copy-reference",
            title: "Copy reference",
            family: Family::Intention,
            priority: 5,
            matcher: Matcher::Token(Token::Identifier),
            submenu: None,
            shortcut: Some("Ctrl+Alt+Shift+C"),
            modifies: false,
        },
        Rule {
            id: "java.convert-to-kotlin",
            title: "Convert Java file to Kotlin",
            family: Family::Intention,
            priority: 2,
            matcher: Matcher::Language(Language::Java),
            submenu: None,
            shortcut: None,
            modifies: true,
        },
    ]
}

/// One entry of the Alt+Enter popup, ready to render.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub id: String,
    pub title: String,
    pub family: Family,
    pub priority: i32,
    pub submenu: Option<String>,
    pub shortcut: Option<String>,
    /// Why the action cannot run now; `None` when it is enabled.
    pub disabled: Option<String>,
    /// Whether running it edits the document.
    pub modifies: bool,
}

impl Action {
    /// Whether the action can run in the current context.
    pub fn is_enabled(&self) -> bool {
        self.disabled.is_none()
    }

    /// Label as the popup renders it: the title plus shortcut or the reason
    /// it is disabled.
    pub fn label(&self) -> String {
        match (&self.disabled, &self.shortcut) {
            (Some(reason), _) => format!("{} ({})", self.title, reason),
            (None, Some(shortcut)) => format!("{} ({})", self.title, shortcut),
            (None, None) => self.title.clone(),
        }
    }
}

/// Title of the quick fix that repairs a diagnostic code, when one is known.
///
/// Codes are matched exactly as the producing tool spells them; unknown codes
/// simply contribute no quick fix (a real LSP layer would supply its own).
pub fn quick_fix_title(code: &str) -> Option<&'static str> {
    match code {
        "UNUSED_IMPORT" => Some("Remove unused import"),
        "UNUSED_VARIABLE" => Some("Remove unused variable"),
        "UNUSED_PARAMETER" => Some("Remove unused parameter"),
        "UNRESOLVED_REFERENCE" => Some("Create declaration"),
        "MISSING_STRING_RESOURCE" | "UNKNOWN_RESOURCE" => Some("Create resource"),
        "TYPE_MISMATCH" => Some("Cast to the expected type"),
        "UNREACHABLE_CODE" => Some("Remove unreachable code"),
        "DEPRECATION" => Some("Replace the deprecated call"),
        "UNNECESSARY_NOT_NULL_ASSERTION" => Some("Remove unnecessary `!!`"),
        "UNNECESSARY_SAFE_CALL" => Some("Replace the safe call"),
        "REDUNDANT_VISIBILITY_MODIFIER" => Some("Remove the redundant modifier"),
        "AndroidLintUnusedResources" => Some("Remove the unused resource"),
        "AndroidLintMissingTranslation" => Some("Add a translation"),
        "AndroidLintHardcodedText" => Some("Extract the string resource"),
        _ => None,
    }
}

/// Priority of a quick fix, so errors sort above warnings and info.
fn severity_priority(severity: Severity) -> i32 {
    match severity {
        Severity::Error => 300,
        Severity::Warning => 200,
        Severity::Info => 100,
    }
}

/// Every action available at the context's caret, in popup order.
///
/// Quick fixes from the diagnostics covering the caret come first, one per
/// distinct code, then the matching intention rules. Actions that would edit a
/// read-only document stay listed but carry [`READ_ONLY_REASON`] as their
/// `disabled` text, matching the IDE's greyed-out entries.
pub fn available(context: &Context<'_>) -> Vec<Action> {
    let mut actions: Vec<Action> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for diagnostic in context.diagnostics_at_caret() {
        let Some(title) = quick_fix_title(&diagnostic.code) else {
            continue;
        };
        let id = format!("quickfix.{}", diagnostic.code);
        if !seen.insert(id.clone()) {
            continue;
        }
        actions.push(Action {
            id,
            title: title.to_string(),
            family: Family::QuickFix,
            priority: severity_priority(diagnostic.severity),
            submenu: None,
            shortcut: None,
            disabled: context.read_only.then(|| READ_ONLY_REASON.to_string()),
            modifies: true,
        });
    }

    for rule in builtin_rules() {
        if !rule.matcher.matches(context) || !seen.insert(rule.id.to_string()) {
            continue;
        }
        actions.push(Action {
            id: rule.id.to_string(),
            title: rule.title.to_string(),
            family: rule.family,
            priority: rule.priority,
            submenu: rule.submenu.map(str::to_string),
            shortcut: rule.shortcut.map(str::to_string),
            disabled: if context.read_only && rule.modifies {
                Some(READ_ONLY_REASON.to_string())
            } else {
                None
            },
            modifies: rule.modifies,
        });
    }

    actions.sort_by(|a, b| {
        a.family
            .cmp(&b.family)
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| a.title.cmp(&b.title))
    });
    actions
}

/// One family's group of actions in the popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub family: Family,
    pub actions: Vec<Action>,
}

impl Section {
    /// Section heading.
    pub fn title(&self) -> &'static str {
        self.family.title()
    }
}

/// The grouped Alt+Enter menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Popup {
    pub sections: Vec<Section>,
}

impl Popup {
    /// Build the popup for a context: [`available`] grouped by family.
    ///
    /// Empty families are dropped, so a context with no diagnostic has only
    /// an intentions section.
    pub fn build(context: &Context<'_>) -> Popup {
        let actions = available(context);
        let mut sections = Vec::new();
        for family in [Family::QuickFix, Family::Intention] {
            let group: Vec<Action> = actions
                .iter()
                .filter(|action| action.family == family)
                .cloned()
                .collect();
            if !group.is_empty() {
                sections.push(Section {
                    family,
                    actions: group,
                });
            }
        }
        Popup { sections }
    }

    /// Total number of actions.
    pub fn len(&self) -> usize {
        self.sections.iter().map(|section| section.actions.len()).sum()
    }

    /// Whether the popup has no actions at all.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every action in display order.
    pub fn actions(&self) -> Vec<&Action> {
        self.sections
            .iter()
            .flat_map(|section| section.actions.iter())
            .collect()
    }

    /// Number of actions that can actually run.
    pub fn enabled(&self) -> usize {
        self.actions().into_iter().filter(|action| action.is_enabled()).count()
    }

    /// First enabled action - what Enter would run.
    pub fn default_action(&self) -> Option<&Action> {
        self.actions().into_iter().find(|action| action.is_enabled())
    }

    /// Action with the given id, if the popup contains it.
    pub fn find(&self, id: &str) -> Option<&Action> {
        self.actions().into_iter().find(|action| action.id == id)
    }

    /// Render the popup as plain text lines, as a status bar or a test sees it.
    pub fn render(&self) -> String {
        let mut lines = Vec::new();
        for section in &self.sections {
            lines.push(format!("{} ({})", section.title(), section.actions.len()));
            for action in &section.actions {
                lines.push(format!("  {}", action.label()));
            }
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A realistic Kotlin document used by the context tests.
    const KOTLIN: &str = r#"package com.example.notes

import com.example.model.Note

/** One saved note. */
class NoteValidator {
    fun validate(note: Note): Boolean {
        // A blank title is not allowed.
        if (note.title.isBlank()) {
            return false
        }
        val message = "title must not be blank"
        return message.isNotEmpty()
    }
}
"#;

    /// Byte offset of the first occurrence of `needle`.
    fn at(text: &str, needle: &str) -> usize {
        text.find(needle)
            .unwrap_or_else(|| panic!("missing {needle:?}"))
    }

    fn ids(actions: &[Action]) -> Vec<&str> {
        actions.iter().map(|action| action.id.as_str()).collect()
    }

    #[test]
    fn range_new_orders_endpoints() {
        assert_eq!(Range::new(4, 9), Range { start: 4, end: 9 });
        assert_eq!(Range::new(9, 4), Range { start: 4, end: 9 });
        assert_eq!(Range::empty(3).len(), 0);
        assert!(Range::empty(3).is_empty());
    }

    #[test]
    fn range_covers_both_endpoints() {
        let range = Range::new(10, 20);
        assert!(range.covers(10));
        assert!(range.covers(15));
        assert!(range.covers(20));
        assert!(!range.covers(9));
        assert!(!range.covers(21));
    }

    #[test]
    fn range_intersects_needs_real_overlap() {
        assert!(Range::new(0, 5).intersects(&Range::new(3, 8)));
        assert!(Range::new(3, 8).intersects(&Range::new(0, 5)));
        // Touching endpoints do not overlap in half-open ranges.
        assert!(!Range::new(0, 5).intersects(&Range::new(5, 10)));
        // Empty ranges never intersect.
        assert!(!Range::empty(3).intersects(&Range::new(0, 10)));
    }

    #[test]
    fn language_from_path_covers_android_files() {
        assert_eq!(Language::from_path("Main.kt"), Language::Kotlin);
        assert_eq!(Language::from_path("build.gradle.kts"), Language::GradleKotlin);
        assert_eq!(Language::from_path("Note.java"), Language::Java);
        assert_eq!(Language::from_path("res/layout/activity_main.xml"), Language::Xml);
        assert_eq!(Language::from_path("C:\\src\\Main.KT"), Language::Kotlin);
        assert_eq!(Language::from_path("README.md"), Language::Other);
        assert_eq!(Language::from_path(""), Language::Other);
    }

    #[test]
    fn language_classifies_kotlin_dialects_and_jvm() {
        assert!(Language::Kotlin.is_kotlin());
        assert!(Language::GradleKotlin.is_kotlin());
        assert!(!Language::Java.is_kotlin());
        assert!(Language::GradleKotlin.is_jvm());
        assert!(Language::Java.is_jvm());
        assert!(!Language::Xml.is_jvm());
    }

    #[test]
    fn token_reports_identifier_at_caret() {
        let caret = at(KOTLIN, "NoteValidator") + 3;
        assert_eq!(Token::at(KOTLIN, caret), Token::Identifier);
    }

    #[test]
    fn token_reports_string_including_the_closing_quote() {
        let open = at(KOTLIN, "must not");
        assert_eq!(Token::at(KOTLIN, open), Token::String);
        let closing = KOTLIN[..].find("blank\"").expect("closing quote") + "blank".len();
        assert_eq!(Token::at(KOTLIN, closing), Token::String);
    }

    #[test]
    fn token_reports_escaped_quote_inside_a_string() {
        let text = r#"val s = "say \"hi\" now""#;
        assert_eq!(Token::at(text, at(text, "hi")), Token::String);
        // The escaped quotes do not end the string; the last one does.
        assert_eq!(Token::at(text, text.len()), Token::Whitespace);
    }

    #[test]
    fn token_reports_kotlin_raw_string() {
        let text = r#"val json = """{"a": 1}""""#;
        assert_eq!(Token::at(text, at(text, ": 1")), Token::String);
    }

    #[test]
    fn token_reports_line_and_block_comments() {
        assert_eq!(Token::at(KOTLIN, at(KOTLIN, "blank title")), Token::Comment);
        let text = "val x = 1 /* inline note */ + 2";
        assert_eq!(Token::at(text, at(text, "note")), Token::Comment);
        // Code after the comment ends is code again.
        assert_eq!(Token::at(text, at(text, "+ 2") + 2), Token::Identifier);
    }

    #[test]
    fn token_reports_xml_comment_and_attribute() {
        let layout = r#"<TextView android:text="Hello" />"#;
        assert_eq!(
            Token::at_in(layout, at(layout, "Hello"), Language::Xml),
            Token::String
        );
        let commented = "<!-- keep me -->\n<TextView />";
        assert_eq!(
            Token::at_in(commented, at(commented, "keep"), Language::Xml),
            Token::Comment
        );
    }

    #[test]
    fn token_ignores_xml_apostrophes() {
        let text = "<string name=\"x\">Don't stop</string>";
        assert_eq!(
            Token::at_in(text, at(text, "stop"), Language::Xml),
            Token::Identifier
        );
    }

    #[test]
    fn token_survives_out_of_bounds_and_unicode_carets() {
        let text = "é \"ü\" // 漢";
        // Inside the two-byte é, past the end, and on every other offset.
        for caret in 0..=text.len() + 4 {
            let _ = Token::at(text, caret);
            let _ = Token::at_in(text, caret, Language::Xml);
        }
        assert_eq!(Token::at(text, 1), Token::Identifier);
    }

    #[test]
    fn context_clamps_caret_to_a_char_boundary() {
        let text = "é";
        let context = Context::new(text, 1, "Main.kt");
        // Byte 1 is inside é; the clamped caret is the char start.
        assert_eq!(context.caret(), 0);
        assert_eq!(context.token(), Token::Identifier);
        let past_end = Context::new(text, 100, "Main.kt");
        assert_eq!(past_end.caret(), text.len());
    }

    #[test]
    fn word_at_caret_spans_the_whole_identifier() {
        let context = Context::new(KOTLIN, at(KOTLIN, "validate") + 2, "NoteValidator.kt");
        let range = context.word_at_caret().expect("identifier");
        assert_eq!(&KOTLIN[range.start..range.end], "validate");
        assert_eq!(context.word_text(), Some("validate"));
    }

    #[test]
    fn word_text_is_none_in_whitespace() {
        // The indentation run before `fun`: the caret is between two spaces.
        let context = Context::new(KOTLIN, at(KOTLIN, "\n    fun") + 2, "Main.kt");
        assert_eq!(context.word_at_caret(), None);
        assert_eq!(context.word_text(), None);
    }

    #[test]
    fn line_at_caret_excludes_the_terminator() {
        let text = "first\r\nsecond\r\nthird";
        let context = Context::new(text, at(text, "second") + 2, "Main.kt");
        let line = context.line_at_caret();
        assert_eq!(&text[line.start..line.end], "second");
        // The last line has no terminator.
        let last = Context::new(text, text.len(), "Main.kt");
        let line = last.line_at_caret();
        assert_eq!(&text[line.start..line.end], "third");
    }

    #[test]
    fn selection_is_clamped_and_empty_selection_ignored() {
        let text = "é abc";
        // Byte 1 is inside é and byte 4 is inside "abc": both are clamped.
        let context = Context::new(text, 0, "Main.kt").with_selection(Range::new(1, 4));
        let selection = context.selection().expect("clamped selection");
        assert_eq!(&text[selection.start..selection.end], "é a");
        let empty = Context::new(text, 0, "Main.kt").with_selection(Range::empty(2));
        assert_eq!(empty.selection(), None);
        let past_end = Context::new(text, 0, "Main.kt").with_selection(Range::new(0, 100));
        assert_eq!(past_end.selection(), Some(Range::new(0, text.len())));
    }

    #[test]
    fn selected_text_returns_the_slice() {
        let text = "val answer = 42";
        let context =
            Context::new(text, 0, "Main.kt").with_selection(Range::new(4, 10));
        assert_eq!(context.selected_text(), "answer");
        let none = Context::new(text, 0, "Main.kt");
        assert_eq!(none.selected_text(), "");
    }

    #[test]
    fn diagnostics_at_caret_orders_worst_first() {
        let diagnostics = [
            Diagnostic::new(Range::new(0, KOTLIN.len()), Severity::Warning, "UNUSED_VARIABLE", "unused"),
            Diagnostic::new(Range::new(0, KOTLIN.len()), Severity::Error, "UNRESOLVED_REFERENCE", "unresolved"),
            Diagnostic::new(Range::new(200, 220), Severity::Error, "TYPE_MISMATCH", "elsewhere"),
        ];
        let context =
            Context::new(KOTLIN, at(KOTLIN, "message"), "NoteValidator.kt").with_diagnostics(&diagnostics);
        let found = context.diagnostics_at_caret();
        let codes: Vec<&str> = found.iter().map(|diagnostic| diagnostic.code.as_str()).collect();
        assert_eq!(codes, ["UNRESOLVED_REFERENCE", "UNUSED_VARIABLE"]);
    }

    #[test]
    fn matcher_all_any_and_not() {
        let context = Context::new(KOTLIN, at(KOTLIN, "must not"), "NoteValidator.kt");
        assert!(Matcher::All(vec![]).matches(&context));
        assert!(!Matcher::Any(vec![]).matches(&context));
        assert!(Matcher::All(vec![
            Matcher::Language(Language::Kotlin),
            Matcher::Token(Token::String),
        ])
        .matches(&context));
        assert!(Matcher::Any(vec![
            Matcher::Token(Token::Comment),
            Matcher::Token(Token::String),
        ])
        .matches(&context));
        assert!(!Matcher::Not(Box::new(Matcher::Token(Token::String))).matches(&context));
        assert!(Matcher::Not(Box::new(Matcher::Token(Token::Comment))).matches(&context));
    }

    #[test]
    fn matcher_word_and_line_prefix() {
        let condition = Context::new(KOTLIN, at(KOTLIN, "if (note") + 1, "NoteValidator.kt");
        assert!(Matcher::Word("if").matches(&condition));
        assert!(!Matcher::Word("when").matches(&condition));

        let import = Context::new(KOTLIN, at(KOTLIN, "import com") + 2, "NoteValidator.kt");
        assert!(Matcher::LineStarts("import ").matches(&import));
        assert!(!Matcher::LineStarts("package ").matches(&import));
    }

    #[test]
    fn matcher_diagnostic_and_has_diagnostic() {
        let diagnostics = [Diagnostic::new(
            Range::new(0, KOTLIN.len()),
            Severity::Error,
            "TYPE_MISMATCH",
            "type mismatch",
        )];
        let context = Context::new(KOTLIN, 0, "NoteValidator.kt").with_diagnostics(&diagnostics);
        assert!(Matcher::Diagnostic("TYPE_MISMATCH".to_string()).matches(&context));
        assert!(!Matcher::Diagnostic("UNUSED_VARIABLE".to_string()).matches(&context));
        assert!(Matcher::HasDiagnostic.matches(&context));

        let clean = Context::new(KOTLIN, 0, "NoteValidator.kt");
        assert!(!Matcher::HasDiagnostic.matches(&clean));
    }

    #[test]
    fn builtin_rule_ids_are_unique() {
        let rules = builtin_rules();
        let ids: BTreeSet<&str> = rules.iter().map(|rule| rule.id).collect();
        assert_eq!(ids.len(), rules.len());
        assert!(rules.len() >= 10);
        assert!(rules.iter().any(|rule| rule.family == Family::Intention));
    }

    #[test]
    fn available_prioritizes_string_actions_inside_a_string() {
        let context = Context::new(KOTLIN, at(KOTLIN, "must not"), "NoteValidator.kt");
        let actions = available(&context);
        let titles: Vec<&str> = actions.iter().map(|action| action.title.as_str()).collect();
        assert_eq!(titles, ["Replace with resource", "Convert to raw string"]);
    }

    #[test]
    fn available_offers_optimize_imports_on_an_import_line() {
        let context =
            Context::new(KOTLIN, at(KOTLIN, "import com.example.model") + 7, "NoteValidator.kt");
        let actions = available(&context);
        assert_eq!(actions[0].id, "editor.optimize-imports");
        assert_eq!(actions[0].shortcut.as_deref(), Some("Ctrl+Alt+O"));
    }

    #[test]
    fn available_inverts_an_if_condition() {
        let context = Context::new(KOTLIN, at(KOTLIN, "if (note") + 1, "NoteValidator.kt");
        assert_eq!(
            ids(&available(&context)),
            [
                "editor.invert-condition",
                "editor.show-documentation",
                "editor.copy-reference",
            ]
        );
    }

    #[test]
    fn available_offers_java_conversion_last() {
        let text = "class Main { }";
        let context = Context::new(text, at(text, "Main"), "Main.java");
        assert_eq!(
            ids(&available(&context)),
            [
                "editor.show-documentation",
                "editor.copy-reference",
                "java.convert-to-kotlin",
            ]
        );
    }

    #[test]
    fn quick_fixes_come_before_intentions() {
        let diagnostics = [
            Diagnostic::new(Range::new(0, KOTLIN.len()), Severity::Warning, "UNUSED_VARIABLE", "unused"),
            Diagnostic::new(Range::new(0, KOTLIN.len()), Severity::Error, "UNRESOLVED_REFERENCE", "unresolved"),
        ];
        let context = Context::new(KOTLIN, at(KOTLIN, "message"), "NoteValidator.kt")
            .with_diagnostics(&diagnostics);
        let actions = available(&context);
        assert_eq!(actions[0].family, Family::QuickFix);
        assert_eq!(actions[0].title, "Create declaration");
        assert_eq!(actions[1].family, Family::QuickFix);
        assert_eq!(actions[1].title, "Remove unused variable");
        assert!(actions[2..].iter().all(|action| action.family == Family::Intention));
    }

    #[test]
    fn quick_fix_titles_are_known_per_code() {
        assert_eq!(quick_fix_title("UNUSED_IMPORT"), Some("Remove unused import"));
        assert_eq!(quick_fix_title("AndroidLintMissingTranslation"), Some("Add a translation"));
        assert_eq!(quick_fix_title("NOT_A_REAL_CODE"), None);
        assert_eq!(quick_fix_title(""), None);
    }

    #[test]
    fn duplicate_quick_fixes_for_the_same_code_appear_once() {
        let diagnostics = [
            Diagnostic::new(Range::new(0, 40), Severity::Warning, "UNUSED_VARIABLE", "first"),
            Diagnostic::new(Range::new(0, 40), Severity::Warning, "UNUSED_VARIABLE", "second"),
        ];
        let context = Context::new(KOTLIN, 0, "NoteValidator.kt").with_diagnostics(&diagnostics);
        let quick: Vec<Action> = available(&context)
            .into_iter()
            .filter(|action| action.family == Family::QuickFix)
            .collect();
        assert_eq!(quick.len(), 1);
        assert_eq!(quick[0].id, "quickfix.UNUSED_VARIABLE");
    }

    #[test]
    fn read_only_disables_editing_actions_but_not_navigation() {
        let context = Context::new(KOTLIN, at(KOTLIN, "import com") + 2, "NoteValidator.kt")
            .read_only(true);
        let actions = available(&context);
        let imports = actions
            .iter()
            .find(|action| action.id == "editor.optimize-imports")
            .expect("optimize imports");
        assert!(!imports.is_enabled());
        assert_eq!(imports.disabled.as_deref(), Some(READ_ONLY_REASON));
        let docs = actions
            .iter()
            .find(|action| action.id == "editor.show-documentation")
            .expect("documentation");
        assert!(docs.is_enabled());
        assert!(!docs.modifies);
    }

    #[test]
    fn popup_groups_actions_into_family_sections() {
        let diagnostics = [Diagnostic::new(
            Range::new(0, KOTLIN.len()),
            Severity::Warning,
            "UNUSED_VARIABLE",
            "unused",
        )];
        let context = Context::new(KOTLIN, at(KOTLIN, "must not"), "NoteValidator.kt")
            .with_diagnostics(&diagnostics);
        let popup = Popup::build(&context);
        assert_eq!(popup.sections.len(), 2);
        assert_eq!(popup.sections[0].family, Family::QuickFix);
        assert_eq!(popup.sections[1].family, Family::Intention);
        assert_eq!(popup.len(), 1 + popup.sections[1].actions.len());
        assert!(!popup.is_empty());
    }

    #[test]
    fn popup_render_lists_sections_and_labels() {
        let context = Context::new(KOTLIN, at(KOTLIN, "must not"), "NoteValidator.kt");
        let popup = Popup::build(&context);
        assert_eq!(
            popup.render(),
            "Intentions (2)\n  Replace with resource\n  Convert to raw string"
        );
    }

    #[test]
    fn popup_default_action_is_the_first_enabled() {
        let diagnostics = [Diagnostic::new(
            Range::new(0, KOTLIN.len()),
            Severity::Error,
            "UNRESOLVED_REFERENCE",
            "unresolved",
        )];
        let context = Context::new(KOTLIN, at(KOTLIN, "message"), "NoteValidator.kt")
            .with_diagnostics(&diagnostics)
            .read_only(true);
        let popup = Popup::build(&context);
        // The quick fix and the suppress intention are disabled by the
        // read-only flag, so the first enabled intention wins.
        let default = popup.default_action().expect("an enabled action");
        assert_eq!(default.id, "editor.show-documentation");
        assert_eq!(popup.enabled(), 2);
    }

    #[test]
    fn popup_find_returns_action_by_id() {
        let context = Context::new(KOTLIN, at(KOTLIN, "must not"), "NoteValidator.kt");
        let popup = Popup::build(&context);
        assert!(popup.find("kotlin.convert-to-raw-string").is_some());
        assert!(popup.find("quickfix.UNUSED_VARIABLE").is_none());
    }

    #[test]
    fn malformed_documents_never_panic() {
        let samples = [
            "",
            "é",
            "\"",
            "\"\"\"",
            "/*",
            "/*/",
            "//\n",
            "\\\"",
            "''",
            "<!--",
            "a\u{1F600}b",
            "val s = \"unterminated",
        ];
        for text in samples {
            for caret in 0..=text.len() + 2 {
                let _ = Token::at(text, caret);
                let _ = Token::at_in(text, caret, Language::Xml);
                let context = Context::new(text, caret, "Weird.kt")
                    .with_selection(Range::new(caret, caret / 2));
                let _ = context.caret();
                let _ = context.token();
                let _ = context.word_at_caret();
                let _ = context.line_at_caret();
                let _ = context.selected_text();
                let popup = Popup::build(&context);
                let _ = popup.render();
                let _ = popup.default_action();
            }
        }
    }
}
