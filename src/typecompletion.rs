//! Smart type completion: keep only the completion candidates whose type fits
//! the type expected at the caret, best match first.
//!
//! Android Studio's Smart Type Completion (Ctrl+Shift+Space) narrows the
//! completion popup to the expressions that can actually be used at the caret:
//! the right side of an assignment, an argument of a call, a `return` value.
//! A language server knows the expected type; this module is the pure std-only
//! model that decides which candidate types fit and how they rank, so the
//! popup behaves the same when no server is available.
//!
//! # Type text
//!
//! [`parse_type`] reads Java and Kotlin type text:
//!
//! - qualified names: `java.util.List`
//! - generic arguments: `Map<String, List<Int>>`
//! - Java wildcards: `? extends Number`, `? super Integer`, `?`
//! - Kotlin variance and star projections: `out T`, `in T`, `*`
//! - Kotlin nullability: `String?`
//! - arrays and varargs: `int[]`, `String[][]`, `String...`
//! - Kotlin function types: `(Int, String) -> Boolean`, normalized to
//!   `Function2<Int, String, Boolean>`
//!
//! Parsing is tolerant: unbalanced brackets, empty arguments and other
//! malformed text never panic - the parser keeps the name it could read and
//! drops what it could not.
//!
//! # Matching
//!
//! [`compatible`] compares an expected type with a candidate type. Names match
//! when they are equal, or when the shorter one is a dot-separated suffix of
//! the longer one (`List` and `java.util.List`), so an unqualified popup entry
//! still matches a qualified expected type. Two different packages that end in
//! the same simple name (`a.Foo` and `b.Foo`) do not match.
//!
//! Generic arguments are compared by position: invariant arguments must match
//! both ways, `? extends T` / `out T` accepts a subtype, and `? super T` /
//! `in T` accepts a supertype. A raw candidate against a parameterized
//! expected type is accepted with a score penalty, like Java's unchecked call.
//! When the raw types differ, argument lists are not compared - the subtype
//! relation is erasure-based, which is what a completion popup needs.
//!
//! [`Hierarchy`] supplies the subtype edges the caller knows about; nothing
//! here parses a project. Primitives get Java's boxing pairs and numeric
//! widening, and Kotlin `?` nullability is enforced in one direction: a
//! non-null expected type rejects a nullable candidate.
//!
//! # Ranking
//!
//! [`rank`] scores every fitting candidate and returns them best first:
//!
//! | fit | score |
//! |---|---|
//! | exact type | 1000 |
//! | generic arguments fit | 900 |
//! | subtype (minus 10 per hierarchy step) | 800 |
//! | boxing | 700 |
//! | numeric widening | 600 |
//! | null literal | 500 |
//!
//! Ties break on the candidate name, then on the type text, and the list is
//! capped at [`MAX_RANKED`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;

/// More fitting candidates than this are noise in a completion popup.
pub const MAX_RANKED: usize = 100;

/// Nesting limit for type text; deeper input is kept as an opaque name.
const MAX_TYPE_DEPTH: usize = 64;

/// Penalty for a raw candidate type against a parameterized expected type.
const RAW_PENALTY: i32 = 100;

/// Penalty per hierarchy step when scoring a subtype.
const DISTANCE_PENALTY: i32 = 10;

/// Penalty per numeric-widening step.
const WIDENING_STEP: i32 = 10;

/// Penalty for matching through array element types.
const ARRAY_PENALTY: i32 = 50;

/// Score when the expected type is unknown and every candidate is kept.
const UNKNOWN_EXPECTED_SCORE: i32 = 100;

/// Projection written on a generic argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Variance {
    /// `T` - no projection.
    Invariant,
    /// `? extends T` in Java, `out T` in Kotlin.
    Out,
    /// `? super T` in Java, `in T` in Kotlin.
    In,
    /// `?` in Java, `*` in Kotlin: an unknown argument.
    Star,
}

/// One generic argument: a projection plus the type it projects.
///
/// For [`Variance::Star`] the inner type is the placeholder `*` and is ignored
/// by matching.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeArg {
    /// The projection written on this argument.
    pub variance: Variance,
    /// The argument type (a placeholder for star projections).
    pub ty: TypeRef,
}

impl TypeArg {
    /// A plain argument, `T`.
    pub fn invariant(ty: TypeRef) -> Self {
        Self { variance: Variance::Invariant, ty }
    }

    /// A covariant argument, `? extends T` or `out T`.
    pub fn out(ty: TypeRef) -> Self {
        Self { variance: Variance::Out, ty }
    }

    /// A contravariant argument, `? super T` or `in T`.
    pub fn in_(ty: TypeRef) -> Self {
        Self { variance: Variance::In, ty }
    }

    /// A star projection, `?` or `*`.
    pub fn star() -> Self {
        Self { variance: Variance::Star, ty: TypeRef::named("*") }
    }

    /// Whether this is a star projection.
    pub fn is_star(&self) -> bool {
        self.variance == Variance::Star
    }
}

impl fmt::Display for TypeArg {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.variance {
            Variance::Invariant => write!(formatter, "{}", self.ty),
            Variance::Out => write!(formatter, "out {}", self.ty),
            Variance::In => write!(formatter, "in {}", self.ty),
            Variance::Star => formatter.write_str("*"),
        }
    }
}

/// A parsed type reference.
///
/// `name` keeps the source spelling without surrounding whitespace
/// (`java.util.List`), `args` holds the generic arguments in source order,
/// `array_dims` counts `[]`/`...` suffixes, and `nullable` records a Kotlin
/// trailing `?`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeRef {
    /// Dotted name, e.g. `java.util.List`, `Int`, `Function2`.
    pub name: String,
    /// Generic arguments in source order.
    pub args: Vec<TypeArg>,
    /// Number of array dimensions (`String[]` is 1, `int[][]` is 2).
    pub array_dims: usize,
    /// Kotlin nullable marker (`String?`).
    pub nullable: bool,
}

impl TypeRef {
    /// A plain, non-nullable type with no arguments or array dimensions.
    pub fn named(name: &str) -> Self {
        Self { name: name.to_string(), args: Vec::new(), array_dims: 0, nullable: false }
    }

