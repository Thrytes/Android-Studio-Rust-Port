//! `.gitattributes` parsing and attribute lookup.
//!
//! Git asks attribute files how a path should be diffed, merged, filtered,
//! archived and exported. Each line pairs a glob pattern with one or more
//! attribute assignments:
//!
//! ```text
//! * text=auto
//! *.png binary
//! *.java diff=java
//! [attr]generated -diff linguist-generated
//! build/ export-ignore
//! ```
//!
//! An assignment is `attr` (set), `-attr` (unset), `!attr` (unspecified) or
//! `attr=value`. Attribute files are read lowest precedence first, and a later
//! value for the same attribute replaces an earlier one; [`AttributeStack`]
//! applies that rule across several files so the last file passed in wins per
//! attribute.
//!
//! Pattern matching follows `.gitignore` with two differences: negative
//! patterns are invalid, and a pattern that matches a directory does not match
//! the paths below it. `*` and `?` never cross `/`, while a `**` segment spans
//! zero or more directories. A pattern without a slash matches the file name
//! at any depth; a pattern with a slash is anchored at the directory of the
//! attribute file. Patterns containing spaces must be quoted (`"my file.txt"`).
//!
//! `[attr]name ...` defines a macro that expands where `name` is used later in
//! the same file. `binary` is predefined as `-diff -merge -text`. Malformed
//! lines (empty patterns, `!` patterns, assignments without a name, ...) are
//! skipped instead of failing the whole file.

use std::collections::{BTreeMap, BTreeSet};

/// Longer patterns and paths are treated as non-matching instead of risking
/// unbounded recursion; real paths never come close to these limits.
const MAX_PATTERN_SEGMENTS: usize = 64;
const MAX_PATH_SEGMENTS: usize = 512;
/// A macro that (indirectly) expands itself stops after this many levels.
const MAX_MACRO_DEPTH: usize = 16;

/// The state assigned to one attribute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttributeState {
    /// `attr`: the attribute is true.
    Set,
    /// `-attr`: the attribute is false.
    Unset,
    /// `!attr`: the attribute is reset. In a stack this shadows every value
    /// from lower-precedence files; [`Attributes::is_set`], [`Attributes::is_unset`]
    /// and [`Attributes::value`] all treat it as absent.
    Unspecified,
    /// `attr=value`: the attribute carries a string value.
    Value(String),
}

/// Attributes resolved for one path, keyed by name.
///
/// The map is ordered by name so iteration is deterministic. An entry may be
/// [`AttributeState::Unspecified`] when a file explicitly reset it with
/// `!attr`; that is a tombstone, not a value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attributes {
    entries: BTreeMap<String, AttributeState>,
}

impl Attributes {
    /// An empty attribute set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a set from explicit pairs; a later pair wins.
    pub fn from_pairs(pairs: &[(&str, AttributeState)]) -> Attributes {
        let mut attrs = Attributes::new();
        for (name, state) in pairs {
            attrs.set(*name, state.clone());
        }
        attrs
    }

    /// The recorded state of `name`, including an explicit `Unspecified`.
    pub fn get(&self, name: &str) -> Option<&AttributeState> {
        self.entries.get(name)
    }

    /// True when `name` is `attr` (and not `-attr`, `!attr` or a value).
    pub fn is_set(&self, name: &str) -> bool {
        matches!(self.get(name), Some(AttributeState::Set))
    }

    /// True when `name` is `-attr`.
    pub fn is_unset(&self, name: &str) -> bool {
        matches!(self.get(name), Some(AttributeState::Unset))
    }

    /// The string of `attr=value`, if that is the recorded state.
    pub fn value(&self, name: &str) -> Option<&str> {
        match self.get(name) {
            Some(AttributeState::Value(value)) => Some(value),
            _ => None,
        }
    }

    /// Record one attribute, replacing any previous state.
    pub fn set(&mut self, name: impl Into<String>, state: AttributeState) {
        self.entries.insert(name.into(), state);
    }

    /// Overlay `higher` on top of this set, attribute by attribute.
    ///
    /// Every entry of `higher` replaces the same-named entry here, including
    /// `Unspecified`, which is exactly how `!attr` shadows a lower file.
    pub fn merge(&mut self, higher: &Attributes) {
        for (name, state) in &higher.entries {
            self.entries.insert(name.clone(), state.clone());
        }
    }

