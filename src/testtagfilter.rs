//! JUnit tag filtering for the Test Runner (catalog RS-637).
//!
//! JUnit 5 marks a test with `@Tag("fast")`, and a run can then be narrowed to
//! a subset with a *tag expression*. Gradle (`includeTags` / `excludeTags`),
//! the JUnit Platform launcher and the IDE's own run configuration all speak
//! the same little language:
//!
//! ```text
//! expression := term ( '|' term )*        // or
//! term       := factor ( '&' factor )*    // and
//! factor     := '!' factor | '(' expression ')' | tag
//! ```
//!
//! `&` binds tighter than `|`, `!` binds tighter than both, and whitespace is
//! ignored between tokens. A tag is any run of characters that is not
//! whitespace and not one of `( ) ! & |`. Examples:
//!
//! ```text
//! fast                         only tests tagged fast
//! fast & ui                    both tags
//! fast | ui & !network         ui & !network is evaluated first
//! !(slow | flaky)              neither tag
//! ```
//!
//! An *include* expression keeps matching tests, an *exclude* expression
//! removes them, and an exclusion always wins: a test tagged both `fast` and
//! `slow` is dropped by `exclude slow` even though it matched `fast`.
//!
//! # Reading tags from source
//!
//! [`discover_tags`] scans Java or Kotlin source text for `@Tag` annotations,
//! in every shape JUnit accepts:
//!
//! ```text
//! @Tag("fast")                              shorthand
//! @Tag(value = "fast")                      named value
//! @org.junit.jupiter.api.Tag("fast")         fully qualified
//! @Tags({@Tag("fast"), @Tag("ui")})          container annotation
//! ```
//!
//! Comments, string literals and character literals are skipped, so a tag
//! mentioned in a comment or in test data is not a tag of the test.
//!
//! Malformed input never panics: an unterminated expression returns a
//! [`TagError`] with the position of the problem, and an unterminated comment
//! or string in source text simply ends the scan.
//!
//! This module is std-only and self-contained, so it compiles and tests on its
//! own: `rustc --edition 2021 --test src/testtagfilter.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Deepest nesting of `!` and parentheses the parser accepts.
///
/// Real expressions are a handful of tokens deep; the limit only exists so a
/// pathological input cannot overflow the stack while parsing or evaluating.
const MAX_DEPTH: usize = 256;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Why a tag expression could not be parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagErrorKind {
    /// The text was empty or only whitespace.
    Empty,
    /// An operator had nothing to its left or `!` had nothing to negate.
    MissingOperand,
    /// Two operands appeared with no `&` or `|` between them.
    MissingOperator,
    /// A `(` was never closed.
    UnclosedParenthesis,
    /// A `)` had no matching `(`.
    UnmatchedParenthesis,
    /// More than [`MAX_DEPTH`] nested `!` or parentheses.
    TooDeep,
}

impl TagErrorKind {
    /// Human-readable description of the problem.
    pub fn message(self) -> &'static str {
        match self {
            TagErrorKind::Empty => "the tag expression is empty",
            TagErrorKind::MissingOperand => "expected a tag name, '!' or '('",
            TagErrorKind::MissingOperator => "expected '&' or '|' between tags",
            TagErrorKind::UnclosedParenthesis => "missing ')'",
            TagErrorKind::UnmatchedParenthesis => "unexpected ')'",
            TagErrorKind::TooDeep => "the tag expression is nested too deeply",
        }
    }
}

/// A parse error with the character position that caused it.
///
/// `position` is a zero-based character index into the expression text (not a
/// byte offset), so it is meaningful for Unicode tag names too. [`Display`]
/// prints a one-based column.
///
/// [`Display`]: fmt::Display
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagError {
    pub kind: TagErrorKind,
    pub position: usize,
}

impl TagError {
    /// Build an error.
    pub fn new(kind: TagErrorKind, position: usize) -> TagError {
        TagError { kind, position }
    }

    /// Shortcut for [`TagErrorKind::message`].
    pub fn message(&self) -> &'static str {
        self.kind.message()
    }
}

impl fmt::Display for TagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at column {}", self.kind.message(), self.position + 1)
    }
}

impl std::error::Error for TagError {}

// ---------------------------------------------------------------------------
// Tag set
// ---------------------------------------------------------------------------

/// The tags of one test, kept sorted and free of duplicates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagSet {
    tags: BTreeSet<String>,
}

impl TagSet {
    /// An empty set.
    pub fn new() -> TagSet {
        TagSet::default()
    }

