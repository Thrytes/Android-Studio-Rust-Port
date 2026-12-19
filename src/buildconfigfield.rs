//! Build configuration fields (`buildConfigField`) in Android Gradle scripts.
//!
//! The Android Gradle plugin can add typed constants to the generated
//! `BuildConfig` class. They are declared inside an `android { }` block, most
//! often under `defaultConfig`, `buildTypes.<type>` or `productFlavors.<flavor>`:
//!
//! ```kotlin
//! android {
//!     defaultConfig {
//!         buildConfigField("String", "API_URL", "\"https://dev.example.com\"")
//!         buildConfigField("int", "TIMEOUT_MS", "3000")
//!     }
//!     buildTypes {
//!         release {
//!             buildConfigField("String", "API_URL", "\"https://api.example.com\"")
//!         }
//!     }
//! }
//! ```
//!
//! Groovy build scripts spell the same call without parentheses:
//!
//! ```groovy
//! android {
//!     buildTypes {
//!         release {
//!             buildConfigField "boolean", "VERBOSE", "false"
//!         }
//!     }
//! }
//! ```
//!
//! # Format
//!
//! ```text
//! field := "buildConfigField" "(" type "," name "," value ")"   // Kotlin DSL
//!        | "buildConfigField" type "," name "," value           // Groovy DSL
//! type  := string-literal        // "String", "int", "boolean", ...
//! name  := string-literal        // the Java identifier of the constant
//! value := java-expression       // raw text; String values keep their quotes
//! ```
//!
//! A `String` constant therefore has a value that is itself a quoted literal,
//! written with escaped quotes inside the Gradle string: `"\"text\""`. The
//! value is stored after Gradle string decoding: `64L * 1024` for the argument
//! `"64L * 1024"`, and `"text"` (quotes included) for `"\"text\""`. It is never
//! evaluated.
//!
//! # Scope
//!
//! Every field records the brace path it sits in, e.g.
//! `android/buildTypes/release`. Block names are the identifier before `{`;
//! for factory-style blocks such as `create("qa") { }` or
//! `getByName("release") { }` the last quoted name inside the parentheses is
//! used instead. Braces inside strings, line comments, block comments (which
//! nest, as in Kotlin) are ignored, so a field is attributed to the block that
//! really encloses it.
//!
//! # Editing and validation
//!
//! [`parse`] is tolerant: malformed calls are skipped and no input panics.
//! [`validate`] reports type problems for one field, [`duplicates`] finds the
//! same name declared twice in one scope, [`effective`] resolves what a variant
//! would actually see, and [`add`], [`set_value`] and [`remove`] edit the script
//! in place while keeping every other character untouched. All offsets are
//! character offsets (not bytes), so a script with non-ASCII comments edits
//! correctly.

use std::collections::{BTreeMap, BTreeSet};

/// How a `buildConfigField` call was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallStyle {
    /// Kotlin DSL: `buildConfigField("String", "NAME", "\"value\"")`.
    Kotlin,
    /// Groovy DSL: `buildConfigField "String", "NAME", "\"value\""`.
    Groovy,
}

/// The Java type of a generated `BuildConfig` constant.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FieldType {
    /// `String`.
    String,
    /// `int`.
    Int,
    /// `long`.
    Long,
    /// `boolean`.
    Boolean,
    /// `float`.
    Float,
    /// `double`.
    Double,
    /// Any other type spelled in the script, e.g. `java.math.BigDecimal`.
    Other(String),
}

impl FieldType {
    /// Classify a type name as written in the script.
    ///
    /// Matching is ASCII case-insensitive for the six common Java types and
    /// accepts `integer` and `bool` as aliases. Everything else keeps its
    /// original spelling as [`FieldType::Other`].
    pub fn parse(name: &str) -> FieldType {
        let trimmed = name.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "string" => FieldType::String,
            "int" | "integer" => FieldType::Int,
            "long" => FieldType::Long,
            "boolean" | "bool" => FieldType::Boolean,
            "float" => FieldType::Float,
            "double" => FieldType::Double,
            _ => FieldType::Other(trimmed.to_string()),
        }
    }

    /// The canonical spelling used in a rendered call.
    pub fn as_str(&self) -> &str {
        match self {
            FieldType::String => "String",
            FieldType::Int => "int",
            FieldType::Long => "long",
            FieldType::Boolean => "boolean",
            FieldType::Float => "float",
            FieldType::Double => "double",
            FieldType::Other(name) => name,
        }
    }

    /// Whether the type is one of the Java primitive types (`int`, `long`,
    /// `boolean`, `float`, `double`).
    pub fn is_primitive(&self) -> bool {
        matches!(
            self,
            FieldType::Int | FieldType::Long | FieldType::Boolean | FieldType::Float | FieldType::Double
        )
    }

    /// A valid Java default literal for the type, handy for a placeholder.
    pub fn java_default(&self) -> &'static str {
        match self {
            FieldType::String => "\"\"",
            FieldType::Int => "0",
            FieldType::Long => "0L",
            FieldType::Boolean => "false",
            FieldType::Float => "0f",
            FieldType::Double => "0d",
            FieldType::Other(_) => "null",
        }
    }
}

/// One parsed `buildConfigField` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildConfigField {
    /// The declared Java type.
    pub field_type: FieldType,
    /// The constant name, e.g. `API_URL`.
    pub name: String,
        /// The Java expression after Gradle string decoding. A `String` constant
    /// keeps its own quotes (`"https://example.com"`).
    pub value: String,
    /// Whether the value argument was one quoted Gradle string (as opposed to
    /// an unquoted expression). Editing re-encodes the value when it was.
    pub value_quoted: bool,
    /// Enclosing Gradle block path, e.g. `android/buildTypes/release`.
    pub scope: String,
    /// 1-based line of the `buildConfigField` token.
    pub line: usize,
    /// Character offset of the `buildConfigField` token.
    pub start: usize,
    /// Character offset just past the call (past `)` or the statement end).
    pub end: usize,
    /// Character offset where the value expression starts.
    pub value_start: usize,
    /// Character offset just past the value expression.
    pub value_end: usize,
    /// Whether the call used the Kotlin or Groovy spelling.
    pub style: CallStyle,
}

/// A constant declared more than once in the same scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicate {
    /// The repeated constant name.
    pub name: String,
    /// The scope both declarations share.
    pub scope: String,
    /// 1-based lines of every declaration, ascending.
    pub lines: Vec<usize>,
}