    /// Number of recorded attributes.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when nothing was recorded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterate `(name, state)` in name order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &AttributeState)> + '_ {
        self.entries.iter().map(|(name, state)| (name.as_str(), state))
    }

    /// Iterate attribute names in order.
    pub fn names(&self) -> impl Iterator<Item = &str> + '_ {
        self.entries.keys().map(String::as_str)
    }
}

/// One parsed `.gitattributes` file.
#[derive(Clone, Debug)]
pub struct AttributesFile {
    rules: Vec<Rule>,
    macros: Vec<(String, Vec<Assignment>)>,
}

impl Default for AttributesFile {
    fn default() -> Self {
        // `binary` is a built-in macro in git.
        AttributesFile {
            rules: Vec::new(),
            macros: vec![(
                "binary".to_string(),
                vec![
                    Assignment {
                        name: "diff".to_string(),
                        state: AttributeState::Unset,
                    },
                    Assignment {
                        name: "merge".to_string(),
                        state: AttributeState::Unset,
                    },
                    Assignment {
                        name: "text".to_string(),
                        state: AttributeState::Unset,
                    },
                ],
            )],
        }
    }
}

/// One pattern line: the pattern and the assignments it applies.
#[derive(Clone, Debug)]
struct Rule {
    pattern: Pattern,
    assignments: Vec<Assignment>,
}

/// A single `name`/`state` pair from a line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Assignment {
    name: String,
    state: AttributeState,
}

impl AttributesFile {
    /// Parse attribute-file text.
    ///
    /// Lines are trimmed; blank lines and `#` comments are dropped. Macros are
    /// expanded while parsing, so a macro must be defined before the line that
    /// uses it.
    pub fn parse(text: &str) -> AttributesFile {
        let mut file = AttributesFile::default();
        for line in text.lines() {
            file.parse_line(line);
        }
        file
    }

    /// Number of pattern rules (macro definitions are not rules).
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// True when the file has no pattern rules.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Names of the macros known to this file, in definition order.
    pub fn macro_names(&self) -> Vec<&str> {
        self.macros.iter().map(|(name, _)| name.as_str()).collect()
    }

    /// Resolve every matching rule for `path`.
    ///
    /// `path` is relative to the directory containing this attribute file and
    /// uses `/` separators. Within the file the last matching line wins.
    pub fn query(&self, path: &str, is_dir: bool) -> Attributes {
        let segments = path_segments(path);
        let mut attrs = Attributes::new();
        for rule in &self.rules {
            if rule.pattern.matches(&segments, is_dir) {
                for assignment in &rule.assignments {
                    attrs.set(assignment.name.clone(), assignment.state.clone());
                }
            }
        }
        attrs
    }

    fn parse_line(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return;
        }
        let mut words = tokenize(line).into_iter();
        let Some(pattern_word) = words.next() else {
            return;
        };
        let raw: Vec<Assignment> = words.filter_map(|word| parse_assignment(&word)).collect();
        let assignments = self.expand_all(&raw);

        if let Some(name) = pattern_word.strip_prefix("[attr]") {
            if name.is_empty() {
                return;
            }
            self.macros.retain(|(existing, _)| existing != name);
            self.macros.push((name.to_string(), assignments));
            return;
        }

        // A pattern without any attribute changes nothing.
        if assignments.is_empty() {
            return;
        }
        if let Some(pattern) = Pattern::parse(&pattern_word) {
            self.rules.push(Rule {
                pattern,
                assignments,
            });
        }
    }

    fn expand_all(&self, assignments: &[Assignment]) -> Vec<Assignment> {
        let mut out = Vec::new();
        for assignment in assignments {
            self.expand_one(assignment, 0, &mut out);
        }
        out
    }

    fn expand_one(&self, assignment: &Assignment, depth: usize, out: &mut Vec<Assignment>) {
        if depth < MAX_MACRO_DEPTH
            && matches!(
                assignment.state,
                AttributeState::Set | AttributeState::Value(_)
            )
        {
            if let Some((_, body)) = self
                .macros
                .iter()
                .rev()
                .find(|(name, _)| name == &assignment.name)
            {
                for inner in body {
                    self.expand_one(inner, depth + 1, out);
                }
                return;
            }
        }
        out.push(assignment.clone());
    }
}