    /// Parse type text; see the module documentation for the accepted syntax.
    pub fn parse(text: &str) -> Self {
        parse_type(text)
    }

    /// The last segment of the name after `.`, `$` or `/`.
    pub fn simple_name(&self) -> &str {
        simple_name_of(&self.name)
    }

    /// Whether the name is one of Java's eight primitive names.
    pub fn is_primitive(&self) -> bool {
        is_primitive_name(&self.name)
    }

    /// Whether the type carries at least one array dimension.
    pub fn is_array(&self) -> bool {
        self.array_dims > 0
    }

    /// Whether this is the placeholder produced for a star projection.
    pub fn is_star(&self) -> bool {
        self.name == "*"
    }

    /// A copy with the array dimensions removed.
    pub fn without_array(&self) -> TypeRef {
        let mut copy = self.clone();
        copy.array_dims = 0;
        copy
    }
}

impl fmt::Display for TypeRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)?;
        if !self.args.is_empty() {
            formatter.write_str("<")?;
            for (index, arg) in self.args.iter().enumerate() {
                if index > 0 {
                    formatter.write_str(", ")?;
                }
                write!(formatter, "{arg}")?;
            }
            formatter.write_str(">")?;
        }
        for _ in 0..self.array_dims {
            formatter.write_str("[]")?;
        }
        if self.nullable {
            formatter.write_str("?")?;
        }
        Ok(())
    }
}

impl From<&str> for TypeRef {
    fn from(text: &str) -> Self {
        parse_type(text)
    }
}

/// Parse a type reference from Java or Kotlin type text.
///
/// The input is trimmed and read best-effort: a projection such as
/// `? extends Number` keeps its bound (`Number`) because variance only has a
/// meaning inside an argument list (use [`parse_type_arg`] there). An empty
/// input returns an empty name, which [`compatible`] treats as "unknown".
pub fn parse_type(text: &str) -> TypeRef {
    parse_at(text, 0)
}

/// Parse one generic argument, keeping its projection.
///
/// `? extends T` and `out T` become [`Variance::Out`], `? super T` and
/// `in T` become [`Variance::In`], `?` and `*` become [`Variance::Star`], and
/// anything else is invariant.
pub fn parse_type_arg(text: &str) -> TypeArg {
    parse_arg_at(text, 0)
}

fn parse_at(text: &str, depth: usize) -> TypeRef {
    if depth > MAX_TYPE_DEPTH {
        return TypeRef::named(text.trim());
    }

    let mut source = strip_annotations(text.trim());
    if let Some(rest) = source.strip_prefix("suspend ") {
        source = rest.trim_start();
    }
    if source.is_empty() {
        return TypeRef::named("");
    }
    if source == "?" || source == "*" {
        return TypeRef::named("*");
    }
    // A top-level wildcard keeps only its bound; variance is read by
    // `parse_type_arg` where it is meaningful.
    if let Some(rest) = source.strip_prefix("? extends ") {
        return parse_at(rest, depth + 1);
    }
    if let Some(rest) = source.strip_prefix("? super ") {
        return parse_at(rest, depth + 1);
    }

    let mut nullable = false;
    let mut array_dims = 0usize;

    loop {
        let tail = source.trim_end();
        if tail.len() > 1 && tail.ends_with('?') {
            let rest = tail[..tail.len() - 1].trim_end();
            let last = rest.chars().next_back();
            // `List<?` is malformed generics, not a nullable `List<`.
            if !rest.is_empty() && !matches!(last, Some('<' | ',' | '(' | '?')) {
                nullable = true;
                source = rest;
                continue;
            }
        }
        if let Some(rest) = tail.strip_suffix("[]") {
            array_dims += 1;
            source = rest.trim_end();
            continue;
        }
        if let Some(rest) = tail.strip_suffix("...") {
            array_dims += 1;
            source = rest.trim_end();
            continue;
        }
        break;
    }

    if let Some(arrow) = find_top_level(source, "->") {
        let parameters = source[..arrow].trim();
        let result = source[arrow + 2..].trim();
        let mut args = Vec::new();
        if parameters.starts_with('(') && parameters.ends_with(')') {
            let inner = &parameters[1..parameters.len() - 1];
            for part in split_top_level(inner, ',') {
                if !part.trim().is_empty() {
                    args.push(parse_arg_at(part, depth + 1));
                }
            }
        } else if !parameters.is_empty() {
            args.push(parse_arg_at(parameters, depth + 1));
        }
        let arity = args.len();
        args.push(TypeArg::invariant(parse_at(result, depth + 1)));
        return TypeRef { name: format!("Function{arity}"), args, array_dims, nullable };
    }

    if let Some(open) = find_top_level(source, "<") {
        if let Some(close) = matching_angle(source, open) {
            let name = source[..open].trim();
            let inner = &source[open + 1..close];
            let trailing = source[close + 1..].trim();
            if !name.is_empty() && trailing.is_empty() {
                let mut args = Vec::new();
                for part in split_top_level(inner, ',') {
                    if !part.trim().is_empty() {
                        args.push(parse_arg_at(part, depth + 1));
                    }
                }
                return TypeRef { name: normalize_name(name), args, array_dims, nullable };
            }
        }
    }

    TypeRef { name: normalize_name(source), args: Vec::new(), array_dims, nullable }
}

fn parse_arg_at(text: &str, depth: usize) -> TypeArg {
    let trimmed = text.trim();
    if trimmed == "?" || trimmed == "*" {
        return TypeArg::star();
    }
    if let Some(rest) = trimmed.strip_prefix("? extends") {
        return TypeArg { variance: Variance::Out, ty: parse_at(rest, depth) };
    }
    if let Some(rest) = trimmed.strip_prefix("? super") {
        return TypeArg { variance: Variance::In, ty: parse_at(rest, depth) };
    }
    if let Some(rest) = trimmed.strip_prefix("out ") {
        return TypeArg { variance: Variance::Out, ty: parse_at(rest, depth) };
    }
    if let Some(rest) = trimmed.strip_prefix("in ") {
        return TypeArg { variance: Variance::In, ty: parse_at(rest, depth) };
    }
    TypeArg { variance: Variance::Invariant, ty: parse_at(trimmed, depth) }
}

