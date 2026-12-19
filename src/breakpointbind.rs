//! Source breakpoint binding (parity catalog RS-202).
//!
//! A breakpoint is set in *source*, but a JVM debugger can only stop at a
//! location that exists in a class the VM has loaded. The two do not line up:
//! Kotlin compiles top-level functions into a `FooKt` facade, nested and
//! anonymous classes become `Foo$Inner` and `Foo$1`, inline functions are
//! copied into their callers, and generated sources such as `R.java` or
//! `BuildConfig.java` contain nothing a user wants to stop in. This module is
//! the pure model that turns a list of source breakpoints plus a table of
//! loaded VM classes into bindings, pending requests and honest failures.
//!
//! Nothing here talks to JDWP, the file system or egui: the debugger supplies
//! the class table, the editor supplies the breakpoints, and the result drives
//! the breakpoint gutter icons. Everything is std only and the module is also
//! verified standalone as its own crate root.
//!
//! # Breakpoint list format
//!
//! One breakpoint per line:
//!
//! ```text
//! <path>:<line> [off|disabled]
//! ```
//!
//! * `<path>` is everything before the last `:<digits>` marker, so a Windows
//!   drive letter (`C:\proj\Main.kt:12`), spaces and other colons in the path
//!   are kept. Paths are compared with `/` and `\` treated the same and ASCII
//!   case folded, because the project is Windows first.
//! * `<line>` is a positive line number.
//! * `off` or `disabled` marks a disabled breakpoint; it is parsed and kept
//!   but never bound.
//! * Blank lines and lines starting with `#` are comments.
//!
//! ```text
//! # Login regression
//! app/src/main/java/com/example/LoginViewModel.kt:55
//! C:\Work\demo\app\src\main\kotlin\Util.kt:17 off
//! ```
//!
//! # Class table format
//!
//! The debugger describes every loaded class on its own `class` line and the
//! methods of that class on the indented lines that follow:
//!
//! ```text
//! class <name> [generated] [source=<path>]
//!   method <name><descriptor> <first>-<last> [from <path>:<first>-<last>]
//! ```
//!
//! * `<name>` is a JVM name (`com/example/Foo$Inner`) or a binary name
//!   (`com.example.Foo$Inner`); it is normalized to the dotted binary form.
//! * `generated` marks a class produced by a tool (`R`, `BuildConfig`,
//!   synthetics); generated classes never satisfy a breakpoint.
//! * `source=<path>` names the source file the class was compiled from. It
//!   must be the last field of the line; the path runs to the end of the line.
//! * A method line gives the source line range the method's executable code
//!   occupies. `from <path>:<first>-<last>` says those lines were really
//!   inlined (or copied) from another source file: origin line `first + k`
//!   corresponds to method line `method.first + k`.
//!
//! ```text
//! class com.example.LoginViewModel source=app/src/main/java/com/example/LoginViewModel.kt
//!   method onLogin(Ljava/lang/String;)V 40-90
//!   method reset()V 92-100
//! class com.example.LoginViewModel$Factory source=app/src/main/java/com/example/LoginViewModel.kt
//!   method create()Lcom/example/LoginViewModel; 10-20
//! class com.example.R generated source=app/build/generated/R.java
//!   method <clinit>()V 1-4
//! class com.example.CallerKt source=app/src/main/kotlin/Caller.kt
//!   method caller()V 100-120 from app/src/main/kotlin/Inline.kt:10-30
//! ```
//!
//! # Binding rules
//!
//! * A breakpoint matches a class when their paths match: equal after
//!   normalization, or one is a `/`-delimited suffix of the other (absolute
//!   editor path against project-relative class source).
//! * A direct match needs the line inside a method range. An inline match
//!   needs the line inside the `from` range and maps it by offset into the
//!   method range.
//! * Every matching location is collected. One location is [`Binding::Bound`];
//!   several are [`Binding::Ambiguous`] (overloads, nested classes, a Kotlin
//!   facade plus a synthetic class). Generated classes are dropped when a real
//!   candidate exists.
//! * No candidate is [`Binding::Pending`] - the class may load later, or the
//!   line has no executable code - except a line that only generated classes
//!   contain, which is [`Binding::Invalid`].
//!
//! Malformed input is reported as a [`ParseError`] with its line number; no
//! function in this module panics on arbitrary text.

/// One breakpoint the user set in a source file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceBreakpoint {
    /// Source path exactly as the editor knows it.
    pub path: String,
    /// Positive 1-based line number.
    pub line: usize,
    /// Disabled breakpoints are kept in the list but never bound.
    pub enabled: bool,
}