/// One brace block found while scanning a script.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    /// Brace path, e.g. `android/buildTypes/release`.
    scope: String,
    /// Character offset of `{`.
    open: usize,
    /// Character offset of the matching `}`; `usize::MAX` when unbalanced.
    close: usize,
}

// ---------------------------------------------------------------------------
// Character-level helpers
// ---------------------------------------------------------------------------

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn count_newlines(chars: &[char], from: usize, to: usize) -> usize {
    chars[from.min(chars.len())..to.min(chars.len())]
        .iter()
        .filter(|c| **c == '\n')
        .count()
}

/// Index just past the string literal that starts at `start`.
///
/// Handles single quotes, double quotes, escapes and Kotlin/Java text blocks
/// (`"""`). An unterminated literal runs to the end of input instead of
/// looping.
fn skip_string(chars: &[char], start: usize) -> usize {
    let quote = chars[start];
    if quote == '"'
        && chars.get(start + 1) == Some(&'"')
        && chars.get(start + 2) == Some(&'"')
    {
        let mut i = start + 3;
        while i < chars.len() {
            if chars[i] == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"')
            {
                return i + 3;
            }
            i += 1;
        }
        return chars.len();
    }
    let mut i = start + 1;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            c if c == quote => return i + 1,
            _ => i += 1,
        }
    }
    chars.len()
}

/// Index of the newline ending a `//` comment (or the end of input).
fn skip_line_comment(chars: &[char], start: usize) -> usize {
    let mut i = start + 2;
    while i < chars.len() && chars[i] != '\n' {
        i += 1;
    }
    i
}

/// Index just past a `/* ... */` comment; Kotlin comments nest.
fn skip_block_comment(chars: &[char], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < chars.len() {
        if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
            depth += 1;
            i += 2;
        } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
            depth = depth.saturating_sub(1);
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    chars.len()
}

fn collect_chars(chars: &[char], range: (usize, usize)) -> String {
    chars[range.0.min(chars.len())..range.1.min(chars.len())]
        .iter()
        .collect()
}

/// Strip one pair of matching quotes from `text`, if present.
fn unquote(text: &str) -> String {
    let trimmed = text.trim();
    let mut iter = trimmed.chars();
    if let (Some(first), Some(last)) = (iter.next(), trimmed.chars().last()) {
        if first == last && (first == '"' || first == '\'') && trimmed.len() >= 2 {
            return trimmed[1..trimmed.len() - 1].to_string();
        }
    }
    trimmed.to_string()
}

