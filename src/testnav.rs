//! Navigate from a test result to its declaration (parity item RS-237).
//!
//! A test report identifies a case with a JUnit `classname` attribute plus a
//! display `name`: `com.app.NoteValidatorTest` and `rejectsBlankTitle[0]`. The
//! Test Results tree can also show the compact form
//! `NoteValidatorTest > rejects blank title`. Opening the declaration has to
//! turn either form back into the `class` / `fun` / `void` line that declares
//! it, and the declaring file is not always the one named after the test: the
//! method can live in a base class, the class can be nested (`Outer$Inner`),
//! and a Kotlin test name can be backtick-quoted with spaces inside it.
//!
//! This module keeps that mapping pure. The caller hands over the source
//! files it already has open or on disk and gets back ranked
//! [`Declaration`] candidates; the GUI only has to open the winner. Source is
//! scanned with a small lexer that blanks comments and string literals while
//! preserving character positions, so a `class FooTest` inside a comment or a
//! `fun testBar(` inside a string is never mistaken for a declaration.
//! Malformed source (an unterminated comment or string) simply masks to the
//! end of the file and never panics.
//!
//! All line and column numbers are 1-based, matching the editor gutter and
//! JUnit stack traces.
//!
//! The module uses `std` only, so it compiles and tests on its own:
//! `rustc --edition 2021 --test src/testnav.rs`.

use std::collections::HashSet;

/// One source file offered to the resolver.
///
/// The caller decides which files participate: open editors, the file the
/// report came from, or every `*Test.kt` / `*Test.java` under the module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// Path shown to the user, e.g. `app/src/test/java/com/app/FooTest.kt`.
    pub path: String,
    /// Full text of the file.
    pub text: String,
}

impl SourceFile {
    /// Build a source file from any path and text.
    pub fn new(path: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            text: text.into(),
        }
    }
}

/// What a candidate declaration declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclKind {
    /// A `class`, `interface`, `object`, `record` or `enum` header.
    Class,
    /// A `fun`, `void` or typed method declaration.
    Method,
}

/// One declaration found in a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    /// Path of the file that contains it, exactly as supplied.
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    /// 1-based character column of the declared name.
    pub column: usize,
    /// Whether this is a class header or a method.
    pub kind: DeclKind,
    /// Declared name, without backticks or a parameter suffix.
    pub name: String,
    /// Enclosing class of a method (or of a nested class), when known.
    pub owner: Option<String>,
}

impl Declaration {
    /// `path:line`, ready for a status bar or a tooltip.
    pub fn location(&self) -> String {
        format!("{}:{}", self.path, self.line)
    }
}

/// A test identity split into the parts a report provides.
///
/// `class` keeps the qualification the report used (`$` included for nested
/// classes). `method` has the parameter suffix and Kotlin backticks removed,
/// while `parameter` preserves the suffix for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestIdentity {
    /// Class as reported, e.g. `com.app.Outer$InnerTest`.
    pub class: String,
    /// Method name without a parameter suffix, e.g. `rejectsBlankTitle`.
    pub method: Option<String>,
    /// Parameter suffix including its delimiters, e.g. `[0]` or `(name=value)`.
    pub parameter: Option<String>,
}

impl TestIdentity {
    /// Combine a JUnit `classname` attribute with a display `name`.
    ///
    /// The display name may be a bare method (`testBar`), a parameterized
    /// case (`testBar[0]`), a Kotlin backticked phrase
    /// (`` `rejects blank titles` ``), or carry a source location
    /// (`testBar(FooTest.kt:12)`). Nothing here fails: a report with an odd
    /// name still yields an identity, it just has no method to navigate to.
    pub fn parse(classname: &str, display_name: &str) -> Self {
        let (method, parameter) = split_method(display_name);
        Self {
            class: classname.trim().to_string(),
            method,
            parameter,
        }
    }

    /// Parse a compact display form such as `com.app.FooTest > testBar[0]`,
    /// `com.app.FooTest#testBar` or `com.app.FooTest.testBar`.
    ///
    /// Returns `None` for blank input. A trailing status word
    /// (`PASSED`, `FAILED`, `SKIPPED`, `IGNORED`) is dropped, because the
    /// Gradle console appends it to the same line.
    pub fn from_display(text: &str) -> Option<Self> {
        let text = strip_status(text.trim());
        if text.is_empty() {
            return None;
        }
        let (class, rest) = if let Some((class, rest)) = text.rsplit_once(" > ") {
            (class, rest)
        } else if let Some((class, rest)) = text.rsplit_once('#') {
            (class, rest)
        } else if let Some((class, rest)) = text.rsplit_once("::") {
            (class, rest)
        } else if let Some((class, rest)) = text.rsplit_once('.') {
            // A dotted name is ambiguous: `com.app.FooTest` is a class while
            // `com.app.FooTest.testBar` is a method. The last segment decides:
            // test methods start lowercase far more often than classes do.
            if rest.chars().next().is_some_and(|c| c.is_lowercase()) {
                (class, rest)
            } else {
                (text, "")
            }
        } else {
            (text, "")
        };
        let class = class.trim();
        if class.is_empty() {
            return None;
        }
        Some(Self::parse(class, rest))
    }

