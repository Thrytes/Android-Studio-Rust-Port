//! Manifest placeholders for Android builds (parity item RS-513).
//!
//! `manifestPlaceholders` is the Gradle map that fills `${name}` holes in
//! `AndroidManifest.xml`. The same map can be declared in several blocks and
//! Android Gradle Plugin layers them per variant:
//!
//! ```groovy
//! android {
//!     defaultConfig { manifestPlaceholders = [host: "www.example.com"] }
//!     buildTypes   { debug { manifestPlaceholders = [host: "localhost"] } }
//!     productFlavors { free { manifestPlaceholders = [tier: "free"] } }
//! }
//! ```
//!
//! The Kotlin DSL spells the same map as `mapOf("host" to "x")`,
//! `mutableMapOf(...)` or one `manifestPlaceholders["host"] = "x"` assignment
//! per entry.
//!
//! This module is the pure model between those scripts and the manifest:
//!
//! * [`parse_build_script`] reads every assignment with the block scope it was
//!   declared in (it tracks braces, so nested `buildTypes`/`productFlavors`
//!   blocks are told apart, and it skips comments, strings and backtick names).
//! * [`resolve`] layers the entries for one variant in AGP's precedence order:
//!   `defaultConfig` < product flavors (in variant order) < build type.
//! * [`references`] and [`expand`] find and substitute `${name}` in manifest
//!   text in a single pass, so a value that itself contains `${...}` is never
//!   expanded again.
//! * [`check`] reports duplicate or unusable entries before they reach a build.
//!
//! Malformed scripts (unclosed blocks, unterminated strings, half-written
//! maps) are tolerated: whatever could be read is returned and nothing
//! panics. All offsets returned by [`references`] are BYTE offsets into the
//! XML text; everything else in this module works on characters.
//!
//! The module is std-only and self-contained, so it can be compiled and tested
//! on its own (`rustc --test src/manifestplaceholders.rs`).

use std::collections::BTreeMap;

/// Where a `manifestPlaceholders` entry was declared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The `android.defaultConfig` block.
    DefaultConfig,
    /// A product flavor block (`free`, `paid`, ...).
    Flavor(String),
    /// A build type block (`debug`, `release`, ...).
    BuildType(String),
    /// Any other block. Entries are kept for diagnostics but [`resolve`]
    /// ignores them because they do not belong to a variant.
    Other(String),
}

impl Scope {
    /// Human-readable label used in diagnostics.
    pub fn label(&self) -> String {
        match self {
            Scope::DefaultConfig => "defaultConfig".to_string(),
            Scope::Flavor(name) => format!("flavor `{name}`"),
            Scope::BuildType(name) => format!("build type `{name}`"),
            Scope::Other(name) if name.is_empty() => "the build script".to_string(),
            Scope::Other(name) => format!("`{name}`"),
        }
    }
}

/// One parsed `name = value` placeholder entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assignment {
    /// Placeholder name as written between the brackets or quotes.
    pub name: String,
    /// Raw value text. Quoted strings are unescaped; bare values (numbers,
    /// booleans, short expressions) keep their source spelling.
    pub value: String,
    /// Block the entry was declared in.
    pub scope: Scope,
    /// 1-based line of the entry in the build script.
    pub line: usize,
}

/// The variant whose placeholders should be resolved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Variant {
    /// Build type name, matching a `buildTypes` block (`debug`).
    pub build_type: String,
    /// Product flavor names in variant order, matching `productFlavors`
    /// blocks (`free`, `paid`).
    pub flavors: Vec<String>,
}

/// One diagnostic about the placeholder entries of a build script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// 1-based line of the offending entry.
    pub line: usize,
    /// What is wrong, in a form a user can act on.
    pub message: String,
}

/// One `${name}` reference inside manifest text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceholderRef {
    /// Name between `${` and `}`.
    pub name: String,
    /// Byte offset of the `$`.
    pub start: usize,
    /// Byte offset just past the closing `}`.
    pub end: usize,
}