    /// Build a set from anything string-like.
    pub fn from_tags<I, S>(tags: I) -> TagSet
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut set = TagSet::new();
        for tag in tags {
            set.insert(tag);
        }
        set
    }

    /// Parse a comma-separated tag list, as written in an IDE field.
    ///
    /// Entries are trimmed and blanks are dropped, so `"fast, , ui"` is the
    /// two-tag set {fast, ui}.
    pub fn from_csv(text: &str) -> TagSet {
        TagSet::from_tags(text.split(','))
    }

    /// Add one tag. Surrounding whitespace is trimmed and an empty tag is
    /// ignored. Returns whether the set changed.
    pub fn insert(&mut self, tag: impl AsRef<str>) -> bool {
        let tag = tag.as_ref().trim();
        if tag.is_empty() {
            return false;
        }
        self.tags.insert(tag.to_string())
    }

    /// Remove one tag (trimmed like [`insert`](TagSet::insert)).
    pub fn remove(&mut self, tag: &str) -> bool {
        self.tags.remove(tag.trim())
    }

    /// Whether the set contains `tag`.
    pub fn contains(&self, tag: &str) -> bool {
        self.tags.contains(tag)
    }

    /// Number of distinct tags.
    pub fn len(&self) -> usize {
        self.tags.len()
    }

    /// True when the test has no tags.
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty()
    }

    /// Iterate the tags in sorted order.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.tags.iter().map(String::as_str)
    }

    /// Owned copy of the tags in sorted order.
    pub fn to_vec(&self) -> Vec<String> {
        self.tags.iter().cloned().collect()
    }

    /// Drop every tag.
    pub fn clear(&mut self) {
        self.tags.clear();
    }

    /// Evaluate `expression` against this set.
    pub fn matches(&self, expression: &TagExpression) -> bool {
        expression.matches(self)
    }
}

impl fmt::Display for TagSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for tag in self.iter() {
            if !first {
                f.write_str(", ")?;
            }
            f.write_str(tag)?;
            first = false;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Tag expressions
// ---------------------------------------------------------------------------

/// A parsed JUnit Platform tag expression.
///
/// Build it with [`parse`](TagExpression::parse), test a set with
/// [`matches`](TagExpression::matches), and render it back with [`Display`]
/// (the printed form always reparses to the same tree).
///
/// [`Display`]: fmt::Display
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagExpression {
    /// A bare tag name; matches when the test carries it.
    Tag(String),
    /// `!operand`.
    Not(Box<TagExpression>),
    /// `left & right`.
    And(Box<TagExpression>, Box<TagExpression>),
    /// `left | right`.
    Or(Box<TagExpression>, Box<TagExpression>),
}

impl TagExpression {
    /// Parse one expression.
    ///
    /// Whitespace between tokens is ignored; an empty string is an error.
    pub fn parse(text: &str) -> Result<TagExpression, TagError> {
        let tokens = tokenize(text);
        let end = text.chars().count();
        if tokens.is_empty() {
            return Err(TagError::new(TagErrorKind::Empty, 0));
        }

        let mut parser = Parser::new(tokens, end);
        let expression = parser.parse_or()?;
        match parser.peek() {
            None => Ok(expression),
            Some(token) => {
                let kind = if token.kind == TokenKind::Close {
                    TagErrorKind::UnmatchedParenthesis
                } else {
                    TagErrorKind::MissingOperator
                };
                Err(TagError::new(kind, token.position))
            }
        }
    }

    /// Whether `tags` satisfies this expression.
    ///
    /// A negated tag matches a test that does not carry it, including a test
    /// with no tags at all.
    pub fn matches(&self, tags: &TagSet) -> bool {
        match self {
            TagExpression::Tag(name) => tags.contains(name),
            TagExpression::Not(inner) => !inner.matches(tags),
            TagExpression::And(left, right) => left.matches(tags) && right.matches(tags),
            TagExpression::Or(left, right) => left.matches(tags) || right.matches(tags),
        }
    }

    /// Every tag name the expression mentions, sorted and deduplicated.
    pub fn tag_names(&self) -> BTreeSet<&str> {
        let mut names = BTreeSet::new();
        self.collect_tag_names(&mut names);
        names
    }

    fn collect_tag_names<'a>(&'a self, names: &mut BTreeSet<&'a str>) {
        match self {
            TagExpression::Tag(name) => {
                names.insert(name.as_str());
            }
            TagExpression::Not(inner) => inner.collect_tag_names(names),
            TagExpression::And(left, right) | TagExpression::Or(left, right) => {
                left.collect_tag_names(names);
                right.collect_tag_names(names);
            }
        }
    }

    /// Binding strength, used to print the fewest parentheses that still
    /// reparse to the same tree.
    fn precedence(&self) -> u8 {
        match self {
            TagExpression::Or(..) => 1,
            TagExpression::And(..) => 2,
            TagExpression::Not(..) => 3,
            TagExpression::Tag(..) => 4,
        }
    }
}

impl fmt::Display for TagExpression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TagExpression::Tag(name) => f.write_str(name),
            TagExpression::Not(inner) => {
                f.write_str("!")?;
                write_operand(f, inner, 3)
            }
            TagExpression::And(left, right) => {
                write_operand(f, left, 2)?;
                f.write_str(" & ")?;
                write_operand(f, right, 2)
            }
            TagExpression::Or(left, right) => {
                write_operand(f, left, 1)?;
                f.write_str(" | ")?;
                write_operand(f, right, 1)
            }
        }
    }
}

/// Write `child`, parenthesized when it binds looser than `parent`.
fn write_operand(
    f: &mut fmt::Formatter<'_>,
    child: &TagExpression,
    parent: u8,
) -> fmt::Result {
    if child.precedence() < parent {
        write!(f, "({child})")
    } else {
        write!(f, "{child}")
    }
}

// ---------------------------------------------------------------------------
// Tokenizer and recursive-descent parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Tag(String),
    Not,
    And,
    Or,
    Open,
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    kind: TokenKind,
    /// Zero-based character index of the token.
    position: usize,
}

/// Characters that end a tag name.
fn is_tag_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | ')' | '!' | '&' | '|')
}

fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let kind = match c {
            '(' => TokenKind::Open,
            ')' => TokenKind::Close,
            '!' => TokenKind::Not,
            '&' => TokenKind::And,
            '|' => TokenKind::Or,
            c if c.is_whitespace() => {
                i += 1;
                continue;
            }
            _ => {
                let start = i;
                while i < chars.len() && !is_tag_delimiter(chars[i]) {
                    i += 1;
                }
                tokens.push(Token {
                    kind: TokenKind::Tag(chars[start..i].iter().collect()),
                    position: start,
                });
                continue;
            }
        };
        tokens.push(Token { kind, position: i });
        i += 1;
    }
    tokens
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
    /// Character length of the input, used to point at the end on abrupt errors.
    end: usize,
    depth: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>, end: usize) -> Parser {
        Parser {
            tokens,
            index: 0,
            end,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index)
    }

    fn advance(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.index).cloned();
        if token.is_some() {
            self.index += 1;
        }
        token
    }

    fn parse_or(&mut self) -> Result<TagExpression, TagError> {
        let mut left = self.parse_and()?;
        loop {
            match self.peek() {
                Some(Token {
                    kind: TokenKind::Or,
                    ..
                }) => {
                    self.index += 1;
                    let right = self.parse_and()?;
                    left = TagExpression::Or(Box::new(left), Box::new(right));
                }
                _ => return Ok(left),
            }
        }
    }

    fn parse_and(&mut self) -> Result<TagExpression, TagError> {
        let mut left = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(Token {
                    kind: TokenKind::And,
                    ..
                }) => {
                    self.index += 1;
                    let right = self.parse_unary()?;
                    left = TagExpression::And(Box::new(left), Box::new(right));
                }
                _ => return Ok(left),
            }
        }
    }

    fn parse_unary(&mut self) -> Result<TagExpression, TagError> {
        match self.advance() {
            Some(Token {
                kind: TokenKind::Tag(name),
                ..
            }) => Ok(TagExpression::Tag(name)),
            Some(Token {
                kind: TokenKind::Not,
                position,
            }) => {
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err(TagError::new(TagErrorKind::TooDeep, position));
                }
                let operand = self.parse_unary()?;
                self.depth -= 1;
                Ok(TagExpression::Not(Box::new(operand)))
            }
            Some(Token {
                kind: TokenKind::Open,
                position,
            }) => {
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err(TagError::new(TagErrorKind::TooDeep, position));
                }
                let inner = self.parse_or()?;
                match self.advance() {
                    Some(Token {
                        kind: TokenKind::Close,
                        ..
                    }) => {
                        self.depth -= 1;
                        Ok(inner)
                    }
                    Some(token) => Err(TagError::new(
                        TagErrorKind::UnclosedParenthesis,
                        token.position,
                    )),
                    None => Err(TagError::new(
                        TagErrorKind::UnclosedParenthesis,
                        self.end,
                    )),
                }
            }
            Some(Token {
                kind: TokenKind::Close,
                position,
            }) => Err(TagError::new(TagErrorKind::UnmatchedParenthesis, position)),
            Some(Token {
                kind: TokenKind::And | TokenKind::Or,
                position,
            }) => Err(TagError::new(TagErrorKind::MissingOperand, position)),
            None => Err(TagError::new(TagErrorKind::MissingOperand, self.end)),
        }
    }
}

// ---------------------------------------------------------------------------
// Include / exclude filter
// ---------------------------------------------------------------------------

/// The include and exclude expressions of one run configuration.
///
/// A test is selected when it matches the include expression (if any) and does
/// not match the exclude expression (if any). Exclusion wins over inclusion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagFilter {
    pub include: Option<TagExpression>,
    pub exclude: Option<TagExpression>,
}

impl TagFilter {
    /// No filtering: everything is selected.
    pub fn none() -> TagFilter {
        TagFilter::default()
    }

    /// Include-only filter.
    pub fn include(expression: TagExpression) -> TagFilter {
        TagFilter {
            include: Some(expression),
            exclude: None,
        }
    }

    /// Exclude-only filter.
    pub fn exclude(expression: TagExpression) -> TagFilter {
        TagFilter {
            include: None,
            exclude: Some(expression),
        }
    }

    /// Parse the two text fields of a run configuration.
    ///
    /// `None`, empty and whitespace-only strings mean "no expression", so a
    /// blank IDE field is not an error.
    pub fn parse(include: Option<&str>, exclude: Option<&str>) -> Result<TagFilter, TagError> {
        fn one(text: Option<&str>) -> Result<Option<TagExpression>, TagError> {
            match text.map(str::trim).filter(|text| !text.is_empty()) {
                Some(text) => TagExpression::parse(text).map(Some),
                None => Ok(None),
            }
        }
        Ok(TagFilter {
            include: one(include)?,
            exclude: one(exclude)?,
        })
    }

    /// Whether a test with `tags` should run.
    pub fn selects(&self, tags: &TagSet) -> bool {
        if let Some(include) = &self.include {
            if !include.matches(tags) {
                return false;
            }
        }
        if let Some(exclude) = &self.exclude {
            if exclude.matches(tags) {
                return false;
            }
        }
        true
    }

    /// True when neither expression is set.
    pub fn is_empty(&self) -> bool {
        self.include.is_none() && self.exclude.is_none()
    }

