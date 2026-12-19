//! TODO comment scanning for the TODO tool window (catalog RS-398).
//!
//! Android Studio's TODO tool window lists every configured marker (`TODO`,
//! `FIXME`, ...) that appears in a *comment*, and jumps from an entry to its
//! source location. This module is the pure model behind that view: it lexes a
//! source file far enough to separate comments from code and string literals,
//! then reports the configured markers with their position and text. It never
//! touches the file system, the editor or the window.
//!
//! # What counts as a TODO
//!
//! A marker is reported only when it sits inside a comment span:
//!
//! - `// ...` to the end of the line
//! - `/* ... */`, which may span many lines; in Kotlin it may nest
//! - `# ...` for shell/Python/YAML/TOML/properties files
//! - `-- ...` and `/* ... */` for SQL, `-- ...` and `--[[ ... ]]` for Lua
//! - `<!-- ... -->` for XML/HTML (attribute strings are not comments)
//! - `REM ...` / `:: ...` for batch files
//!
//! Strings are skipped while lexing: `val s = "// TODO not a comment"` reports
//! nothing. Double, single, backtick and triple-quoted strings are understood,
//! plus Rust raw strings (`r#"..."#`). A file with an unknown extension is
//! treated as plain text, so a TODO in a notes file still shows up.
//!
//! # Pattern matching
//!
//! A [`TodoPattern`] is a literal marker word. It matches only on word
//! boundaries (`TODO` matches `TODO:` and `(TODO)` but not `TODOS` or
//! `myTODO`) and folds ASCII case unless it is case-sensitive. The standard
//! patterns are [`STANDARD_MARKERS`].
//!
//! # Positions
//!
//! [`TodoItem`] carries 1-based `line` and `column` (in characters), and a
//! 0-based `offset` in characters into the whole file, matching the project's
//! "char offsets, never byte offsets" rule. LF, CRLF and a lone CR all count
//! as one line break.
//!
//! # Pattern configuration text
//!
//! [`TodoConfig::parse`] reads the Settings -> Editor -> TODO style list:
//!
//! ```text
//! # a comment line is ignored
//! TODO
//! FIXME case
//! ```
//!
//! One pattern per line. Blank lines and lines starting with `#` or `//` are
//! ignored. The first token is the marker (a token starting with `@` is
//! reserved and skipped); an optional second token `case`, `@case` or
//! `case_sensitive` makes it case-sensitive. Lines with more tokens or an
//! unknown flag are skipped. Duplicate markers (ignoring case) keep the first
//! definition.
//!
//! # Robustness
//!
//! Scanning is total: empty input, an unterminated block comment, an
//! unterminated string, mixed line endings, a BOM and arbitrary Unicode are
//! all accepted and never panic. An unterminated block comment is scanned to
//! end of file; an unterminated single-line string ends at the line break so
//! the rest of the file is still analysed normally.

use std::collections::BTreeMap;
use std::ops::Range;

/// Default cap for [`TodoItem::text`], in characters.
pub const DEFAULT_MAX_TEXT_CHARS: usize = 200;

/// Markers the TODO view looks for out of the box.
pub const STANDARD_MARKERS: &[&str] = &["TODO", "FIXME", "HACK", "XXX"];

// ---------------------------------------------------------------------------
// Patterns
// ---------------------------------------------------------------------------

/// One TODO-style marker and its matching options.
///
/// The marker is a literal string compared against comment text on word
/// boundaries. An empty marker never matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoPattern {
    marker: String,
    case_sensitive: bool,
}

impl TodoPattern {
    /// A case-insensitive pattern, the Android Studio default.
    pub fn new(marker: &str) -> Self {
        Self {
            marker: marker.to_string(),
            case_sensitive: false,
        }
    }

    /// A pattern that only matches the marker's exact case.
    pub fn case_sensitive(marker: &str) -> Self {
        Self {
            marker: marker.to_string(),
            case_sensitive: true,
        }
    }

    /// The marker text as configured.
    pub fn marker(&self) -> &str {
        &self.marker
    }

    /// Whether matching is case-sensitive.
    pub fn is_case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    /// First match in `text` as a 0-based char index, or `None`.
    ///
    /// Word boundaries are respected and case is folded unless the pattern is
    /// case-sensitive. This is the same rule used when scanning comments.
    pub fn find_in(&self, text: &str) -> Option<usize> {
        find_matches(self, text)
            .first()
            .map(|&byte| text[..byte].chars().count())
    }
}

/// Word character used for boundary checks: letters, digits and `_`.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// All matches of `pattern` in `haystack` as byte offsets, on word boundaries.
fn find_matches(pattern: &TodoPattern, haystack: &str) -> Vec<usize> {
    let marker = pattern.marker.as_str();
    if marker.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (index, _) in haystack.char_indices() {
        let rest = &haystack[index..];
        if rest.len() < marker.len() {
            break;
        }
        let matched = if pattern.case_sensitive {
            rest.starts_with(marker)
        } else {
            rest.as_bytes()[..marker.len()].eq_ignore_ascii_case(marker.as_bytes())
        };
        if !matched {
            continue;
        }
        let before_ok = haystack[..index]
            .chars()
            .next_back()
            .map_or(true, |c| !is_word_char(c));
        let after_index = index + marker.len();
        let after_ok = haystack[after_index..]
            .chars()
            .next()
            .map_or(true, |c| !is_word_char(c));
        if before_ok && after_ok {
            found.push(index);
        }
    }
    found
}