    /// Last segment of the class name, splitting package and nesting dots and
    /// the JVM `$` separator: `com.app.Outer$InnerTest` -> `InnerTest`.
    pub fn simple_class(&self) -> &str {
        self.class
            .rsplit(|c| c == '.' || c == '$')
            .next()
            .unwrap_or(&self.class)
    }

    /// Every class segment, outermost first: `com.app.Outer$Inner` ->
    /// `["com", "app", "Outer", "Inner"]`.
    pub fn class_chain(&self) -> Vec<String> {
        self.class
            .split(|c| c == '.' || c == '$')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Short label for the results tree: `FooTest.rejectsBlankTitle[0]`.
    pub fn label(&self) -> String {
        let mut label = self.simple_class().to_string();
        if let Some(method) = &self.method {
            label.push('.');
            label.push_str(method);
        }
        if let Some(parameter) = &self.parameter {
            label.push_str(parameter);
        }
        label
    }

    /// Fully qualified Gradle `--tests` identity, without the parameter
    /// suffix (Gradle matches methods, not parameterized iterations).
    pub fn gradle_filter(&self) -> String {
        match &self.method {
            Some(method) => format!("{}.{}", self.class, method),
            None => self.class.clone(),
        }
    }
}

/// Split a reported display name into a method and a parameter suffix.
///
/// Handles the three shapes real runners emit: a trailing `[...]` group
/// (`testBar[0]`), a trailing `(...)` group (`testBar(name=value)`), and a
/// source-location suffix (`testBar(FooTest.kt:12)`), which is not a
/// parameter and is discarded. A name wrapped in backticks is taken
/// verbatim, because spaces, brackets and parentheses are legal inside it.
fn split_method(input: &str) -> (Option<String>, Option<String>) {
    let mut rest = input.trim();
    if rest.is_empty() {
        return (None, None);
    }

    // Kotlin backticked names may contain anything, so they are handled
    // before any suffix stripping.
    if rest.starts_with('`') && rest.ends_with('`') && rest.chars().count() >= 2 {
        let inner: String = rest.chars().skip(1).take(rest.chars().count() - 2).collect();
        let inner = inner.trim().to_string();
        return (if inner.is_empty() { None } else { Some(inner) }, None);
    }

    // Drop a source-location suffix: `testBar(FooTest.kt:12)`.
    if rest.ends_with(')') {
        if let Some(open) = rest.rfind('(') {
            let inner = &rest[open + 1..rest.len() - 1];
            let looks_like_location = inner.contains(".kt:")
                || inner.contains(".java:")
                || inner.contains(".groovy:")
                || inner.contains(".kts:");
            if looks_like_location {
                rest = rest[..open].trim_end();
            }
        }
    }

    let mut parameter = None;
    if rest.ends_with(']') {
        if let Some(open) = rest.rfind('[') {
            if open > 0 {
                parameter = Some(rest[open..].to_string());
                rest = rest[..open].trim_end();
            }
        }
    }
    if parameter.is_none() && rest.ends_with(')') {
        if let Some(open) = rest.rfind('(') {
            if open > 0 {
                parameter = Some(rest[open..].to_string());
                rest = rest[..open].trim_end();
            }
        }
    }

    let method = rest.trim();
    let method = method.trim_matches('`').trim();
    let method = if method.is_empty() {
        None
    } else {
        Some(method.to_string())
    };
    (method, parameter)
}

/// Drop a trailing run status word from a console line.
fn strip_status(text: &str) -> &str {
    for status in ["PASSED", "FAILED", "SKIPPED", "IGNORED"] {
        if let Some(rest) = text.strip_suffix(status) {
            let rest = rest.trim_end();
            if rest.ends_with(']') || rest.ends_with(')') || !rest.is_empty() {
                return rest;
            }
        }
    }
    text
}

/// Find declarations for `identity` across `files`, best candidate first.
///
/// Method candidates are only produced when the identity names a method.
/// Class headers are always considered, so a class-only identity still
/// navigates. Ranking prefers, in this order: the method declared by the
/// matching class, a file named after the class, a package that matches the
/// reported qualification, an exact-case name, and a `@Test` annotation just
/// above the declaration. Ties break by path and then line, so the result is
/// deterministic.
pub fn find(files: &[SourceFile], identity: &TestIdentity) -> Vec<Declaration> {
    let wanted_class = identity.simple_class();
    if wanted_class.is_empty() {
        return Vec::new();
    }
    let chain = identity.class_chain();
    let mut scored: Vec<(i32, Declaration)> = Vec::new();

    for file in files {
        let masked = mask_source(&file.text);
        let lines: Vec<&str> = masked.lines().collect();
        let package = package_name(&masked);
        let stem = file_stem(&file.path);
        let mut depth: i32 = 0;
        let mut owners: Vec<(i32, String)> = Vec::new();

        for (index, line) in lines.iter().enumerate() {
            while owners
                .last()
                .map_or(false, |(owner_depth, _)| *owner_depth > depth)
            {
                owners.pop();
            }

            if let Some(hit) = class_declaration(line) {
                let exact = hit.name == wanted_class;
                let caseless = hit.name.eq_ignore_ascii_case(wanted_class);
                if exact || caseless {
                    let mut score = 10;
                    if exact {
                        score += 10;
                    }
                    if package_matches(&package, &identity.class) {
                        score += 20;
                    }
                    if stem == hit.name {
                        score += 10;
                    }
                    if chain.len() >= 2 {
                        let parent = &chain[chain.len() - 2];
                        if owners.last().map_or(false, |(_, name)| name == parent) {
                            score += 15;
                        }
                    }
                    scored.push((
                        score,
                        Declaration {
                            path: file.path.clone(),
                            line: index + 1,
                            column: column_of(line, hit.column),
                            kind: DeclKind::Class,
                            name: hit.name.clone(),
                            owner: owners.last().map(|(_, name)| name.clone()),
                        },
                    ));
                }
                owners.push((depth + 1, hit.name));
            }

            if let Some(wanted) = identity.method.as_deref() {
                if let Some(hit) = method_declaration(line, wanted) {
                    let owner = owners.last().map(|(_, name)| name.as_str());
                    let mut score = 30;
                    if owner == Some(wanted_class) {
                        score += 40;
                    } else if owner.map_or(false, |name| chain.iter().any(|part| part == name)) {
                        score += 10;
                    }
                    if hit.exact_case {
                        score += 5;
                    }
                    if package_matches(&package, &identity.class) {
                        score += 5;
                    }
                    if has_test_annotation(&lines, index) {
                        score += 10;
                    }
                    scored.push((
                        score,
                        Declaration {
                            path: file.path.clone(),
                            line: index + 1,
                            column: column_of(line, hit.column),
                            kind: DeclKind::Method,
                            name: hit.name,
                            owner: owner.map(str::to_string),
                        },
                    ));
                }
            }

            depth += brace_delta(line);
        }
    }

    scored.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.path.cmp(&right.1.path))
            .then_with(|| left.1.line.cmp(&right.1.line))
    });
    let mut seen = HashSet::new();
    scored
        .into_iter()
        .filter(|(_, declaration)| seen.insert((declaration.path.clone(), declaration.line)))
        .map(|(_, declaration)| declaration)
        .collect()
}