/// The source range a method's code was copied from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    /// Source file the code originally lives in.
    pub path: String,
    /// First line of the origin range.
    pub first_line: usize,
    /// Last line of the origin range, inclusive.
    pub last_line: usize,
}

/// One method of a loaded class and the source lines it covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodLine {
    /// Method name plus JVM descriptor (`onCreate(Landroid/os/Bundle;)V`).
    pub method: String,
    /// First source line with executable code, inclusive.
    pub first_line: usize,
    /// Last source line with executable code, inclusive.
    pub last_line: usize,
    /// Set when the code was inlined from another source file.
    pub origin: Option<Origin>,
}

/// One class the VM has loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmClass {
    /// Normalized dotted binary name (`com.example.Foo$Inner`).
    pub name: String,
    /// Source file the class was compiled from, if the VM reported one.
    pub source: Option<String>,
    /// Tool-generated classes never satisfy a breakpoint.
    pub generated: bool,
    /// Methods with their source line ranges.
    pub methods: Vec<MethodLine>,
}

/// A concrete place the debugger can stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// Dotted binary class name.
    pub class: String,
    /// Method name plus descriptor.
    pub method: String,
    /// Line number the VM reports for the location.
    pub vm_line: usize,
}

impl Location {
    /// Compact label for logs and gutter tooltips: `class::method:line`.
    pub fn label(&self) -> String {
        format!("{}::{}:{}", self.class, self.method, self.vm_line)
    }
}

/// What happened to one source breakpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    /// Exactly one VM location matches.
    Bound(Location),
    /// Several locations match; sorted by class, method and line.
    Ambiguous(Vec<Location>),
    /// Nothing matches yet; the reason says why.
    Pending(String),
    /// Nothing will ever match; the reason says why.
    Invalid(String),
    /// The breakpoint was disabled.
    Disabled,
}

impl Binding {
    /// Whether the breakpoint resolved to exactly one location.
    pub fn is_bound(&self) -> bool {
        matches!(self, Binding::Bound(_))
    }

    /// One-line human-readable state for tooltips and logs.
    pub fn label(&self) -> String {
        match self {
            Binding::Bound(location) => format!("bound {}", location.label()),
            Binding::Ambiguous(locations) => format!(
                "ambiguous ({})",
                locations
                    .iter()
                    .map(Location::label)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Binding::Pending(reason) => format!("pending: {reason}"),
            Binding::Invalid(reason) => format!("invalid: {reason}"),
            Binding::Disabled => "disabled".to_string(),
        }
    }
}

/// A source breakpoint and what became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    /// The request as parsed.
    pub breakpoint: SourceBreakpoint,
    /// The resolution result.
    pub binding: Binding,
}

/// One malformed input line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based line number in the input text.
    pub line: usize,
    /// What was wrong.
    pub message: String,
}

/// Parsed items plus the errors found on the way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed<T> {
    /// Everything that parsed.
    pub items: Vec<T>,
    /// Everything that did not, with its line number.
    pub errors: Vec<ParseError>,
}

impl<T> Parsed<T> {
    /// Whether every non-comment line parsed.
    pub fn is_clean(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Counts per binding state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BindingSummary {
    /// Breakpoints bound to exactly one location.
    pub bound: usize,
    /// Breakpoints with several candidate locations.
    pub ambiguous: usize,
    /// Breakpoints waiting for a class or executable line.
    pub pending: usize,
    /// Breakpoints that can never bind.
    pub invalid: usize,
    /// Disabled breakpoints.
    pub disabled: usize,
}

/// Parse a breakpoint list.
pub fn parse_breakpoints(text: &str) -> Parsed<SourceBreakpoint> {
    let mut items = Vec::new();
    let mut errors = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match parse_breakpoint(line) {
            Ok(breakpoint) => items.push(breakpoint),
            Err(message) => errors.push(ParseError { line: number, message }),
        }
    }
    Parsed { items, errors }
}

fn parse_breakpoint(line: &str) -> Result<SourceBreakpoint, String> {
    let marker = line
        .rfind(':')
        .ok_or_else(|| "expected <path>:<line>".to_string())?;
    let path = line[..marker].trim();
    if path.is_empty() {
        return Err("breakpoint path is empty".to_string());
    }
    let (value, rest) = split_digits(&line[marker + 1..]);
    let line_number = value.ok_or_else(|| "breakpoint line is not a number".to_string())?;
    if line_number == 0 {
        return Err("breakpoint line starts at 1".to_string());
    }
    let mut enabled = true;
    for flag in rest.split_whitespace() {
        match flag {
            "off" | "disabled" => enabled = false,
            other => return Err(format!("unknown breakpoint flag `{other}`")),
        }
    }
    Ok(SourceBreakpoint {
        path: strip_quotes(path).to_string(),
        line: line_number,
        enabled,
    })
}

/// Parse a VM class table.
pub fn parse_classes(text: &str) -> Parsed<VmClass> {
    let mut items: Vec<VmClass> = Vec::new();
    let mut errors = Vec::new();
    let mut current: Option<VmClass> = None;
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = directive(line, "class") {
            if let Some(done) = current.take() {
                items.push(done);
            }
            match parse_class_header(rest) {
                Ok(class) => current = Some(class),
                Err(message) => errors.push(ParseError { line: number, message }),
            }
            continue;
        }
        if let Some(rest) = directive(line, "method") {
            match &mut current {
                Some(class) => match parse_method(rest) {
                    Ok(method) => class.methods.push(method),
                    Err(message) => errors.push(ParseError { line: number, message }),
                },
                None => errors.push(ParseError {
                    line: number,
                    message: "method line before any class".to_string(),
                }),
            }
            continue;
        }
        errors.push(ParseError {
            line: number,
            message: format!("expected `class` or `method`, got `{}`", first_token(line)),
        });
    }
    if let Some(done) = current.take() {
        items.push(done);
    }
    Parsed { items, errors }
}