/// Drop leading `@Annotation` or `@Annotation(...)` prefixes.
fn strip_annotations(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start();
        if !trimmed.starts_with('@') {
            return trimmed;
        }
        let mut depth = 0i32;
        let mut end = 1;
        for (index, ch) in trimmed.char_indices().skip(1) {
            match ch {
                '(' => depth += 1,
                ')' => depth = (depth - 1).max(0),
                ch if ch.is_whitespace() && depth == 0 => {
                    end = index;
                    break;
                }
                _ => end = index + ch.len_utf8(),
            }
        }
        text = &trimmed[end..];
    }
}

/// Remove all whitespace from a type name.
fn normalize_name(name: &str) -> String {
    name.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// Last segment of a dotted name after `.`, `$` or `/`.
fn simple_name_of(name: &str) -> &str {
    let mut start = 0;
    for (index, ch) in name.char_indices() {
        if ch == '.' || ch == '$' || ch == '/' {
            start = index + ch.len_utf8();
        }
    }
    &name[start..]
}

/// Whether two type names denote the same type.
///
/// Equal names match, and so do names where the shorter one is a
/// dot-separated suffix of the longer one (`List` / `java.util.List`). Empty
/// names never match, and `a.Foo` does not match `b.Foo`.
fn names_match(left: &str, right: &str) -> bool {
    if left.is_empty() || right.is_empty() {
        return false;
    }
    if left == right {
        return true;
    }
    let (short, long) = if left.len() <= right.len() { (left, right) } else { (right, left) };
    match long.strip_suffix(short) {
        Some(prefix) => prefix.ends_with('.'),
        None => false,
    }
}

/// The eight Java primitive names.
fn is_primitive_name(name: &str) -> bool {
    boxed_name(name).is_some()
}

fn boxed_name(primitive: &str) -> Option<&'static str> {
    match primitive {
        "byte" => Some("Byte"),
        "short" => Some("Short"),
        "int" => Some("Integer"),
        "long" => Some("Long"),
        "float" => Some("Float"),
        "double" => Some("Double"),
        "boolean" => Some("Boolean"),
        "char" => Some("Character"),
        _ => None,
    }
}

fn numeric_rank(name: &str) -> Option<u8> {
    match name {
        "byte" => Some(0),
        "short" => Some(1),
        "int" => Some(2),
        "long" => Some(3),
        "float" => Some(4),
        "double" => Some(5),
        _ => None,
    }
}

/// Steps needed to widen `from` into `to`, following Java's rules.
fn widens(from: &str, to: &str) -> Option<u8> {
    if from == "char" {
        return matches!(to, "int" | "long" | "float" | "double").then_some(1);
    }
    if to == "char" {
        return None;
    }
    let (from_rank, to_rank) = (numeric_rank(from)?, numeric_rank(to)?);
    if from_rank < to_rank {
        Some(to_rank - from_rank)
    } else {
        None
    }
}

/// Whether the name is the universal root type (`Object` or `Any`).
fn is_root_type(name: &str) -> bool {
    matches!(simple_name_of(name), "Object" | "Any")
}

/// Find `needle` outside of any angle bracket, parenthesis, bracket or quote.
fn find_top_level(text: &str, needle: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let wanted = needle.as_bytes();
    let mut angle = 0i32;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut quote: Option<u8> = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(open) = quote {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == open {
                quote = None;
            }
            index += 1;
            continue;
        }
        if angle == 0 && paren == 0 && bracket == 0 && bytes[index..].starts_with(wanted) {
            return Some(index);
        }
        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'<' => angle += 1,
            b'>' => angle = (angle - 1).max(0),
            b'(' => paren += 1,
            b')' => paren = (paren - 1).max(0),
            b'[' => bracket += 1,
            b']' => bracket = (bracket - 1).max(0),
            _ => {}
        }
        index += 1;
    }
    None
}