// ---------------------------------------------------------------------------
// Comment syntax
// ---------------------------------------------------------------------------

/// One string-literal shape: how it opens and closes, whether backslash
/// escapes the next character, and whether it may span lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StringRule {
    open: &'static str,
    close: &'static str,
    escape: bool,
    multiline: bool,
}

const DQ: StringRule = StringRule {
    open: "\"",
    close: "\"",
    escape: true,
    multiline: false,
};
const SQ: StringRule = StringRule {
    open: "'",
    close: "'",
    escape: true,
    multiline: false,
};
const BQ: StringRule = StringRule {
    open: "`",
    close: "`",
    escape: true,
    multiline: false,
};
const TRIPLE_DQ: StringRule = StringRule {
    open: "\"\"\"",
    close: "\"\"\"",
    escape: false,
    multiline: true,
};
const TRIPLE_SQ: StringRule = StringRule {
    open: "'''",
    close: "'''",
    escape: false,
    multiline: true,
};
const XML_DQ: StringRule = StringRule {
    open: "\"",
    close: "\"",
    escape: false,
    multiline: false,
};
const XML_SQ: StringRule = StringRule {
    open: "'",
    close: "'",
    escape: false,
    multiline: false,
};

/// Comment and string syntax for one language family.
///
/// Built-in values cover the languages an Android project contains; use
/// [`CommentSyntax::for_extension`] to pick one from a file name. Fields are
/// private so the set stays closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommentSyntax {
    line_comments: &'static [&'static str],
    block_comments: &'static [(&'static str, &'static str)],
    nested_block: bool,
    strings: &'static [StringRule],
    raw_strings: bool,
    plain_text: bool,
}

impl CommentSyntax {
    /// The whole text is scanned as if it were a comment (plain text files).
    pub const PLAIN: Self = Self {
        line_comments: &[],
        block_comments: &[],
        nested_block: false,
        strings: &[],
        raw_strings: false,
        plain_text: true,
    };

    /// `//` and `/* */` with Java/Groovy/C-family string literals.
    pub const C_LIKE: Self = Self {
        line_comments: &["//"],
        block_comments: &[("/*", "*/")],
        nested_block: false,
        strings: &[TRIPLE_DQ, DQ, SQ, BQ],
        raw_strings: false,
        plain_text: false,
    };

    /// Kotlin: like C, but block comments nest.
    pub const KOTLIN: Self = Self {
        line_comments: &["//"],
        block_comments: &[("/*", "*/")],
        nested_block: true,
        strings: &[TRIPLE_DQ, DQ, SQ, BQ],
        raw_strings: false,
        plain_text: false,
    };

    /// Rust: C-style comments plus raw strings (`r"..."`, `r#"..."#`).
    pub const RUST: Self = Self {
        line_comments: &["//"],
        block_comments: &[("/*", "*/")],
        nested_block: true,
        strings: &[DQ, SQ],
        raw_strings: true,
        plain_text: false,
    };

    /// `#` comments with quoted strings: shell, YAML, TOML, properties.
    pub const HASH: Self = Self {
        line_comments: &["#"],
        block_comments: &[],
        nested_block: false,
        strings: &[DQ, SQ],
        raw_strings: false,
        plain_text: false,
    };

    /// Python: `#` comments and triple-quoted strings.
    pub const PYTHON: Self = Self {
        line_comments: &["#"],
        block_comments: &[],
        nested_block: false,
        strings: &[TRIPLE_DQ, TRIPLE_SQ, DQ, SQ],
        raw_strings: false,
        plain_text: false,
    };

    /// XML/HTML: `<!-- -->`, with attribute strings skipped.
    pub const XML: Self = Self {
        line_comments: &[],
        block_comments: &[("<!--", "-->")],
        nested_block: false,
        strings: &[XML_DQ, XML_SQ],
        raw_strings: false,
        plain_text: false,
    };

    /// SQL: `--` lines and `/* */` blocks.
    pub const SQL: Self = Self {
        line_comments: &["--"],
        block_comments: &[("/*", "*/")],
        nested_block: false,
        strings: &[DQ, SQ],
        raw_strings: false,
        plain_text: false,
    };

    /// Lua: `--` lines and `--[[ ]]` long comments.
    pub const LUA: Self = Self {
        line_comments: &["--"],
        block_comments: &[("--[[", "]]")],
        nested_block: false,
        strings: &[DQ, SQ],
        raw_strings: false,
        plain_text: false,
    };

    /// Batch files: `REM` (any case) and `::` lines.
    pub const BATCH: Self = Self {
        line_comments: &["::", "REM"],
        block_comments: &[],
        nested_block: false,
        strings: &[],
        raw_strings: false,
        plain_text: false,
    };