/// Decode JVM string escapes (`\"`, `\\`, `\n`, `\t`, `\$`, ...).
///
/// Unknown escapes lose the backslash, which keeps a half-typed script
/// readable instead of failing.
fn decode_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('0') => out.push('\0'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Encode a value as a double-quoted Gradle string literal.
fn encode_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Content of `text` when it is exactly one quoted string literal.
fn string_content(text: &str) -> Option<String> {
    let chars: Vec<char> = text.trim().chars().collect();
    if chars.is_empty() || (chars[0] != '"' && chars[0] != '\'') {
        return None;
    }
    if skip_string(&chars, 0) != chars.len() {
        return None;
    }
    if chars.len() >= 6 && chars[0] == '"' && chars[1] == '"' && chars[2] == '"' {
        return Some(chars[3..chars.len() - 3].iter().collect());
    }
    let inner: String = chars[1..chars.len() - 1].iter().collect();
    Some(decode_string(&inner))
}

// ---------------------------------------------------------------------------
// Scanning
// ---------------------------------------------------------------------------

/// Label of the block opened by the `{` at `brace`.
///
/// Reads backwards: `release {` yields `release`, `create("qa") {` yields
/// `qa`, `getByName("release") {` yields `release`.
fn block_label(chars: &[char], brace: usize) -> String {
    let mut i = brace;
    while i > 0 && chars[i - 1].is_whitespace() {
        i -= 1;
    }
    if i == 0 {
        return String::new();
    }
    if chars[i - 1] == ')' {
        let close = i - 1;
        let mut depth = 0usize;
        let mut j = close;
        loop {
            match chars[j] {
                ')' => depth += 1,
                '(' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            if j == 0 {
                break;
            }
            j -= 1;
        }
        let inside = &chars[j + 1..close];
        if let Some(quoted) = last_quoted(inside) {
            return quoted;
        }
        return last_word(inside);
    }
    if is_ident_continue(chars[i - 1]) {
        let end = i;
        while i > 0 && is_ident_continue(chars[i - 1]) {
            i -= 1;
        }
        return chars[i..end].iter().collect();
    }
    String::new()
}

fn last_quoted(chars: &[char]) -> Option<String> {
    let mut last = None;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '"' || chars[i] == '\'' {
            let end = skip_string(chars, i);
            if end > i + 1 && end <= chars.len() {
                last = Some(chars[i + 1..end - 1].iter().collect());
            }
            i = end;
        } else {
            i += 1;
        }
    }
    last
}

fn last_word(chars: &[char]) -> String {
    let mut last = String::new();
    let mut i = 0;
    while i < chars.len() {
        if is_ident_start(chars[i]) {
            let start = i;
            while i < chars.len() && is_ident_continue(chars[i]) {
                i += 1;
            }
            last = chars[start..i].iter().collect();
        } else {
            i += 1;
        }
    }
    last
}

/// Walk the script once, collecting fields and brace blocks.
fn scan(chars: &[char]) -> (Vec<BuildConfigField>, Vec<Block>) {
    let mut fields = Vec::new();
    let mut blocks = Vec::new();
    let mut scope: Vec<String> = Vec::new();
    let mut open_blocks: Vec<usize> = Vec::new();
    let mut line = 1usize;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            i = skip_line_comment(chars, i);
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            let end = skip_block_comment(chars, i);
            line += count_newlines(chars, i, end);
            i = end;
        } else if c == '"' || c == '\'' {
            let end = skip_string(chars, i);
            line += count_newlines(chars, i, end);
            i = end;
        } else if c == '{' {
            scope.push(block_label(chars, i));
            blocks.push(Block {
                scope: scope.join("/"),
                open: i,
                close: usize::MAX,
            });
            open_blocks.push(blocks.len() - 1);
            i += 1;
        } else if c == '}' {
            scope.pop();
            if let Some(index) = open_blocks.pop() {
                blocks[index].close = i;
            }
            i += 1;
        } else if is_ident_start(c) {
            let start = i;
            let mut j = i;
            while j < chars.len() && is_ident_continue(chars[j]) {
                j += 1;
            }
            let word: String = chars[start..j].iter().collect();
            if word == "buildConfigField" {
                let path = scope.join("/");
                if let Some(field) = parse_call(chars, start, j, line, &path) {
                    line += count_newlines(chars, j, field.end);
                    i = field.end;
                    fields.push(field);
                    continue;
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    (fields, blocks)
}

/// Parse every well-formed `buildConfigField` call in `text`.
///
/// Calls inside comments and string literals are ignored, as are calls with
/// fewer than three arguments or an empty type/name/value. Malformed input
/// (unterminated strings, unbalanced braces) never panics; it simply yields
/// fewer fields.
pub fn parse(text: &str) -> Vec<BuildConfigField> {
    let chars: Vec<char> = text.chars().collect();
    scan(&chars).0
}

fn parse_call(
    chars: &[char],
    start: usize,
    after_word: usize,
    line: usize,
    scope: &str,
) -> Option<BuildConfigField> {
    let mut i = after_word;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let (args, end, style) = if i < chars.len() && chars[i] == '(' {
        let close = matching_delimiter(chars, i, '(', ')')?;
        (
            split_arguments(chars, i + 1, close),
            close + 1,
            CallStyle::Kotlin,
        )
    } else {
        let stop = statement_end(chars, after_word);
        (
            split_arguments(chars, after_word, stop),
            stop,
            CallStyle::Groovy,
        )
    };
    if args.len() < 3 {
        return None;
    }
    let type_text = string_content(&collect_chars(chars, args[0]))
        .unwrap_or_else(|| unquote(&collect_chars(chars, args[0])));
    let name = string_content(&collect_chars(chars, args[1]))
        .unwrap_or_else(|| unquote(&collect_chars(chars, args[1])));
    let value_start = args[2].0;
    let value_end = args
        .iter()
        .skip(2)
        .filter(|(a, b)| b > a)
        .last()
        .map(|(_, b)| *b)
        .unwrap_or(args[2].1);
    let raw_value = collect_chars(chars, (value_start, value_end));
    let (value, value_quoted) = match string_content(&raw_value) {
        Some(decoded) => (decoded, true),
        None => (raw_value, false),
    };
    if type_text.is_empty() || name.is_empty() || value.is_empty() {
        return None;
    }
    Some(BuildConfigField {
        field_type: FieldType::parse(&type_text),
        name,
        value,
        value_quoted,
        scope: scope.to_string(),
        line,
        start,
        end,
        value_start,
        value_end,
        style,
    })
}

/// Matching close delimiter for the opener at `open`, skipping strings and
/// comments.
fn matching_delimiter(
    chars: &[char],
    open: usize,
    open_char: char,
    close_char: char,
) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' || c == '\'' {
            i = skip_string(chars, i);
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            i = skip_line_comment(chars, i);
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            i = skip_block_comment(chars, i);
            continue;
        }
        if c == open_char {
            depth += 1;
        } else if c == close_char {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// End of a Groovy-style statement: the first newline at nesting depth zero
/// that is not preceded by a comma (line continuation).
fn statement_end(chars: &[char], from: usize) -> usize {
    let mut depth = 0i32;
    let mut i = from;
    while i < chars.len() {
        match chars[i] {
            '(' | '[' | '{' => {
                depth += 1;
                i += 1;
            }
            ')' | ']' | '}' => {
                if depth == 0 {
                    return i;
                }
                depth -= 1;
                i += 1;
            }
            '"' | '\'' => i = skip_string(chars, i),
            '/' if chars.get(i + 1) == Some(&'/') => return i,
            '\n' if depth == 0 => {
                let mut j = i;
                while j > from && chars[j - 1].is_whitespace() {
                    j -= 1;
                }
                if j > from && chars[j - 1] == ',' {
                    i += 1;
                } else {
                    return i;
                }
            }
            _ => i += 1,
        }
    }
    chars.len()
}

/// Split `from..to` on top-level commas, trimming whitespace and dropping
/// empty ranges.
fn split_arguments(chars: &[char], from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut depth = 0i32;
    let mut start = from;
    let mut i = from;
    let limit = to.min(chars.len());
    while i < limit {
        match chars[i] {
            '"' | '\'' => {
                i = skip_string(chars, i).min(limit);
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                push_trimmed(chars, start, i, &mut ranges);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    push_trimmed(chars, start, limit, &mut ranges);
    ranges
}

fn push_trimmed(chars: &[char], from: usize, to: usize, out: &mut Vec<(usize, usize)>) {
    let mut a = from;
    let mut b = to.min(chars.len());
    while a < b && chars[a].is_whitespace() {
        a += 1;
    }
    while b > a && chars[b - 1].is_whitespace() {
        b -= 1;
    }
    if a < b {
        out.push((a, b));
    }
}

// ---------------------------------------------------------------------------
// Querying
// ---------------------------------------------------------------------------

/// Normalize a scope path: forward slashes, no surrounding slashes.
fn normalize_scope(scope: &str) -> String {
    scope.replace('\\', "/").trim_matches('/').to_string()
}

/// Whether `scope` is `wanted` or ends with `/wanted`.
///
/// The comparison lets callers pass the short tail (`buildTypes/release`)
/// instead of the full brace path (`android/buildTypes/release`). An empty
/// `wanted` only matches an empty scope.
pub fn scope_matches(scope: &str, wanted: &str) -> bool {
    let scope = normalize_scope(scope);
    let wanted = normalize_scope(wanted);
    if wanted.is_empty() {
        return scope.is_empty();
    }
    scope == wanted || scope.ends_with(&format!("/{wanted}"))
}

/// First field named `name`, optionally restricted to a scope tail.
///
/// Fields are returned in document order, so with duplicates this is the
/// first declaration; use [`duplicates`] to see all of them.
pub fn find<'a>(
    fields: &'a [BuildConfigField],
    name: &str,
    scope: Option<&str>,
) -> Option<&'a BuildConfigField> {
    fields
        .iter()
        .find(|field| field.name == name && scope.map_or(true, |s| scope_matches(&field.scope, s)))
}

/// Every field declared inside the block whose path contains `scope`.
///
/// Unlike [`scope_matches`], the scope may name an interior run of the path:
/// `productFlavors` covers `android/productFlavors/free`.
pub fn fields_in_scope<'a>(
    fields: &'a [BuildConfigField],
    scope: &str,
) -> Vec<&'a BuildConfigField> {
    fields
        .iter()
        .filter(|field| scope_contains(&field.scope, scope))
        .collect()
}

/// Whether `scope` contains `wanted` as a whole run of path segments.
fn scope_contains(scope: &str, wanted: &str) -> bool {
    let scope = normalize_scope(scope);
    let wanted = normalize_scope(wanted);
    if wanted.is_empty() {
        return scope.is_empty();
    }
    scope == wanted
        || scope.starts_with(&format!("{wanted}/"))
        || scope.ends_with(&format!("/{wanted}"))
        || scope.contains(&format!("/{wanted}/"))
}

/// Constants declared more than once in the same scope, sorted by name.
///
/// Two fields with the same name but different scopes are not duplicates:
/// a `release` override of a `debug` field is normal.
pub fn duplicates(fields: &[BuildConfigField]) -> Vec<Duplicate> {
    let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for field in fields {
        groups
            .entry((field.name.clone(), field.scope.clone()))
            .or_default()
            .push(field.line);
    }
    groups
        .into_iter()
        .filter(|(_, lines)| lines.len() > 1)
        .map(|((name, scope), mut lines)| {
            lines.sort_unstable();
            Duplicate {
                name,
                scope,
                lines,
            }
        })
        .collect()
}

/// Resolve the constants a variant would see.
///
/// Precedence follows the Android Gradle plugin: `defaultConfig` first, then
/// the product flavors in the order given (the last flavor wins on a tie), and
/// the build type last. Fields outside those scopes are ignored. The winners
/// are returned sorted by name.
pub fn effective(
    fields: &[BuildConfigField],
    build_type: &str,
    flavors: &[String],
) -> Vec<BuildConfigField> {
    let build_type_scope = format!("buildTypes/{build_type}");
    let mut winners: BTreeMap<String, (usize, usize, BuildConfigField)> = BTreeMap::new();
    for (index, field) in fields.iter().enumerate() {
        let rank = if scope_matches(&field.scope, &build_type_scope) {
            Some(usize::MAX)
        } else if scope_matches(&field.scope, "defaultConfig") {
            Some(0)
        } else {
            let mut found = None;
            for (order, flavor) in flavors.iter().enumerate() {
                if scope_matches(&field.scope, &format!("productFlavors/{flavor}")) {
                    found = Some(order + 1);
                }
            }
            found
        };
        let Some(rank) = rank else { continue };
        match winners.get(&field.name) {
            Some((best_rank, best_index, _))
                if *best_rank > rank || (*best_rank == rank && *best_index > index) => {}
            _ => {
                winners.insert(field.name.clone(), (rank, index, field.clone()));
            }
        }
    }
    let mut out: Vec<BuildConfigField> = winners.into_values().map(|(_, _, field)| field).collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

fn is_java_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if is_ident_start(first) => {}
        _ => return false,
    }
    chars.all(is_ident_continue)
}

/// Parse a Java integer literal: decimal, hex (`0x`) or binary (`0b`),
/// optional sign, `_` separators and an `L` suffix.
fn parse_integer(value: &str) -> Option<i64> {
    let mut cleaned: String = value.trim().replace('_', "");
    if cleaned.ends_with('L') || cleaned.ends_with('l') {
        cleaned.pop();
    }
    let (negative, rest) = match cleaned.strip_prefix('-') {
        Some(rest) => (true, rest.to_string()),
        None => (false, cleaned),
    };
    let magnitude = if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16).ok()?
    } else if let Some(bin) = rest.strip_prefix("0b").or_else(|| rest.strip_prefix("0B")) {
        i64::from_str_radix(bin, 2).ok()?
    } else {
        rest.parse::<i64>().ok()?
    };
    Some(if negative { -magnitude } else { magnitude })
}