/// Result of expanding a manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expansion {
    /// Manifest text with every known placeholder substituted.
    pub text: String,
    /// Names that had no value, in first-seen order and without duplicates.
    /// Their `${...}` reference is left in the text verbatim.
    pub unresolved: Vec<String>,
}

/// Parse every `manifestPlaceholders` assignment in a build script.
///
/// Groovy maps (`[a: "1"]`), Kotlin maps (`mapOf("a" to "1")`,
/// `mutableMapOf(...)`), index assignments (`manifestPlaceholders["a"] = "1"`)
/// and `.put("a", "1")` calls are understood. Entries in unknown blocks are
/// returned with [`Scope::Other`]. The parser never fails: malformed input
/// yields the entries that could be read.
pub fn parse_build_script(text: &str) -> Vec<Assignment> {
    let chars: Vec<char> = text.chars().collect();
    let mut scan = Scan::new(&chars);
    let mut stack: Vec<Block> = Vec::new();
    let mut out: Vec<Assignment> = Vec::new();

    while let Some(c) = scan.peek() {
        match c {
            '\n' => {
                scan.bump();
            }
            '/' if scan.peek_at(1) == Some('/') => skip_line_comment(&mut scan),
            '/' if scan.peek_at(1) == Some('*') => skip_block_comment(&mut scan),
            '"' | '\'' => {
                let _ = scan.string();
            }
            '`' => skip_backtick(&mut scan),
            '{' => {
                let name = block_name(&chars, scan.pos).unwrap_or_default();
                let kind = classify(&stack, &name);
                stack.push(Block { kind, name });
                scan.bump();
            }
            '}' => {
                stack.pop();
                scan.bump();
            }
            _ if is_ident_start(c) => {
                let word = scan.identifier();
                if word == "manifestPlaceholders" {
                    let scope = current_scope(&stack);
                    parse_placeholder_assignment(&mut scan, &scope, &mut out);
                }
            }
            _ => {
                scan.bump();
            }
        }
    }
    out
}

/// Layer the entries that apply to `variant`.
///
/// AGP applies `defaultConfig` first, then each product flavor in variant
/// order, then the build type; a later write wins. Entries in
/// [`Scope::Other`] are ignored. The returned map is sorted by name.
pub fn resolve(assignments: &[Assignment], variant: &Variant) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    for assignment in assignments {
        if assignment.scope == Scope::DefaultConfig {
            values.insert(assignment.name.clone(), assignment.value.clone());
        }
    }
    for flavor in &variant.flavors {
        for assignment in assignments {
            if matches!(&assignment.scope, Scope::Flavor(name) if name == flavor) {
                values.insert(assignment.name.clone(), assignment.value.clone());
            }
        }
    }
    for assignment in assignments {
        if matches!(&assignment.scope, Scope::BuildType(name) if name == &variant.build_type) {
            values.insert(assignment.name.clone(), assignment.value.clone());
        }
    }
    values
}

/// Report duplicate and unusable placeholder entries.
///
/// A name may be repeated across scopes (that is how a flavor or build type
/// overrides `defaultConfig`), but a second entry for the same name in the
/// same scope silently wins, and a name containing whitespace can never be
/// referenced from a manifest, so both are reported.
pub fn check(assignments: &[Assignment]) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut seen: Vec<(Scope, String, usize)> = Vec::new();
    for assignment in assignments {
        if assignment.name.chars().any(|c| c.is_whitespace()) {
            problems.push(Problem {
                line: assignment.line,
                message: format!("placeholder `{}` contains whitespace", assignment.name),
            });
        }
        match seen
            .iter()
            .find(|(scope, name, _)| scope == &assignment.scope && name == &assignment.name)
        {
            Some((_, _, first)) => problems.push(Problem {
                line: assignment.line,
                message: format!(
                    "`{}` is already set for {} on line {}; this value overrides it",
                    assignment.name,
                    assignment.scope.label(),
                    first
                ),
            }),
            None => seen.push((
                assignment.scope.clone(),
                assignment.name.clone(),
                assignment.line,
            )),
        }
    }
    problems
}