/// The rest of `line` when it starts with the word `keyword`.
fn directive<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(keyword)?;
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim())
    } else {
        None
    }
}

fn parse_class_header(text: &str) -> Result<VmClass, String> {
    let (name, rest) = split_token(text);
    if name.is_empty() {
        return Err("class name is missing".to_string());
    }
    let mut rest = rest.trim();
    let mut generated = false;
    if let Some(after) = rest.strip_prefix("generated") {
        if after.is_empty() || after.starts_with(char::is_whitespace) {
            generated = true;
            rest = after.trim();
        }
    }
    let source = if rest.is_empty() {
        None
    } else if let Some(path) = rest.strip_prefix("source=") {
        let path = path.trim();
        if path.is_empty() {
            return Err("source path is empty".to_string());
        }
        Some(strip_quotes(path).to_string())
    } else {
        return Err(format!(
            "expected `generated` or `source=<path>`, got `{rest}`"
        ));
    };
    Ok(VmClass {
        name: normalize_class_name(name),
        source,
        generated,
        methods: Vec::new(),
    })
}

fn parse_method(text: &str) -> Result<MethodLine, String> {
    let (signature, rest) = split_token(text);
    if signature.is_empty() {
        return Err("method signature is missing".to_string());
    }
    let (range, rest) = split_token(rest.trim());
    if range.is_empty() {
        return Err("method line range is missing".to_string());
    }
    let (first_line, last_line) = parse_range(range)?;
    let rest = rest.trim();
    let origin = if rest.is_empty() {
        None
    } else if let Some(tail) = rest.strip_prefix("from") {
        if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
            return Err(format!("expected `from <path>:<first>-<last>`, got `{rest}`"));
        }
        Some(parse_origin(tail.trim())?)
    } else {
        return Err(format!("expected `from ...`, got `{rest}`"));
    };
    Ok(MethodLine {
        method: signature.to_string(),
        first_line,
        last_line,
        origin,
    })
}

fn parse_range(text: &str) -> Result<(usize, usize), String> {
    let (start, end) = text
        .split_once('-')
        .ok_or_else(|| format!("range `{text}` is not <first>-<last>"))?;
    let start = parse_line_number(start)?;
    let end = parse_line_number(end)?;
    if end < start {
        return Err(format!("range `{text}` ends before it starts"));
    }
    Ok((start, end))
}

fn parse_origin(text: &str) -> Result<Origin, String> {
    let dash = text
        .rfind('-')
        .ok_or_else(|| format!("origin `{text}` is not <path>:<first>-<last>"))?;
    let (head, last) = (&text[..dash], &text[dash + 1..]);
    let last_line = parse_line_number(last)?;
    let (path, first_line) = split_line_marker(head)
        .ok_or_else(|| format!("origin `{text}` has no `:<line>` marker"))?;
    if path.trim().is_empty() {
        return Err("origin path is empty".to_string());
    }
    if last_line < first_line {
        return Err(format!(
            "origin range `{first_line}-{last_line}` ends before it starts"
        ));
    }
    Ok(Origin {
        path: strip_quotes(path.trim()).to_string(),
        first_line,
        last_line,
    })
}