    /// JSON: no comments; strings are skipped so string contents are data.
    pub const JSON: Self = Self {
        line_comments: &[],
        block_comments: &[],
        nested_block: false,
        strings: &[DQ],
        raw_strings: false,
        plain_text: false,
    };

    /// Syntax for a file extension or full file name (case-insensitive, the
    /// part after the last dot is used). Unknown formats fall back to
    /// [`CommentSyntax::PLAIN`].
    pub fn for_extension(extension: &str) -> Self {
        let lowered = extension.trim().to_ascii_lowercase();
        let ext = lowered.rsplit('.').next().unwrap_or("");
        match ext {
            "java" | "groovy" | "gradle" | "scala" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp"
            | "hh" | "hxx" | "cs" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx"
            | "css" | "scss" | "less" | "php" | "go" | "swift" | "dart" | "sol" | "zig"
            | "glsl" | "proto" | "jsonc" => Self::C_LIKE,
            "kt" | "kts" => Self::KOTLIN,
            "rs" => Self::RUST,
            "py" | "pyw" => Self::PYTHON,
            "sh" | "bash" | "zsh" | "fish" | "yaml" | "yml" | "toml" | "ps1" | "r" | "pl"
            | "rb" | "tf" | "hcl" | "nix" | "properties" | "ini" | "cfg" | "conf"
            | "dockerfile" | "makefile" | "mk" | "awk" => Self::HASH,
            "xml" | "html" | "htm" | "xhtml" | "svg" => Self::XML,
            "sql" => Self::SQL,
            "lua" => Self::LUA,
            "bat" | "cmd" => Self::BATCH,
            "json" => Self::JSON,
            _ => Self::PLAIN,
        }
    }

    /// Whether this syntax treats the whole text as a comment.
    pub fn is_plain_text(&self) -> bool {
        self.plain_text
    }

    /// Whether the syntax knows any comment form at all.
    pub fn has_comments(&self) -> bool {
        self.plain_text || !self.line_comments.is_empty() || !self.block_comments.is_empty()
    }
}

/// Length in bytes of the char at `index`.
fn char_len_at(text: &str, index: usize) -> usize {
    text[index..].chars().next().map_or(1, |c| c.len_utf8())
}

/// ASCII case-insensitive `starts_with` that never slices a char in half.
fn starts_with_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack.len() >= needle.len()
        && haystack.is_char_boundary(needle.len())
        && haystack.as_bytes()[..needle.len()].eq_ignore_ascii_case(needle.as_bytes())
}

/// If a Rust raw string starts at `index`, return the index just past it.
fn raw_string_end(text: &str, index: usize) -> Option<usize> {
    let rest = &text[index..];
    if !rest.starts_with('r') {
        return None;
    }
    if text[..index]
        .chars()
        .next_back()
        .map_or(false, is_word_char)
    {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut cursor = 1;
    let mut hashes = 0;
    while bytes.get(cursor) == Some(&b'#') {
        hashes += 1;
        cursor += 1;
    }
    if bytes.get(cursor) != Some(&b'"') {
        return None;
    }
    cursor += 1;
    while cursor < bytes.len() {
        if bytes[cursor] == b'"' {
            let closed = (0..hashes).all(|hash| bytes.get(cursor + 1 + hash) == Some(&b'#'));
            if closed {
                return Some(index + cursor + 1 + hashes);
            }
        }
        cursor += 1;
    }
    Some(text.len())
}

/// Byte ranges of every comment in `text` according to `syntax`.
fn comment_spans(text: &str, syntax: &CommentSyntax) -> Vec<Range<usize>> {
    if syntax.plain_text {
        return vec![0..text.len()];
    }
    let mut spans = Vec::new();
    let mut index = 0;
    while index < text.len() {
        if let Some(&(open, close)) = syntax
            .block_comments
            .iter()
            .find(|(open, _)| text[index..].starts_with(open))
        {
            let start = index;
            index += open.len();
            let mut depth = 1usize;
            while index < text.len() {
                if syntax.nested_block && text[index..].starts_with(open) {
                    depth += 1;
                    index += open.len();
                } else if text[index..].starts_with(close) {
                    depth -= 1;
                    index += close.len();
                    if depth == 0 {
                        break;
                    }
                } else {
                    index += char_len_at(text, index);
                }
            }
            spans.push(start..index);
            continue;
        }
        if syntax
            .line_comments
            .iter()
            .any(|prefix| starts_with_ignore_case(&text[index..], prefix))
        {
            let start = index;
            while index < text.len() {
                let c = text[index..].chars().next().unwrap();
                if c == '\n' || c == '\r' {
                    break;
                }
                index += c.len_utf8();
            }
            spans.push(start..index);
            continue;
        }
        if syntax.raw_strings {
            if let Some(end) = raw_string_end(text, index) {
                index = end;
                continue;
            }
        }
        if let Some(&rule) = syntax
            .strings
            .iter()
            .find(|rule| text[index..].starts_with(rule.open))
        {
            index += rule.open.len();
            while index < text.len() {
                let c = text[index..].chars().next().unwrap();
                if rule.escape && c == '\\' {
                    index += c.len_utf8();
                    if index < text.len() {
                        index += char_len_at(text, index);
                    }
                    continue;
                }
                if text[index..].starts_with(rule.close) {
                    index += rule.close.len();
                    break;
                }
                if !rule.multiline && (c == '\n' || c == '\r') {
                    // Recover at the line break: a stray quote must not hide
                    // the rest of the file.
                    break;
                }
                index += c.len_utf8();
            }
            continue;
        }
        index += char_len_at(text, index);
    }
    spans
}

// ---------------------------------------------------------------------------
// Lines
// ---------------------------------------------------------------------------

/// Byte offset of the first char of every line. LF, CRLF and lone CR each end
/// one line.
fn line_starts(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut starts = vec![0];
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                starts.push(index + 1);
                index += 1;
            }
            b'\r' => {
                if bytes.get(index + 1) == Some(&b'\n') {
                    starts.push(index + 2);
                    index += 2;
                } else {
                    starts.push(index + 1);
                    index += 1;
                }
            }
            _ => index += 1,
        }
    }
    starts
}