    /// One-line description for a toolbar or a summary.
    pub fn describe(&self) -> String {
        match (&self.include, &self.exclude) {
            (None, None) => "no tag filter".to_string(),
            (Some(include), None) => format!("include: {include}"),
            (None, Some(exclude)) => format!("exclude: {exclude}"),
            (Some(include), Some(exclude)) => {
                format!("include: {include}, exclude: {exclude}")
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Turning a filter into a run selection
// ---------------------------------------------------------------------------

/// One test identity plus its tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaggedTest {
    /// Fully qualified class, e.g. `com.app.LoginTest`.
    pub class: String,
    /// Method name, e.g. `testWrongPassword`.
    pub method: String,
    pub tags: TagSet,
}

impl TaggedTest {
    /// Build a test from its parts.
    pub fn new(
        class: impl Into<String>,
        method: impl Into<String>,
        tags: TagSet,
    ) -> TaggedTest {
        TaggedTest {
            class: class.into(),
            method: method.into(),
            tags,
        }
    }

    /// `class.method`, or just the method for a class-less test.
    pub fn display_name(&self) -> String {
        if self.class.is_empty() {
            self.method.clone()
        } else {
            format!("{}.{}", self.class, self.method)
        }
    }
}

/// Why a test was left out of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The include expression did not match.
    NotIncluded,
    /// The exclude expression matched.
    Excluded,
}

impl SkipReason {
    /// Short label for a tooltip or a report line.
    pub fn label(self) -> &'static str {
        match self {
            SkipReason::NotIncluded => "not included",
            SkipReason::Excluded => "excluded",
        }
    }
}

/// A test that will not run, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedTest {
    pub test: TaggedTest,
    pub reason: SkipReason,
}

/// The outcome of applying a [`TagFilter`] to a list of tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// The filter that produced this selection.
    pub filter: TagFilter,
    /// Tests that will run, in input order.
    pub selected: Vec<TaggedTest>,
    /// Tests that will not run, in input order.
    pub skipped: Vec<SkippedTest>,
}

impl Selection {
    /// Split `tests` into selected and skipped according to `filter`.
    pub fn apply(tests: &[TaggedTest], filter: &TagFilter) -> Selection {
        let mut selection = Selection {
            filter: filter.clone(),
            ..Selection::default()
        };
        for test in tests {
            if filter.selects(&test.tags) {
                selection.selected.push(test.clone());
            } else {
                let reason = match &filter.include {
                    Some(include) if !include.matches(&test.tags) => SkipReason::NotIncluded,
                    _ => SkipReason::Excluded,
                };
                selection.skipped.push(SkippedTest {
                    test: test.clone(),
                    reason,
                });
            }
        }
        selection
    }

    /// Tests that will run.
    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }

    /// Tests that will not run.
    pub fn skipped_count(&self) -> usize {
        self.skipped.len()
    }

    /// All tests considered.
    pub fn total(&self) -> usize {
        self.selected.len() + self.skipped.len()
    }

    /// How many selected tests carry each tag.
    pub fn tag_counts(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for test in &self.selected {
            for tag in test.tags.iter() {
                *counts.entry(tag.to_string()).or_insert(0) += 1;
            }
        }
        counts
    }

    /// One-line status for the run dialog.
    pub fn summary(&self) -> String {
        if self.total() == 0 {
            return "No tests.".to_string();
        }
        if self.filter.is_empty() {
            format!("{} tests selected", self.total())
        } else {
            format!(
                "{} of {} tests selected ({})",
                self.selected.len(),
                self.total(),
                self.filter.describe()
            )
        }
    }
}

// ---------------------------------------------------------------------------
// Tag discovery in Java / Kotlin source
// ---------------------------------------------------------------------------

/// Extract every JUnit `@Tag` value from Java or Kotlin source text.
///
/// The scan understands the annotation forms listed in the module docs and
/// ignores comments and string/character literals. A malformed file simply
/// yields the tags found before the problem; nothing panics.
pub fn discover_tags(source: &str) -> TagSet {
    let chars: Vec<char> = source.chars().collect();
    let mut tags = TagSet::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => i = skip_line_comment(&chars, i),
            '/' if chars.get(i + 1) == Some(&'*') => i = skip_block_comment(&chars, i),
            '"' => i = skip_string(&chars, i),
            '\'' => i = skip_char_literal(&chars, i),
            '@' => {
                let (name, after_name) = read_qualified_name(&chars, i + 1);
                i = after_name;
                if name.rsplit('.').next() == Some("Tag") {
                    let mut open = after_name;
                    while open < chars.len() && chars[open].is_whitespace() {
                        open += 1;
                    }
                    if chars.get(open) == Some(&'(') {
                        let (values, after_args) = read_annotation_arguments(&chars, open);
                        for value in values {
                            tags.insert(value);
                        }
                        i = after_args;
                    }
                }
            }
            _ => i += 1,
        }
    }
    tags
}

/// Read `a.b.C` (letters, digits, `_`, `$` and dots) and return it with the index
/// after the last consumed character.
fn read_qualified_name(chars: &[char], start: usize) -> (String, usize) {
    let mut i = start;
    let mut name = String::new();
    while i < chars.len() {
        let c = chars[i];
        if c.is_alphanumeric() || c == '_' || c == '$' || c == '.' {
            name.push(c);
            i += 1;
        } else {
            break;
        }
    }
    (name, i)
}