/// Split `text` at the last `:` whose tail is all digits.
fn split_line_marker(text: &str) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    for index in (0..bytes.len()).rev() {
        if bytes[index] == b':' {
            let tail = &text[index + 1..];
            if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
                return tail.parse::<usize>().ok().map(|value| (&text[..index], value));
            }
        }
    }
    None
}

fn parse_line_number(text: &str) -> Result<usize, String> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("`{text}` is not a line number"));
    }
    match text.parse::<usize>() {
        Ok(0) => Err("line numbers start at 1".to_string()),
        Ok(value) => Ok(value),
        Err(_) => Err(format!("line number `{text}` is out of range")),
    }
}

/// A leading run of ASCII digits and the text after it.
fn split_digits(text: &str) -> (Option<usize>, &str) {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return (None, text);
    }
    (text[..digits].parse::<usize>().ok(), &text[digits..])
}

fn first_token(text: &str) -> &str {
    text.split_whitespace().next().unwrap_or("")
}

/// Split off the first whitespace-delimited token.
fn split_token(text: &str) -> (&str, &str) {
    let text = text.trim();
    match text.find(char::is_whitespace) {
        Some(index) => (&text[..index], &text[index..]),
        None => (text, ""),
    }
}

fn strip_quotes(text: &str) -> &str {
    let text = text.trim();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        &text[1..text.len() - 1]
    } else {
        text
    }
}

/// Normalize a JVM or binary class name to dotted binary form.
pub fn normalize_class_name(name: &str) -> String {
    name.trim().replace('/', ".")
}

/// Whether two source paths refer to the same file.
///
/// Separators are unified, `./` prefixes and trailing slashes dropped, and
/// comparison is case-insensitive (Windows-first). One path may be a
/// `/`-delimited suffix of the other so absolute editor paths match
/// project-relative class sources. Empty paths never match.
pub fn paths_match(a: &str, b: &str) -> bool {
    let a = path_key(a);
    let b = path_key(b);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || a.ends_with(&format!("/{b}")) || b.ends_with(&format!("/{a}"))
}

fn path_key(path: &str) -> String {
    let mut key = strip_quotes(path).replace('\\', "/");
    while key.starts_with("./") {
        key.drain(..2);
    }
    while key.ends_with('/') {
        key.pop();
    }
    key.to_lowercase()
}

/// Resolve one breakpoint against the loaded classes.
pub fn bind_one(breakpoint: &SourceBreakpoint, classes: &[VmClass]) -> Binding {
    if !breakpoint.enabled {
        return Binding::Disabled;
    }
    if breakpoint.line == 0 {
        return Binding::Invalid("line 0 has no location".to_string());
    }
    let mut candidates: Vec<Location> = Vec::new();
    let mut saw_path_match = false;
    let mut saw_generated = false;
    for class in classes {
        let direct = class
            .source
            .as_deref()
            .map_or(false, |source| paths_match(source, &breakpoint.path));
        if direct {
            saw_path_match = true;
        }
        for method in &class.methods {
            let mut vm_line = None;
            if direct && method.first_line <= breakpoint.line && breakpoint.line <= method.last_line
            {
                vm_line = Some(breakpoint.line);
            } else if let Some(origin) = &method.origin {
                if paths_match(&origin.path, &breakpoint.path) {
                    saw_path_match = true;
                    if origin.first_line <= breakpoint.line && breakpoint.line <= origin.last_line
                    {
                        let offset = breakpoint.line - origin.first_line;
                        if offset <= method.last_line.saturating_sub(method.first_line) {
                            vm_line = Some(method.first_line + offset);
                        }
                    }
                }
            }
            if let Some(vm_line) = vm_line {
                if class.generated {
                    saw_generated = true;
                } else {
                    candidates.push(Location {
                        class: class.name.clone(),
                        method: method.method.clone(),
                        vm_line,
                    });
                }
            }
        }
    }
    candidates.sort_by(|left, right| {
        left.class
            .cmp(&right.class)
            .then(left.method.cmp(&right.method))
            .then(left.vm_line.cmp(&right.vm_line))
    });
    candidates.dedup();
    match candidates.len() {
        0 if saw_generated => {
            Binding::Invalid("only generated classes contain this line".to_string())
        }
        0 if saw_path_match => Binding::Pending(format!(
            "no executable code at line {}",
            breakpoint.line
        )),
        0 => Binding::Pending("class not loaded".to_string()),
        1 => Binding::Bound(candidates.remove(0)),
        _ => Binding::Ambiguous(candidates),
    }
}

/// Resolve every breakpoint, keeping input order.
pub fn bind(breakpoints: &[SourceBreakpoint], classes: &[VmClass]) -> Vec<Bound> {
    breakpoints
        .iter()
        .map(|breakpoint| Bound {
            breakpoint: breakpoint.clone(),
            binding: bind_one(breakpoint, classes),
        })
        .collect()
}