/// 0-based line index of a byte offset.
fn line_of(starts: &[usize], byte: usize) -> usize {
    starts.partition_point(|&start| start <= byte).saturating_sub(1)
}

/// Byte offset of the line terminator (or end of text) for the line starting
/// at `line_start`.
fn line_end(text: &str, line_start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut index = line_start;
    while index < bytes.len() {
        if bytes[index] == b'\n' || bytes[index] == b'\r' {
            return index;
        }
        index += 1;
    }
    bytes.len()
}

// ---------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------

/// One TODO marker found in a comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoItem {
    /// File the marker was found in, exactly as passed to [`scan_text`].
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column in characters.
    pub column: usize,
    /// 0-based offset in characters into the whole file.
    pub offset: usize,
    /// The marker as configured, for example `TODO`.
    pub marker: String,
    /// The comment text from the marker to the end of the line, trimmed and
    /// capped at the configured length.
    pub text: String,
}

impl TodoItem {
    /// `path:line:column`, suitable for a jump target.
    pub fn location(&self) -> String {
        format!("{}:{}:{}", self.path, self.line, self.column)
    }

    /// The text after the marker, with an optional `(owner)` group and the
    /// `:`/`-` separator removed. Empty when the marker ends the comment.
    pub fn message(&self) -> &str {
        let Some(rest) = self.text.get(self.marker.len()..) else {
            return "";
        };
        let rest = match rest.strip_prefix('(') {
            Some(after) => after.split_once(')').map_or(rest, |(_, tail)| tail),
            None => rest,
        };
        rest.trim_start_matches(|c: char| c == ':' || c == '-' || c.is_whitespace())
            .trim()
    }

    /// The owner in `TODO(alice): ...`, if the comment has one.
    pub fn owner(&self) -> Option<&str> {
        let rest = self.text.get(self.marker.len()..)?;
        let rest = rest.strip_prefix('(')?;
        let (owner, _) = rest.split_once(')')?;
        let owner = owner.trim();
        if owner.is_empty() || owner.contains(['\n', '\r']) {
            None
        } else {
            Some(owner)
        }
    }
}

impl std::fmt::Display for TodoItem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} {}", self.location(), self.text)
    }
}

/// Cap `text` at `max` characters, ending in `…` when it was cut.
fn truncate_chars(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Which markers to look for and how long an item's text may get.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoConfig {
    patterns: Vec<TodoPattern>,
    max_text_chars: usize,
}

impl Default for TodoConfig {
    fn default() -> Self {
        Self::standard()
    }
}

impl TodoConfig {
    /// The default patterns: [`STANDARD_MARKERS`], case-insensitive.
    pub fn standard() -> Self {
        Self {
            patterns: STANDARD_MARKERS
                .iter()
                .map(|marker| TodoPattern::new(marker))
                .collect(),
            max_text_chars: DEFAULT_MAX_TEXT_CHARS,
        }
    }

    /// A config with explicit patterns.
    pub fn new(patterns: Vec<TodoPattern>) -> Self {
        Self {
            patterns,
            max_text_chars: DEFAULT_MAX_TEXT_CHARS,
        }
    }

    /// Set the text cap in characters.
    pub fn with_max_text_chars(mut self, max: usize) -> Self {
        self.max_text_chars = max;
        self
    }

    /// Configured patterns, in match order.
    pub fn patterns(&self) -> &[TodoPattern] {
        &self.patterns
    }

    /// Text cap in characters.
    pub fn max_text_chars(&self) -> usize {
        self.max_text_chars
    }

    /// Add a pattern unless a marker with the same spelling ignoring case is
    /// already configured.
    pub fn add_pattern(&mut self, pattern: TodoPattern) {
        if !self
            .patterns
            .iter()
            .any(|existing| existing.marker.eq_ignore_ascii_case(&pattern.marker))
        {
            self.patterns.push(pattern);
        }
    }