/// Several attribute files layered by precedence.
///
/// Files are stored lowest precedence first, the order git reads them: system
/// attributes, the user's global file, `.gitattributes` from the repository
/// root down to the path's directory, and finally `$GIT_DIR/info/attributes`.
/// Querying applies them in that order, so the highest-precedence file wins
/// per attribute.
#[derive(Clone, Debug, Default)]
pub struct AttributeStack {
    files: Vec<AttributesFile>,
}

impl AttributeStack {
    /// Build a stack from files ordered lowest precedence first.
    pub fn new(files: Vec<AttributesFile>) -> AttributeStack {
        AttributeStack { files }
    }

    /// Parse one text per file, ordered lowest precedence first.
    pub fn from_texts(texts: &[&str]) -> AttributeStack {
        AttributeStack::new(texts.iter().map(|text| AttributesFile::parse(text)).collect())
    }

    /// Append a file at the highest precedence.
    pub fn push(&mut self, file: AttributesFile) {
        self.files.push(file);
    }

    /// Number of layered files.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// True when no file is layered.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Resolve the stack for one path, highest precedence winning.
    pub fn query(&self, path: &str, is_dir: bool) -> Attributes {
        let mut merged = Attributes::new();
        for file in &self.files {
            merged.merge(&file.query(path, is_dir));
        }
        merged
    }
}

/// Split a path into components, dropping empty and `.` segments.
fn path_segments(path: &str) -> Vec<&str> {
    path.split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect()
}

/// One compiled pattern from an attribute line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pattern {
    segments: Vec<Segment>,
    /// Trailing `/`: directories only.
    dir_only: bool,
    /// A slash (or an initial slash) anchors the pattern; without one it
    /// matches the file name at any depth.
    anchored: bool,
}

impl Pattern {
    fn parse(text: &str) -> Option<Pattern> {
        // Negative patterns are forbidden in attribute files.
        if text.is_empty() || text.starts_with('!') {
            return None;
        }
        let dir_only = text.ends_with('/');
        let text = text.trim_end_matches('/');
        if text.is_empty() {
            return None;
        }
        let anchored = text.starts_with('/') || text.contains('/');
        let segments: Vec<Segment> = text
            .trim_start_matches('/')
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(Segment::parse)
            .collect();
        if segments.is_empty() || segments.len() > MAX_PATTERN_SEGMENTS {
            return None;
        }
        Some(Pattern {
            segments,
            dir_only,
            anchored,
        })
    }

    fn matches(&self, path: &[&str], is_dir: bool) -> bool {
        if path.is_empty() || path.len() > MAX_PATH_SEGMENTS {
            return false;
        }
        if self.dir_only && !is_dir {
            return false;
        }
        if self.anchored {
            return match_segments(&self.segments, path);
        }
        match self.segments.as_slice() {
            // A slashless pattern only looks at the final component.
            [Segment::Glob(tokens)] => path.last().is_some_and(|name| glob_match(tokens, name)),
            [Segment::DoubleStar] => true,
            _ => false,
        }
    }
}

/// One `/`-separated piece of a pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Segment {
    /// `**`: zero or more whole path segments.
    DoubleStar,
    /// A normal glob for exactly one segment.
    Glob(Vec<Token>),
}

impl Segment {
    fn parse(text: &str) -> Segment {
        if text == "**" {
            Segment::DoubleStar
        } else {
            Segment::Glob(parse_tokens(text))
        }
    }
}

/// A compiled glob element inside one path segment.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Literal(char),
    /// `?`
    Any,
    /// `*`
    Star,
    /// `[...]` / `[!...]`
    Class {
        ranges: Vec<(char, char)>,
        negated: bool,
    },
}

impl Token {
    fn matches(&self, c: char) -> bool {
        match self {
            Token::Literal(literal) => *literal == c,
            Token::Any | Token::Star => true,
            Token::Class { ranges, negated } => {
                let hit = ranges.iter().any(|(low, high)| *low <= c && c <= *high);
                hit != *negated
            }
        }
    }
}