/// Position of the `>` that closes the `<` at `open`, if any.
fn matching_angle(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for (offset, ch) in text[open..].char_indices() {
        if let Some(open_quote) = quote {
            if ch == open_quote {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split on `separator`, ignoring separators inside brackets, parentheses or
/// quotes.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut angle = 0i32;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '<' => angle += 1,
            '>' => angle = (angle - 1).max(0),
            '(' => paren += 1,
            ')' => paren = (paren - 1).max(0),
            '[' => bracket += 1,
            ']' => bracket = (bracket - 1).max(0),
            ch if ch == separator && angle == 0 && paren == 0 && bracket == 0 => {
                parts.push(&text[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// How a candidate type fits the expected type, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Same type after normalization.
    Exact,
    /// Same raw type and the generic arguments fit.
    Generic,
    /// Candidate is a subtype of the expected type.
    Subtype,
    /// Primitive and boxed counterpart.
    Boxed,
    /// Primitive numeric widening.
    Widening,
    /// The `null` literal.
    Null,
}

impl Fit {
    /// Ranking score; higher is better.
    pub fn score(self) -> i32 {
        match self {
            Fit::Exact => 1000,
            Fit::Generic => 900,
            Fit::Subtype => 800,
            Fit::Boxed => 700,
            Fit::Widening => 600,
            Fit::Null => 500,
        }
    }

    /// Short human-readable label for status text.
    pub fn label(self) -> &'static str {
        match self {
            Fit::Exact => "exact type",
            Fit::Generic => "generic argument match",
            Fit::Subtype => "subtype",
            Fit::Boxed => "boxing",
            Fit::Widening => "numeric widening",
            Fit::Null => "null literal",
        }
    }
}

/// A caller-supplied subtype graph.
///
/// Edges are directed from subtype to supertype and may be added in any
/// order. Lookups try a name and its simple name, so registering
/// `ArrayList -> List` also answers for `java.util.ArrayList`. Cycles are
/// tolerated.
#[derive(Clone, Debug, Default)]
pub struct Hierarchy {
    edges: HashMap<String, Vec<String>>,
}

impl Hierarchy {
    /// An empty hierarchy.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one `subtype -> supertype` edge; duplicates are ignored.
    pub fn add(&mut self, subtype: &str, supertype: &str) {
        let subtype = subtype.trim();
        let supertype = supertype.trim();
        if subtype.is_empty() || supertype.is_empty() {
            return;
        }
        let entry = self.edges.entry(subtype.to_string()).or_default();
        if !entry.iter().any(|existing| existing == supertype) {
            entry.push(supertype.to_string());
        }
    }

    /// Builder form of [`Hierarchy::add`].
    pub fn with_edge(mut self, subtype: &str, supertype: &str) -> Self {
        self.add(subtype, supertype);
        self
    }

    /// All direct and indirect supertypes of `ty`, first seen first.
    pub fn supertypes(&self, ty: &str) -> Vec<String> {
        let mut result = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<String> = VecDeque::new();
        seen.insert(ty.to_string());
        queue.push_back(ty.to_string());
        while let Some(node) = queue.pop_front() {
            for supertype in self.edges_of(&node) {
                if seen.insert(supertype.clone()) {
                    result.push(supertype.clone());
                    queue.push_back(supertype.clone());
                }
            }
        }
        result
    }

    /// Shortest path length from `subtype` to `supertype`, if any.
    pub fn distance(&self, subtype: &str, supertype: &str) -> Option<usize> {
        if names_match(subtype, supertype) {
            return Some(0);
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<(String, usize)> = VecDeque::new();
        seen.insert(subtype.to_string());
        queue.push_back((subtype.to_string(), 0));
        while let Some((node, distance)) = queue.pop_front() {
            for supertype_name in self.edges_of(&node) {
                if names_match(&supertype_name, supertype) {
                    return Some(distance + 1);
                }
                if seen.insert(supertype_name.clone()) {
                    queue.push_back((supertype_name.clone(), distance + 1));
                }
            }
        }
        None
    }

    /// Whether `subtype` reaches `supertype` in the graph.
    pub fn is_subtype(&self, subtype: &str, supertype: &str) -> bool {
        self.distance(subtype, supertype).is_some()
    }

    fn edges_of(&self, node: &str) -> Vec<String> {
        let mut result = Vec::new();
        for (key, edges) in &self.edges {
            if names_match(key, node) {
                for edge in edges {
                    if !result.contains(edge) {
                        result.push(edge.clone());
                    }
                }
            }
        }
        result
    }
}

/// Kind of a completion candidate, used by [`parse_candidates`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateKind {
    /// A method or function.
    Method,
    /// A field.
    Field,
    /// A Kotlin property.
    Property,
    /// A local variable.
    Local,
    /// A parameter.
    Parameter,
    /// A class or type.
    Class,
    /// A language keyword.
    Keyword,
}

impl CandidateKind {
    /// Parse a kind word (`method`, `field`, `property`, `local`, `param`,
    /// `class`, `keyword`), case-insensitively.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "method" | "fun" | "function" => Some(Self::Method),
            "field" => Some(Self::Field),
            "property" | "prop" => Some(Self::Property),
            "local" => Some(Self::Local),
            "param" | "parameter" => Some(Self::Parameter),
            "class" | "type" => Some(Self::Class),
            "keyword" => Some(Self::Keyword),
            _ => None,
        }
    }

    /// The canonical lowercase word.
    pub fn label(self) -> &'static str {
        match self {
            Self::Method => "method",
            Self::Field => "field",
            Self::Property => "property",
            Self::Local => "local",
            Self::Parameter => "parameter",
            Self::Class => "class",
            Self::Keyword => "keyword",
        }
    }
}

/// One entry of the completion popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Identifier shown in the list.
    pub name: String,
    /// Declared type text, parsed with [`parse_type`].
    pub type_text: String,
    /// What kind of element this is.
    pub kind: CandidateKind,
}

impl Candidate {
    /// Build a candidate.
    pub fn new(name: &str, type_text: &str, kind: CandidateKind) -> Self {
        Self { name: name.to_string(), type_text: type_text.to_string(), kind }
    }
}

/// Parse a popup listing into candidates.
///
/// One candidate per line; blank lines and lines starting with `#` or `//`
/// are skipped. A line is `[kind] name: type` - the kind word is optional and
/// defaults to `field`. A line without a colon is a bare type name used as
/// both the candidate name and its type (a class entry):
///
/// ```text
/// # completion popup
/// method greet: String
/// count: Int
/// local index: int
/// String
/// ```
pub fn parse_candidates(text: &str) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        candidates.push(parse_candidate_line(line));
    }
    candidates
}

fn parse_candidate_line(line: &str) -> Candidate {
    let (kind, rest) = match line.find(char::is_whitespace) {
        Some(index) => match CandidateKind::parse(&line[..index]) {
            Some(kind) => (kind, line[index..].trim()),
            None => (CandidateKind::Field, line),
        },
        None => (CandidateKind::Field, line),
    };
    match rest.split_once(':') {
        Some((name, ty)) => Candidate { name: name.trim().to_string(), type_text: ty.trim().to_string(), kind },
        None => Candidate {
            name: rest.trim().to_string(),
            type_text: rest.trim().to_string(),
            kind: if kind == CandidateKind::Field { CandidateKind::Class } else { kind },
        },
    }
}

/// A candidate together with its parsed type and fit.
#[derive(Clone, Debug)]
pub struct Ranked<'a> {
    /// The candidate this row describes.
    pub candidate: &'a Candidate,
    /// Its parsed declared type.
    pub ty: TypeRef,
    /// How it fits the expected type.
    pub fit: Fit,
    /// Ranking score; higher is better.
    pub score: i32,
}

/// Whether `candidate` can be used where `expected` is needed, and how well.
///
/// Returns `None` when the candidate is unusable. An unknown expected type
/// (empty name) accepts every non-empty candidate as [`Fit::Generic`].
pub fn compatible(expected: &TypeRef, candidate: &TypeRef, hierarchy: &Hierarchy) -> Option<Fit> {
    assess(expected, candidate, hierarchy).map(|(fit, _)| fit)
}

/// Rank `candidates` for `expected`, best fit first.
///
/// Candidates that do not fit are dropped; ties break on the candidate name
/// and then the type text, and the result is capped at [`MAX_RANKED`].
pub fn rank<'a>(expected: &TypeRef, candidates: &'a [Candidate], hierarchy: &Hierarchy) -> Vec<Ranked<'a>> {
    let mut ranked: Vec<Ranked<'a>> = Vec::new();
    for candidate in candidates {
        let ty = parse_type(&candidate.type_text);
        if let Some((fit, score)) = assess(expected, &ty, hierarchy) {
            ranked.push(Ranked { candidate, ty, fit, score });
        }
    }
    ranked.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.candidate.name.cmp(&right.candidate.name))
            .then_with(|| left.ty.name.cmp(&right.ty.name))
    });
    ranked.truncate(MAX_RANKED);
    ranked
}