/// Best declaration for `identity`, or `None` when nothing matches.
pub fn best(files: &[SourceFile], identity: &TestIdentity) -> Option<Declaration> {
    find(files, identity).into_iter().next()
}

/// Resolve the declaration to open, following the test class's superclass.
///
/// The method is searched in the reported class first. When it is inherited,
/// the direct superclass is searched too, up to four hops, with a visited set
/// so a cyclic class hierarchy terminates. If no method is found, the class
/// header itself is returned as a fallback.
pub fn resolve(files: &[SourceFile], identity: &TestIdentity) -> Option<Declaration> {
    if !files.is_empty() && identity.method.is_none() {
        return find(files, identity)
            .into_iter()
            .find(|declaration| declaration.kind == DeclKind::Class);
    }

    let mut current = identity.simple_class().to_string();
    let mut seen: HashSet<String> = HashSet::new();
    let mut class_fallback = None;

    for _ in 0..4 {
        if current.is_empty() || !seen.insert(current.clone()) {
            break;
        }
        let mut probe = identity.clone();
        probe.class = current.clone();
        let found = find(files, &probe);
        if let Some(method) = found.iter().find(|declaration| {
            declaration.kind == DeclKind::Method
                && declaration
                    .owner
                    .as_deref()
                    .map_or(true, |owner| owner == current)
        }) {
            return Some(method.clone());
        }
        if class_fallback.is_none() {
            class_fallback = found
                .into_iter()
                .find(|declaration| declaration.kind == DeclKind::Class);
        }
        match superclass(files, &current) {
            Some(next) => current = next,
            None => break,
        }
    }

    class_fallback.or_else(|| {
        find(files, identity)
            .into_iter()
            .find(|declaration| declaration.kind == DeclKind::Class)
    })
}