/// Find every `${name}` reference in manifest text.
///
/// A reference is `${`, a non-empty name without whitespace or braces, and
/// `}`. Empty or malformed sequences (`${}`, `${a b}`, a missing `}`) are left
/// alone and not reported. Offsets are byte offsets into `xml`.
pub fn references(xml: &str) -> Vec<PlaceholderRef> {
    let mut out = Vec::new();
    let bytes = xml.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
            if let Some(close) = xml[i + 2..].find('}') {
                let name = xml[i + 2..i + 2 + close].trim();
                if !name.is_empty() && !name.contains(|c: char| c == '{' || c.is_whitespace()) {
                    out.push(PlaceholderRef {
                        name: name.to_string(),
                        start: i,
                        end: i + 2 + close + 1,
                    });
                    i = i + 2 + close + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Substitute `${name}` references using `values`.
///
/// Substitution is a single pass over the original text: a replacement value
/// that itself contains `${...}` is inserted literally and never expanded
/// again. Unknown names keep their `${...}` text and are listed once in
/// [`Expansion::unresolved`].
pub fn expand(xml: &str, values: &BTreeMap<String, String>) -> Expansion {
    let mut text = String::with_capacity(xml.len());
    let mut unresolved = Vec::new();
    let mut last = 0;
    for reference in references(xml) {
        text.push_str(&xml[last..reference.start]);
        match values.get(&reference.name) {
            Some(value) => text.push_str(value),
            None => {
                text.push_str(&xml[reference.start..reference.end]);
                if !unresolved.iter().any(|name: &String| name == &reference.name) {
                    unresolved.push(reference.name.clone());
                }
            }
        }
        last = reference.end;
    }
    text.push_str(&xml[last..]);
    Expansion { text, unresolved }
}

// ---------------------------------------------------------------------------
// Scanner
// ---------------------------------------------------------------------------

struct Scan<'a> {
    chars: &'a [char],
    pos: usize,
    line: usize,
}

impl<'a> Scan<'a> {
    fn new(chars: &'a [char]) -> Self {
        Scan {
            chars,
            pos: 0,
            line: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.bump();
        }
    }

    fn identifier(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if is_ident_char(c) {
                out.push(c);
                self.bump();
            } else {
                break;
            }
        }
        out
    }

    /// Read a quoted string (single, double, or a triple-quoted raw string).
    fn string(&mut self) -> Option<String> {
        let quote = self.peek()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let triple =
            self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote);
        if triple {
            self.bump();
            self.bump();
            self.bump();
            let mut out = String::new();
            loop {
                let c = self.bump()?;
                if c == quote && self.peek() == Some(quote) && self.peek_at(1) == Some(quote) {
                    self.bump();
                    self.bump();
                    return Some(out);
                }
                out.push(c);
            }
        }
        self.bump();
        let mut out = String::new();
        loop {
            let c = self.bump()?;
            if c == quote {
                return Some(out);
            }
            if c == '\\' {
                let escaped = self.bump()?;
                match escaped {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    '\'' => out.push('\''),
                    '$' => out.push('$'),
                    'u' => {
                        let mut hex = String::new();
                        for _ in 0..4 {
                            if let Some(h) = self.bump() {
                                hex.push(h);
                            }
                        }
                        if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                            out.push(c);
                        }
                    }
                    other => out.push(other),
                }
            } else {
                out.push(c);
            }
        }
    }

    /// Read one value: a quoted string, or bare text up to the first
    /// top-level stop character.
    fn value(&mut self, stops: &[char]) -> Option<String> {
        self.skip_ws();
        match self.peek()? {
            '"' | '\'' => self.string(),
            _ => {
                let start = self.pos;
                let mut depth = 0usize;
                while let Some(c) = self.peek() {
                    if depth == 0 && stops.contains(&c) {
                        break;
                    }
                    match c {
                        '(' | '[' | '{' => {
                            depth += 1;
                            self.bump();
                        }
                        ')' | ']' | '}' => {
                            if depth == 0 {
                                break;
                            }
                            depth -= 1;
                            self.bump();
                        }
                        '"' | '\'' => {
                            let _ = self.string();
                        }
                        _ => {
                            self.bump();
                        }
                    }
                }
                let raw: String = self.chars[start..self.pos].iter().collect();
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
        }
    }
}