    /// Parse the pattern list described in the module docs.
    ///
    /// An empty text yields a config that matches nothing; use
    /// [`TodoConfig::standard`] for the defaults.
    pub fn parse(config: &str) -> Self {
        let mut patterns: Vec<TodoPattern> = Vec::new();
        for line in config.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.is_empty() || tokens.len() > 2 || tokens[0].starts_with('@') {
                continue;
            }
            let case_sensitive = match tokens.get(1) {
                None => false,
                Some(flag) => {
                    if flag.eq_ignore_ascii_case("case")
                        || flag.eq_ignore_ascii_case("@case")
                        || flag.eq_ignore_ascii_case("case_sensitive")
                    {
                        true
                    } else {
                        continue;
                    }
                }
            };
            let pattern = TodoPattern {
                marker: tokens[0].to_string(),
                case_sensitive,
            };
            if !patterns
                .iter()
                .any(|existing| existing.marker.eq_ignore_ascii_case(&pattern.marker))
            {
                patterns.push(pattern);
            }
        }
        Self {
            patterns,
            max_text_chars: DEFAULT_MAX_TEXT_CHARS,
        }
    }
}

// ---------------------------------------------------------------------------
// Scanning
// ---------------------------------------------------------------------------

/// Scan `text` with the syntax implied by `path`'s extension.
///
/// The result is sorted by [`TodoItem::offset`], then by marker.
pub fn scan_text(path: &str, text: &str, config: &TodoConfig) -> Vec<TodoItem> {
    let syntax = CommentSyntax::for_extension(path);
    scan_text_with(path, text, config, &syntax)
}

/// Scan one file with the standard configuration.
pub fn scan_file(path: &str, text: &str) -> Vec<TodoItem> {
    scan_text(path, text, &TodoConfig::standard())
}

/// Scan `text` with an explicit comment syntax.
pub fn scan_text_with(
    path: &str,
    text: &str,
    config: &TodoConfig,
    syntax: &CommentSyntax,
) -> Vec<TodoItem> {
    if config.patterns.is_empty() {
        return Vec::new();
    }
    let starts = line_starts(text);
    let mut items = Vec::new();
    for span in comment_spans(text, syntax) {
        let span_text = &text[span.clone()];
        for pattern in &config.patterns {
            for relative in find_matches(pattern, span_text) {
                let marker_byte = span.start + relative;
                let line_index = line_of(&starts, marker_byte);
                let line_start = starts[line_index];
                let line_end = line_end(text, line_start);
                let column = text[line_start..marker_byte].chars().count() + 1;
                let offset = text[..marker_byte].chars().count();
                let tail = text[marker_byte..line_end].trim();
                items.push(TodoItem {
                    path: path.to_string(),
                    line: line_index + 1,
                    column,
                    offset,
                    marker: pattern.marker.clone(),
                    text: truncate_chars(tail, config.max_text_chars),
                });
            }
        }
    }
    items.sort_by(|left, right| {
        left.offset
            .cmp(&right.offset)
            .then_with(|| left.marker.cmp(&right.marker))
    });
    items
}

/// Scan several `(path, text)` pairs, sorted by path then offset.
pub fn scan_files<'a, I>(files: I, config: &TodoConfig) -> Vec<TodoItem>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut items: Vec<TodoItem> = files
        .into_iter()
        .flat_map(|(path, text)| scan_text(path, text, config))
        .collect();
    items.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.offset.cmp(&right.offset))
            .then_with(|| left.marker.cmp(&right.marker))
    });
    items
}

// ---------------------------------------------------------------------------
// TodoList
// ---------------------------------------------------------------------------

/// A scanned TODO set with grouping and navigation helpers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TodoList {
    items: Vec<TodoItem>,
}