/// Compile one segment into tokens; `\` escapes the next character.
fn parse_tokens(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                i += 1;
                if i < chars.len() {
                    tokens.push(Token::Literal(chars[i]));
                    i += 1;
                }
            }
            '*' => {
                if !matches!(tokens.last(), Some(Token::Star)) {
                    tokens.push(Token::Star);
                }
                i += 1;
            }
            '?' => {
                tokens.push(Token::Any);
                i += 1;
            }
            '[' => match parse_class(&chars, i) {
                Some((class, next)) => {
                    tokens.push(class);
                    i = next;
                }
                None => {
                    tokens.push(Token::Literal('['));
                    i += 1;
                }
            },
            c => {
                tokens.push(Token::Literal(c));
                i += 1;
            }
        }
    }
    tokens
}

/// Parse `[...]` starting at `start`; returns the class and the index after it.
fn parse_class(chars: &[char], start: usize) -> Option<(Token, usize)> {
    let mut i = start + 1;
    let mut negated = false;
    if i < chars.len() && (chars[i] == '!' || chars[i] == '^') {
        negated = true;
        i += 1;
    }
    let mut ranges: Vec<(char, char)> = Vec::new();
    let mut first = true;
    while i < chars.len() {
        let c = chars[i];
        // A `]` right after `[` (or `[!`) is a literal member.
        if c == ']' && !first {
            if ranges.is_empty() {
                return None;
            }
            return Some((Token::Class { ranges, negated }, i + 1));
        }
        first = false;
        if c == '\\' && i + 1 < chars.len() {
            ranges.push((chars[i + 1], chars[i + 1]));
            i += 2;
        } else if i + 2 < chars.len() && chars[i + 1] == '-' && chars[i + 2] != ']' {
            ranges.push((c, chars[i + 2]));
            i += 3;
        } else {
            ranges.push((c, c));
            i += 1;
        }
    }
    None
}

/// Match one segment's tokens against one path component.
///
/// Classic star backtracking: remember the last `*` and how much of the name
/// it has consumed, and resume there when a later token fails.
fn glob_match(tokens: &[Token], name: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let mut p = 0;
    let mut n = 0;
    let mut star: Option<usize> = None;
    let mut star_name = 0;

    while n < name.len() {
        match tokens.get(p) {
            Some(Token::Star) => {
                star = Some(p);
                star_name = n;
                p += 1;
            }
            Some(token) if token.matches(name[n]) => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some(star_p) => {
                    star_name += 1;
                    n = star_name;
                    p = star_p + 1;
                }
                None => return false,
            },
        }
    }
    while matches!(tokens.get(p), Some(Token::Star)) {
        p += 1;
    }
    p == tokens.len()
}

/// Match pattern segments against path segments with a memo of failed states,
/// so patterns with several `**` stay polynomial.
fn match_segments(pattern: &[Segment], path: &[&str]) -> bool {
    let mut failed = BTreeSet::new();
    match_from(pattern, path, 0, 0, &mut failed)
}

fn match_from(
    pattern: &[Segment],
    path: &[&str],
    p: usize,
    i: usize,
    failed: &mut BTreeSet<(usize, usize)>,
) -> bool {
    if failed.contains(&(p, i)) {
        return false;
    }
    let matched = if p == pattern.len() {
        i == path.len()
    } else {
        match &pattern[p] {
            Segment::DoubleStar => {
                if p + 1 == pattern.len() {
                    // `dir/**` covers what is inside `dir`, not `dir` itself.
                    i < path.len()
                } else {
                    match_from(pattern, path, p + 1, i, failed)
                        || (i < path.len() && match_from(pattern, path, p, i + 1, failed))
                }
            }
            Segment::Glob(tokens) => {
                i < path.len()
                    && glob_match(tokens, path[i])
                    && match_from(pattern, path, p + 1, i + 1, failed)
            }
        }
    };
    if !matched {
        failed.insert((p, i));
    }
    matched
}