/// [`rank`] with the expected type given as text.
pub fn rank_text<'a>(expected: &str, candidates: &'a [Candidate], hierarchy: &Hierarchy) -> Vec<Ranked<'a>> {
    rank(&parse_type(expected), candidates, hierarchy)
}

/// Keep only the candidates that fit, in ranked order.
pub fn filter<'a>(expected: &TypeRef, candidates: &'a [Candidate], hierarchy: &Hierarchy) -> Vec<&'a Candidate> {
    rank(expected, candidates, hierarchy).into_iter().map(|ranked| ranked.candidate).collect()
}

/// The single best candidate, if any fits.
pub fn best<'a>(expected: &TypeRef, candidates: &'a [Candidate], hierarchy: &Hierarchy) -> Option<Ranked<'a>> {
    rank(expected, candidates, hierarchy).into_iter().next()
}

/// One-line status for the top of a ranked list.
pub fn summary(ranked: &[Ranked<'_>]) -> String {
    match ranked.first() {
        None => "no candidate fits the expected type".to_string(),
        Some(best) => format!("{} candidates fit; best is `{}` ({})", ranked.len(), best.candidate.name, best.fit.label()),
    }
}

/// Human-readable explanation of one expected/candidate pair.
pub fn explain(expected: &TypeRef, candidate: &TypeRef, hierarchy: &Hierarchy) -> String {
    match compatible(expected, candidate, hierarchy) {
        Some(fit) => format!("`{candidate}` fits `{expected}` ({})", fit.label()),
        None => format!("`{candidate}` cannot be used where `{expected}` is expected"),
    }
}

fn assess(expected: &TypeRef, candidate: &TypeRef, hierarchy: &Hierarchy) -> Option<(Fit, i32)> {
    if !expected.nullable && candidate.nullable {
        return None;
    }
    if candidate.name.is_empty() {
        return None;
    }
    if expected.name.is_empty() {
        return Some((Fit::Generic, UNKNOWN_EXPECTED_SCORE));
    }
    if candidate.is_star() || expected.is_star() {
        return Some((Fit::Generic, Fit::Generic.score() - RAW_PENALTY));
    }
    if candidate.name == "null" {
        return if expected.nullable || !is_primitive_name(&expected.name) {
            Some((Fit::Null, Fit::Null.score()))
        } else {
            None
        };
    }
    if candidate.name == "Nothing" && !is_primitive_name(&expected.name) {
        return Some((Fit::Subtype, Fit::Subtype.score() - DISTANCE_PENALTY));
    }
    if expected.array_dims > 0 || candidate.array_dims > 0 {
        return assess_array(expected, candidate, hierarchy);
    }
    if names_match(&expected.name, &candidate.name) {
        return match compare_args(expected, candidate, hierarchy) {
            ArgFit::Exact => Some((Fit::Exact, Fit::Exact.score())),
            ArgFit::Generic => Some((Fit::Generic, Fit::Generic.score())),
            ArgFit::Raw => Some((Fit::Generic, Fit::Generic.score() - RAW_PENALTY)),
            ArgFit::Mismatch => None,
        };
    }
    if let Some(result) = primitive_fit(expected, candidate, hierarchy) {
        return Some(result);
    }
    if let Some(distance) = hierarchy.distance(&candidate.name, &expected.name) {
        let penalty = distance.min(5) as i32 * DISTANCE_PENALTY;
        return Some((Fit::Subtype, Fit::Subtype.score() - penalty));
    }
    if is_root_type(&expected.name) {
        return Some(if candidate.is_primitive() {
            (Fit::Boxed, Fit::Boxed.score() - ARRAY_PENALTY)
        } else {
            (Fit::Subtype, Fit::Subtype.score() - ARRAY_PENALTY)
        });
    }
    None
}

fn assess_array(expected: &TypeRef, candidate: &TypeRef, hierarchy: &Hierarchy) -> Option<(Fit, i32)> {
    if expected.array_dims == 0 {
        // An array used where a plain type is expected: only the universal
        // roots accept it.
        return if is_root_type(&expected.name) {
            Some((Fit::Subtype, Fit::Subtype.score() - ARRAY_PENALTY))
        } else {
            None
        };
    }
    if candidate.array_dims != expected.array_dims {
        return None;
    }
    let want = expected.without_array();
    let have = candidate.without_array();
    if want.is_primitive() || have.is_primitive() {
        return if want.name == have.name {
            Some((Fit::Exact, Fit::Exact.score() - ARRAY_PENALTY))
        } else {
            None
        };
    }
    match assess(&want, &have, hierarchy) {
        Some((Fit::Exact, score)) => Some((Fit::Generic, score - ARRAY_PENALTY)),
        Some((_, score)) => Some((Fit::Subtype, score - ARRAY_PENALTY)),
        None => None,
    }
}

/// How the generic argument lists of two same-named types compare.
enum ArgFit {
    Exact,
    Generic,
    Raw,
    Mismatch,
}

fn compare_args(expected: &TypeRef, candidate: &TypeRef, hierarchy: &Hierarchy) -> ArgFit {
    if expected.args.is_empty() {
        return if candidate.args.is_empty() { ArgFit::Exact } else { ArgFit::Generic };
    }
    if candidate.args.is_empty() {
        return ArgFit::Raw;
    }
    if expected.args.len() != candidate.args.len() {
        return ArgFit::Mismatch;
    }
    let mut exact = true;
    for (want, have) in expected.args.iter().zip(&candidate.args) {
        if want.is_star() || have.is_star() {
            exact = false;
            continue;
        }
        match want.variance {
            Variance::Out => {
                if assess(&want.ty, &have.ty, hierarchy).is_none() {
                    return ArgFit::Mismatch;
                }
                exact = false;
            }
            Variance::In => {
                if assess(&have.ty, &want.ty, hierarchy).is_none() {
                    return ArgFit::Mismatch;
                }
                exact = false;
            }
            Variance::Invariant | Variance::Star => {
                let forward = assess(&want.ty, &have.ty, hierarchy);
                let backward = assess(&have.ty, &want.ty, hierarchy);
                match (forward, backward) {
                    (Some((Fit::Exact, _)), Some((Fit::Exact, _))) => {}
                    (Some(_), Some(_)) => exact = false,
                    _ => return ArgFit::Mismatch,
                }
                if have.variance != Variance::Invariant {
                    exact = false;
                }
            }
        }
    }
    if exact {
        ArgFit::Exact
    } else {
        ArgFit::Generic
    }
}

fn primitive_fit(expected: &TypeRef, candidate: &TypeRef, hierarchy: &Hierarchy) -> Option<(Fit, i32)> {
    if expected.array_dims > 0
        || candidate.array_dims > 0
        || !expected.args.is_empty()
        || !candidate.args.is_empty()
    {
        return None;
    }
    let want = expected.simple_name();
    let have = candidate.simple_name();
    let boxes = (is_primitive_name(have) && boxed_name(have) == Some(want))
        || (is_primitive_name(want) && boxed_name(want) == Some(have));
    if boxes {
        return Some((Fit::Boxed, Fit::Boxed.score()));
    }
    if let Some(steps) = widens(have, want) {
        return Some((Fit::Widening, Fit::Widening.score() - steps as i32 * WIDENING_STEP));
    }
    // A boxed primitive still reaches its boxed supertypes (`Integer` ->
    // `Number`) when the caller registered them.
    if let Some(boxed) = boxed_name(have) {
        if let Some(distance) = hierarchy.distance(boxed, want) {
            let penalty = distance.min(5) as i32 * DISTANCE_PENALTY;
            return Some((Fit::Boxed, Fit::Boxed.score() - penalty));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_and_qualified_names() {
        let ty = parse_type("String");
        assert_eq!(ty.name, "String");
        assert!(ty.args.is_empty());
        assert_eq!(ty.array_dims, 0);
        assert!(!ty.nullable);

        let qualified = parse_type(" java.util.List ");
        assert_eq!(qualified.name, "java.util.List");
        assert_eq!(qualified.simple_name(), "List");
    }

    #[test]
    fn parses_generic_arguments() {
        let ty = parse_type("Map<String, Int>");
        assert_eq!(ty.name, "Map");
        assert_eq!(ty.args.len(), 2);
        assert_eq!(ty.args[0].ty.name, "String");
        assert_eq!(ty.args[1].ty.name, "Int");
        assert_eq!(ty.args[0].variance, Variance::Invariant);
    }

    #[test]
    fn parses_nested_generics_and_nullability() {
        let ty = parse_type("Map<String, List<Int>>?");
        assert_eq!(ty.name, "Map");
        assert!(ty.nullable);
        let list = &ty.args[1].ty;
        assert_eq!(list.name, "List");
        assert_eq!(list.args[0].ty.name, "Int");
    }

    #[test]
    fn parses_arrays_and_varargs() {
        assert_eq!(parse_type("String[]").array_dims, 1);
        assert_eq!(parse_type("int[][]").array_dims, 2);
        assert_eq!(parse_type("String...").array_dims, 1);
        let generic_array = parse_type("List<String>[]");
        assert_eq!(generic_array.name, "List");
        assert_eq!(generic_array.args.len(), 1);
        assert_eq!(generic_array.array_dims, 1);
    }

    #[test]
    fn parses_nullability() {
        assert!(parse_type("String?").nullable);
        assert!(!parse_type("String").nullable);
        assert!(parse_type("List<String?>").args[0].ty.nullable);
        assert!(parse_type("List<String>?").nullable);
    }

    #[test]
    fn parses_java_wildcards() {
        let arg = parse_type_arg("? extends Number");
        assert_eq!(arg.variance, Variance::Out);
        assert_eq!(arg.ty.name, "Number");

        let arg = parse_type_arg("? super Integer");
        assert_eq!(arg.variance, Variance::In);
        assert_eq!(arg.ty.name, "Integer");

        assert!(parse_type_arg("?").is_star());

        let ty = parse_type("List<? extends CharSequence>");
        assert_eq!(ty.args[0].variance, Variance::Out);
        assert_eq!(ty.args[0].ty.name, "CharSequence");
    }

    #[test]
    fn parses_kotlin_variance_and_star() {
        let ty = parse_type("Array<out Int>");
        assert_eq!(ty.args[0].variance, Variance::Out);

        let ty = parse_type("MutableList<in String>");
        assert_eq!(ty.args[0].variance, Variance::In);

        let ty = parse_type("List<*>");
        assert!(ty.args[0].is_star());
    }

    #[test]
    fn parses_function_types() {
        let ty = parse_type("(Int, String) -> Boolean");
        assert_eq!(ty.name, "Function2");
        assert_eq!(ty.args.len(), 3);
        assert_eq!(ty.args[2].ty.name, "Boolean");

        let nullable = parse_type("() -> Unit?");
        assert_eq!(nullable.name, "Function0");
        assert!(nullable.nullable);
        assert_eq!(nullable.args.len(), 1);
    }

    #[test]
    fn parses_annotations_and_suspend() {
        assert_eq!(parse_type("@NonNull String").name, "String");
        assert_eq!(parse_type("@Size(min = 1, max = 4) List<String>").name, "List");
        assert_eq!(parse_type("suspend (Int) -> String").name, "Function1");
    }

    #[test]
    fn malformed_types_never_panic() {
        let samples = [
            "",
            "   ",
            "List<",
            "Map<,>",
            ">>>",
            "? extends",
            "Array<out",
            "Foo)",
            "<T>",
            "a..b",
            "@",
            "suspend",
            "(Int",
            "Int) ->",
            "List<String>>",
            "?,?",
            "<",
            ">",
            "[]",
            "?[]",
            "...",
            "List<[]>",
            "String??",
            "@Foo(",
            "\"quoted\"",
        ];
        for sample in samples {
            let ty = parse_type(sample);
            let _ = ty.to_string();
            let _ = compatible(&ty, &ty, &Hierarchy::new());
            let _ = rank(&ty, &[Candidate::new("x", sample, CandidateKind::Local)], &Hierarchy::new());
        }
    }

    #[test]
    fn every_prefix_of_a_complex_type_parses() {
        let text = "Map<String, List<out (Int) -> Boolean?>>[]?";
        let mut end = text.len();
        while end > 0 {
            let prefix = &text[..end];
            let ty = parse_type(prefix);
            let _ = ty.to_string();
            let _ = compatible(&ty, &ty, &Hierarchy::new());
            end = match text[..end].char_indices().next_back() {
                Some((index, _)) => index,
                None => 0,
            };
        }
    }

    #[test]
    fn exact_match_ignores_package_qualification() {
        let hierarchy = Hierarchy::new();
        assert_eq!(
            compatible(&parse_type("java.util.List<String>"), &parse_type("List<String>"), &hierarchy),
            Some(Fit::Exact)
        );
        assert_eq!(
            compatible(&parse_type("String"), &parse_type("java.lang.String"), &hierarchy),
            Some(Fit::Exact)
        );
        assert_eq!(compatible(&parse_type("Map.Entry"), &parse_type("Entry"), &hierarchy), Some(Fit::Exact));
    }

    #[test]
    fn different_packages_with_the_same_simple_name_do_not_match() {
        let hierarchy = Hierarchy::new();
        assert_eq!(compatible(&parse_type("a.Foo"), &parse_type("b.Foo"), &hierarchy), None);
        // A mere suffix is not enough either: `int` is not a `Point`.
        assert_eq!(compatible(&parse_type("int"), &parse_type("Point"), &hierarchy), None);
    }

    #[test]
    fn subtype_matches_through_the_hierarchy() {
        let mut hierarchy = Hierarchy::new();
        hierarchy.add("ArrayList", "List");
        hierarchy.add("List", "Collection");
        assert_eq!(hierarchy.distance("ArrayList", "Collection"), Some(2));
        assert!(hierarchy.is_subtype("ArrayList", "Collection"));
        assert_eq!(
            compatible(&parse_type("Collection<String>"), &parse_type("ArrayList<String>"), &hierarchy),
            Some(Fit::Subtype)
        );
        // The simple name is enough for both ends.
        assert!(hierarchy.is_subtype("java.util.ArrayList", "Collection"));
    }

    #[test]
    fn hierarchy_survives_cycles() {
        let mut hierarchy = Hierarchy::new();
        hierarchy.add("A", "B");
        hierarchy.add("B", "A");
        assert_eq!(hierarchy.distance("A", "B"), Some(1));
        assert_eq!(hierarchy.distance("A", "Z"), None);
        assert!(!hierarchy.is_subtype("A", "Z"));
    }

    #[test]
    fn supertypes_are_transitive_and_deduplicated() {
        let mut hierarchy = Hierarchy::new();
        hierarchy.add("C", "B");
        hierarchy.add("B", "A");
        hierarchy.add("C", "A");
        let mut supers = hierarchy.supertypes("C");
        supers.sort();
        assert_eq!(supers, vec!["A".to_string(), "B".to_string()]);
    }

    #[test]
    fn invariant_arguments_must_match_exactly() {
        let mut hierarchy = Hierarchy::new();
        hierarchy.add("String", "CharSequence");
        assert_eq!(
            compatible(&parse_type("List<String>"), &parse_type("List<String>"), &hierarchy),
            Some(Fit::Exact)
        );
        assert_eq!(compatible(&parse_type("List<CharSequence>"), &parse_type("List<String>"), &hierarchy), None);
        assert_eq!(compatible(&parse_type("List<Int>"), &parse_type("List<String>"), &hierarchy), None);
    }

    #[test]
    fn wildcards_accept_subtypes_and_supertypes() {
        let mut hierarchy = Hierarchy::new();
        hierarchy.add("String", "CharSequence");
        hierarchy.add("Integer", "Number");
        assert_eq!(
            compatible(&parse_type("List<? extends CharSequence>"), &parse_type("List<String>"), &hierarchy),
            Some(Fit::Generic)
        );
        assert_eq!(
            compatible(&parse_type("List<? super Integer>"), &parse_type("List<Number>"), &hierarchy),
            Some(Fit::Generic)
        );
        assert_eq!(compatible(&parse_type("List<? extends Number>"), &parse_type("List<String>"), &hierarchy), None);
    }

    #[test]
    fn star_projection_matches_any_argument() {
        let hierarchy = Hierarchy::new();
        assert_eq!(
            compatible(&parse_type("List<*>"), &parse_type("List<String>"), &hierarchy),
            Some(Fit::Generic)
        );
        assert_eq!(
            compatible(&parse_type("List<String>"), &parse_type("List<*>"), &hierarchy),
            Some(Fit::Generic)
        );
        assert_eq!(compatible(&parse_type("List<*>"), &parse_type("List<Int>"), &hierarchy), Some(Fit::Generic));
    }

    #[test]
    fn raw_candidate_is_accepted_with_a_penalty() {
        let hierarchy = Hierarchy::new();
        assert_eq!(compatible(&parse_type("List<String>"), &parse_type("List"), &hierarchy), Some(Fit::Generic));
        let candidates = [
            Candidate::new("raw", "List", CandidateKind::Local),
            Candidate::new("exact", "List<String>", CandidateKind::Local),
        ];
        let ranked = rank(&parse_type("List<String>"), &candidates, &hierarchy);
        assert_eq!(ranked[0].candidate.name, "exact");
        assert!(ranked[0].score > ranked[1].score);
    }

    #[test]
    fn primitives_box_and_unbox() {
        let hierarchy = Hierarchy::new();
        assert_eq!(compatible(&parse_type("Integer"), &parse_type("int"), &hierarchy), Some(Fit::Boxed));
        assert_eq!(compatible(&parse_type("int"), &parse_type("Integer"), &hierarchy), Some(Fit::Boxed));
        assert_eq!(compatible(&parse_type("java.lang.Integer"), &parse_type("int"), &hierarchy), Some(Fit::Boxed));
        assert_eq!(compatible(&parse_type("Long"), &parse_type("int"), &hierarchy), None);
    }

    #[test]
    fn numeric_widening_only_goes_up() {
        let hierarchy = Hierarchy::new();
        assert_eq!(compatible(&parse_type("long"), &parse_type("int"), &hierarchy), Some(Fit::Widening));
        assert_eq!(compatible(&parse_type("double"), &parse_type("byte"), &hierarchy), Some(Fit::Widening));
        assert_eq!(compatible(&parse_type("int"), &parse_type("long"), &hierarchy), None);
        assert_eq!(compatible(&parse_type("short"), &parse_type("char"), &hierarchy), None);
        assert_eq!(compatible(&parse_type("int"), &parse_type("char"), &hierarchy), Some(Fit::Widening));
    }

    #[test]
    fn nullability_is_enforced_for_the_expected_type() {
        let hierarchy = Hierarchy::new();
        assert_eq!(compatible(&parse_type("String?"), &parse_type("String"), &hierarchy), Some(Fit::Exact));
        assert_eq!(compatible(&parse_type("String"), &parse_type("String?"), &hierarchy), None);
        assert_eq!(compatible(&parse_type("Any?"), &parse_type("String?"), &hierarchy), Some(Fit::Subtype));
    }

    #[test]
    fn null_fits_reference_types_only() {
        let hierarchy = Hierarchy::new();
        assert_eq!(compatible(&parse_type("String"), &parse_type("null"), &hierarchy), Some(Fit::Null));
        assert_eq!(compatible(&parse_type("int"), &parse_type("null"), &hierarchy), None);
    }

    #[test]
    fn arrays_match_element_types() {
        let mut hierarchy = Hierarchy::new();
        hierarchy.add("String", "Object");
        assert_eq!(compatible(&parse_type("Object[]"), &parse_type("String[]"), &hierarchy), Some(Fit::Subtype));
        assert_eq!(compatible(&parse_type("String[]"), &parse_type("String"), &hierarchy), None);
        assert_eq!(compatible(&parse_type("Object"), &parse_type("String[]"), &hierarchy), Some(Fit::Subtype));
        assert_eq!(compatible(&parse_type("long[]"), &parse_type("int[]"), &hierarchy), None);
        assert_eq!(compatible(&parse_type("int[]"), &parse_type("int[]"), &hierarchy), Some(Fit::Exact));
    }

    #[test]
    fn rank_orders_exact_before_subtype_before_widening() {
        let mut hierarchy = Hierarchy::new();
        hierarchy.add("String", "CharSequence");
        hierarchy.add("StringBuilder", "CharSequence");
        let candidates = [
            Candidate::new("count", "long", CandidateKind::Local),
            Candidate::new("builder", "StringBuilder", CandidateKind::Local),
            Candidate::new("text", "String", CandidateKind::Local),
            Candidate::new("exact", "CharSequence", CandidateKind::Local),
        ];
        let ranked = rank(&parse_type("CharSequence"), &candidates, &hierarchy);
        let names: Vec<&str> = ranked.iter().map(|row| row.candidate.name.as_str()).collect();
        assert_eq!(names, vec!["exact", "builder", "text"]);
    }

    #[test]
    fn rank_caps_the_popup() {
        let candidates: Vec<Candidate> = (0..MAX_RANKED + 25)
            .map(|index| Candidate::new(&format!("item{index:03}"), "String", CandidateKind::Field))
            .collect();
        let ranked = rank(&parse_type("String"), &candidates, &Hierarchy::new());
        assert_eq!(ranked.len(), MAX_RANKED);
        assert_eq!(ranked[0].candidate.name, "item000");
    }

    #[test]
    fn parse_candidates_reads_popup_lines() {
        let text = "# completion popup\nmethod greet: String\ncount: Int\nlocal index: int\nString\n";
        let parsed = parse_candidates(text);
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].kind, CandidateKind::Method);
        assert_eq!(parsed[0].name, "greet");
        assert_eq!(parsed[0].type_text, "String");
        assert_eq!(parsed[1].kind, CandidateKind::Field);
        assert_eq!(parsed[2].kind, CandidateKind::Local);
        assert_eq!(parsed[3].kind, CandidateKind::Class);
        assert_eq!(parsed[3].type_text, "String");
    }

    #[test]
    fn summary_names_the_best_match() {
        let candidates = [Candidate::new("text", "String", CandidateKind::Local)];
        let ranked = rank(&parse_type("String"), &candidates, &Hierarchy::new());
        let text = summary(&ranked);
        assert!(text.contains("text"), "{text}");
        assert!(summary(&[]).contains("no candidate"));
    }

    #[test]
    fn explain_describes_the_match() {
        let text = explain(&parse_type("Number"), &parse_type("Integer"), &Hierarchy::new());
        assert!(text.contains("cannot"), "{text}");
        let mut hierarchy = Hierarchy::new();
        hierarchy.add("Integer", "Number");
        let text = explain(&parse_type("Number"), &parse_type("Integer"), &hierarchy);
        assert!(text.contains("subtype"), "{text}");
    }

    #[test]
    fn filter_and_best_agree_with_rank() {
        let candidates = [
            Candidate::new("a", "String", CandidateKind::Local),
            Candidate::new("b", "Int", CandidateKind::Local),
        ];
        let expected = parse_type("String");
        let filtered = filter(&expected, &candidates, &Hierarchy::new());
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "a");
        assert_eq!(best(&expected, &candidates, &Hierarchy::new()).expect("a fit").candidate.name, "a");
    }

    #[test]
    fn unknown_expected_type_accepts_everything() {
        let hierarchy = Hierarchy::new();
        assert_eq!(compatible(&parse_type(""), &parse_type("String"), &hierarchy), Some(Fit::Generic));
        assert_eq!(compatible(&parse_type("String"), &parse_type(""), &hierarchy), None);
    }

    #[test]
    fn function_types_normalize_to_function_n() {
        let hierarchy = Hierarchy::new();
        assert_eq!(
            compatible(&parse_type("Function1<Int, String>"), &parse_type("(Int) -> String"), &hierarchy),
            Some(Fit::Exact)
        );
    }

    #[test]
    fn display_round_trips_type_text() {
        for text in ["Map<String, List<Int>>?", "int[][]", "List<out Number>", "String"] {
            let ty = parse_type(text);
            assert_eq!(ty.to_string(), text);
        }
    }
}