/// Collect the string literals of one annotation argument list.
///
/// `open` points at the `(`. Returns the decoded literals and the index after
/// the matching `)`, or the end of input when the list is unterminated.
fn read_annotation_arguments(chars: &[char], open: usize) -> (Vec<String>, usize) {
    let mut values = Vec::new();
    let mut depth = 0usize;
    let mut i = open;
    while i < chars.len() {
        match chars[i] {
            '(' => {
                depth += 1;
                i += 1;
            }
            ')' => {
                if depth == 0 {
                    return (values, i + 1);
                }
                depth -= 1;
                i += 1;
                if depth == 0 {
                    return (values, i);
                }
            }
            '"' => match read_string_literal(chars, i) {
                Some((value, next)) => {
                    values.push(value);
                    i = next;
                }
                None => return (values, chars.len()),
            },
            '\'' => i = skip_char_literal(chars, i),
            '/' if chars.get(i + 1) == Some(&'/') => i = skip_line_comment(chars, i),
            '/' if chars.get(i + 1) == Some(&'*') => i = skip_block_comment(chars, i),
            _ => i += 1,
        }
    }
    (values, chars.len())
}

/// Decode one double-quoted literal (or `"""` raw literal) starting at `start`.
///
/// Returns the decoded text and the index after the closing quotes, or `None`
/// when the literal is unterminated.
fn read_string_literal(chars: &[char], start: usize) -> Option<(String, usize)> {
    if chars.get(start) != Some(&'"') {
        return None;
    }
    // Java text block / Kotlin raw string.
    if chars.get(start + 1) == Some(&'"') && chars.get(start + 2) == Some(&'"') {
        let mut i = start + 3;
        let mut value = String::new();
        while i < chars.len() {
            if chars[i] == '"'
                && chars.get(i + 1) == Some(&'"')
                && chars.get(i + 2) == Some(&'"')
            {
                return Some((value, i + 3));
            }
            value.push(chars[i]);
            i += 1;
        }
        return None;
    }

    let mut i = start + 1;
    let mut value = String::new();
    while i < chars.len() {
        match chars[i] {
            '"' => return Some((value, i + 1)),
            '\\' => {
                let (decoded, next) = read_escape(chars, i);
                if let Some(c) = decoded {
                    value.push(c);
                }
                i = next;
            }
            c => {
                value.push(c);
                i += 1;
            }
        }
    }
    None
}

/// Decode the escape at `start` (which points at `\`).
///
/// Returns the decoded character (when the escape is valid) and the index after
/// it. An unknown escape keeps the escaped character, like Java does for
/// non-escape sequences in lenient scanners.
fn read_escape(chars: &[char], start: usize) -> (Option<char>, usize) {
    let escaped = match chars.get(start + 1) {
        Some(&c) => c,
        None => return (None, chars.len()),
    };
    match escaped {
        'n' => (Some('\n'), start + 2),
        't' => (Some('\t'), start + 2),
        'r' => (Some('\r'), start + 2),
        'b' => (Some('\u{0008}'), start + 2),
        'f' => (Some('\u{000C}'), start + 2),
        '0' => (Some('\0'), start + 2),
        '\\' => (Some('\\'), start + 2),
        '\'' => (Some('\''), start + 2),
        '"' => (Some('"'), start + 2),
        'u' => read_unicode_escape(chars, start),
        other => (Some(other), start + 2),
    }
}

/// Decode `\uXXXX`; invalid or surrogate code points yield `None`.
fn read_unicode_escape(chars: &[char], start: usize) -> (Option<char>, usize) {
    let mut i = start + 2;
    let mut code = 0u32;
    let mut digits = 0;
    while digits < 4 {
        match chars.get(i).and_then(|c| c.to_digit(16)) {
            Some(digit) => {
                code = code * 16 + digit;
                i += 1;
                digits += 1;
            }
            None => break,
        }
    }
    if digits == 0 {
        return (None, start + 2);
    }
    (char::from_u32(code), i)
}

fn skip_line_comment(chars: &[char], start: usize) -> usize {
    let mut i = start;
    while i < chars.len() && chars[i] != '\n' {
        i += 1;
    }
    i
}

fn skip_block_comment(chars: &[char], start: usize) -> usize {
    let mut i = start + 2;
    while i < chars.len() {
        if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
            return i + 2;
        }
        i += 1;
    }
    chars.len()
}

fn skip_string(chars: &[char], start: usize) -> usize {
    match read_string_literal(chars, start) {
        Some((_, next)) => next,
        None => chars.len(),
    }
}