/// Parse a Java floating-point literal, ignoring an `f`/`F`/`d`/`D` suffix.
fn parse_float(value: &str) -> Option<f64> {
    let trimmed = value.trim();
    let without_suffix = trimmed
        .strip_suffix('f')
        .or_else(|| trimmed.strip_suffix('F'))
        .or_else(|| trimmed.strip_suffix('d'))
        .or_else(|| trimmed.strip_suffix('D'))
        .unwrap_or(trimmed);
    without_suffix.parse().ok()
}

/// Whether `value` is exactly one quoted Java string literal.
fn is_string_literal(value: &str) -> bool {
    let chars: Vec<char> = value.trim().chars().collect();
    !chars.is_empty() && chars[0] == '"' && skip_string(&chars, 0) == chars.len()
}

/// Whether a value is clearly an expression rather than one literal token.
///
/// Expressions are not judged by [`validate`]: only a single token can be
/// checked without a Java compiler.
fn is_expression(value: &str) -> bool {
    value.contains(char::is_whitespace)
        || value
            .chars()
            .any(|c| matches!(c, '+' | '*' | '/' | '%' | '(' | ')' | '$'))
}

/// Problems with one field; an empty result means it is valid.
///
/// Checks the constant name (non-empty Java identifier), a non-empty value,
/// and that a single-token value can be the declared type: numeric literals
/// for `int`/`long`/`float`/`double`, `true`/`false` for `boolean`, and one
/// quoted literal for `String`. Multi-token expressions (such as
/// `64L * 1024` or `project.property("url")`) and custom types are not
/// judged.
pub fn validate(field: &BuildConfigField) -> Vec<String> {
    let mut problems = Vec::new();
    if field.name.is_empty() {
        problems.push("field name is empty".to_string());
    } else if !is_java_identifier(&field.name) {
        problems.push(format!("`{}` is not a valid Java identifier", field.name));
    }
    if field.value.trim().is_empty() {
        problems.push("value is empty".to_string());
        return problems;
    }
    let expression = is_expression(&field.value);
    match &field.field_type {
        FieldType::Int => {
            if !expression {
                match parse_integer(&field.value) {
                    Some(v) if v >= i32::MIN as i64 && v <= i32::MAX as i64 => {}
                    _ => problems.push(format!("`{}` is not a valid int literal", field.value)),
                }
            }
        }
        FieldType::Long => {
            if !expression && parse_integer(&field.value).is_none() {
                problems.push(format!("`{}` is not a valid long literal", field.value));
            }
        }
        FieldType::Boolean => {
            let value = field.value.trim();
            if !expression && value != "true" && value != "false" {
                problems.push(format!("`{}` is not true or false", field.value));
            }
        }
        FieldType::Float | FieldType::Double => {
            if !expression && parse_float(&field.value).is_none() {
                problems.push(format!("`{}` is not a numeric literal", field.value));
            }
        }
        FieldType::String => {
            if !is_string_literal(&field.value) {
                let starts_quoted = field.value.trim_start().starts_with('"');
                if starts_quoted || !expression {
                    problems.push(
                        "a String value must be one quoted Java string literal".to_string(),
                    );
                }
            }
        }
        FieldType::Other(_) => {}
    }
    problems
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// Escape a value into a Java string literal, quotes included.
pub fn string_literal(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Render one call in the given style. `value` is inserted verbatim.
pub fn render_parts(style: CallStyle, field_type: &str, name: &str, value: &str) -> String {
    match style {
        CallStyle::Kotlin => format!(
            "buildConfigField(\"{}\", \"{}\", {})",
            field_type.replace('"', "\\\""),
            name.replace('"', "\\\""),
            value
        ),
        CallStyle::Groovy => format!(
            "buildConfigField \"{}\", \"{}\", {}",
            field_type.replace('"', "\\\""),
            name.replace('"', "\\\""),
            value
        ),
    }
}

/// Render a parsed field in the style it was written in.
pub fn render(field: &BuildConfigField) -> String {
    let value = if field.value_quoted {
        encode_string(&field.value)
    } else {
        field.value.clone()
    };
    render_parts(field.style, field.field_type.as_str(), &field.name, &value)
}

/// One-line summary for a status bar, e.g.
/// `7 field(s) in 5 scope(s): String 4, boolean 1, int 1, long 1`.
pub fn summary(text: &str) -> String {
    let fields = parse(text);
    if fields.is_empty() {
        return "no buildConfigField declarations".to_string();
    }
    let scopes: BTreeSet<&str> = fields.iter().map(|field| field.scope.as_str()).collect();
    let mut type_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for field in &fields {
        *type_counts.entry(field.field_type.as_str()).or_default() += 1;
    }
    let types = type_counts
        .iter()
        .map(|(name, count)| format!("{name} {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    let duplicates = duplicates(&fields).len();
    let mut out = format!(
        "{} field(s) in {} scope(s): {}",
        fields.len(),
        scopes.len(),
        types
    );
    if duplicates > 0 {
        out.push_str(&format!(
            "; {duplicates} duplicate{}",
            if duplicates == 1 { "" } else { "s" }
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// Editing
// ---------------------------------------------------------------------------

/// Indentation to use for a new line inside a block.
fn block_indent(chars: &[char], open: usize, close: usize) -> String {
    let open_line_start = chars[..open]
        .iter()
        .rposition(|c| *c == '\n')
        .map(|p| p + 1)
        .unwrap_or(0);
    let parent_indent: String = chars[open_line_start..open]
        .iter()
        .take_while(|c| **c == ' ' || **c == '\t')
        .collect();
    let mut i = open + 1;
    while i < close {
        let mut j = i;
        while j < close && (chars[j] == ' ' || chars[j] == '\t') {
            j += 1;
        }
        if j < close && chars[j] != '\n' && chars[j] != '\r' {
            return chars[i..j].iter().collect();
        }
        while i < close && chars[i] != '\n' {
            i += 1;
        }
        i += 1;
    }
    format!("{parent_indent}    ")
}

/// Add a field at the end of the block matching `scope`.
///
/// Returns `None` when no closed block matches, or when the same name already
/// exists in that scope. The new line copies the indentation and call style of
/// the block's existing content (Kotlin when the block is empty). `value` is
/// the decoded Java expression - for a `String` constant the value with its
/// own quotes, as produced by [`string_literal`] - and is encoded back into a
/// quoted Gradle string.
pub fn add(
    text: &str,
    scope: &str,
    field_type: &str,
    name: &str,
    value: &str,
) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let (fields, blocks) = scan(&chars);
    if find(&fields, name, Some(scope)).is_some() {
        return None;
    }
    let block = blocks
        .iter()
        .filter(|block| block.close != usize::MAX && scope_matches(&block.scope, scope))
        .min_by_key(|block| block.close.saturating_sub(block.open))?;
    let style = fields
        .iter()
        .filter(|field| field.start > block.open && field.end < block.close)
        .last()
        .map(|field| field.style)
        .unwrap_or(CallStyle::Kotlin);
    let indent = block_indent(&chars, block.open, block.close);
    let rendered = render_parts(style, field_type, name, &encode_string(value));
    let close_line_start = chars[..block.close]
        .iter()
        .rposition(|c| *c == '\n')
        .map(|p| p + 1)
        .unwrap_or(0);
    let prefix: String = chars[close_line_start..block.close].iter().collect();
    let (insert_at, insertion) = if prefix.trim().is_empty() {
        (close_line_start, format!("{indent}{rendered}\n"))
    } else {
        (block.close, format!("\n{indent}{rendered}\n"))
    };
    let mut out: String = chars[..insert_at].iter().collect();
    out.push_str(&insertion);
    out.extend(chars[insert_at..].iter());
    Some(out)
}

/// Replace the value expression of the first matching field.
///
/// With `scope` the field must live in that scope tail; without it the first
/// field with the name is used. `value` is the decoded Java expression and is
/// re-encoded when the original argument was a quoted Gradle string. Returns
/// `None` when nothing matches.
pub fn set_value(text: &str, name: &str, scope: Option<&str>, value: &str) -> Option<String> {
    let fields = parse(text);
    let field = find(&fields, name, scope)?;
    let chars: Vec<char> = text.chars().collect();
    let encoded = if field.value_quoted {
        encode_string(value)
    } else {
        value.to_string()
    };
    let mut out: String = chars[..field.value_start].iter().collect();
    out.push_str(&encoded);
    out.extend(chars[field.value_end..].iter());
    Some(out)
}

/// Remove the first matching field.
///
/// When the call is alone on its line the whole line (including its line
/// break) goes; an inline call is cut out and the rest of the line stays.
/// Returns `None` when nothing matches.
pub fn remove(text: &str, name: &str, scope: Option<&str>) -> Option<String> {
    let fields = parse(text);
    let field = find(&fields, name, scope)?;
    let chars: Vec<char> = text.chars().collect();
    let line_start = chars[..field.start]
        .iter()
        .rposition(|c| *c == '\n')
        .map(|p| p + 1)
        .unwrap_or(0);
    let line_end = chars[field.end..]
        .iter()
        .position(|c| *c == '\n')
        .map(|p| field.end + p + 1)
        .unwrap_or(chars.len());
    let before: String = chars[line_start..field.start].iter().collect();
    let after: String = chars[field.end..line_end].iter().collect();
    let (from, to) = if before.trim().is_empty() && after.trim().is_empty() {
        (line_start, line_end)
    } else {
        (field.start, field.end)
    };
    let mut out: String = chars[..from].iter().collect();
    out.extend(chars[to..].iter());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"android {
    defaultConfig {
        buildConfigField("String", "API_URL", "\"https://dev.example.com\"")
        buildConfigField("int", "TIMEOUT_MS", "3000")
    }
    buildTypes {
        debug {
            buildConfigField("boolean", "VERBOSE", "true")
        }
        release {
            buildConfigField("String", "API_URL", "\"https://api.example.com\"")
            buildConfigField("long", "CACHE_BYTES", "64L * 1024")
        }
    }
    productFlavors {
        free {
            buildConfigField("String", "TIER", "\"free\"")
        }
        paid {
            buildConfigField("String", "TIER", "\"paid\"")
        }
    }
}
"#;

    fn names(fields: &[BuildConfigField]) -> Vec<&str> {
        fields.iter().map(|field| field.name.as_str()).collect()
    }

    #[test]
    fn parses_kotlin_fields_in_order() {
        let fields = parse(SAMPLE);
        assert_eq!(fields.len(), 7);
        assert_eq!(
            names(&fields),
            ["API_URL", "TIMEOUT_MS", "VERBOSE", "API_URL", "CACHE_BYTES", "TIER", "TIER"]
        );
        assert_eq!(fields[0].field_type, FieldType::String);
        assert_eq!(fields[1].field_type, FieldType::Int);
        assert_eq!(fields[2].field_type, FieldType::Boolean);
        assert_eq!(fields[4].value, "64L * 1024");
        assert!(fields.iter().all(|field| field.style == CallStyle::Kotlin));
    }

    #[test]
    fn scope_is_the_enclosing_brace_path() {
        let fields = parse(SAMPLE);
        assert_eq!(fields[0].scope, "android/defaultConfig");
        assert_eq!(fields[2].scope, "android/buildTypes/debug");
        assert_eq!(fields[3].scope, "android/buildTypes/release");
        assert_eq!(fields[5].scope, "android/productFlavors/free");
        assert_eq!(fields[6].scope, "android/productFlavors/paid");
    }

    #[test]
    fn line_numbers_are_one_based() {
        let fields = parse(SAMPLE);
        assert_eq!(fields[0].line, 3);
        assert_eq!(fields[2].line, 8);
        assert_eq!(fields[4].line, 12);
    }

    #[test]
    fn string_value_keeps_its_quotes() {
        let fields = parse(SAMPLE);
        assert_eq!(fields[0].value, "\"https://dev.example.com\"");
        assert_eq!(fields[3].value, "\"https://api.example.com\"");
    }

    #[test]
    fn parses_groovy_style() {
        let text = r#"android {
    buildTypes {
        release {
            buildConfigField "String", "API_URL", "\"https://api.example.com\""
            buildConfigField "int", "TIMEOUT_MS", "3000"
        }
    }
}
"#;
        let fields = parse(text);
        assert_eq!(names(&fields), ["API_URL", "TIMEOUT_MS"]);
        assert!(fields.iter().all(|field| field.style == CallStyle::Groovy));
        assert_eq!(fields[0].scope, "android/buildTypes/release");
        assert_eq!(fields[0].value, "\"https://api.example.com\"");
    }

    #[test]
    fn ignores_comments() {
        let text = r#"android {
    // buildConfigField("String", "GHOST", "\"x\"")
    /* buildConfigField("String", "ALSO_GHOST", "\"y\"") */
    buildTypes {
        release {
            buildConfigField("String", "REAL", "\"ok\"") // trailing
        }
    }
}
"#;
        let fields = parse(text);
        assert_eq!(names(&fields), ["REAL"]);
    }

    #[test]
    fn nested_block_comments_do_not_leak_fields() {
        let text = r#"android {
    /* outer /* inner */ buildConfigField("String", "HIDDEN", "\"x\"") */
    buildConfigField("String", "VISIBLE", "\"y\"")
}
"#;
        let fields = parse(text);
        assert_eq!(names(&fields), ["VISIBLE"]);
    }

    #[test]
    fn ignores_field_names_that_only_contain_the_word() {
        let text = r#"android {
    mybuildConfigField("String", "A", "\"a\"")
    buildConfigFieldSuffix("String", "B", "\"b\"")
    buildConfigField("String", "C", "\"c\"")
}
"#;
        assert_eq!(names(&parse(text)), ["C"]);
    }

    #[test]
    fn value_with_comma_inside_string_stays_one_argument() {
        let text = r#"android {
    defaultConfig {
        buildConfigField("String", "CSV", "\"a,b,c\"")
    }
}
"#;
        let fields = parse(text);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].value, "\"a,b,c\"");
    }

    #[test]
    fn value_with_nested_call_is_kept_verbatim() {
        let text = r#"android {
    defaultConfig {
        buildConfigField("int", "PORT", portOf("api", 443))
    }
}
"#;
        let fields = parse(text);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].value, "portOf(\"api\", 443)");
    }

    #[test]
    fn multiline_kotlin_call_parses() {
        let text = r#"android {
    defaultConfig {
        buildConfigField(
            "String",
            "MULTI",
            "\"v\""
        )
    }
}
"#;
        let fields = parse(text);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "MULTI");
        assert_eq!(fields[0].value, "\"v\"");
    }

    #[test]
    fn groovy_line_continuation_parses() {
        let text = r#"android {
    defaultConfig {
        buildConfigField "String", "MULTI",
                "\"v\""
    }
}
"#;
        let fields = parse(text);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "MULTI");
        assert_eq!(fields[0].value, "\"v\"");
    }

    #[test]
    fn factory_style_block_uses_the_quoted_name() {
        let text = r#"android {
    buildTypes {
        create("staging") {
            buildConfigField("String", "NAME", "\"staging\"")
        }
        getByName("release") {
            buildConfigField("String", "NAME", "\"release\"")
        }
    }
}
"#;
        let fields = parse(text);
        assert_eq!(fields[0].scope, "android/buildTypes/staging");
        assert_eq!(fields[1].scope, "android/buildTypes/release");
    }

    #[test]
    fn crlf_is_accepted() {
        let text = SAMPLE.replace('\n', "\r\n");
        let fields = parse(&text);
        assert_eq!(fields.len(), 7);
        assert_eq!(fields[0].scope, "android/defaultConfig");
        assert_eq!(fields[4].value, "64L * 1024");
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "android {",
            "android { buildTypes { release {",
            "buildConfigField(",
            "buildConfigField(\"String\"",
            "buildConfigField(\"String\", \"X\")",
            "buildConfigField(\"String\", \"X, \"v\")",
            "}}} buildConfigField",
            "\"unterminated",
            "/* unterminated",
            "android { buildConfigField(\"String\", \"X\", \"\\\"v\\\"\") } }",
        ];
        for sample in samples {
            let fields = parse(sample);
            // Only the well-formed last sample may produce a field.
            if !sample.contains("\\\"v\\\"") {
                assert!(fields.is_empty(), "unexpected field in {sample:?}");
            }
            let _ = summary(sample);
            let _ = duplicates(&fields);
        }
    }

    #[test]
    fn unicode_char_offsets_stay_valid_for_editing() {
        let text = "android {\n    // πé😀 comment\n    defaultConfig {\n        buildConfigField(\"String\", \"URL\", \"\\\"old\\\"\")\n    }\n}\n";
        let updated = set_value(text, "URL", None, "\"new\"").expect("field found");
        assert!(updated.contains("buildConfigField(\"String\", \"URL\", \"\\\"new\\\"\")"));
        assert!(updated.contains("// πé😀 comment"));
        let removed = remove(&updated, "URL", None).expect("field found");
        assert!(!removed.contains("buildConfigField"));
        assert!(removed.contains("// πé😀 comment"));
    }

    #[test]
    fn find_filters_by_scope_tail() {
        let fields = parse(SAMPLE);
        let release = find(&fields, "API_URL", Some("release")).expect("release field");
        assert_eq!(release.value, "\"https://api.example.com\"");
        let debug = find(&fields, "VERBOSE", Some("buildTypes/debug")).expect("debug field");
        assert_eq!(debug.value, "true");
        assert!(find(&fields, "API_URL", Some("staging")).is_none());
        assert_eq!(find(&fields, "API_URL", None).unwrap().line, 3);
    }

    #[test]
    fn fields_in_scope_returns_every_match() {
        let fields = parse(SAMPLE);
        assert_eq!(fields_in_scope(&fields, "productFlavors").len(), 2);
        assert_eq!(fields_in_scope(&fields, "buildTypes/release").len(), 2);
        assert!(fields_in_scope(&fields, "nowhere").is_empty());
    }

    #[test]
    fn duplicates_are_per_scope() {
        let text = r#"android {
    buildTypes {
        release {
            buildConfigField("String", "NAME", "\"a\"")
            buildConfigField("String", "NAME", "\"b\"")
        }
        debug {
            buildConfigField("String", "NAME", "\"c\"")
        }
    }
}
"#;
        let fields = parse(text);
        let duplicates = duplicates(&fields);
        assert_eq!(duplicates.len(), 1);
        assert_eq!(duplicates[0].name, "NAME");
        assert_eq!(duplicates[0].scope, "android/buildTypes/release");
        assert_eq!(duplicates[0].lines, [4, 5]);
    }

    #[test]
    fn effective_follows_agp_precedence() {
        let text = r#"android {
    defaultConfig {
        buildConfigField("String", "API_URL", "\"default\"")
        buildConfigField("int", "TIMEOUT", "1000")
    }
    productFlavors {
        free {
            buildConfigField("String", "API_URL", "\"free\"")
            buildConfigField("String", "TIER", "\"free\"")
        }
        paid {
            buildConfigField("String", "TIER", "\"paid\"")
        }
    }
    buildTypes {
        release {
            buildConfigField("String", "API_URL", "\"release\"")
        }
    }
}
"#;
        let fields = parse(text);
        let release = effective(&fields, "release", &["free".to_string()]);
        let by_name: BTreeMap<&str, &str> = release
            .iter()
            .map(|field| (field.name.as_str(), field.value.as_str()))
            .collect();
        assert_eq!(by_name["API_URL"], "\"release\"");
        assert_eq!(by_name["TIMEOUT"], "1000");
        assert_eq!(by_name["TIER"], "\"free\"");

        let debug_paid = effective(&fields, "debug", &["free".to_string(), "paid".to_string()]);
        let by_name: BTreeMap<&str, &str> = debug_paid
            .iter()
            .map(|field| (field.name.as_str(), field.value.as_str()))
            .collect();
        assert_eq!(by_name["API_URL"], "\"free\"");
        assert_eq!(by_name["TIER"], "\"paid\"");
    }

    #[test]
    fn add_inserts_into_the_matching_block() {
        let updated = add(SAMPLE, "buildTypes/release", "boolean", "CRASH_REPORTING", "true")
            .expect("block found");
        let fields = parse(&updated);
        let added = find(&fields, "CRASH_REPORTING", Some("release")).expect("added field");
        assert_eq!(added.field_type, FieldType::Boolean);
        assert_eq!(added.value, "true");
        assert_eq!(added.scope, "android/buildTypes/release");
        // Existing content is untouched.
        assert_eq!(fields.len(), 8);
        assert!(updated.contains("            buildConfigField(\"boolean\", \"CRASH_REPORTING\", \"true\")"));
    }

    #[test]
    fn add_rejects_missing_scope_and_duplicates() {
        assert!(add(SAMPLE, "buildTypes/staging", "String", "X", "\"x\"").is_none());
        assert!(add(SAMPLE, "buildTypes/release", "String", "API_URL", "\"x\"").is_none());
        // Unbalanced blocks cannot be edited.
        let broken = "android {\n    buildTypes {\n        release {\n";
        assert!(add(broken, "release", "String", "X", "\"x\"").is_none());
    }

    #[test]
    fn add_mirrors_groovy_style() {
        let text = r#"android {
    buildTypes {
        release {
            buildConfigField "String", "API_URL", "\"https://api.example.com\""
        }
    }
}
"#;
        let updated = add(text, "buildTypes/release", "int", "RETRIES", "3").expect("block found");
        assert!(updated.contains("buildConfigField \"int\", \"RETRIES\", \"3\""));
        let fields = parse(&updated);
        assert_eq!(fields.len(), 2);
    }

    #[test]
    fn set_value_only_touches_the_target() {
        let updated = set_value(SAMPLE, "API_URL", Some("release"), "\"https://new.example.com\"")
            .expect("field found");
        let fields = parse(&updated);
        assert_eq!(fields.len(), 7);
        let release = find(&fields, "API_URL", Some("release")).expect("release field");
        assert_eq!(release.value, "\"https://new.example.com\"");
        let debug = find(&fields, "VERBOSE", Some("debug")).expect("debug field");
        assert_eq!(debug.value, "true");
        assert!(set_value(SAMPLE, "MISSING", None, "x").is_none());
    }

    #[test]
    fn remove_deletes_a_whole_line() {
        let updated = remove(SAMPLE, "TIMEOUT_MS", None).expect("field found");
        assert!(!updated.contains("TIMEOUT_MS"));
        let fields = parse(&updated);
        assert_eq!(fields.len(), 6);
    }

    #[test]
    fn remove_inline_keeps_the_rest_of_the_line() {
        let text = "android { defaultConfig { buildConfigField(\"String\", \"X\", \"\\\"v\\\"\") } }\n";
        let updated = remove(text, "X", None).expect("field found");
        assert!(!updated.contains("buildConfigField"));
        assert!(updated.contains("android { defaultConfig {  } }"));
        assert!(remove(text, "Y", None).is_none());
    }

    #[test]
    fn render_round_trips_both_styles() {
        let fields = parse(SAMPLE);
        assert_eq!(
            render(&fields[0]),
            "buildConfigField(\"String\", \"API_URL\", \"\\\"https://dev.example.com\\\"\")"
        );
        let groovy = parse("android {\n    defaultConfig {\n        buildConfigField \"int\", \"N\", \"7\"\n    }\n}\n");
        assert_eq!(render(&groovy[0]), "buildConfigField \"int\", \"N\", \"7\"");
        assert_eq!(
            render_parts(CallStyle::Kotlin, "boolean", "FLAG", "false"),
            "buildConfigField(\"boolean\", \"FLAG\", false)"
        );
    }

    #[test]
    fn string_literal_escapes_java_specials() {
        assert_eq!(string_literal("plain"), "\"plain\"");
        assert_eq!(string_literal("a\"b"), "\"a\\\"b\"");
        assert_eq!(string_literal("line\nbreak\t\\"), "\"line\\nbreak\\t\\\\\"");
    }

    #[test]
    fn field_type_classification() {
        assert_eq!(FieldType::parse("String"), FieldType::String);
        assert_eq!(FieldType::parse("int"), FieldType::Int);
        assert_eq!(FieldType::parse("integer"), FieldType::Int);
        assert_eq!(FieldType::parse("bool"), FieldType::Boolean);
        assert_eq!(
            FieldType::parse("java.math.BigDecimal"),
            FieldType::Other("java.math.BigDecimal".to_string())
        );
        assert_eq!(FieldType::Other("X".to_string()).as_str(), "X");
        assert!(FieldType::Long.is_primitive());
        assert!(!FieldType::String.is_primitive());
        assert_eq!(FieldType::String.java_default(), "\"\"");
        assert_eq!(FieldType::Other("X".to_string()).java_default(), "null");
    }

    #[test]
    fn validate_accepts_well_typed_fields() {
        let fields = parse(SAMPLE);
        for field in &fields {
            assert_eq!(validate(field), Vec::<String>::new(), "{}", field.name);
        }
        let custom = parse("android {\n    defaultConfig {\n        buildConfigField(\"java.math.BigDecimal\", \"RATE\", \"BigDecimal.ONE\")\n    }\n}\n");
        assert!(validate(&custom[0]).is_empty());
        let long = parse("android {\n    defaultConfig {\n        buildConfigField(\"long\", \"ZERO\", \"0L\")\n    }\n}\n");
        assert!(validate(&long[0]).is_empty());
    }

    #[test]
    fn validate_reports_type_mismatches() {
        let int = parse("android {\n    defaultConfig {\n        buildConfigField(\"int\", \"N\", \"abc\")\n    }\n}\n");
        assert_eq!(validate(&int[0]).len(), 1);
        assert!(validate(&int[0])[0].contains("int literal"));

        let boolean = parse("android {\n    defaultConfig {\n        buildConfigField(\"boolean\", \"B\", \"yes\")\n    }\n}\n");
        assert!(validate(&boolean[0])[0].contains("true or false"));

        let string = parse("android {\n    defaultConfig {\n        buildConfigField(\"String\", \"S\", \"plain\")\n    }\n}\n");
        assert!(validate(&string[0])[0].contains("quoted Java string literal"));

        let int_overflow = parse("android {\n    defaultConfig {\n        buildConfigField(\"int\", \"N\", \"3000000000\")\n    }\n}\n");
        assert!(!validate(&int_overflow[0]).is_empty());
    }

    #[test]
    fn validate_reports_bad_names() {
        let mut field = parse(SAMPLE)[0].clone();
        field.name = "api-url".to_string();
        assert!(validate(&field)[0].contains("Java identifier"));
        field.name.clear();
        assert!(validate(&field)[0].contains("name is empty"));
        field.name = "OK".to_string();
        field.value.clear();
        assert!(validate(&field)[0].contains("value is empty"));
    }

    #[test]
    fn summary_counts_types_and_duplicates() {
        assert_eq!(
            summary(SAMPLE),
            "7 field(s) in 5 scope(s): String 4, boolean 1, int 1, long 1"
        );
        assert_eq!(summary(""), "no buildConfigField declarations");
        let duplicated = "android {\n    defaultConfig {\n        buildConfigField(\"String\", \"X\", \"\\\"a\\\"\")\n        buildConfigField(\"String\", \"X\", \"\\\"b\\\"\")\n    }\n}\n";
        assert!(summary(duplicated).ends_with("; 1 duplicate"));
        // Ordinary Gradle text without fields is not a field.
        assert_eq!(summary("dependencies {\n    implementation(\"a:b:1\")\n}\n"), "no buildConfigField declarations");
    }

    #[test]
    fn scope_matching_is_segment_aware() {
        assert!(scope_matches("android/buildTypes/release", "release"));
        assert!(scope_matches("android/buildTypes/release", "buildTypes/release"));
        assert!(scope_matches("android/buildTypes/release", "android/buildTypes/release"));
        assert!(!scope_matches("android/buildTypes/release", "debug"));
        assert!(!scope_matches("android/buildTypes/released", "release"));
        assert!(scope_matches("release\\debug", "release/debug"));
        assert!(scope_matches("", ""));
    }
}