impl TodoList {
    /// Wrap items, sorting them by path, offset and marker.
    pub fn new(items: Vec<TodoItem>) -> Self {
        let mut items = items;
        items.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then_with(|| left.offset.cmp(&right.offset))
                .then_with(|| left.marker.cmp(&right.marker))
        });
        Self { items }
    }

    /// The items in order.
    pub fn items(&self) -> &[TodoItem] {
        &self.items
    }

    /// Number of items.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the list is empty.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Count per marker, keyed by the ASCII-uppercased marker.
    pub fn counts(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for item in &self.items {
            *counts
                .entry(item.marker.to_ascii_uppercase())
                .or_insert(0) += 1;
        }
        counts
    }

    /// Items whose marker equals `marker`, ignoring ASCII case.
    pub fn by_pattern(&self, marker: &str) -> Vec<&TodoItem> {
        self.items
            .iter()
            .filter(|item| item.marker.eq_ignore_ascii_case(marker))
            .collect()
    }

    /// Items grouped by the ASCII-uppercased marker.
    pub fn group_by_pattern(&self) -> BTreeMap<String, Vec<&TodoItem>> {
        let mut groups: BTreeMap<String, Vec<&TodoItem>> = BTreeMap::new();
        for item in &self.items {
            groups
                .entry(item.marker.to_ascii_uppercase())
                .or_default()
                .push(item);
        }
        groups
    }

    /// Items grouped by file path.
    pub fn group_by_file(&self) -> BTreeMap<String, Vec<&TodoItem>> {
        let mut groups: BTreeMap<String, Vec<&TodoItem>> = BTreeMap::new();
        for item in &self.items {
            groups.entry(item.path.clone()).or_default().push(item);
        }
        groups
    }

    /// The first item in `path` after a char offset, for "next TODO".
    pub fn next_after(&self, path: &str, offset: usize) -> Option<&TodoItem> {
        self.items
            .iter()
            .filter(|item| item.path == path && item.offset > offset)
            .min_by_key(|item| item.offset)
    }

    /// The last item in `path` before a char offset, for "previous TODO".
    pub fn previous_before(&self, path: &str, offset: usize) -> Option<&TodoItem> {
        self.items
            .iter()
            .filter(|item| item.path == path && item.offset < offset)
            .max_by_key(|item| item.offset)
    }

    /// Items satisfying `predicate`, in list order.
    pub fn filter<F>(&self, predicate: F) -> Vec<&TodoItem>
    where
        F: Fn(&TodoItem) -> bool,
    {
        self.items.iter().filter(|item| predicate(item)).collect()
    }
}