/// Split a line into whitespace-separated words, honouring quotes.
///
/// Inside `"..."` whitespace does not split and C escapes (`\t`, `\n`, octal,
/// `\"`, ...) are decoded. Outside quotes a backslash protects the next
/// character (so `foo\ bar` stays one word) and is kept for the glob parser.
fn tokenize(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '"' => in_quotes = !in_quotes,
            '\\' if in_quotes => match chars.next() {
                Some(escaped) => current.push(decode_escape(escaped, &mut chars)),
                None => current.push('\\'),
            },
            '\\' => {
                current.push('\\');
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// Decode one C-style escape after a backslash inside quotes.
fn decode_escape(first: char, rest: &mut std::iter::Peekable<std::str::Chars<'_>>) -> char {
    match first {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        'b' => '\u{8}',
        'f' => '\u{c}',
        'v' => '\u{b}',
        'a' => '\u{7}',
        '0'..='7' => {
            // Octal escapes take up to three digits in total.
            let mut value = first.to_digit(8).unwrap_or(0);
            for _ in 0..2 {
                match rest.peek().and_then(|c| c.to_digit(8)) {
                    Some(digit) => {
                        value = value * 8 + digit;
                        rest.next();
                    }
                    None => break,
                }
            }
            char::from_u32(value).unwrap_or('\u{fffd}')
        }
        other => other,
    }
}

/// Parse one assignment word: `attr`, `-attr`, `!attr` or `attr=value`.
fn parse_assignment(word: &str) -> Option<Assignment> {
    if word.is_empty() {
        return None;
    }
    if let Some(name) = word.strip_prefix('-') {
        if name.is_empty() {
            return None;
        }
        return Some(Assignment {
            name: name.to_string(),
            state: AttributeState::Unset,
        });
    }
    if let Some(name) = word.strip_prefix('!') {
        if name.is_empty() {
            return None;
        }
        return Some(Assignment {
            name: name.to_string(),
            state: AttributeState::Unspecified,
        });
    }
    if let Some((name, value)) = word.split_once('=') {
        if name.is_empty() {
            return None;
        }
        return Some(Assignment {
            name: name.to_string(),
            state: AttributeState::Value(value.to_string()),
        });
    }
    Some(Assignment {
        name: word.to_string(),
        state: AttributeState::Set,
    })
}

/// True when a diff should treat the path as binary.
///
/// `diff` wins when present (set or driver value means text, unset means
/// binary); otherwise `-text` means binary and everything else is left to
/// content sniffing.
pub fn is_binary(attrs: &Attributes) -> bool {
    match attrs.get("diff") {
        Some(AttributeState::Unset) => true,
        Some(AttributeState::Set) | Some(AttributeState::Value(_)) => false,
        _ => attrs.is_unset("text"),
    }
}

/// Line-ending policy from the `eol` attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    Lf,
    Crlf,
}

impl Eol {
    /// Accept `lf` or `crlf`, case-insensitively.
    pub fn parse(value: &str) -> Option<Eol> {
        if value.eq_ignore_ascii_case("lf") {
            Some(Eol::Lf)
        } else if value.eq_ignore_ascii_case("crlf") {
            Some(Eol::Crlf)
        } else {
            None
        }
    }

    /// The canonical attribute spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Eol::Lf => "lf",
            Eol::Crlf => "crlf",
        }
    }
}

/// Whitespace error classes configured by the `whitespace` attribute.
///
/// The value is a comma-separated list; each name may be prefixed with `-` to
/// disable it. `trailing-space` is shorthand for `blank-at-eol` plus
/// `blank-at-eof`, and unknown names are ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WhitespaceRules {
    pub blank_at_eol: bool,
    pub blank_at_eof: bool,
    pub space_before_tab: bool,
    pub cr_at_eol: bool,
}

impl WhitespaceRules {
    /// Git's default rule set.
    pub fn defaults() -> WhitespaceRules {
        WhitespaceRules {
            blank_at_eol: true,
            blank_at_eof: true,
            space_before_tab: true,
            cr_at_eol: false,
        }
    }

    /// Parse an attribute value such as `-trailing-space,space-before-tab`.
    pub fn parse(value: &str) -> WhitespaceRules {
        let mut rules = WhitespaceRules::default();
        for part in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (enabled, name) = match part.strip_prefix('-') {
                Some(name) => (false, name),
                None => (true, part),
            };
            match name {
                "blank-at-eol" => rules.blank_at_eol = enabled,
                "blank-at-eof" => rules.blank_at_eof = enabled,
                "space-before-tab" => rules.space_before_tab = enabled,
                "cr-at-eol" => rules.cr_at_eol = enabled,
                "trailing-space" => {
                    rules.blank_at_eol = enabled;
                    rules.blank_at_eof = enabled;
                }
                _ => {}
            }
        }
        rules
    }
}