/// Simple name of the first declared supertype of `class`, if any.
///
/// Kotlin `: BaseTest()` and Java `extends BaseTest` are both understood; the
/// class header may wrap over several lines. Interfaces listed after the
/// superclass are ignored, and `Any` / `Object` are reported as no superclass
/// because they declare nothing useful to navigate to.
pub fn superclass(files: &[SourceFile], class: &str) -> Option<String> {
    let simple = simple_name(class);
    if simple.is_empty() {
        return None;
    }
    for file in files {
        let masked = mask_source(&file.text);
        let lines: Vec<&str> = masked.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let Some(hit) = class_declaration(line) else {
                continue;
            };
            if hit.name != simple {
                continue;
            }
            // The header can continue on following lines until the body
            // opens; three lines is enough for realistic wrapped headers.
            let mut header = line[hit.end..].to_string();
            for next in lines.iter().skip(index + 1).take(3) {
                if header.contains('{') {
                    break;
                }
                header.push(' ');
                header.push_str(next);
            }
            if let Some(name) = kotlin_supertype(&header).or_else(|| java_supertype(&header)) {
                return Some(name);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Source scanning
// ---------------------------------------------------------------------------

/// Lexical state carried across lines while comments and strings are blanked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LexState {
    Code,
    LineComment,
    BlockComment(u32),
    Quoted(char),
    TripleQuoted,
}

/// Blank comments and string literals while preserving every character
/// position and newline.
///
/// The result has exactly the same character count as the input, so a column
/// measured in the masked text is the same column in the original source.
/// Kotlin block comments nest, Java's do not, but treating `/* */` as nested
/// for both is harmless: an extra `/*` inside a Java comment only keeps the
/// mask open longer inside the comment.
fn mask_source(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = chars.clone();
    let mut state = LexState::Code;
    let mut index = 0;

    while index < chars.len() {
        let current = chars[index];
        let next = chars.get(index + 1).copied();
        match state {
            LexState::Code => {
                if current == '/' && next == Some('/') {
                    out[index] = ' ';
                    out[index + 1] = ' ';
                    state = LexState::LineComment;
                    index += 2;
                    continue;
                }
                if current == '/' && next == Some('*') {
                    out[index] = ' ';
                    out[index + 1] = ' ';
                    state = LexState::BlockComment(1);
                    index += 2;
                    continue;
                }
                if current == '"' {
                    let triple = chars.get(index + 1) == Some(&'"')
                        && chars.get(index + 2) == Some(&'"');
                    if triple {
                        out[index] = ' ';
                        out[index + 1] = ' ';
                        out[index + 2] = ' ';
                        state = LexState::TripleQuoted;
                        index += 3;
                        continue;
                    }
                    out[index] = ' ';
                    state = LexState::Quoted('"');
                } else if current == '\'' {
                    out[index] = ' ';
                    state = LexState::Quoted('\'');
                }
            }
            LexState::LineComment => {
                if current == '\n' {
                    state = LexState::Code;
                } else {
                    out[index] = ' ';
                }
            }
            LexState::BlockComment(depth) => {
                if current == '/' && next == Some('*') {
                    out[index] = ' ';
                    out[index + 1] = ' ';
                    state = LexState::BlockComment(depth + 1);
                    index += 2;
                    continue;
                }
                if current == '*' && next == Some('/') {
                    out[index] = ' ';
                    out[index + 1] = ' ';
                    state = if depth <= 1 {
                        LexState::Code
                    } else {
                        LexState::BlockComment(depth - 1)
                    };
                    index += 2;
                    continue;
                }
                if current != '\n' {
                    out[index] = ' ';
                }
            }
            LexState::Quoted(quote) => {
                if current == '\\' {
                    out[index] = ' ';
                    if let Some(following) = next {
                        if following != '\n' {
                            out[index + 1] = ' ';
                            index += 2;
                            continue;
                        }
                    }
                } else if current == quote {
                    out[index] = ' ';
                    state = LexState::Code;
                } else if current != '\n' {
                    out[index] = ' ';
                }
            }
            LexState::TripleQuoted => {
                if current == '"' && next == Some('"') && chars.get(index + 2) == Some(&'"') {
                    out[index] = ' ';
                    out[index + 1] = ' ';
                    out[index + 2] = ' ';
                    state = LexState::Code;
                    index += 3;
                    continue;
                }
                if current != '\n' {
                    out[index] = ' ';
                }
            }
        }
        index += 1;
    }
    out.into_iter().collect()
}

/// One class-like declaration on a line.
struct ClassHit {
    name: String,
    /// Byte index of the name in the masked line.
    column: usize,
    /// Byte index just past the name.
    end: usize,
}

/// Recognise `class`, `interface`, `object`, `record` and the `class` in
/// `enum class` / `data class` / `sealed class` headers.
fn class_declaration(line: &str) -> Option<ClassHit> {
    let words = tokens(line);
    for (index, (start, token)) in words.iter().enumerate() {
        if !matches!(*token, "class" | "interface" | "object" | "record") {
            continue;
        }
        // `Foo::class` is a class literal, not a declaration.
        if line[..*start].trim_end().ends_with("::") {
            continue;
        }
        let Some((name_start, name_token)) = words.get(index + 1) else {
            continue;
        };
        // An anonymous `object : Runnable` has no declared name; the token
        // after `object` is its supertype.
        if *token == "object" && line[*start + token.len()..*name_start].contains(':') {
            continue;
        }
        if !is_identifier(name_token) {
            continue;
        }
        return Some(ClassHit {
            name: name_token.to_string(),
            column: *name_start,
            end: *name_start + name_token.len(),
        });
    }
    None
}

/// One method declaration on a line.
struct MethodHit {
    name: String,
    /// Byte index of the name in the masked line.
    column: usize,
    /// Whether the name matched with its original letter case.
    exact_case: bool,
}

/// Recognise a declaration of `wanted`, rejecting calls and expression uses.
///
/// A declaration has a type or `fun`/`override`/modifier before the name and
/// an opening parenthesis after it. Calls are rejected by looking at the text
/// before the name: `foo.bar(` (member call), `= bar(` (assignment),
/// `return bar(` and `{ bar(` (statement start) are not declarations.
fn method_declaration(line: &str, wanted: &str) -> Option<MethodHit> {
    // Exact-case scan first, then an ASCII case-insensitive fallback.
    let mut found = scan_method(line, wanted, true);
    if found.is_none() {
        found = scan_method(line, wanted, false);
    }
    found
}

fn scan_method(line: &str, wanted: &str, exact: bool) -> Option<MethodHit> {
    if wanted.is_empty() {
        return None;
    }
    let mut search_from = 0;
    while search_from <= line.len() {
        let offset = if exact {
            line[search_from..].find(wanted).map(|offset| search_from + offset)
        } else {
            find_ignore_ascii_case(&line[search_from..], wanted).map(|offset| search_from + offset)
        };
        let Some(start) = offset else {
            return None;
        };
        let end = start + wanted.len();
        search_from = start + wanted.chars().next().map_or(1, |c| c.len_utf8());

        // Identifier boundaries: `testBar` must not match `testBarExtra`.
        let before_ok = line[..start]
            .chars()
            .next_back()
            .map_or(true, |c| !(c.is_alphanumeric() || c == '_' || c == '$'));
        let after = &line[end..];
        let after_trimmed = after.trim_start();
        let after_trimmed = after_trimmed.strip_prefix('`').unwrap_or(after_trimmed);
        if !before_ok || !after_trimmed.starts_with('(') {
            continue;
        }

        let prefix = line[..start].trim_end();
        if prefix.is_empty() {
            continue;
        }
        if prefix.ends_with('.')
            || prefix.ends_with('=')
            || prefix.ends_with("->")
            || prefix.ends_with('(')
            || prefix.ends_with('{')
            || prefix.ends_with('}')
            || prefix.ends_with(';')
            || prefix.ends_with(',')
            || prefix.ends_with(':')
            || prefix.ends_with('[')
            || prefix.ends_with(')')
        {
            continue;
        }
        let last_word = prefix.split_whitespace().next_back().unwrap_or("");
        if matches!(
            last_word,
            "return" | "new" | "throw" | "else" | "when" | "if" | "while" | "for"
        ) {
            continue;
        }
        return Some(MethodHit {
            name: wanted.to_string(),
            column: start,
            exact_case: exact,
        });
    }
    None
}

/// ASCII case-insensitive substring search that returns a byte index.
fn find_ignore_ascii_case(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    let mut offsets = haystack.char_indices().map(|(byte, _)| byte).peekable();
    while let Some(start) = offsets.next() {
        let end = start + needle.len();
        if end > haystack.len() || !haystack.is_char_boundary(end) {
            continue;
        }
        if haystack[start..end].eq_ignore_ascii_case(needle) {
            return Some(start);
        }
    }
    None
}

/// Identifier-like tokens with their byte positions.
fn tokens(line: &str) -> Vec<(usize, &str)> {
    let mut words = Vec::new();
    let mut start = None;
    for (index, character) in line.char_indices() {
        if character.is_alphanumeric() || character == '_' || character == '$' {
            if start.is_none() {
                start = Some(index);
            }
        } else if let Some(begin) = start.take() {
            words.push((begin, &line[begin..index]));
        }
    }
    if let Some(begin) = start {
        words.push((begin, &line[begin..]));
    }
    words
}

/// A plain Java/Kotlin identifier: letter or `_` first, then letters, digits,
/// `_` or `$`.
fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// Net `{` minus `}` on a masked line.
fn brace_delta(line: &str) -> i32 {
    let mut delta = 0;
    for character in line.chars() {
        match character {
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// 1-based character column for a byte offset.
fn column_of(line: &str, byte: usize) -> usize {
    line[..byte.min(line.len())].chars().count() + 1
}

/// Package declared in the file, or an empty string.
fn package_name(masked: &str) -> String {
    for line in masked.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("package ") {
            let name = rest
                .trim()
                .trim_end_matches(';')
                .split_whitespace()
                .next()
                .unwrap_or("");
            return name.to_string();
        }
    }
    String::new()
}

/// Whether the reported class belongs to the file's package.
fn package_matches(package: &str, class: &str) -> bool {
    if package.is_empty() {
        return true;
    }
    class == package || class.starts_with(&format!("{package}."))
}

/// File name without directories or extension.
fn file_stem(path: &str) -> &str {
    let name = path
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or(path);
    match name.rfind('.') {
        Some(dot) => &name[..dot],
        None => name,
    }
}

/// Last segment of a qualified class name.
fn simple_name(class: &str) -> &str {
    class
        .rsplit(|c| c == '.' || c == '$')
        .next()
        .unwrap_or(class)
        .trim()
}

/// Whether a `@Test`-family annotation sits within three lines above.
fn has_test_annotation(lines: &[&str], index: usize) -> bool {
    let start = index.saturating_sub(3);
    lines[start..index]
        .iter()
        .any(|line| line.contains("@Test") || line.contains("@ParameterizedTest") || line.contains("@RepeatedTest"))
}

/// First supertype after Kotlin's `:`, without generics or constructor parens.
fn kotlin_supertype(header: &str) -> Option<String> {
    let colon = header
        .char_indices()
        .find(|(index, character)| *character == ':' && header[*index..].chars().nth(1) != Some(':'))
        .map(|(index, _)| index)?;
    let after = &header[colon + 1..];
    first_type_name(after, &["by", "where"])
}

/// First supertype after Java's `extends`.
fn java_supertype(header: &str) -> Option<String> {
    let words: Vec<&str> = header.split_whitespace().collect();
    let index = words.iter().position(|word| *word == "extends")?;
    first_type_name(words.get(index + 1..)?.join(" ").as_str(), &[])
}

/// First plausible type name in a supertype list.
fn first_type_name(text: &str, stop: &[&str]) -> Option<String> {
    for raw in text.split(|c: char| c == ',' || c.is_whitespace()) {
        let token = raw.trim();
        if stop.contains(&token) {
            break;
        }
        if token.is_empty() {
            continue;
        }
        let token = token
            .trim_end_matches(|c: char| c == '(' || c == ')' || c == '{' || c == ';');
        let token = match token.find('<') {
            Some(index) => &token[..index],
            None => token,
        };
        let token = token.trim_end_matches('?');
        if !token.is_empty()
            && token.chars().next().is_some_and(|c| c.is_uppercase())
            && !matches!(token, "Any" | "Object")
        {
            return Some(simple_name(token).to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> SourceFile {
        SourceFile::new(path, text)
    }

    fn identity(class: &str, method: &str) -> TestIdentity {
        TestIdentity {
            class: class.to_string(),
            method: Some(method.to_string()),
            parameter: None,
        }
    }

    // -- TestIdentity ------------------------------------------------------

    #[test]
    fn parse_plain_method() {
        let id = TestIdentity::parse("com.app.NoteValidatorTest", "rejectsBlankTitle");
        assert_eq!(id.class, "com.app.NoteValidatorTest");
        assert_eq!(id.method.as_deref(), Some("rejectsBlankTitle"));
        assert_eq!(id.parameter, None);
    }

    #[test]
    fn parse_parameterized_case() {
        let id = TestIdentity::parse("com.app.NoteValidatorTest", "rejectsBlankTitle[2]");
        assert_eq!(id.method.as_deref(), Some("rejectsBlankTitle"));
        assert_eq!(id.parameter.as_deref(), Some("[2]"));
        assert_eq!(id.label(), "NoteValidatorTest.rejectsBlankTitle[2]");
    }

    #[test]
    fn parse_parenthesised_parameter() {
        let id = TestIdentity::parse("com.app.FooTest", "runsTwice(3)");
        assert_eq!(id.method.as_deref(), Some("runsTwice"));
        assert_eq!(id.parameter.as_deref(), Some("(3)"));
    }

    #[test]
    fn parse_backticked_name_keeps_spaces_and_brackets() {
        let id = TestIdentity::parse(
            "com.app.FooTest",
            "`rejects [bad] input (still)`",
        );
        assert_eq!(
            id.method.as_deref(),
            Some("rejects [bad] input (still)")
        );
        assert_eq!(id.parameter, None);
    }

    #[test]
    fn parse_strips_source_location_suffix() {
        let id = TestIdentity::parse("com.app.FooTest", "testBar(FooTest.kt:12)");
        assert_eq!(id.method.as_deref(), Some("testBar"));
        assert_eq!(id.parameter, None);
    }

    #[test]
    fn parse_tolerates_empty_display_name() {
        let id = TestIdentity::parse("com.app.FooTest", "");
        assert_eq!(id.class, "com.app.FooTest");
        assert_eq!(id.method, None);
    }

    #[test]
    fn from_display_uses_arrow_form() {
        let id = TestIdentity::from_display("com.app.FooTest > testBar[0]").unwrap();
        assert_eq!(id.class, "com.app.FooTest");
        assert_eq!(id.method.as_deref(), Some("testBar"));
        assert_eq!(id.parameter.as_deref(), Some("[0]"));
    }

    #[test]
    fn from_display_uses_hash_form() {
        let id = TestIdentity::from_display("com.app.FooTest#testBar").unwrap();
        assert_eq!(id.class, "com.app.FooTest");
        assert_eq!(id.method.as_deref(), Some("testBar"));
    }

    #[test]
    fn from_display_drops_status_word() {
        let id = TestIdentity::from_display("com.app.FooTest > testBar PASSED").unwrap();
        assert_eq!(id.method.as_deref(), Some("testBar"));
    }

    #[test]
    fn from_display_class_only() {
        let id = TestIdentity::from_display("com.app.FooTest").unwrap();
        assert_eq!(id.class, "com.app.FooTest");
        assert_eq!(id.method, None);
    }

    #[test]
    fn from_display_dotted_method() {
        let id = TestIdentity::from_display("com.app.FooTest.testBar").unwrap();
        assert_eq!(id.class, "com.app.FooTest");
        assert_eq!(id.method.as_deref(), Some("testBar"));
    }

    #[test]
    fn from_display_blank_is_none() {
        assert_eq!(TestIdentity::from_display("   "), None);
        assert_eq!(TestIdentity::from_display(""), None);
    }

    #[test]
    fn simple_class_splits_nested_names() {
        let id = TestIdentity::parse("com.app.Outer$InnerTest", "works");
        assert_eq!(id.simple_class(), "InnerTest");
        assert_eq!(
            id.class_chain(),
            vec!["com", "app", "Outer", "InnerTest"]
        );
    }

    #[test]
    fn gradle_filter_is_class_and_method() {
        let id = TestIdentity::parse("com.app.FooTest", "testBar[1]");
        assert_eq!(id.gradle_filter(), "com.app.FooTest.testBar");
    }

    // -- find --------------------------------------------------------------

    const KOTLIN: &str = r#"package com.app

class NoteValidatorTest {
    @Test
    fun rejectsBlankTitle() {
        val validator = NoteValidator()
        assertFalse(validator.accepts(""))
    }

    @Test
    fun acceptsTitle() {
        assertTrue(NoteValidator().accepts("hi"))
    }
}
"#;

    const JAVA: &str = r#"package com.app;

public class LegacyValidatorTest {
    @Test
    public void rejectsBlankTitle() throws Exception {
        assertFalse(new LegacyValidator().accepts(""));
    }
}
"#;

    #[test]
    fn finds_kotlin_method() {
        let files = vec![file("app/src/test/java/com/app/NoteValidatorTest.kt", KOTLIN)];
        let id = identity("com.app.NoteValidatorTest", "rejectsBlankTitle");
        let found = best(&files, &id).expect("declaration");
        assert_eq!(found.kind, DeclKind::Method);
        assert_eq!(found.line, 5);
        assert_eq!(found.owner.as_deref(), Some("NoteValidatorTest"));
    }

    #[test]
    fn finds_java_method() {
        let files = vec![file("app/src/test/java/com/app/LegacyValidatorTest.java", JAVA)];
        let id = identity("com.app.LegacyValidatorTest", "rejectsBlankTitle");
        let found = best(&files, &id).expect("declaration");
        assert_eq!(found.kind, DeclKind::Method);
        assert_eq!(found.line, 5);
    }

    #[test]
    fn ranks_the_matching_class_over_a_same_named_method_elsewhere() {
        let files = vec![
            file(
                "app/src/test/java/com/app/OtherTest.kt",
                "package com.app\nclass OtherTest {\n    fun rejectsBlankTitle() {}\n}\n",
            ),
            file("app/src/test/java/com/app/NoteValidatorTest.kt", KOTLIN),
        ];
        let id = identity("com.app.NoteValidatorTest", "rejectsBlankTitle");
        let found = best(&files, &id).unwrap();
        assert_eq!(found.path, "app/src/test/java/com/app/NoteValidatorTest.kt");
    }

    #[test]
    fn resolves_nested_class() {
        let source = "package com.app\nclass Outer {\n    class InnerTest {\n        @Test\n        fun works() {}\n    }\n}\n";
        let files = vec![file("Outer.kt", source)];
        let id = identity("com.app.Outer$InnerTest", "works");
        let found = best(&files, &id).unwrap();
        assert_eq!(found.line, 5);
        assert_eq!(found.owner.as_deref(), Some("InnerTest"));
    }

    #[test]
    fn ignores_commented_out_declaration() {
        let source = "package com.app\nclass FooTest {\n    // fun hidden() {}\n    /*\n    fun hidden() {}\n    */\n    fun visible() {}\n}\n";
        let files = vec![file("FooTest.kt", source)];
        let id = identity("com.app.FooTest", "hidden");
        assert!(!find(&files, &id)
            .iter()
            .any(|declaration| declaration.kind == DeclKind::Method));
        let visible = identity("com.app.FooTest", "visible");
        assert_eq!(best(&files, &visible).unwrap().line, 7);
    }

    #[test]
    fn ignores_declaration_inside_string() {
        let source = "package com.app\nclass FooTest {\n    val sample = \"fun hidden() {}\"\n    fun visible() {}\n}\n";
        let files = vec![file("FooTest.kt", source)];
        assert!(!find(&files, &identity("com.app.FooTest", "hidden"))
            .iter()
            .any(|declaration| declaration.kind == DeclKind::Method));
        assert!(best(&files, &identity("com.app.FooTest", "visible")).is_some());
    }

    #[test]
    fn ignores_method_calls() {
        let source = "package com.app\nclass FooTest {\n    fun real() {\n        helper()\n        list.map { helper() }\n        val x = helper()\n    }\n}\n";
        let files = vec![file("FooTest.kt", source)];
        assert!(!find(&files, &identity("com.app.FooTest", "helper"))
            .iter()
            .any(|declaration| declaration.kind == DeclKind::Method));
        assert!(best(&files, &identity("com.app.FooTest", "real")).is_some());
    }

    #[test]
    fn finds_backticked_method() {
        let source = "package com.app\nclass FooTest {\n    @Test\n    fun `rejects blank input`() {}\n}\n";
        let files = vec![file("FooTest.kt", source)];
        let id = identity("com.app.FooTest", "rejects blank input");
        let found = best(&files, &id).unwrap();
        assert_eq!(found.line, 4);
    }

    #[test]
    fn class_only_identity_returns_the_class() {
        let files = vec![file("FooTest.kt", KOTLIN)];
        let id = TestIdentity::parse("com.app.NoteValidatorTest", "");
        let found = best(&files, &id).unwrap();
        assert_eq!(found.kind, DeclKind::Class);
        assert_eq!(found.name, "NoteValidatorTest");
        assert_eq!(found.line, 3);
    }

    #[test]
    fn case_insensitive_fallback_still_finds_the_method() {
        let source = "package com.app\nclass FooTest {\n    fun rejectsBlankTitle() {}\n}\n";
        let files = vec![file("FooTest.kt", source)];
        let found = best(&files, &identity("com.app.FooTest", "rejectsblanktitle")).unwrap();
        assert_eq!(found.name, "rejectsblanktitle");
    }

    #[test]
    fn empty_inputs_are_safe() {
        let id = identity("", "");
        assert!(find(&[], &id).is_empty());
        assert!(best(&[], &id).is_none());
        assert!(resolve(&[], &id).is_none());
        assert_eq!(superclass(&[], ""), None);
    }

    #[test]
    fn malformed_source_never_panics() {
        let samples = [
            "class FooTest { fun testBar(",
            "class FooTest { val s = \"unterminated",
            "/* never closed\nclass FooTest",
            "class FooTest { val r = \"\"\"raw",
            "```fun testBar```",
            "\u{1F600} class FooTest { fun testBar() {} }",
        ];
        for sample in samples {
            let files = vec![file("Broken.kt", sample)];
            let _ = find(&files, &identity("FooTest", "testBar"));
            let _ = resolve(&files, &identity("FooTest", "testBar"));
            let _ = superclass(&files, "FooTest");
        }
    }

    #[test]
    fn columns_are_characters_not_bytes() {
        let source = "package com.app\n// \u{1F600}\u{1F600}\nclass FooTest {\n    fun testBar() {}\n}\n";
        let files = vec![file("FooTest.kt", source)];
        let found = best(&files, &identity("com.app.FooTest", "testBar")).unwrap();
        assert_eq!(found.line, 4);
        assert_eq!(found.column, 9);
    }

    #[test]
    fn package_mismatch_still_navigates_but_ranks_lower() {
        let same_package = "package com.app\nclass FooTest {\n    fun testBar() {}\n}\n";
        let other_package = "package com.other\nclass FooTest {\n    fun testBar() {}\n}\n";
        let files = vec![
            file("other/FooTest.kt", other_package),
            file("app/FooTest.kt", same_package),
        ];
        let found = best(&files, &identity("com.app.FooTest", "testBar")).unwrap();
        assert_eq!(found.path, "app/FooTest.kt");
    }

    // -- superclass / resolve ---------------------------------------------

    #[test]
    fn kotlin_superclass_is_read_from_the_header() {
        let files = vec![file(
            "Base.kt",
            "package com.app\nopen class BaseTest {\n    fun shared() {}\n}\nclass SubTest : BaseTest() {\n}\n",
        )];
        assert_eq!(superclass(&files, "SubTest").as_deref(), Some("BaseTest"));
    }

    #[test]
    fn java_superclass_is_read_from_extends() {
        let files = vec![file(
            "Sub.java",
            "package com.app;\npublic class SubTest extends BaseTest implements Runnable {\n}\n",
        )];
        assert_eq!(superclass(&files, "SubTest").as_deref(), Some("BaseTest"));
    }

    #[test]
    fn interface_only_class_has_no_superclass() {
        let files = vec![file(
            "Sub.java",
            "package com.app;\npublic class SubTest implements Runnable {\n}\n",
        )];
        assert_eq!(superclass(&files, "SubTest"), None);
    }

    #[test]
    fn resolve_follows_to_the_superclass() {
        let files = vec![
            file(
                "app/src/test/java/com/app/BaseTest.kt",
                "package com.app\nopen class BaseTest {\n    fun sharedCase() {}\n}\n",
            ),
            file(
                "app/src/test/java/com/app/SubTest.kt",
                "package com.app\nclass SubTest : BaseTest() {\n}\n",
            ),
        ];
        let found = resolve(&files, &identity("com.app.SubTest", "sharedCase")).unwrap();
        assert_eq!(found.path, "app/src/test/java/com/app/BaseTest.kt");
        assert_eq!(found.line, 3);
    }

    #[test]
    fn resolve_terminates_on_a_cyclic_hierarchy() {
        let files = vec![
            file("A.kt", "package com.app\nclass A : B() {\n}\n"),
            file("B.kt", "package com.app\nclass B : A() {\n}\n"),
        ];
        let found = resolve(&files, &identity("com.app.A", "missingCase"));
        assert_eq!(found.unwrap().kind, DeclKind::Class);
    }

    #[test]
    fn resolve_falls_back_to_the_class_declaration() {
        let files = vec![file("FooTest.kt", KOTLIN)];
        let found = resolve(&files, &identity("com.app.NoteValidatorTest", "noSuchTest")).unwrap();
        assert_eq!(found.kind, DeclKind::Class);
    }

    #[test]
    fn resolve_prefers_a_method_over_the_class_fallback() {
        let files = vec![file("FooTest.kt", KOTLIN)];
        let found = resolve(&files, &identity("com.app.NoteValidatorTest", "acceptsTitle")).unwrap();
        assert_eq!(found.kind, DeclKind::Method);
        assert_eq!(found.name, "acceptsTitle");
    }
}