fn skip_char_literal(chars: &[char], start: usize) -> usize {
    let mut i = start + 1;
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                let (_, next) = read_escape(chars, i);
                i = next;
            }
            '\'' => return i + 1,
            _ => i += 1,
        }
    }
    chars.len()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(names: &[&str]) -> TagSet {
        TagSet::from_tags(names.iter().copied())
    }

    fn parse(text: &str) -> TagExpression {
        TagExpression::parse(text).expect("valid expression")
    }

    // -- expressions ------------------------------------------------------

    #[test]
    fn bare_tag_matches_only_when_present() {
        let expression = parse("fast");
        assert!(expression.matches(&tags(&["fast"])));
        assert!(expression.matches(&tags(&["ui", "fast"])));
        assert!(!expression.matches(&tags(&["slow"])));
        assert!(!expression.matches(&TagSet::new()));
    }

    #[test]
    fn and_or_require_their_sides() {
        let and = parse("fast & ui");
        assert!(and.matches(&tags(&["fast", "ui"])));
        assert!(!and.matches(&tags(&["fast"])));
        assert!(!and.matches(&tags(&["ui"])));

        let or = parse("fast | ui");
        assert!(or.matches(&tags(&["fast"])));
        assert!(or.matches(&tags(&["ui"])));
        assert!(!or.matches(&tags(&["slow"])));
    }

    #[test]
    fn not_inverts_including_the_empty_set() {
        let expression = parse("!slow");
        assert!(!expression.matches(&tags(&["slow"])));
        assert!(expression.matches(&tags(&["fast"])));
        assert!(expression.matches(&TagSet::new()));
    }

    #[test]
    fn and_binds_tighter_than_or() {
        let expression = parse("fast | ui & !network");
        assert!(expression.matches(&tags(&["fast"])));
        assert!(expression.matches(&tags(&["ui"])));
        assert!(!expression.matches(&tags(&["ui", "network"])));
        assert!(!expression.matches(&tags(&["network"])));
    }

    #[test]
    fn parentheses_override_precedence() {
        let expression = parse("(fast | ui) & !network");
        assert!(expression.matches(&tags(&["fast"])));
        assert!(!expression.matches(&tags(&["fast", "network"])));
        assert!(expression.matches(&tags(&["ui", "slow"])));
        assert!(!expression.matches(&tags(&["slow"])));
    }

    #[test]
    fn whitespace_between_tokens_is_ignored() {
        assert_eq!(
            parse("  fast&ui|  slow "),
            parse("fast & ui | slow")
        );
        assert_eq!(parse("!( fast )"), parse("!fast"));
    }

    #[test]
    fn tag_names_are_sorted_and_deduplicated() {
        let expression = parse("ui | fast & !ui");
        let names: Vec<&str> = expression.tag_names().into_iter().collect();
        assert_eq!(names, vec!["fast", "ui"]);
    }

    #[test]
    fn display_reparses_to_the_same_tree() {
        for text in [
            "a",
            "!a",
            "a & b",
            "a | b",
            "a & b | c",
            "a & (b | c)",
            "!(a & b) | c",
            "!!a",
            "(a)",
            "a | b & c | !d",
        ] {
            let expression = parse(text);
            let printed = expression.to_string();
            assert_eq!(parse(&printed), expression, "printed: {printed}");
        }
    }

    #[test]
    fn display_prints_the_fewest_parentheses() {
        assert_eq!(parse("(a)").to_string(), "a");
        assert_eq!(parse("(a & b) | c").to_string(), "a & b | c");
        assert_eq!(parse("a & (b | c)").to_string(), "a & (b | c)");
        assert_eq!(parse("!(a & b)").to_string(), "!(a & b)");
        assert_eq!(parse("(!a) & b").to_string(), "!a & b");
    }

    #[test]
    fn unicode_tag_names_are_supported() {
        let expression = parse("日本語 & !сеть");
        assert!(expression.matches(&tags(&["日本語"])));
        assert!(!expression.matches(&tags(&["日本語", "сеть"])));
        assert_eq!(expression.to_string(), "日本語 & !сеть");
    }

    #[test]
    fn a_very_long_flat_expression_stays_iterative() {
        let text = std::iter::repeat("t")
            .take(2000)
            .collect::<Vec<_>>()
            .join(" & ");
        let expression = parse(&text);
        assert!(expression.matches(&tags(&["t"])));
    }

    // -- parse errors -----------------------------------------------------

    #[test]
    fn empty_expression_is_an_error() {
        assert_eq!(
            TagExpression::parse("").unwrap_err(),
            TagError::new(TagErrorKind::Empty, 0)
        );
        assert_eq!(
            TagExpression::parse("   ").unwrap_err().kind,
            TagErrorKind::Empty
        );
    }

    #[test]
    fn dangling_operators_are_errors() {
        for text in ["&", "|", "a &", "a |", "!", "a & & b", "a | | b"] {
            let error = TagExpression::parse(text)
                .expect_err(text)
                .kind;
            assert_eq!(error, TagErrorKind::MissingOperand, "for {text:?}");
        }
    }

    #[test]
    fn unbalanced_parentheses_are_errors() {
        for text in ["(a", "(a & b", "a)", "(a))", "()", "(a & )"] {
            let error = TagExpression::parse(text).expect_err(text);
            assert!(
                matches!(
                    error.kind,
                    TagErrorKind::UnclosedParenthesis | TagErrorKind::UnmatchedParenthesis
                ),
                "for {text:?}: {error:?}"
            );
        }
    }

    #[test]
    fn adjacent_operands_need_an_operator() {
        for text in ["a b", "a (b)", "a !b", "(a)(b)"] {
            let error = TagExpression::parse(text).expect_err(text);
            assert_eq!(error.kind, TagErrorKind::MissingOperator, "for {text:?}");
        }
    }

    #[test]
    fn error_positions_point_at_the_problem() {
        assert_eq!(TagExpression::parse("& a").unwrap_err().position, 0);
        assert_eq!(TagExpression::parse("a &").unwrap_err().position, 3);
        assert_eq!(TagExpression::parse("a)").unwrap_err().position, 1);
        assert_eq!(TagExpression::parse("(a").unwrap_err().position, 2);
        assert_eq!(TagExpression::parse("a b").unwrap_err().position, 2);
    }

    #[test]
    fn error_display_names_the_column() {
        let error = TagExpression::parse("a &").unwrap_err();
        assert_eq!(error.to_string(), "expected a tag name, '!' or '(' at column 4");
        assert_eq!(error.message(), TagErrorKind::MissingOperand.message());
    }

    #[test]
    fn deep_nesting_is_rejected_instead_of_overflowing() {
        let text = format!("{}a", "!".repeat(MAX_DEPTH + 10));
        let error = TagExpression::parse(&text).unwrap_err();
        assert_eq!(error.kind, TagErrorKind::TooDeep);
    }

    #[test]
    fn malformed_text_never_panics() {
        let inputs = [
            "",
            " ",
            "!",
            "&|!",
            "((((((((((",
            ")))))))))",
            "a & (b | )",
            "&&&",
            "a!!b",
            "\u{0}\u{1}\u{2}",
            "🙂 & 🙂",
            &"(".repeat(1000),
            &"!".repeat(1000),
        ];
        for text in inputs {
            let _ = TagExpression::parse(text).map(|expression| {
                assert!(!expression.to_string().is_empty());
                let _ = expression.matches(&TagSet::new());
            });
        }
    }

    // -- tag sets ---------------------------------------------------------

    #[test]
    fn tag_set_insert_trims_and_ignores_blanks() {
        let mut set = TagSet::new();
        assert!(set.insert(" fast "));
        assert!(!set.insert("fast"));
        assert!(!set.insert("   "));
        assert!(!set.insert(""));
        assert_eq!(set.to_vec(), vec!["fast"]);
        assert!(set.contains("fast"));
        assert!(!set.contains(" slow "));
        assert!(set.insert("ui"));
        assert!(set.remove("ui"));
        assert!(!set.remove("ui"));
    }

    #[test]
    fn tag_set_from_tags_dedupes_and_sorts() {
        let set = TagSet::from_tags(["ui", "fast", "ui"]);
        assert_eq!(set.to_vec(), vec!["fast", "ui"]);
        assert_eq!(set.len(), 2);
        assert_eq!(set.to_string(), "fast, ui");
    }

    #[test]
    fn tag_set_from_csv_skips_empty_entries() {
        let set = TagSet::from_csv("fast, , ui,");
        assert_eq!(set.to_vec(), vec!["fast", "ui"]);
        assert!(TagSet::from_csv("").is_empty());
    }

    // -- discovery --------------------------------------------------------

    const JAVA_TEST: &str = r#"