impl<'a> IntoIterator for &'a TodoList {
    type Item = &'a TodoItem;
    type IntoIter = std::slice::Iter<'a, TodoItem>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn markers(items: &[TodoItem]) -> Vec<(&str, usize, usize)> {
        items
            .iter()
            .map(|item| (item.marker.as_str(), item.line, item.column))
            .collect()
    }

    fn item(path: &str, line: usize, offset: usize, marker: &str) -> TodoItem {
        TodoItem {
            path: path.to_string(),
            line,
            column: 1,
            offset,
            marker: marker.to_string(),
            text: format!("{marker} sample"),
        }
    }

    #[test]
    fn kotlin_line_comment_reports_marker() {
        let text = "fun main() {\n    // TODO: cache the result\n}\n";
        let items = scan_text("Main.kt", text, &TodoConfig::standard());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].line, 2);
        assert_eq!(items[0].column, 8);
        assert_eq!(items[0].marker, "TODO");
        assert_eq!(items[0].text, "TODO: cache the result");
        assert_eq!(items[0].message(), "cache the result");
        assert_eq!(items[0].location(), "Main.kt:2:8");
    }

    #[test]
    fn block_comment_reports_each_line() {
        let text = "/*\n * FIXME: first\n * TODO second\n */\nval x = 1\n";
        let items = scan_text("A.kt", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("FIXME", 2, 4), ("TODO", 3, 4)]);
    }

    #[test]
    fn markers_in_strings_are_not_comments() {
        let text = "val a = \"// TODO not a comment\"\nval b = \"TODO\"\n// TODO real\n";
        let items = scan_text("A.kt", text, &TodoConfig::standard());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].line, 3);
    }

    #[test]
    fn escaped_quote_keeps_the_string_open() {
        let text = "val a = \"say \\\" // TODO hidden\"\n// FIXME visible\n";
        let items = scan_text("A.kt", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("FIXME", 2, 4)]);
    }

    #[test]
    fn triple_quoted_string_hides_markers() {
        let text = "val a = \"\"\"\n// TODO hidden in a raw string\n\"\"\"\n// TODO visible\n";
        let items = scan_text("A.kt", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 4, 4)]);
    }

    #[test]
    fn rust_raw_string_hides_markers() {
        let text = "let a = r#\"\n// TODO hidden \" still hidden\n\"#;\n// TODO visible\n";
        let items = scan_text("a.rs", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 4, 4)]);
    }

    #[test]
    fn nested_block_comments_stay_comments() {
        let text = "/* outer /* inner */ TODO still commented */\nval x = 1\n";
        let kotlin = scan_text_with(
            "A.kt",
            text,
            &TodoConfig::standard(),
            &CommentSyntax::KOTLIN,
        );
        assert_eq!(kotlin.len(), 1);
        // C does not nest: the marker ends up outside the first comment.
        let c = scan_text_with("a.c", text, &TodoConfig::standard(), &CommentSyntax::C_LIKE);
        assert!(c.is_empty());
    }

    #[test]
    fn xml_comments_only_and_attribute_strings_skipped() {
        let text = "<TextView\n    android:text=\"<!-- TODO not a comment -->\"\n    android:id=\"@+id/title\" />\n<!-- TODO: real -->\n";
        let items = scan_text("layout.xml", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 4, 6)]);
    }

    #[test]
    fn python_hash_comments_and_strings() {
        let text = "s = \"# TODO hidden\"\nt = '# FIXME hidden'\n# TODO visible\n";
        let items = scan_text("a.py", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 3, 3)]);
    }

    #[test]
    fn sql_dash_and_block_comments() {
        let text = "SELECT 1; -- TODO tune\n/* FIXME block */\n";
        let items = scan_text("q.sql", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 1, 14), ("FIXME", 2, 4)]);
    }

    #[test]
    fn lua_long_comment_and_string() {
        let text = "-- TODO line\n--[[ FIXME long ]]\nlocal s = \"-- TODO hidden\"\n";
        let items = scan_text("a.lua", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 1, 4), ("FIXME", 2, 6)]);
    }

    #[test]
    fn batch_rem_is_case_insensitive() {
        let text = "rem TODO fix\n:: FIXME note\necho TODO not a comment\n";
        let items = scan_text("a.bat", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 1, 5), ("FIXME", 2, 4)]);
    }

    #[test]
    fn crlf_and_lone_cr_line_numbers() {
        let crlf = "// one\r\n// TODO two\r\n// TODO three";
        let items = scan_text("a.kt", crlf, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 2, 4), ("TODO", 3, 4)]);
        let cr = "// one\r// FIXME two\r";
        let items = scan_text("a.kt", cr, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("FIXME", 2, 4)]);
    }

    #[test]
    fn bom_counts_as_one_char() {
        let text = "\u{feff}// TODO first\n";
        let items = scan_text("a.kt", text, &TodoConfig::standard());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].line, 1);
        assert_eq!(items[0].column, 5);
    }

    #[test]
    fn word_boundaries_are_respected() {
        let text = "// TODOS later\n// myTODO nope\n// TODO_ITEM nope\n// TODO: yes\n// (TODO) yes\n";
        let items = scan_text("a.kt", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 4, 4), ("TODO", 5, 5)]);
    }

    #[test]
    fn case_folding_and_case_sensitive_patterns() {
        let text = "// todo lower\n// Todo mixed\n// TODO upper\n";
        let folded = scan_text("a.kt", text, &TodoConfig::standard());
        assert_eq!(folded.len(), 3);
        let exact = TodoConfig::new(vec![TodoPattern::case_sensitive("TODO")]);
        let strict = scan_text("a.kt", text, &exact);
        assert_eq!(strict.len(), 1);
        assert_eq!(strict[0].line, 3);
    }

    #[test]
    fn custom_patterns_only_match_configured_markers() {
        let config = TodoConfig::new(vec![TodoPattern::case_sensitive("OPTIMIZE")]);
        let text = "// optimize no\n// OPTIMIZE yes\n// TODO ignored\n";
        let items = scan_text("a.kt", text, &config);
        assert_eq!(markers(&items), vec![("OPTIMIZE", 2, 4)]);
    }

    #[test]
    fn several_markers_on_one_line() {
        let text = "// TODO first, FIXME second\n";
        let items = scan_text("a.kt", text, &TodoConfig::standard());
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].marker, "TODO");
        assert_eq!(items[1].marker, "FIXME");
        assert!(items[0].offset < items[1].offset);
    }

    #[test]
    fn owner_and_message_parsing() {
        let text = "// TODO(alice): fix the leak\n// FIXME- hardened\n// HACK\n";
        let items = scan_text("a.kt", text, &TodoConfig::standard());
        assert_eq!(items[0].owner(), Some("alice"));
        assert_eq!(items[0].message(), "fix the leak");
        assert_eq!(items[1].owner(), None);
        assert_eq!(items[1].message(), "hardened");
        assert_eq!(items[2].message(), "");
    }

    #[test]
    fn pattern_config_text() {
        let config = TodoConfig::parse(
            "# patterns\n\nTODO\nFIXME case\nTODO\nBAD_FLAG nope\nTOO MANY tokens\n@case\n",
        );
        assert_eq!(config.patterns().len(), 2);
        assert_eq!(config.patterns()[0].marker(), "TODO");
        assert!(!config.patterns()[0].is_case_sensitive());
        assert_eq!(config.patterns()[1].marker(), "FIXME");
        assert!(config.patterns()[1].is_case_sensitive());
        assert!(TodoConfig::parse("").patterns().is_empty());
    }

    #[test]
    fn add_pattern_deduplicates_ignoring_case() {
        let mut config = TodoConfig::standard();
        config.add_pattern(TodoPattern::new("todo"));
        config.add_pattern(TodoPattern::new("NOTE"));
        let markers: Vec<&str> = config
            .patterns()
            .iter()
            .map(|pattern| pattern.marker())
            .collect();
        assert_eq!(markers, vec!["TODO", "FIXME", "HACK", "XXX", "NOTE"]);
    }

    #[test]
    fn unterminated_block_comment_scans_to_eof() {
        let text = "/* TODO no end\nFIXME more\n";
        let items = scan_text("a.kt", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 1, 4), ("FIXME", 2, 1)]);
    }

    #[test]
    fn unterminated_string_recovers_at_the_line_break() {
        let text = "val s = \"unterminated\n// TODO after\n";
        let items = scan_text("a.kt", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 2, 4)]);
    }

    #[test]
    fn empty_and_comment_free_inputs_are_fine() {
        let config = TodoConfig::standard();
        assert!(scan_text("empty.kt", "", &config).is_empty());
        assert!(scan_text("data.json", "{\"note\": \"TODO hidden\"}", &config).is_empty());
        assert!(scan_text("a.kt", "val x = 1\n", &config).is_empty());
    }

    #[test]
    fn unknown_extension_is_plain_text() {
        let items = scan_text("notes.log", "TODO somewhere\n", &TodoConfig::standard());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].line, 1);
        assert_eq!(items[0].column, 1);
    }

    #[test]
    fn unicode_columns_and_char_offsets() {
        let text = "// é TODO here\n";
        let items = scan_text("a.kt", text, &TodoConfig::standard());
        assert_eq!(items[0].column, 6);
        let shifted = "é\n// TODO\n";
        let items = scan_text("a.kt", shifted, &TodoConfig::standard());
        assert_eq!(items[0].offset, 5);
        assert_eq!(items[0].column, 4);
    }

    #[test]
    fn text_is_truncated_on_char_boundaries() {
        let config = TodoConfig::standard().with_max_text_chars(10);
        let text = "// TODO éééééééééééééééé\n";
        let items = scan_text("a.kt", text, &config);
        assert_eq!(items[0].text.chars().count(), 10);
        assert!(items[0].text.ends_with('…'));
    }

    #[test]
    fn marker_at_end_of_file() {
        let items = scan_text("a.kt", "// TODO", &TodoConfig::standard());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].message(), "");
        assert_eq!(items[0].text, "TODO");
    }

    #[test]
    fn block_comment_closer_then_line_comment() {
        let text = "/* done */ val x = 1 // TODO later\n";
        let items = scan_text("a.kt", text, &TodoConfig::standard());
        assert_eq!(markers(&items), vec![("TODO", 1, 25)]);
    }

    #[test]
    fn todo_list_navigation() {
        let list = TodoList::new(vec![
            item("b.kt", 1, 0, "TODO"),
            item("a.kt", 2, 10, "FIXME"),
            item("a.kt", 1, 0, "TODO"),
        ]);
        assert_eq!(list.len(), 3);
        assert_eq!(list.next_after("a.kt", 0).map(|it| it.offset), Some(10));
        assert_eq!(list.next_after("a.kt", 10), None);
        assert_eq!(list.previous_before("a.kt", 10).map(|it| it.offset), Some(0));
        assert_eq!(list.previous_before("a.kt", 0), None);
    }

    #[test]
    fn todo_list_grouping_and_counts() {
        let list = TodoList::new(vec![
            item("a.kt", 1, 0, "TODO"),
            item("a.kt", 2, 10, "todo"),
            item("b.xml", 1, 0, "FIXME"),
        ]);
        let counts = list.counts();
        assert_eq!(counts.get("TODO"), Some(&2));
        assert_eq!(counts.get("FIXME"), Some(&1));
        assert_eq!(list.by_pattern("todo").len(), 2);
        assert_eq!(list.group_by_pattern().len(), 2);
        assert_eq!(list.group_by_file().len(), 2);
        assert_eq!(list.filter(|it| it.path == "a.kt").len(), 2);
        assert_eq!((&list).into_iter().count(), 3);
    }

    #[test]
    fn scan_files_merges_and_sorts() {
        let files = [
            ("b.xml", "<!-- TODO b -->\n"),
            ("a.kt", "// TODO a\n"),
            ("a.kt", "// FIXME a2\n"),
        ];
        let items = scan_files(files, &TodoConfig::standard());
        let paths: Vec<&str> = items.iter().map(|item| item.path.as_str()).collect();
        assert_eq!(paths, vec!["a.kt", "a.kt", "b.xml"]);
    }

    #[test]
    fn find_in_uses_the_same_boundary_rules() {
        let pattern = TodoPattern::new("TODO");
        assert_eq!(pattern.find_in("x TODO y"), Some(2));
        assert_eq!(pattern.find_in("x todo y"), Some(2));
        assert_eq!(pattern.find_in("TODOS"), None);
        assert_eq!(pattern.find_in("myTODO"), None);
        assert_eq!(TodoPattern::case_sensitive("TODO").find_in("todo"), None);
        assert_eq!(TodoPattern::new("").find_in("TODO"), None);
    }

    #[test]
    fn syntax_lookup_by_extension() {
        assert_eq!(CommentSyntax::for_extension("Main.kt"), CommentSyntax::KOTLIN);
        assert_eq!(CommentSyntax::for_extension("build.gradle.kts"), CommentSyntax::KOTLIN);
        assert_eq!(CommentSyntax::for_extension("A.java"), CommentSyntax::C_LIKE);
        assert_eq!(CommentSyntax::for_extension("lib.rs"), CommentSyntax::RUST);
        assert_eq!(CommentSyntax::for_extension("layout.xml"), CommentSyntax::XML);
        assert_eq!(CommentSyntax::for_extension("script.sh"), CommentSyntax::HASH);
        assert!(CommentSyntax::for_extension("photo.png").is_plain_text());
        assert!(!CommentSyntax::for_extension("data.json").has_comments());
        assert!(CommentSyntax::for_extension("Main.kt").has_comments());
    }
}