/// Whitespace rules for a path, or `None` when checking is disabled/absent.
///
/// A bare `whitespace` attribute selects [`WhitespaceRules::defaults`];
/// `-whitespace` disables checking; `whitespace=...` parses the list.
pub fn whitespace_rules(attrs: &Attributes) -> Option<WhitespaceRules> {
    match attrs.get("whitespace")? {
        AttributeState::Set => Some(WhitespaceRules::defaults()),
        AttributeState::Unset | AttributeState::Unspecified => None,
        AttributeState::Value(value) => Some(WhitespaceRules::parse(value)),
    }
}

/// The attributes that usually change how a file is shown and stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileAttributes {
    /// Content should be diffed as binary.
    pub binary: bool,
    /// Named diff driver from `diff=<name>`.
    pub diff_driver: Option<String>,
    /// Named merge driver from `merge=<name>`.
    pub merge_driver: Option<String>,
    /// Clean/smudge filter from `filter=<name>`.
    pub filter: Option<String>,
    /// Requested working-tree line endings.
    pub eol: Option<Eol>,
    /// Whitespace error configuration, when checking is enabled.
    pub whitespace: Option<WhitespaceRules>,
}

/// Condense a resolved attribute set into the common per-file settings.
pub fn summarize(attrs: &Attributes) -> FileAttributes {
    FileAttributes {
        binary: is_binary(attrs),
        diff_driver: attrs.value("diff").map(str::to_string),
        merge_driver: attrs.value("merge").map(str::to_string),
        filter: attrs.value("filter").map(str::to_string),
        eol: attrs.value("eol").and_then(Eol::parse),
        whitespace: whitespace_rules(attrs),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse one file and query one path.
    fn query(text: &str, path: &str) -> Attributes {
        AttributesFile::parse(text).query(path, false)
    }

    #[test]
    fn parses_simple_patterns() {
        let text = "*.java diff=java\n*.md text\n";
        let java = query(text, "src/main/java/A.java");
        assert_eq!(java.value("diff"), Some("java"));
        assert_eq!(java.get("text"), None);

        let md = query(text, "docs/README.md");
        assert!(md.is_set("text"));
        assert_eq!(md.value("diff"), None);
    }

    #[test]
    fn slashless_patterns_match_at_any_depth() {
        let file = AttributesFile::parse("*.png binary\n");
        // The built-in `binary` macro expands to -diff -merge -text.
        for path in ["icon.png", "res/drawable/icon.png"] {
            let attrs = file.query(path, false);
            assert!(attrs.is_unset("diff"), "{path}");
            assert!(attrs.is_unset("merge"), "{path}");
            assert!(attrs.is_unset("text"), "{path}");
            assert!(is_binary(&attrs), "{path}");
        }
    }

    #[test]
    fn attribute_states() {
        let attrs = query("*.txt text -merge !diff\n", "a.txt");
        assert!(attrs.is_set("text"));
        assert!(attrs.is_unset("merge"));
        assert_eq!(attrs.get("diff"), Some(&AttributeState::Unspecified));
        // Unspecified is a tombstone: no value helpers report it.
        assert!(!attrs.is_set("diff"));
        assert!(!attrs.is_unset("diff"));
        assert_eq!(attrs.value("diff"), None);
    }

    #[test]
    fn last_matching_line_wins() {
        let text = "*.txt text\nspecial.txt -text\n";
        assert!(query(text, "other.txt").is_set("text"));
        assert!(query(text, "special.txt").is_unset("text"));
    }

    #[test]
    fn quoted_patterns_and_values() {
        let text = "\"notes dir/*.md\" diff=markdown\n*.md attr=\"hello world\"\n";
        assert_eq!(query(text, "notes dir/a.md").value("diff"), Some("markdown"));
        assert_eq!(query(text, "other/a.md").value("diff"), None);
        assert_eq!(query(text, "x.md").value("attr"), Some("hello world"));
        // A quoted leading `#` is a pattern, not a comment.
        assert!(query("\"#weird.txt\" text\n", "#weird.txt").is_set("text"));
    }

    #[test]
    fn escaped_space_stays_one_word() {
        let attrs = query("foo\\ bar.txt text\n", "foo bar.txt");
        assert!(attrs.is_set("text"));
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let file = AttributesFile::parse("# *.rs -diff\n\n   \r\n*.rs text\r\n");
        assert_eq!(file.len(), 1);
        assert!(file.query("a.rs", false).is_set("text"));
    }

    #[test]
    fn negative_patterns_are_invalid() {
        let file = AttributesFile::parse("!keep.txt -diff\n!*.bin binary\n");
        assert_eq!(file.len(), 0);
    }

    #[test]
    fn directory_patterns_do_not_recurse() {
        let file = AttributesFile::parse("build/ export-ignore\n");
        assert!(file.query("build", true).is_set("export-ignore"));
        assert!(file.query("sub/build", true).is_set("export-ignore"));
        // Files are not directories, and contents below a matched directory
        // are not matched by it in attribute files.
        assert_eq!(file.query("build", false).get("export-ignore"), None);
        assert_eq!(file.query("build/out.txt", false).get("export-ignore"), None);
    }

    #[test]
    fn globstar_spans_directories() {
        let text = "docs/**/generated/*.kt generated\n";
        assert!(query(text, "docs/generated/A.kt").is_set("generated"));
        assert!(query(text, "docs/a/b/generated/A.kt").is_set("generated"));
        assert!(!query(text, "docs/a/A.kt").is_set("generated"));
        assert!(!query(text, "src/generated/A.kt").is_set("generated"));
    }

    #[test]
    fn star_does_not_cross_segments() {
        let file = AttributesFile::parse("src/*.rs text\n");
        assert!(file.query("src/main.rs", false).is_set("text"));
        assert!(!file.query("src/deep/main.rs", false).is_set("text"));
    }

    #[test]
    fn character_classes_and_question_mark() {
        let text = "file[0-9]?.txt text\n";
        assert!(query(text, "file3x.txt").is_set("text"));
        assert!(!query(text, "filex1.txt").is_set("text"));

        let negated = "file[!0-9].txt text\n";
        assert!(query(negated, "filea.txt").is_set("text"));
        assert!(!query(negated, "file5.txt").is_set("text"));
    }

    #[test]
    fn leading_slash_is_anchored_to_the_file_directory() {
        let file = AttributesFile::parse("/top.txt text\n");
        assert!(file.query("top.txt", false).is_set("text"));
        assert!(!file.query("nested/top.txt", false).is_set("text"));
    }

    #[test]
    fn user_macros_expand() {
        let file = AttributesFile::parse(
            "[attr]generated -diff linguist-generated\nlib/a.g.dart generated\n",
        );
        let attrs = file.query("lib/a.g.dart", false);
        assert!(attrs.is_unset("diff"));
        assert!(attrs.is_set("linguist-generated"));
    }

    #[test]
    fn macro_redefinition_keeps_the_last_definition() {
        let file = AttributesFile::parse("[attr]m -diff\n[attr]m -text\n*.x m\n");
        let attrs = file.query("a.x", false);
        assert!(attrs.is_unset("text"));
        assert_eq!(attrs.get("diff"), None);
    }

    #[test]
    fn macro_expands_where_used_not_where_defined_later() {
        // Expansion happens while parsing, so the later definition misses the
        // earlier line: `late` stays an ordinary attribute there.
        let file = AttributesFile::parse("*.x late\n[attr]late -text\n");
        let attrs = file.query("a.x", false);
        assert!(attrs.is_set("late"));
        assert_eq!(attrs.get("text"), None);
        // A line after the definition does expand.
        let file = AttributesFile::parse("[attr]late -text\n*.x late\n");
        assert!(file.query("a.x", false).is_unset("text"));
    }

    #[test]
    fn stack_prefers_higher_precedence_files() {
        // Lowest first: system, repository root, $GIT_DIR/info/attributes.
        let stack = AttributeStack::from_texts(&[
            "*.txt text\n",
            "*.txt -text\n",
            "notes.txt !text\n",
        ]);
        assert_eq!(stack.len(), 3);
        let notes = stack.query("notes.txt", false);
        assert_eq!(notes.get("text"), Some(&AttributeState::Unspecified));

        let other = stack.query("other.txt", false);
        assert!(other.is_unset("text"));
        assert!(!other.is_set("text"));
    }

    #[test]
    fn stack_merges_per_attribute() {
        let stack = AttributeStack::from_texts(&["*.rs diff=rust text\n", "*.rs -text\n"]);
        let attrs = stack.query("a.rs", false);
        assert_eq!(attrs.value("diff"), Some("rust"));
        assert!(attrs.is_unset("text"));
    }

    #[test]
    fn diff_attributes_summary() {
        let text = "*.bat eol=crlf filter=cleanup whitespace=-trailing-space,space-before-tab\n";
        let summary = summarize(&query(text, "run.bat"));
        assert!(!summary.binary);
        assert_eq!(summary.eol, Some(Eol::Crlf));
        assert_eq!(summary.eol.map(Eol::as_str), Some("crlf"));
        assert_eq!(summary.filter.as_deref(), Some("cleanup"));
        let rules = summary.whitespace.expect("whitespace rules");
        assert!(!rules.blank_at_eol);
        assert!(!rules.blank_at_eof);
        assert!(rules.space_before_tab);
        assert!(!rules.cr_at_eol);

        let png = summarize(&query("*.png binary\n", "icon.png"));
        assert!(png.binary);
        assert_eq!(png.diff_driver, None);
    }

    #[test]
    fn binary_detection_order() {
        assert!(is_binary(&query("*.bin -text\n", "a.bin")));
        assert!(!is_binary(&query("*.txt text\n", "a.txt")));
        assert!(!is_binary(&query("*.java diff=java\n", "A.java")));
        // `diff` beats `text`.
        assert!(!is_binary(&query("*.dat -text diff=custom\n", "a.dat")));
        // Unknown stays undecided (false) for content sniffing.
        assert!(!is_binary(&query("", "a.unknown")));
    }

    #[test]
    fn whitespace_rules_parse_and_resolve() {
        let rules = WhitespaceRules::parse("blank-at-eol,-space-before-tab,cr-at-eol");
        assert!(rules.blank_at_eol);
        assert!(!rules.space_before_tab);
        assert!(rules.cr_at_eol);
        assert!(!rules.blank_at_eof);

        let defaults = query("*.c whitespace\n", "a.c");
        assert_eq!(whitespace_rules(&defaults), Some(WhitespaceRules::defaults()));

        let disabled = query("*.c -whitespace\n", "a.c");
        assert_eq!(whitespace_rules(&disabled), None);
        assert_eq!(whitespace_rules(&Attributes::new()), None);
    }

    #[test]
    fn eol_parsing() {
        assert_eq!(Eol::parse("lf"), Some(Eol::Lf));
        assert_eq!(Eol::parse("CRLF"), Some(Eol::Crlf));
        assert_eq!(Eol::parse("native"), None);
        assert_eq!(query("*.sh eol=lf\n", "a.sh").value("eol"), Some("lf"));
    }

    #[test]
    fn accessors_are_ordered_and_complete() {
        let attrs = query("*.rs text diff=rust\n", "a.rs");
        assert_eq!(attrs.len(), 2);
        assert!(!attrs.is_empty());
        assert_eq!(attrs.names().collect::<Vec<_>>(), vec!["diff", "text"]);
        assert_eq!(attrs.iter().count(), 2);
        assert_eq!(attrs.value("text"), None);
        assert!(Attributes::new().is_empty());
        assert_eq!(Attributes::from_pairs(&[("x", AttributeState::Set)]).len(), 1);
    }

    #[test]
    fn malformed_input_never_panics() {
        let nasty = "\
\"unterminated -diff
[attr]
[attr]x
-diff
=value
attr=
*.rs diff=
!neg -text
[abc -text
**/**/**/**/**/**/**/**/**/**/**/**/**/**/**/**/x text
";
        let file = AttributesFile::parse(nasty);
        let _ = file.query("a/b/c.rs", false);
        let _ = file.query("", false);
        let _ = file.query("/", true);
        // `diff=` is a driver with an empty name, not a parse failure.
        assert_eq!(file.query("a.rs", false).value("diff"), Some(""));
        // A macro with an empty body is still recordable but changes nothing.
        assert!(file.macro_names().contains(&"x"));
        let stack = AttributeStack::new(vec![file]);
        let _ = stack.query("deep/a/b/c.rs", false);
    }

    #[test]
    fn empty_and_odd_paths_do_not_match() {
        let file = AttributesFile::parse("* text\n");
        assert!(file.query("", false).is_empty());
        // `.` segments are ignored when splitting.
        assert!(file.query("./a/./b.txt", false).is_set("text"));
        assert_eq!(file.query("a/b.txt", false), file.query("./a//b.txt", false));
    }
}