/// Count the states in a binding list.
pub fn summarize(bindings: &[Bound]) -> BindingSummary {
    let mut summary = BindingSummary::default();
    for bound in bindings {
        match &bound.binding {
            Binding::Bound(_) => summary.bound += 1,
            Binding::Ambiguous(_) => summary.ambiguous += 1,
            Binding::Pending(_) => summary.pending += 1,
            Binding::Invalid(_) => summary.invalid += 1,
            Binding::Disabled => summary.disabled += 1,
        }
    }
    summary
}

/// One-line counts, ready for a status bar.
pub fn summary(bindings: &[Bound]) -> String {
    let counts = summarize(bindings);
    format!(
        "{} bound, {} ambiguous, {} pending, {} invalid, {} disabled",
        counts.bound, counts.ambiguous, counts.pending, counts.invalid, counts.disabled
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn breakpoint(path: &str, line: usize) -> SourceBreakpoint {
        SourceBreakpoint {
            path: path.to_string(),
            line,
            enabled: true,
        }
    }

    fn class(name: &str, source: &str, methods: &[(&str, usize, usize)]) -> VmClass {
        VmClass {
            name: name.to_string(),
            source: Some(source.to_string()),
            generated: false,
            methods: methods
                .iter()
                .map(|(method, first, last)| MethodLine {
                    method: method.to_string(),
                    first_line: *first,
                    last_line: *last,
                    origin: None,
                })
                .collect(),
        }
    }

    const CLASS_TABLE: &str = "\
# Loaded classes for the login demo
class com.example.LoginViewModel source=app/src/main/java/com/example/LoginViewModel.kt
  method onLogin(Ljava/lang/String;)V 40-90
  method reset()V 92-100
class com/example/LoginViewModel$Factory source=app/src/main/java/com/example/LoginViewModel.kt
  method create()Lcom/example/LoginViewModel; 10-20
class com.example.R generated source=app/build/generated/R.java
  method <clinit>()V 1-4
class com.example.CallerKt source=app/src/main/kotlin/Caller.kt
  method caller()V 100-120 from app/src/main/kotlin/Inline.kt:10-30
";

    // ----- breakpoint parsing -----

    #[test]
    fn parses_breakpoints_with_comments_and_blanks() {
        let parsed = parse_breakpoints(
            "# login\n\napp/src/main/java/com/example/LoginViewModel.kt:55\n   \n",
        );
        assert!(parsed.is_clean());
        assert_eq!(
            parsed.items,
            vec![breakpoint("app/src/main/java/com/example/LoginViewModel.kt", 55)]
        );
    }

    #[test]
    fn keeps_windows_drive_colons_and_spaces_in_paths() {
        let parsed = parse_breakpoints(r"C:\Work\my demo\Main.kt:12");
        assert!(parsed.is_clean());
        assert_eq!(parsed.items[0].path, r"C:\Work\my demo\Main.kt");
        assert_eq!(parsed.items[0].line, 12);
    }

    #[test]
    fn parses_disabled_flags() {
        let parsed = parse_breakpoints("Main.kt:12 off\nUtil.kt:3 disabled\n");
        assert!(parsed.is_clean());
        assert!(!parsed.items[0].enabled);
        assert!(!parsed.items[1].enabled);
    }

    #[test]
    fn strips_quotes_around_breakpoint_paths() {
        let parsed = parse_breakpoints("\"C:\\Work\\demo\\Main.kt\":7");
        assert!(parsed.is_clean());
        assert_eq!(parsed.items[0].path, r"C:\Work\demo\Main.kt");
    }

    #[test]
    fn rejects_missing_line_marker() {
        let parsed = parse_breakpoints("Main.kt\n");
        assert!(parsed.items.is_empty());
        assert_eq!(parsed.errors.len(), 1);
        assert_eq!(parsed.errors[0].line, 1);
        assert!(parsed.errors[0].message.contains("<path>:<line>"));
    }

    #[test]
    fn rejects_non_numeric_line() {
        let parsed = parse_breakpoints("Main.kt:abc");
        assert!(parsed.items.is_empty());
        assert_eq!(parsed.errors.len(), 1);
    }

    #[test]
    fn rejects_line_zero() {
        let parsed = parse_breakpoints("Main.kt:0");
        assert!(parsed.items.is_empty());
        assert!(parsed.errors[0].message.contains("starts at 1"));
    }

    #[test]
    fn rejects_unknown_flags() {
        let parsed = parse_breakpoints("Main.kt:5 paused");
        assert!(parsed.items.is_empty());
        assert!(parsed.errors[0].message.contains("paused"));
    }

    #[test]
    fn rejects_overflowing_line_numbers() {
        let parsed = parse_breakpoints("Main.kt:999999999999999999999999999999");
        assert!(parsed.items.is_empty());
        assert_eq!(parsed.errors.len(), 1);
    }

    #[test]
    fn empty_breakpoint_list_is_clean() {
        let parsed = parse_breakpoints("");
        assert!(parsed.is_clean());
        assert!(parsed.items.is_empty());
    }

    // ----- class table parsing -----

    #[test]
    fn parses_classes_and_methods() {
        let parsed = parse_classes(CLASS_TABLE);
        assert!(parsed.is_clean(), "{:?}", parsed.errors);
        assert_eq!(parsed.items.len(), 4);
        assert_eq!(parsed.items[0].name, "com.example.LoginViewModel");
        assert_eq!(parsed.items[0].methods.len(), 2);
        assert_eq!(
            parsed.items[0].methods[0].method,
            "onLogin(Ljava/lang/String;)V"
        );
        assert_eq!(parsed.items[0].methods[0].first_line, 40);
        assert_eq!(parsed.items[0].methods[0].last_line, 90);
    }

    #[test]
    fn normalizes_slash_class_names() {
        let parsed = parse_classes("class com/example/Foo$Inner source=A.kt\n");
        assert!(parsed.is_clean());
        assert_eq!(parsed.items[0].name, "com.example.Foo$Inner");
    }

    #[test]
    fn parses_generated_classes() {
        let parsed = parse_classes("class com.example.R generated source=R.java\n");
        assert!(parsed.is_clean());
        assert!(parsed.items[0].generated);
        assert_eq!(parsed.items[0].source.as_deref(), Some("R.java"));
    }

    #[test]
    fn parses_inline_origin_with_spaces_and_dashes() {
        let parsed = parse_classes(
            "class X source=Caller.kt\n  method caller()V 100-120 from C:\\my src\\inline-util.kt:10-30\n",
        );
        assert!(parsed.is_clean(), "{:?}", parsed.errors);
        let origin = parsed.items[0].methods[0].origin.as_ref().unwrap();
        assert_eq!(origin.path, r"C:\my src\inline-util.kt");
        assert_eq!(origin.first_line, 10);
        assert_eq!(origin.last_line, 30);
    }

    #[test]
    fn class_without_source_is_allowed() {
        let parsed = parse_classes("class com.example.Synthetic\n  method run()V 1-5\n");
        assert!(parsed.is_clean());
        assert_eq!(parsed.items[0].source, None);
    }

    #[test]
    fn quoted_source_paths_are_unwrapped() {
        let parsed = parse_classes("class X source=\"C:\\my src\\Main.kt\"\n");
        assert!(parsed.is_clean());
        assert_eq!(parsed.items[0].source.as_deref(), Some(r"C:\my src\Main.kt"));
    }

    #[test]
    fn method_before_class_is_an_error() {
        let parsed = parse_classes("method run()V 1-5\n");
        assert!(parsed.items.is_empty());
        assert_eq!(parsed.errors.len(), 1);
        assert!(parsed.errors[0].message.contains("before any class"));
    }

    #[test]
    fn reversed_range_is_an_error() {
        let parsed = parse_classes("class X source=X.kt\n  method run()V 20-10\n");
        assert_eq!(parsed.items.len(), 1);
        assert!(parsed.items[0].methods.is_empty());
        assert_eq!(parsed.errors.len(), 1);
        assert!(parsed.errors[0].message.contains("ends before it starts"));
    }

    #[test]
    fn non_numeric_range_is_an_error() {
        let parsed = parse_classes("class X\n  method run()V a-b\n");
        assert_eq!(parsed.errors.len(), 1);
    }

    #[test]
    fn unknown_directive_is_an_error() {
        let parsed = parse_classes("field x I\n");
        assert_eq!(parsed.errors.len(), 1);
        assert!(parsed.errors[0].message.contains("expected `class` or `method`"));
    }

    #[test]
    fn class_named_like_a_keyword_still_parses_as_one_word() {
        let parsed = parse_classes("classX source=X.kt\n");
        assert!(parsed.items.is_empty());
        assert_eq!(parsed.errors.len(), 1);
    }

    #[test]
    fn empty_class_table_is_clean() {
        let parsed = parse_classes("");
        assert!(parsed.is_clean());
        assert!(parsed.items.is_empty());
    }

    // ----- path matching -----

    #[test]
    fn matches_relative_against_absolute_paths() {
        assert!(paths_match(
            r"C:\Work\demo\app\src\main\java\com\example\LoginViewModel.kt",
            "app/src/main/java/com/example/LoginViewModel.kt"
        ));
    }

    #[test]
    fn path_matching_is_case_insensitive_and_separator_agnostic() {
        assert!(paths_match(r"C:\WORK\Demo\Main.KT", "c:/work/demo/main.kt"));
    }

    #[test]
    fn path_suffix_must_end_on_a_segment_boundary() {
        assert!(!paths_match("src/FooBar.kt", "Bar.kt"));
    }

    #[test]
    fn empty_paths_never_match() {
        assert!(!paths_match("", "Main.kt"));
        assert!(!paths_match("", ""));
    }

    // ----- binding -----

    fn classes() -> Vec<VmClass> {
        let parsed = parse_classes(CLASS_TABLE);
        assert!(parsed.is_clean());
        parsed.items
    }

    #[test]
    fn binds_a_direct_source_line() {
        let binding = bind_one(
            &breakpoint("app/src/main/java/com/example/LoginViewModel.kt", 55),
            &classes(),
        );
        assert_eq!(
            binding,
            Binding::Bound(Location {
                class: "com.example.LoginViewModel".to_string(),
                method: "onLogin(Ljava/lang/String;)V".to_string(),
                vm_line: 55,
            })
        );
    }

    #[test]
    fn binds_an_absolute_path_by_suffix() {
        let binding = bind_one(
            &breakpoint(
                r"C:\Work\demo\app\src\main\java\com\example\LoginViewModel.kt",
                15,
            ),
            &classes(),
        );
        assert_eq!(
            binding,
            Binding::Bound(Location {
                class: "com.example.LoginViewModel$Factory".to_string(),
                method: "create()Lcom/example/LoginViewModel;".to_string(),
                vm_line: 15,
            })
        );
    }

    #[test]
    fn line_outside_every_method_is_pending() {
        let binding = bind_one(
            &breakpoint("app/src/main/java/com/example/LoginViewModel.kt", 91),
            &classes(),
        );
        assert_eq!(
            binding,
            Binding::Pending("no executable code at line 91".to_string())
        );
    }

    #[test]
    fn unknown_source_is_pending_on_class_load() {
        let binding = bind_one(&breakpoint("Unknown.kt", 5), &classes());
        assert_eq!(binding, Binding::Pending("class not loaded".to_string()));
    }

    #[test]
    fn generated_only_source_is_invalid() {
        let binding = bind_one(&breakpoint("app/build/generated/R.java", 2), &classes());
        assert_eq!(
            binding,
            Binding::Invalid("only generated classes contain this line".to_string())
        );
    }

    #[test]
    fn generated_candidates_are_dropped_when_a_real_one_exists() {
        let loaded = vec![
            VmClass {
                name: "com.example.Fake".to_string(),
                source: Some("Foo.kt".to_string()),
                generated: true,
                methods: vec![MethodLine {
                    method: "fake()V".to_string(),
                    first_line: 1,
                    last_line: 10,
                    origin: None,
                }],
            },
            class("com.example.Real", "Foo.kt", &[("real()V", 1, 10)]),
        ];
        let binding = bind_one(&breakpoint("Foo.kt", 5), &loaded);
        assert_eq!(
            binding,
            Binding::Bound(Location {
                class: "com.example.Real".to_string(),
                method: "real()V".to_string(),
                vm_line: 5,
            })
        );
    }

    #[test]
    fn inline_breakpoint_maps_into_the_loaded_class() {
        let binding = bind_one(
            &breakpoint("app/src/main/kotlin/Inline.kt", 15),
            &classes(),
        );
        assert_eq!(
            binding,
            Binding::Bound(Location {
                class: "com.example.CallerKt".to_string(),
                method: "caller()V".to_string(),
                vm_line: 105,
            })
        );
    }

    #[test]
    fn inline_line_past_the_method_range_is_pending() {
        let loaded = vec![VmClass {
            name: "com.example.CallerKt".to_string(),
            source: Some("Caller.kt".to_string()),
            generated: false,
            methods: vec![MethodLine {
                method: "caller()V".to_string(),
                first_line: 100,
                last_line: 105,
                origin: Some(Origin {
                    path: "Inline.kt".to_string(),
                    first_line: 10,
                    last_line: 40,
                }),
            }],
        }];
        let binding = bind_one(&breakpoint("Inline.kt", 30), &loaded);
        assert_eq!(
            binding,
            Binding::Pending("no executable code at line 30".to_string())
        );
    }

    #[test]
    fn two_classes_in_one_file_are_ambiguous_and_sorted() {
        let loaded = vec![
            class("com.example.Beta", "Same.kt", &[("run()V", 1, 10)]),
            class("com.example.Alpha", "Same.kt", &[("run()V", 1, 10)]),
        ];
        let binding = bind_one(&breakpoint("Same.kt", 5), &loaded);
        match binding {
            Binding::Ambiguous(locations) => {
                assert_eq!(locations.len(), 2);
                assert_eq!(locations[0].class, "com.example.Alpha");
                assert_eq!(locations[1].class, "com.example.Beta");
            }
            other => panic!("expected ambiguity, got {other:?}"),
        }
    }

    #[test]
    fn two_overloads_on_one_line_are_ambiguous() {
        let loaded = vec![class(
            "com.example.Foo",
            "Foo.kt",
            &[("run()V", 1, 10), ("run(I)V", 5, 15)],
        )];
        let binding = bind_one(&breakpoint("Foo.kt", 7), &loaded);
        assert!(matches!(binding, Binding::Ambiguous(ref locations) if locations.len() == 2));
    }

    #[test]
    fn disabled_breakpoints_are_not_bound() {
        let mut request = breakpoint("app/src/main/java/com/example/LoginViewModel.kt", 55);
        request.enabled = false;
        assert_eq!(bind_one(&request, &classes()), Binding::Disabled);
    }

    #[test]
    fn line_zero_is_invalid() {
        assert_eq!(
            bind_one(&breakpoint("Foo.kt", 0), &classes()),
            Binding::Invalid("line 0 has no location".to_string())
        );
    }

    #[test]
    fn bind_keeps_order_and_every_request() {
        let requests = vec![
            breakpoint("app/src/main/java/com/example/LoginViewModel.kt", 55),
            breakpoint("Unknown.kt", 1),
            breakpoint("app/src/main/java/com/example/LoginViewModel.kt", 95),
        ];
        let bound = bind(&requests, &classes());
        assert_eq!(bound.len(), 3);
        assert_eq!(bound[0].breakpoint, requests[0]);
        assert!(bound[0].binding.is_bound());
        assert!(matches!(bound[1].binding, Binding::Pending(_)));
        assert!(bound[2].binding.is_bound());
    }

    #[test]
    fn summary_counts_every_state() {
        let requests = vec![
            breakpoint("app/src/main/java/com/example/LoginViewModel.kt", 55),
            breakpoint("Unknown.kt", 1),
            breakpoint("app/build/generated/R.java", 2),
        ];
        let mut bound = bind(&requests, &classes());
        let mut off = breakpoint("Off.kt", 1);
        off.enabled = false;
        bound.push(Bound {
            breakpoint: off,
            binding: Binding::Disabled,
        });
        bound.push(Bound {
            breakpoint: breakpoint("Same.kt", 1),
            binding: Binding::Ambiguous(vec![
                Location {
                    class: "com.example.A".to_string(),
                    method: "a()V".to_string(),
                    vm_line: 1,
                },
                Location {
                    class: "com.example.B".to_string(),
                    method: "b()V".to_string(),
                    vm_line: 1,
                },
            ]),
        });
        let counts = summarize(&bound);
        assert_eq!(
            counts,
            BindingSummary {
                bound: 1,
                ambiguous: 1,
                pending: 1,
                invalid: 1,
                disabled: 1,
            }
        );
        assert_eq!(
            summary(&bound),
            "1 bound, 1 ambiguous, 1 pending, 1 invalid, 1 disabled"
        );
    }

    #[test]
    fn binding_labels_are_readable() {
        let bound = Binding::Bound(Location {
            class: "com.example.Foo".to_string(),
            method: "run()V".to_string(),
            vm_line: 7,
        });
        assert_eq!(bound.label(), "bound com.example.Foo::run()V:7");
        assert_eq!(Binding::Disabled.label(), "disabled");
        assert_eq!(
            Binding::Pending("class not loaded".to_string()).label(),
            "pending: class not loaded"
        );
    }

    #[test]
    fn garbage_input_never_panics() {
        for text in [
            "\u{2603}\n: : :\nclass\nmethod\n-\nclass X source=\n  method ()V -5-3\n",
            "class A source=A.kt\n  method m()V 1-2 from :-\n",
            "::::\n0-\n999999999999999999999999999999999999\n",
        ] {
            let breakpoints = parse_breakpoints(text);
            let classes = parse_classes(text);
            let _ = bind(&breakpoints.items, &classes.items);
            let _ = summary(&bind(&breakpoints.items, &classes.items));
        }
    }
}