fn skip_line_comment(scan: &mut Scan) {
    while let Some(c) = scan.peek() {
        if c == '\n' {
            break;
        }
        scan.bump();
    }
}

fn skip_block_comment(scan: &mut Scan) {
    scan.bump();
    scan.bump();
    let mut depth = 1usize;
    while let Some(c) = scan.bump() {
        if c == '/' && scan.peek() == Some('*') {
            scan.bump();
            depth += 1;
        } else if c == '*' && scan.peek() == Some('/') {
            scan.bump();
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
    }
}

fn skip_backtick(scan: &mut Scan) {
    scan.bump();
    while let Some(c) = scan.bump() {
        if c == '`' {
            break;
        }
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Android,
    DefaultConfig,
    BuildTypes,
    ProductFlavors,
    Flavor(String),
    BuildType(String),
    Other,
}

#[derive(Clone, Debug)]
struct Block {
    kind: Kind,
    name: String,
}

/// Name attached to a `{`: the identifier before it, or the first quoted
/// argument of a call before it (`create("free") {`).
fn block_name(chars: &[char], brace: usize) -> Option<String> {
    let mut i = brace;
    while i > 0 && chars[i - 1].is_whitespace() {
        i -= 1;
    }
    if i == 0 {
        return None;
    }
    if chars[i - 1] == ')' {
        let mut depth = 0usize;
        let mut j = i - 1;
        while j > 0 {
            j -= 1;
            match chars[j] {
                ')' => depth += 1,
                '(' => {
                    if depth == 0 {
                        let inner: String = chars[j + 1..i - 1].iter().collect();
                        return first_quoted(&inner);
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        return None;
    }
    if is_ident_char(chars[i - 1]) {
        let mut j = i;
        while j > 0 && is_ident_char(chars[j - 1]) {
            j -= 1;
        }
        return Some(chars[j..i].iter().collect());
    }
    None
}

fn first_quoted(text: &str) -> Option<String> {
    let mut quote = None;
    let mut out = String::new();
    for c in text.chars() {
        match quote {
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                }
            }
            Some(q) => {
                if c == q {
                    return Some(out);
                }
                out.push(c);
            }
        }
    }
    None
}

fn classify(stack: &[Block], name: &str) -> Kind {
    match name {
        "android" => Kind::Android,
        "defaultConfig" if stack.iter().any(|block| block.kind == Kind::Android) => {
            Kind::DefaultConfig
        }
        "buildTypes" => Kind::BuildTypes,
        "productFlavors" => Kind::ProductFlavors,
        _ => match stack.last().map(|block| &block.kind) {
            Some(Kind::BuildTypes) => Kind::BuildType(name.to_string()),
            Some(Kind::ProductFlavors) => Kind::Flavor(name.to_string()),
            _ => Kind::Other,
        },
    }
}

fn current_scope(stack: &[Block]) -> Scope {
    for block in stack.iter().rev() {
        match &block.kind {
            Kind::BuildType(name) => return Scope::BuildType(name.clone()),
            Kind::Flavor(name) => return Scope::Flavor(name.clone()),
            Kind::DefaultConfig => return Scope::DefaultConfig,
            _ => {}
        }
    }
    Scope::Other(stack.last().map(|block| block.name.clone()).unwrap_or_default())
}

fn push_assignment(
    out: &mut Vec<Assignment>,
    name: String,
    value: String,
    scope: &Scope,
    line: usize,
) {
    let name = name.trim().to_string();
    if name.is_empty() {
        return;
    }
    out.push(Assignment {
        name,
        value: value.trim().to_string(),
        scope: scope.clone(),
        line,
    });
}

fn parse_placeholder_assignment(scan: &mut Scan, scope: &Scope, out: &mut Vec<Assignment>) {
    scan.skip_ws();
    match scan.peek() {
        Some('=') => {
            scan.bump();
            parse_map_expression(scan, scope, out);
        }
        Some('+') if scan.peek_at(1) == Some('=') => {
            scan.bump();
            scan.bump();
            parse_map_expression(scan, scope, out);
        }
        Some('[') => {
            let saved = (scan.pos, scan.line);
            scan.bump();
            scan.skip_ws();
            let name = match scan.peek() {
                Some('"') | Some('\'') => scan.string(),
                _ => None,
            };
            if let Some(name) = name {
                scan.skip_ws();
                if scan.peek() == Some(']') {
                    scan.bump();
                    scan.skip_ws();
                    if scan.peek() == Some('=') {
                        scan.bump();
                        if let Some(value) = scan.value(&['\n', ';']) {
                            push_assignment(out, name, value, scope, saved.1);
                        }
                        return;
                    }
                }
            }
            scan.pos = saved.0;
            scan.line = saved.1;
            parse_groovy_map(scan, scope, out);
        }
        Some('.') => {
            scan.bump();
            scan.skip_ws();
            let method = scan.identifier();
            if method == "put" {
                scan.skip_ws();
                if scan.peek() == Some('(') {
                    scan.bump();
                    scan.skip_ws();
                    let line = scan.line;
                    let name = match scan.peek() {
                        Some('"') | Some('\'') => scan.string(),
                        _ => None,
                    };
                    scan.skip_ws();
                    if scan.peek() == Some(',') {
                        scan.bump();
                    }
                    let value = scan.value(&[',', ')']);
                    if let (Some(name), Some(value)) = (name, value) {
                        push_assignment(out, name, value, scope, line);
                    }
                    while let Some(c) = scan.peek() {
                        scan.bump();
                        if c == ')' {
                            break;
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn parse_map_expression(scan: &mut Scan, scope: &Scope, out: &mut Vec<Assignment>) {
    scan.skip_ws();
    if scan.peek() == Some('[') {
        parse_groovy_map(scan, scope, out);
        return;
    }
    let saved = (scan.pos, scan.line);
    let word = scan.identifier();
    if word.to_ascii_lowercase().ends_with("mapof") {
        scan.skip_ws();
        if scan.peek() == Some('(') {
            parse_map_of(scan, scope, out);
            return;
        }
    }
    scan.pos = saved.0;
    scan.line = saved.1;
}

fn parse_groovy_map(scan: &mut Scan, scope: &Scope, out: &mut Vec<Assignment>) {
    if scan.peek() != Some('[') {
        return;
    }
    scan.bump();
    loop {
        scan.skip_ws();
        match scan.peek() {
            None => return,
            Some(']') => {
                scan.bump();
                return;
            }
            _ => {}
        }
        let line = scan.line;
        let key = match scan.peek() {
            Some('"') | Some('\'') => scan.string(),
            _ => {
                let start = scan.pos;
                while let Some(c) = scan.peek() {
                    if c == ':' || c == ',' || c == ']' || c == '\n' {
                        break;
                    }
                    scan.bump();
                }
                let raw: String = scan.chars[start..scan.pos].iter().collect();
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
        };
        scan.skip_ws();
        if scan.peek() != Some(':') {
            skip_entry(scan);
            continue;
        }
        scan.bump();
        let value = scan.value(&[',', ']']);
        if let (Some(key), Some(value)) = (key, value) {
            push_assignment(out, key, value, scope, line);
        }
        scan.skip_ws();
        if scan.peek() == Some(',') {
            scan.bump();
        }
    }
}

fn parse_map_of(scan: &mut Scan, scope: &Scope, out: &mut Vec<Assignment>) {
    if scan.peek() != Some('(') {
        return;
    }
    scan.bump();
    loop {
        scan.skip_ws();
        match scan.peek() {
            None => return,
            Some(')') => {
                scan.bump();
                return;
            }
            _ => {}
        }
        let line = scan.line;
        let key = match scan.peek() {
            Some('"') | Some('\'') => scan.string(),
            _ => {
                let _ = scan.value(&[',', ')']);
                None
            }
        };
        scan.skip_ws();
        let arrow = scan.identifier();
        if arrow != "to" {
            skip_entry(scan);
            continue;
        }
        let value = scan.value(&[',', ')']);
        if let (Some(key), Some(value)) = (key, value) {
            push_assignment(out, key, value, scope, line);
        }
        scan.skip_ws();
        if scan.peek() == Some(',') {
            scan.bump();
        }
    }
}

/// Consume one malformed map entry up to the next top-level `,` or closer.
fn skip_entry(scan: &mut Scan) {
    let mut depth = 0usize;
    while let Some(c) = scan.peek() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                scan.bump();
            }
            ')' | '}' => {
                if depth == 0 {
                    return;
                }
                depth -= 1;
                scan.bump();
            }
            ']' => {
                if depth == 0 {
                    return;
                }
                depth -= 1;
                scan.bump();
            }
            ',' if depth == 0 => {
                scan.bump();
                return;
            }
            '"' | '\'' => {
                let _ = scan.string();
            }
            _ => {
                scan.bump();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const KOTLIN: &str = r#"android {
    defaultConfig {
        manifestPlaceholders["host"] = "example.com"
        manifestPlaceholders["port"] = "443"
    }
    buildTypes {
        debug {
            manifestPlaceholders["host"] = "localhost"
        }
        release {
            manifestPlaceholders = mapOf(
                "host" to "api.example.com",
                "scheme" to "https"
            )
        }
    }
    productFlavors {
        free {
            manifestPlaceholders["tier"] = "free"
        }
        paid {
            manifestPlaceholders = mutableMapOf("tier" to "paid")
        }
    }
}"#;

    const GROOVY: &str = r#"android {
    defaultConfig {
        manifestPlaceholders = [host: "www.example.com", scheme: 'https', port: 8080]
    }
    buildTypes {
        release {
            manifestPlaceholders += [host: "api.example.com", minify: true]
        }
    }
    productFlavors {
        free {
            manifestPlaceholders = [tier: "free"]
        }
        create("benchmark") {
            manifestPlaceholders = [tier: "bench"]
        }
    }
}"#;

    const MANIFEST: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="com.example">
    <application>
        <activity android:name=".MainActivity" android:exported="true">
            <intent-filter>
                <data android:scheme="${scheme}" android:host="${host}" />
            </intent-filter>
        </activity>
        <meta-data android:name="port" android:value="${port}" />
    </application>
</manifest>"#;

    fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn variant(build_type: &str, flavors: &[&str]) -> Variant {
        Variant {
            build_type: build_type.to_string(),
            flavors: flavors.iter().map(|flavor| flavor.to_string()).collect(),
        }
    }

    #[test]
    fn parses_kotlin_index_and_map_of_forms() {
        let parsed = parse_build_script(KOTLIN);
        assert_eq!(parsed.len(), 7, "{parsed:?}");
        let host = parsed
            .iter()
            .find(|entry| entry.name == "host" && entry.scope == Scope::DefaultConfig)
            .expect("host in defaultConfig");
        assert_eq!(host.value, "example.com");
        assert_eq!(host.line, 3);
        assert!(parsed.iter().any(|entry| {
            entry.name == "scheme"
                && entry.value == "https"
                && entry.scope == Scope::BuildType("release".to_string())
        }));
        assert!(parsed.iter().any(|entry| {
            entry.name == "tier"
                && entry.value == "paid"
                && entry.scope == Scope::Flavor("paid".to_string())
        }));
    }

    #[test]
    fn parses_groovy_maps_plus_equals_and_bare_values() {
        let parsed = parse_build_script(GROOVY);
        assert_eq!(parsed.len(), 7, "{parsed:?}");
        let port = parsed.iter().find(|entry| entry.name == "port").unwrap();
        assert_eq!(port.value, "8080");
        let minify = parsed.iter().find(|entry| entry.name == "minify").unwrap();
        assert_eq!(minify.value, "true");
        assert_eq!(
            minify.scope,
            Scope::BuildType("release".to_string())
        );
    }

    #[test]
    fn parses_create_named_flavor_blocks() {
        let parsed = parse_build_script(GROOVY);
        let benchmark = parsed
            .iter()
            .find(|entry| entry.name == "tier" && entry.value == "bench")
            .expect("benchmark flavor entry");
        assert_eq!(benchmark.scope, Scope::Flavor("benchmark".to_string()));
    }

    #[test]
    fn skips_comments_strings_and_backtick_names() {
        let text = r#"android {
    defaultConfig {
        // manifestPlaceholders["commented"] = "1"
        /* manifestPlaceholders["block"] = "2" */
        val note = "manifestPlaceholders[\"string\"] = \"3\""
        val `manifestPlaceholders odd name` = 0
        manifestPlaceholders["real"] = "yes"
    }
}"#;
        let parsed = parse_build_script(text);
        assert_eq!(parsed.len(), 1, "{parsed:?}");
        assert_eq!(parsed[0].name, "real");
        assert_eq!(parsed[0].value, "yes");
    }

    #[test]
    fn tolerates_malformed_input_without_panicking() {
        let text = "android {\n    defaultConfig {\n        manifestPlaceholders = [a: \"1\", b:\n";
        let parsed = parse_build_script(text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "a");

        let samples = [
            "",
            "android {",
            "manifestPlaceholders[",
            "manifestPlaceholders = mapOf(",
            "manifestPlaceholders[\"a\"] = \"b",
            "manifestPlaceholders = [a: foo(, b: \"2\"]",
            "}}} manifestPlaceholders = [x: 'y'",
        ];
        for sample in samples {
            let _ = parse_build_script(sample);
        }
    }

    #[test]
    fn records_one_based_lines() {
        let text = "android {\n    defaultConfig {\n        manifestPlaceholders[\"a\"] = \"1\"\n    }\n}";
        let parsed = parse_build_script(text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].line, 3);
    }

    #[test]
    fn empty_scripts_yield_nothing() {
        assert!(parse_build_script("").is_empty());
        assert!(parse_build_script("// nothing to see\n").is_empty());
        assert!(parse_build_script("android { }\n").is_empty());
    }

    #[test]
    fn crlf_script_parses_the_same() {
        let lf = parse_build_script(KOTLIN);
        let crlf = parse_build_script(&KOTLIN.replace('\n', "\r\n"));
        assert_eq!(lf, crlf);
    }

    #[test]
    fn build_type_overrides_flavor_overrides_default() {
        let parsed = parse_build_script(KOTLIN);
        let resolved = resolve(&parsed, &variant("debug", &["free"]));
        assert_eq!(resolved.get("host").unwrap(), "localhost");
        assert_eq!(resolved.get("port").unwrap(), "443");
        assert_eq!(resolved.get("tier").unwrap(), "free");
    }

    #[test]
    fn release_with_paid_flavor_uses_every_layer() {
        let parsed = parse_build_script(KOTLIN);
        let resolved = resolve(&parsed, &variant("release", &["paid"]));
        assert_eq!(resolved.get("host").unwrap(), "api.example.com");
        assert_eq!(resolved.get("scheme").unwrap(), "https");
        assert_eq!(resolved.get("tier").unwrap(), "paid");
        assert_eq!(resolved.get("port").unwrap(), "443");
    }

    #[test]
    fn unlisted_flavor_is_ignored() {
        let parsed = parse_build_script(KOTLIN);
        let resolved = resolve(&parsed, &variant("release", &[]));
        assert!(!resolved.contains_key("tier"));
    }

    #[test]
    fn later_assignment_in_the_same_scope_wins() {
        let text = "android {\n    defaultConfig {\n        manifestPlaceholders[\"a\"] = \"1\"\n        manifestPlaceholders[\"a\"] = \"2\"\n    }\n}";
        let resolved = resolve(&parse_build_script(text), &variant("debug", &[]));
        assert_eq!(resolved.get("a").unwrap(), "2");
    }

    #[test]
    fn check_reports_duplicates_in_the_same_scope() {
        let text = "android {\n    defaultConfig {\n        manifestPlaceholders[\"a\"] = \"1\"\n        manifestPlaceholders[\"a\"] = \"2\"\n    }\n}";
        let problems = check(&parse_build_script(text));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].line, 4);
        assert!(problems[0].message.contains("already set"));
    }

    #[test]
    fn check_allows_the_same_name_in_different_scopes() {
        let text = "android {\n    defaultConfig {\n        manifestPlaceholders[\"a\"] = \"1\"\n    }\n    buildTypes {\n        debug {\n            manifestPlaceholders[\"a\"] = \"2\"\n        }\n    }\n}";
        assert!(check(&parse_build_script(text)).is_empty());
    }

    #[test]
    fn check_reports_names_with_whitespace() {
        let text = "android {\n    defaultConfig {\n        manifestPlaceholders[\"a b\"] = \"1\"\n    }\n}";
        let problems = check(&parse_build_script(text));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].message.contains("whitespace"));
    }

    #[test]
    fn references_find_every_placeholder() {
        let found: Vec<String> = references(MANIFEST)
            .into_iter()
            .map(|reference| reference.name)
            .collect();
        assert_eq!(found, vec!["scheme", "host", "port"]);
    }

    #[test]
    fn references_report_byte_offsets() {
        for reference in references(MANIFEST) {
            let raw = &MANIFEST[reference.start..reference.end];
            assert!(raw.starts_with("${"), "{raw}");
            assert!(raw.ends_with('}'), "{raw}");
            assert!(raw.contains(&reference.name));
        }
        let xml = "<!-- é🌍 --><data android:host=\"${host}\" />";
        let reference = references(xml).remove(0);
        assert_eq!(&xml[reference.start..reference.end], "${host}");
        assert_eq!(reference.start, xml.find("${host}").unwrap());
    }

    #[test]
    fn expand_replaces_known_values() {
        let expansion = expand(MANIFEST, &values(&[("scheme", "https"), ("host", "example.com"), ("port", "8443")]));
        assert!(!expansion.text.contains("${"), "{}", expansion.text);
        assert!(expansion.text.contains("android:scheme=\"https\""));
        assert!(expansion.text.contains("android:host=\"example.com\""));
        assert!(expansion.text.contains("android:value=\"8443\""));
        assert!(expansion.unresolved.is_empty());
    }

    #[test]
    fn expand_keeps_unknown_references_and_lists_them_once() {
        let xml = "${missing} ${missing} ${host}";
        let expansion = expand(xml, &values(&[("host", "x")]));
        assert_eq!(expansion.text, "${missing} ${missing} x");
        assert_eq!(expansion.unresolved, vec!["missing".to_string()]);
    }

    #[test]
    fn expand_is_single_pass() {
        let expansion = expand("${a}-${b}", &values(&[("a", "${b}"), ("b", "B")]));
        assert_eq!(expansion.text, "${b}-B");
        assert!(expansion.unresolved.is_empty());
    }

    #[test]
    fn expand_handles_multibyte_text() {
        let xml = "<label title=\"é🌍 ${host}\" />";
        let expansion = expand(xml, &values(&[("host", "example.com")]));
        assert_eq!(expansion.text, "<label title=\"é🌍 example.com\" />");
    }

    #[test]
    fn malformed_references_are_left_alone() {
        for xml in ["${", "${unclosed", "${}", "${a b}", "$ {x}", "plain"] {
            assert!(references(xml).is_empty(), "{xml:?}");
            let expansion = expand(xml, &values(&[("x", "1")]));
            assert_eq!(expansion.text, xml);
            assert!(expansion.unresolved.is_empty());
        }
    }

    #[test]
    fn empty_value_removes_the_placeholder() {
        let expansion = expand("a${x}b", &values(&[("x", "")]));
        assert_eq!(expansion.text, "ab");
    }

    #[test]
    fn flavor_switch_changes_the_expanded_manifest() {
        let parsed = parse_build_script(KOTLIN);
        let manifest = "<data android:host=\"${host}\" />";

        let debug_free = resolve(&parsed, &variant("debug", &["free"]));
        assert_eq!(expand(manifest, &debug_free).text, "<data android:host=\"localhost\" />");

        let release_paid = resolve(&parsed, &variant("release", &["paid"]));
        assert_eq!(
            expand(manifest, &release_paid).text,
            "<data android:host=\"api.example.com\" />"
        );
    }
}