package com.example.notes;

import org.junit.jupiter.api.Tag;
import org.junit.jupiter.api.Test;

/** Validates notes. */
@Tag("unit")
class NoteValidatorTest {

    @Test
    @Tag("fast")
    void rejectsBlankTitle() {
        // @Tag("commented-out") is not a tag
        String text = "@Tag(\"in-a-string\")";
    }

    @Test
    @Tag(value = "slow")
    @Tag("integration")
    void savesLargeNote() { }
}
"#;

    #[test]
    fn discovers_java_tag_annotations() {
        let found = discover_tags(JAVA_TEST);
        assert_eq!(found.to_vec(), vec!["fast", "integration", "slow", "unit"]);
    }

    #[test]
    fn discovers_fully_qualified_and_kotlin_annotations() {
        let source = r#"
@org.junit.jupiter.api.Tag("jvm")
class MixedTest {
    @Tag("ui")
    fun showsLogin() { }
}
"#;
        assert_eq!(discover_tags(source).to_vec(), vec!["jvm", "ui"]);
    }

    #[test]
    fn discovers_tags_nested_in_a_container_annotation() {
        let source = "@Tags({@Tag(\"fast\"), @Tag(value = \"ui\")}) class T {}";
        assert_eq!(discover_tags(source).to_vec(), vec!["fast", "ui"]);
    }

    #[test]
    fn ignores_tags_in_comments_strings_and_char_literals() {
        let source = r#"
// @Tag("line-comment")
/* @Tag("block-comment") */
@Tag("real")
class T {
    String a = "@Tag(\"string\")";
    char b = '@';
}
"#;
        assert_eq!(discover_tags(source).to_vec(), vec!["real"]);
    }

    #[test]
    fn annotation_without_parentheses_or_with_another_name_is_ignored() {
        let source = "@Tag @Tagged(\"x\") @Tags class T {}";
        assert!(discover_tags(source).is_empty());
    }

    #[test]
    fn escaped_quotes_in_tag_values_are_decoded() {
        let source = r#"@Tag("a\"b") @Tag("c\\d")"#;
        let found = discover_tags(source);
        assert!(found.contains("a\"b"));
        assert!(found.contains("c\\d"));
    }

    #[test]
    fn malformed_source_never_panics() {
        let inputs = [
            "@Tag(\"unterminated",
            "/* @Tag(\"x\")",
            "@Tag((",
            "@Tag(@Tag(\"nested\")",
            "@",
            "@Tag",
            "'unterminated char",
            "\"unterminated string @Tag(\"x\")",
            "@Tag(\"\\u12\")",
            "@Tag(\"\\q\")",
            "",
        ];
        for source in inputs {
            let _ = discover_tags(source);
        }
        assert_eq!(discover_tags("@Tag(\"ok\") @Tag(\"broken").to_vec(), vec!["ok"]);
    }

    // -- filter and selection ---------------------------------------------

    fn sample_tests() -> Vec<TaggedTest> {
        vec![
            TaggedTest::new("com.app.LoginTest", "fastLogin", tags(&["fast", "ui"])),
            TaggedTest::new("com.app.LoginTest", "slowLogin", tags(&["slow", "ui"])),
            TaggedTest::new("com.app.CartTest", "fastCart", tags(&["fast"])),
            TaggedTest::new("com.app.CartTest", "networkCart", tags(&["network"])),
            TaggedTest::new("com.app.CartTest", "untagged", TagSet::new()),
        ]
    }

    #[test]
    fn filter_without_expressions_selects_everything() {
        let filter = TagFilter::none();
        assert!(filter.is_empty());
        for test in sample_tests() {
            assert!(filter.selects(&test.tags));
        }
        assert_eq!(filter.describe(), "no tag filter");
    }

    #[test]
    fn include_selects_only_matching_tests() {
        let filter = TagFilter::include(parse("fast"));
        let selection = Selection::apply(&sample_tests(), &filter);

        let names: Vec<String> = selection
            .selected
            .iter()
            .map(TaggedTest::display_name)
            .collect();
        assert_eq!(
            names,
            vec!["com.app.LoginTest.fastLogin", "com.app.CartTest.fastCart"]
        );
        assert_eq!(selection.skipped_count(), 3);
        assert!(selection
            .skipped
            .iter()
            .all(|skipped| skipped.reason == SkipReason::NotIncluded));
    }

    #[test]
    fn exclude_wins_over_include() {
        let filter = TagFilter::parse(Some("ui"), Some("slow")).expect("valid filter");
        let selection = Selection::apply(&sample_tests(), &filter);

        let names: Vec<String> = selection
            .selected
            .iter()
            .map(TaggedTest::display_name)
            .collect();
        assert_eq!(names, vec!["com.app.LoginTest.fastLogin"]);
        let excluded: Vec<&str> = selection
            .skipped
            .iter()
            .filter(|skipped| skipped.reason == SkipReason::Excluded)
            .map(|skipped| skipped.test.method.as_str())
            .collect();
        assert_eq!(excluded, vec!["slowLogin"]);
    }

    #[test]
    fn filter_parse_treats_blank_fields_as_absent() {
        assert_eq!(
            TagFilter::parse(None, None).unwrap(),
            TagFilter::none()
        );
        assert_eq!(
            TagFilter::parse(Some("  "), Some("")).unwrap(),
            TagFilter::none()
        );
        let filter = TagFilter::parse(Some("fast"), None).unwrap();
        assert_eq!(filter.include, Some(parse("fast")));
        assert_eq!(filter.exclude, None);
        assert_eq!(TagFilter::parse(Some("(fast"), None).unwrap_err().kind, TagErrorKind::UnclosedParenthesis);
    }

    #[test]
    fn filter_describe_names_both_sides() {
        assert_eq!(
            TagFilter::parse(Some("fast"), None).unwrap().describe(),
            "include: fast"
        );
        assert_eq!(
            TagFilter::parse(None, Some("slow")).unwrap().describe(),
            "exclude: slow"
        );
        assert_eq!(
            TagFilter::parse(Some("fast"), Some("slow"))
                .unwrap()
                .describe(),
            "include: fast, exclude: slow"
        );
    }

    #[test]
    fn selection_summary_names_the_filter() {
        let filter = TagFilter::parse(Some("fast"), Some("flaky")).unwrap();
        let selection = Selection::apply(&sample_tests(), &filter);
        assert_eq!(
            selection.summary(),
            "2 of 5 tests selected (include: fast, exclude: flaky)"
        );

        let all = Selection::apply(&sample_tests(), &TagFilter::none());
        assert_eq!(all.summary(), "5 tests selected");

        let empty = Selection::apply(&[], &TagFilter::none());
        assert_eq!(empty.summary(), "No tests.");
    }

    #[test]
    fn selection_tag_counts_only_include_selected_tests() {
        let filter = TagFilter::include(parse("ui"));
        let selection = Selection::apply(&sample_tests(), &filter);
        let counts = selection.tag_counts();

        assert_eq!(counts.get("ui"), Some(&2));
        assert_eq!(counts.get("fast"), Some(&1));
        assert_eq!(counts.get("slow"), Some(&1));
        assert_eq!(counts.get("network"), None);
    }

    #[test]
    fn selection_preserves_input_order_and_totals() {
        let filter = TagFilter::include(parse("fast | network"));
        let selection = Selection::apply(&sample_tests(), &filter);

        let names: Vec<String> = selection
            .selected
            .iter()
            .map(TaggedTest::display_name)
            .collect();
        assert_eq!(
            names,
            vec![
                "com.app.LoginTest.fastLogin",
                "com.app.CartTest.fastCart",
                "com.app.CartTest.networkCart"
            ]
        );
        assert_eq!(selection.total(), 5);
        assert_eq!(selection.selected_count() + selection.skipped_count(), 5);
        assert_eq!(selection.filter, filter);
    }

    #[test]
    fn tagged_test_display_name_handles_missing_class() {
        let test = TaggedTest::new("", "onlyMethod", TagSet::new());
        assert_eq!(test.display_name(), "onlyMethod");
        assert_eq!(
            TaggedTest::new("com.app.Foo", "bar", TagSet::new()).display_name(),
            "com.app.Foo.bar"
        );
    }

    #[test]
    fn skip_reason_labels_are_stable() {
        assert_eq!(SkipReason::NotIncluded.label(), "not included");
        assert_eq!(SkipReason::Excluded.label(), "excluded");
    }
}
