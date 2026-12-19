//! Compose compiler metrics report (catalog RS-550).
//!
//! When a project enables the Compose compiler's metrics flags, the compiler
//! writes a set of report files next to the build output:
//!
//! * `<module>-module.json` - aggregate counts (how many composables are
//!   skippable, restartable or readonly) plus the module name and package.
//! * `<module>-classes.txt` - one block per class with the stability the
//!   compiler inferred for the class and for each of its properties.
//! * `<module>-composables.txt` - one entry per composable function with its
//!   `restartable` / `skippable` / `readonly` flags, the composable scheme and
//!   the stability of every parameter.
//!
//! This module parses those three files and answers the acceptance question
//! for RS-550: locate the stability classification for one type
//! ([`Report::stability_of`]). It is a pure text model - no compiler, no Gradle
//! and no UI. Malformed input never panics: the text parsers keep what they
//! understand and skip the rest, and the JSON parser returns a
//! [`MetricsError`] carrying the offending line and column.
//!
//! # Report shapes
//!
//! `classes.txt`:
//!
//! ```text
//! stable class com.example.Button {
//!   stable val label: String
//!   unstable val onClick: () -> Unit
//!   <runtime stability> = Stable
//! }
//! ```
//!
//! `composables.txt`:
//!
//! ```text
//! restartable skippable scheme("[androidx.compose.ui.UiComposable]") fun Greeting(
//!   stable name: String,
//!   unstable colors: List<Color>
//! )
//! ```
//!
//! The parsers are heuristics over text, not a compiler front end: they
//! recognise the shapes above and ignore everything else.

use std::fmt;

/// Maximum JSON nesting accepted by the report reader.
///
/// A malformed file must never overflow the stack, so nesting deeper than this
/// is rejected as an error instead of recursing further.
const MAX_JSON_DEPTH: usize = 64;

/// The stability classification the Compose compiler assigns to a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stability {
    /// Immutable and comparable: the Compose runtime can skip it.
    Stable,
    /// Mutable or weakly comparable: the runtime must recompose on change.
    Unstable,
    /// Depends on type arguments and is decided at the call site.
    Runtime,
    /// The report listed the entry without a usable classification.
    Unknown,
}

impl Stability {
    /// Parse a classification as the report spells it.
    ///
    /// Matching is case-insensitive and prefix based, so `Stable`, `stable`,
    /// `Unstable`, `Runtime(T)` and `Runtime` all resolve. Anything else is
    /// [`Stability::Unknown`].
    pub fn parse(text: &str) -> Stability {
        let lowered = text.trim().to_ascii_lowercase();
        if lowered.starts_with("runtime") {
            Stability::Runtime
        } else if lowered.starts_with("unstable") {
            Stability::Unstable
        } else if lowered.starts_with("stable") {
            Stability::Stable
        } else {
            Stability::Unknown
        }
    }

    /// The classification as a short human-readable label.
    pub fn label(self) -> &'static str {
        match self {
            Stability::Stable => "stable",
            Stability::Unstable => "unstable",
            Stability::Runtime => "runtime",
            Stability::Unknown => "unknown",
        }
    }

    /// Whether the runtime can treat the type as stable.
    ///
    /// `Runtime` is deliberately not stable: whether it is depends on type
    /// arguments this model does not resolve.
    pub fn is_stable(self) -> bool {
        self == Stability::Stable
    }
}

impl fmt::Display for Stability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// A syntax or shape error in a report file.
///
/// Positions are 1-based; `line` and `column` point at the first byte the
/// parser could not accept. The message never includes the input itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricsError {
    /// 1-based line of the offending input.
    pub line: usize,
    /// 1-based column (in characters) of the offending input.
    pub column: usize,
    /// What went wrong.
    pub message: String,
}

impl MetricsError {
    /// Build an error for a byte offset into `text`.
    ///
    /// Offsets past the end are clamped and offsets inside a multi-byte
    /// character are moved back to its start, so the position is always
    /// meaningful.
    pub fn at(text: &str, offset: usize, message: impl Into<String>) -> MetricsError {
        let mut offset = offset.min(text.len());
        while offset > 0 && !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let before = &text[..offset];
        let line = before.matches('\n').count() + 1;
        let column = before
            .rsplit('\n')
            .next()
            .map(|line| line.chars().count())
            .unwrap_or(0)
            + 1;
        MetricsError {
            line,
            column,
            message: message.into(),
        }
    }
}

impl fmt::Display for MetricsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "line {}, column {}: {}",
            self.line, self.column, self.message
        )
    }
}

impl std::error::Error for MetricsError {}

/// Aggregate counts from `<module>-module.json`.
///
/// Missing fields default to zero and unknown fields are ignored, because the
/// report gains counters between Compose compiler versions. Two reports can be
/// told apart by [`ModuleMetrics::module`] and [`ModuleMetrics::package`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModuleMetrics {
    /// `module.name` from the report, or empty when absent.
    pub module: String,
    /// `module.package` from the report, or empty when absent.
    pub package: String,
    /// Composables the compiler proved skippable.
    pub skippable_composables: u64,
    /// Composables that can restart without recomposing the parent.
    pub restartable_composables: u64,
    /// Composables that only read state.
    pub readonly_composables: u64,
    /// All composable functions in the module.
    pub total_composables: u64,
    /// All IR functions in the module.
    pub total_ir_functions: u64,
    /// Recomposition groups emitted by the compiler.
    pub groups: u64,
}

impl ModuleMetrics {
    /// Parse a `module.json` document.
    ///
    /// The document must be a JSON object. Known counters must be non-negative
    /// integers when present; `module` must be an object with string `name` and
    /// `package` fields (other shapes are ignored).
    pub fn parse(json: &str) -> Result<ModuleMetrics, MetricsError> {
        let document = Reader::new(json).parse_document()?;
        let JsonKind::Object(fields) = &document.kind else {
            return Err(MetricsError::at(
                json,
                document.start,
                "module metrics must be a JSON object",
            ));
        };

        let mut metrics = ModuleMetrics::default();
        for (key, value) in fields {
            match key.as_str() {
                "module" => {
                    if let JsonKind::Object(identity) = &value.kind {
                        for (name, field) in identity {
                            match name.as_str() {
                                "name" => {
                                    if let JsonKind::String(text) = &field.kind {
                                        metrics.module = text.clone();
                                    }
                                }
                                "package" => {
                                    if let JsonKind::String(text) = &field.kind {
                                        metrics.package = text.clone();
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                "skippableComposables" => {
                    metrics.skippable_composables = count(json, value, key)?;
                }
                "restartableComposables" => {
                    metrics.restartable_composables = count(json, value, key)?;
                }
                "readonlyComposables" => {
                    metrics.readonly_composables = count(json, value, key)?;
                }
                "totalComposables" => {
                    metrics.total_composables = count(json, value, key)?;
                }
                "totalIrFunctions" => {
                    metrics.total_ir_functions = count(json, value, key)?;
                }
                "groups" => {
                    metrics.groups = count(json, value, key)?;
                }
                _ => {}
            }
        }
        Ok(metrics)
    }

    /// Fraction of composables that are skippable, or `None` when the report
    /// does not carry a total.
    pub fn skippable_ratio(&self) -> Option<f64> {
        if self.total_composables == 0 {
            None
        } else {
            Some(self.skippable_composables as f64 / self.total_composables as f64)
        }
    }

    /// Fraction of composables that are restartable, or `None` when the report
    /// does not carry a total.
    pub fn restartable_ratio(&self) -> Option<f64> {
        if self.total_composables == 0 {
            None
        } else {
            Some(self.restartable_composables as f64 / self.total_composables as f64)
        }
    }
}

/// One property listed inside a class block of `classes.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberMetrics {
    /// Property name as declared.
    pub name: String,
    /// Declared type, kept raw (generics included).
    pub type_name: String,
    /// Stability the compiler inferred for the property.
    pub stability: Stability,
    /// True for `var`, false for `val`.
    pub mutable: bool,
}

/// One class block from `classes.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMetrics {
    /// Fully qualified class name, without type parameters.
    pub name: String,
    /// Stability written before `class`, or `Unknown` when absent.
    pub declared_stability: Stability,
    /// `<runtime stability> = ...` value, when the block declares one.
    pub runtime_stability: Option<Stability>,
    /// Properties in source order.
    pub members: Vec<MemberMetrics>,
}

impl ClassMetrics {
    /// The classification to report: the runtime value when it is usable,
    /// otherwise the declared one.
    pub fn stability(&self) -> Stability {
        match self.runtime_stability {
            Some(Stability::Unknown) | None => self.declared_stability,
            Some(stability) => stability,
        }
    }

    /// Properties that are not stable, in source order.
    pub fn unstable_members(&self) -> Vec<&MemberMetrics> {
        self.members
            .iter()
            .filter(|member| !member.stability.is_stable())
            .collect()
    }
}

/// One parameter of a composable entry in `composables.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamMetrics {
    /// Parameter name, without a `vararg` modifier.
    pub name: String,
    /// Declared type, kept raw.
    pub type_name: String,
    /// Stability prefix from the report, or `Unknown` when none was written.
    pub stability: Stability,
    /// Default expression, kept raw, when the parameter has one.
    pub default_value: Option<String>,
}

/// One composable function from `composables.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposableMetrics {
    /// Function name as written, including a receiver such as `RowScope.Item`.
    pub name: String,
    /// The compiler marked the composable restartable.
    pub restartable: bool,
    /// The compiler marked the composable skippable.
    pub skippable: bool,
    /// The compiler marked the composable readonly.
    pub readonly: bool,
    /// `scheme("...")` value, e.g. `[androidx.compose.ui.UiComposable]`.
    pub scheme: Option<String>,
    /// Parameters in declaration order.
    pub params: Vec<ParamMetrics>,
}

impl ComposableMetrics {
    /// Parameters whose stability is explicitly unstable.
    pub fn unstable_parameters(&self) -> Vec<&ParamMetrics> {
        self.params
            .iter()
            .filter(|param| param.stability == Stability::Unstable)
            .collect()
    }
}

/// Counts over a whole [`Report`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Summary {
    /// Class blocks parsed.
    pub classes: usize,
    /// Classes whose effective stability is stable.
    pub stable_classes: usize,
    /// Classes whose effective stability is unstable.
    pub unstable_classes: usize,
    /// Classes whose effective stability depends on type arguments.
    pub runtime_classes: usize,
    /// Composable entries parsed.
    pub composables: usize,
    /// Composables flagged skippable.
    pub skippable_composables: usize,
    /// Composables flagged restartable.
    pub restartable_composables: usize,
    /// Parameters explicitly marked unstable.
    pub unstable_parameters: usize,
}

impl fmt::Display for Summary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} classes ({} stable, {} unstable, {} runtime), {} composables ({} skippable, {} restartable), {} unstable parameters",
            self.classes,
            self.stable_classes,
            self.unstable_classes,
            self.runtime_classes,
            self.composables,
            self.skippable_composables,
            self.restartable_composables,
            self.unstable_parameters
        )
    }
}

/// The three report files of one module, parsed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// `module.json`, when the caller supplied it.
    pub module: Option<ModuleMetrics>,
    /// Class blocks from `classes.txt`.
    pub classes: Vec<ClassMetrics>,
    /// Composable entries from `composables.txt`.
    pub composables: Vec<ComposableMetrics>,
}

impl Report {
    /// Parse the report files of one module.
    ///
    /// `module_json` is optional because the text reports are useful on their
    /// own; when it is present it must parse. The text parsers never fail.
    pub fn parse(
        module_json: Option<&str>,
        classes: &str,
        composables: &str,
    ) -> Result<Report, MetricsError> {
        Ok(Report {
            module: match module_json {
                Some(json) => Some(ModuleMetrics::parse(json)?),
                None => None,
            },
            classes: parse_classes(classes),
            composables: parse_composables(composables),
        })
    }

    /// The first class entry whose name matches `type_name`.
    ///
    /// Exact names win; otherwise a qualified suffix (`.Button`) or the simple
    /// name is accepted. Generic arguments and a trailing `?` are stripped from
    /// the query first, so `MutableList<Int>` looks up `MutableList`.
    pub fn class(&self, type_name: &str) -> Option<&ClassMetrics> {
        let query = normalize_type(type_name);
        if query.is_empty() {
            return None;
        }
        self.classes
            .iter()
            .find(|class| class.name == query)
            .or_else(|| {
                let suffix = format!(".{query}");
                self.classes
                    .iter()
                    .find(|class| class.name.ends_with(&suffix))
            })
    }

    /// Locate the stability classification for one type (the RS-550
    /// acceptance check).
    ///
    /// The exact class name is preferred, then a qualified suffix, then the
    /// simple name. When several distinct classes share the requested simple
    /// name and disagree about stability, the result is ambiguous and `None`
    /// is returned rather than an arbitrary guess.
    pub fn stability_of(&self, type_name: &str) -> Option<Stability> {
        let query = normalize_type(type_name);
        if query.is_empty() {
            return None;
        }

        let exact: Vec<&ClassMetrics> = self
            .classes
            .iter()
            .filter(|class| class.name == query)
            .collect();
        if let Some(stability) = agreed_stability(&exact) {
            return Some(stability);
        }

        let suffix = format!(".{query}");
        let qualified: Vec<&ClassMetrics> = self
            .classes
            .iter()
            .filter(|class| class.name.ends_with(&suffix))
            .collect();
        if !qualified.is_empty() {
            return agreed_stability(&qualified);
        }

        let simple: Vec<&ClassMetrics> = self
            .classes
            .iter()
            .filter(|class| simple_name(&class.name) == query)
            .collect();
        agreed_stability(&simple)
    }

    /// The first composable entry with exactly this name.
    pub fn composable(&self, name: &str) -> Option<&ComposableMetrics> {
        self.composables
            .iter()
            .find(|composable| composable.name == name)
    }

    /// Classes whose effective stability is not stable.
    pub fn unstable_types(&self) -> Vec<&ClassMetrics> {
        self.classes
            .iter()
            .filter(|class| !class.stability().is_stable())
            .collect()
    }

    /// Composables with at least one explicitly unstable parameter.
    pub fn composables_with_unstable_parameters(&self) -> Vec<&ComposableMetrics> {
        self.composables
            .iter()
            .filter(|composable| !composable.unstable_parameters().is_empty())
            .collect()
    }

    /// Aggregate the parsed entries into counts.
    pub fn summary(&self) -> Summary {
        let mut summary = Summary::default();
        for class in &self.classes {
            summary.classes += 1;
            match class.stability() {
                Stability::Stable => summary.stable_classes += 1,
                Stability::Unstable => summary.unstable_classes += 1,
                Stability::Runtime => summary.runtime_classes += 1,
                Stability::Unknown => {}
            }
        }
        for composable in &self.composables {
            summary.composables += 1;
            if composable.skippable {
                summary.skippable_composables += 1;
            }
            if composable.restartable {
                summary.restartable_composables += 1;
            }
            summary.unstable_parameters += composable
                .params
                .iter()
                .filter(|param| param.stability == Stability::Unstable)
                .count();
        }
        summary
    }
}

/// Parse a `classes.txt` report.
///
/// Each `[stable|unstable] class <name> {` line opens a block, `<runtime
/// stability> = ...` sets the runtime classification, and `[stable|unstable]
/// val|var <name>: <type>` lines add properties. Unrecognised lines are
/// ignored, a block left open at end of input is kept, and a new class header
/// closes the previous block so a missing brace loses nothing.
pub fn parse_classes(text: &str) -> Vec<ClassMetrics> {
    let mut classes: Vec<ClassMetrics> = Vec::new();
    let mut current: Option<(ClassMetrics, usize)> = None;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if current.is_some() {
            // A new header while a block is still open means the previous
            // block lost its closing brace; keep what was parsed.
            if class_header(trimmed).is_some() {
                let (class, _) = current.take().expect("checked above");
                classes.push(class);
            } else {
                let (class, depth) = current.as_mut().expect("checked above");
                if trimmed.starts_with("<runtime stability>") {
                    if let Some((_, value)) = trimmed.split_once('=') {
                        class.runtime_stability = Some(Stability::parse(value));
                    }
                } else if let Some(member) = member_line(trimmed) {
                    class.members.push(member);
                }
                let next = (*depth as i64 + brace_depth(trimmed)).max(0) as usize;
                *depth = next;
                if next == 0 {
                    let (class, _) = current.take().expect("checked above");
                    classes.push(class);
                }
                continue;
            }
        }

        if let Some((stability, name)) = class_header(trimmed) {
            let depth = brace_depth(trimmed).max(1) as usize;
            current = Some((
                ClassMetrics {
                    name,
                    declared_stability: stability,
                    runtime_stability: None,
                    members: Vec::new(),
                },
                depth,
            ));
        }
    }

    if let Some((class, _)) = current.take() {
        classes.push(class);
    }
    classes
}

/// Parse a `composables.txt` report.
///
/// Every line with a `fun ` token starts an entry. Flags before `fun`
/// (`restartable`, `skippable`, `readonly`), an optional `scheme("...")` and the
/// parameter list - which may span lines - are read from it. A parameter list
/// that is never closed consumes the rest of the input without panicking.
pub fn parse_composables(text: &str) -> Vec<ComposableMetrics> {
    let lines: Vec<&str> = text.lines().collect();
    let mut composables = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let Some(fun_position) = find_fun(lines[index]) else {
            index += 1;
            continue;
        };
        match parse_composable_entry(&lines, index, fun_position) {
            Some((composable, consumed)) => {
                composables.push(composable);
                index = consumed;
            }
            None => index += 1,
        }
    }
    composables
}

/// Parse the entry that starts at `lines[index]`, `fun` at `fun_position`.
///
/// Returns the entry and the index of the first line after it.
fn parse_composable_entry(
    lines: &[&str],
    index: usize,
    fun_position: usize,
) -> Option<(ComposableMetrics, usize)> {
    let line = lines[index];
    let prefix = &line[..fun_position];
    let flags: Vec<&str> = prefix.split_whitespace().collect();
    let after = line[fun_position + 4..].trim_start();
    let after = skip_type_parameters(after);
    let name_end = after
        .find(|character: char| character == '(' || character.is_whitespace())
        .unwrap_or(after.len());
    let name = after[..name_end].to_string();
    if name.is_empty() {
        return None;
    }

    let mut params = Vec::new();
    let mut consumed = index + 1;
    if let Some(open) = after[name_end..].find('(') {
        let base = line.len() - after.len();
        let open_column = base + name_end + open;
        let (parameter_text, end_line) = collect_parameters(lines, index, open_column);
        params = split_parameters(&parameter_text)
            .iter()
            .filter_map(|part| parse_parameter(part))
            .collect();
        consumed = end_line + 1;
    }

    Some((
        ComposableMetrics {
            name,
            restartable: flags.contains(&"restartable"),
            skippable: flags.contains(&"skippable"),
            readonly: flags.contains(&"readonly"),
            scheme: scheme_of(line),
            params,
        },
        consumed,
    ))
}

/// Byte offset of the first standalone `fun ` token, if any.
fn find_fun(line: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = line[from..].find("fun ") {
        let position = from + offset;
        let boundary = line[..position]
            .chars()
            .next_back()
            .map_or(true, |character| character.is_whitespace());
        if boundary {
            return Some(position);
        }
        from = position + 4;
    }
    None
}

/// Skip a leading `<T, ...>` type-parameter list.
fn skip_type_parameters(text: &str) -> &str {
    if !text.starts_with('<') {
        return text;
    }
    let mut depth = 0usize;
    for (index, character) in text.char_indices() {
        match character {
            '<' => depth += 1,
            '>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return text[index + character.len_utf8()..].trim_start();
                }
            }
            _ => {}
        }
    }
    text
}

/// Extract a `scheme("...")` value from a header line.
fn scheme_of(line: &str) -> Option<String> {
    let marker = "scheme(";
    let start = line.find(marker)? + marker.len();
    let rest = &line[start..];
    let open = rest.find('"')?;
    let after = &rest[open + 1..];
    let close = after.find('"')?;
    Some(after[..close].to_string())
}

/// Collect the text between the parameter parentheses.
///
/// Starts at `open_column` on `start_line` (the byte offset of the opening
/// `(`) and walks forward, tracking parentheses, angle brackets and quoted
/// strings, until the matching `)`. Returns the inner text and the line the
/// closing parenthesis sits on; an unclosed list runs to the end of input.
fn collect_parameters(lines: &[&str], start_line: usize, open_column: usize) -> (String, usize) {
    let mut collected = String::new();
    let mut round = 0i32;
    let mut angle = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut first_line = true;

    for (line_index, line) in lines.iter().enumerate().skip(start_line) {
        let begin = if first_line {
            line[..open_column].chars().count()
        } else {
            0
        };
        first_line = false;
        for character in line.chars().skip(begin) {
            if let Some(open_quote) = quote {
                collected.push(character);
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == open_quote {
                    quote = None;
                }
                continue;
            }
            match character {
                '"' | '\'' => {
                    quote = Some(character);
                    collected.push(character);
                }
                '(' => {
                    round += 1;
                    if round > 1 {
                        collected.push(character);
                    }
                }
                ')' => {
                    round -= 1;
                    if round == 0 {
                        return (collected, line_index);
                    }
                    collected.push(character);
                }
                '<' => {
                    angle += 1;
                    collected.push(character);
                }
                '>' => {
                    angle = angle.saturating_sub(1);
                    collected.push(character);
                }
                _ => collected.push(character),
            }
        }
        collected.push('\n');
    }

    (collected, lines.len().saturating_sub(1))
}

/// Split a parameter list on top-level commas.
///
/// Commas inside parentheses, brackets, braces, angle brackets or strings stay
/// with their parameter. Malformed nesting is clamped at zero so a stray
/// closing bracket cannot stop the split forever.
fn split_parameters(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut round = 0i32;
    let mut square = 0i32;
    let mut curly = 0i32;
    let mut angle = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for character in text.chars() {
        if let Some(open_quote) = quote {
            current.push(character);
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == open_quote {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => {
                quote = Some(character);
                current.push(character);
            }
            '(' => {
                round += 1;
                current.push(character);
            }
            ')' => {
                round = (round - 1).max(0);
                current.push(character);
            }
            '[' => {
                square += 1;
                current.push(character);
            }
            ']' => {
                square = (square - 1).max(0);
                current.push(character);
            }
            '{' => {
                curly += 1;
                current.push(character);
            }
            '}' => {
                curly = (curly - 1).max(0);
                current.push(character);
            }
            '<' => {
                angle += 1;
                current.push(character);
            }
            '>' => {
                angle = (angle - 1).max(0);
                current.push(character);
            }
            ',' if round == 0 && square == 0 && curly == 0 && angle == 0 => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(character),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

/// Parse one parameter.
///
/// Accepts `[stable|unstable|runtime] [vararg] name: Type [= default]`.
/// Returns `None` for a fragment without a name and type.
fn parse_parameter(part: &str) -> Option<ParamMetrics> {
    let mut text = part.trim();
    if text.is_empty() {
        return None;
    }

    let mut stability = Stability::Unknown;
    for keyword in ["stable", "unstable", "runtime"] {
        if let Some(rest) = text.strip_prefix(keyword) {
            if rest.starts_with(char::is_whitespace) && rest.contains(':') {
                stability = Stability::parse(keyword);
                text = rest.trim_start();
                break;
            }
        }
    }

    let (declaration, default) = split_default(text);
    let (name, type_name) = declaration.split_once(':')?;
    let name = name.trim();
    let name = name.strip_prefix("vararg ").unwrap_or(name).trim();
    if name.is_empty() || type_name.trim().is_empty() {
        return None;
    }

    Some(ParamMetrics {
        name: name.to_string(),
        type_name: type_name.trim().to_string(),
        stability,
        default_value: default
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
    })
}

/// Split `declaration = default` at the first top-level assignment.
///
/// `==`, `>=`, `<=` and `!=` are comparisons, not the default separator.
fn split_default(text: &str) -> (&str, Option<&str>) {
    let mut round = 0i32;
    let mut square = 0i32;
    let mut curly = 0i32;
    let mut angle = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous = '\0';

    for (position, character) in text.char_indices() {
        if let Some(open_quote) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == open_quote {
                quote = None;
            }
            previous = character;
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '(' => round += 1,
            ')' => round = (round - 1).max(0),
            '[' => square += 1,
            ']' => square = (square - 1).max(0),
            '{' => curly += 1,
            '}' => curly = (curly - 1).max(0),
            '<' => angle += 1,
            '>' => angle = (angle - 1).max(0),
            '=' if round == 0 && square == 0 && curly == 0 && angle == 0 => {
                let is_comparison = matches!(previous, '=' | '<' | '>' | '!')
                    || text[position + 1..].starts_with('=');
                if !is_comparison {
                    return (&text[..position], Some(&text[position + 1..]));
                }
            }
            _ => {}
        }
        previous = character;
    }
    (text, None)
}

/// Split a `[stable|unstable|runtime] ` prefix off a line.
fn split_stability(text: &str) -> (Stability, &str) {
    for keyword in ["stable", "unstable", "runtime"] {
        if let Some(rest) = text.strip_prefix(keyword) {
            if rest.starts_with(char::is_whitespace) {
                return (Stability::parse(keyword), rest.trim_start());
            }
        }
    }
    (Stability::Unknown, text)
}

/// Recognise `[stable|unstable] class <name> {`.
fn class_header(line: &str) -> Option<(Stability, String)> {
    let (stability, rest) = split_stability(line);
    let rest = rest.strip_prefix("class ")?;
    let name = rest.trim().trim_end_matches('{').trim();
    let name = strip_generics(name);
    if name.is_empty() {
        return None;
    }
    Some((stability, name))
}

/// Recognise `[stable|unstable] val|var <name>: <type>`.
fn member_line(line: &str) -> Option<MemberMetrics> {
    let (stability, rest) = split_stability(line);
    let (mutable, rest) = if let Some(after) = rest.strip_prefix("val ") {
        (false, after)
    } else if let Some(after) = rest.strip_prefix("var ") {
        (true, after)
    } else {
        return None;
    };
    let rest = rest.trim();
    let (name, type_name) = rest.split_once(':')?;
    let name = name.trim();
    let type_name = type_name.trim();
    if name.is_empty() || type_name.is_empty() {
        return None;
    }
    Some(MemberMetrics {
        name: name.to_string(),
        type_name: type_name.to_string(),
        stability,
        mutable,
    })
}

/// Net brace count of a line, ignoring braces inside quoted text.
fn brace_depth(line: &str) -> i64 {
    let mut depth = 0i64;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for character in line.chars() {
        if let Some(open_quote) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == open_quote {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// Remove top-level `<...>` generic arguments from a type name.
fn strip_generics(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for character in text.chars() {
        match character {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(character),
            _ => {}
        }
    }
    out.trim().to_string()
}

/// Normalise a type query: drop generics, a trailing `?` and whitespace.
fn normalize_type(text: &str) -> String {
    let without_generics = strip_generics(text.trim());
    without_generics
        .trim_end_matches('?')
        .trim()
        .to_string()
}

/// The last dot-separated segment of a class name.
fn simple_name(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// The stability shared by every entry, or `None` when they disagree or the
/// set is empty.
fn agreed_stability(classes: &[&ClassMetrics]) -> Option<Stability> {
    let mut agreed: Option<Stability> = None;
    for class in classes {
        let stability = class.stability();
        match agreed {
            None => agreed = Some(stability),
            Some(known) if known == stability => {}
            Some(_) => return None,
        }
    }
    agreed
}

/// Read a known counter field, rejecting non-integers.
fn count(text: &str, value: &Json, key: &str) -> Result<u64, MetricsError> {
    value.as_u64().ok_or_else(|| {
        MetricsError::at(
            text,
            value.start,
            format!("\"{key}\" must be a non-negative integer"),
        )
    })
}

/// A JSON value with the byte offset it started at, for error positions.
struct Json {
    kind: JsonKind,
    start: usize,
}

impl Json {
    /// Interpret the value as a non-negative integer count.
    fn as_u64(&self) -> Option<u64> {
        match &self.kind {
            JsonKind::Number(number)
                if number.is_finite()
                    && *number >= 0.0
                    && number.fract() == 0.0
                    && *number < 18_446_744_073_709_551_616.0 =>
            {
                Some(*number as u64)
            }
            _ => None,
        }
    }
}

/// The subset of JSON the report files use.
enum JsonKind {
    Null,
    Bool,
    Number(f64),
    String(String),
    Array,
    Object(Vec<(String, Json)>),
}

/// Recursive-descent reader for standard JSON.
struct Reader<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Reader<'a> {
        Reader { text, pos: 0 }
    }

    /// Parse the whole input as exactly one JSON value.
    fn parse_document(mut self) -> Result<Json, MetricsError> {
        self.skip_whitespace();
        let value = self.value(0)?;
        self.skip_whitespace();
        if self.pos != self.text.len() {
            return Err(self.error("trailing characters after the JSON document"));
        }
        Ok(value)
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn error(&self, message: impl Into<String>) -> MetricsError {
        MetricsError::at(self.text, self.pos, message)
    }

    fn expect_literal(&mut self, literal: &str) -> Result<(), MetricsError> {
        if self.text[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            Ok(())
        } else {
            Err(self.error(format!("expected `{literal}`")))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, MetricsError> {
        if depth > MAX_JSON_DEPTH {
            return Err(self.error("JSON is nested too deeply"));
        }
        self.skip_whitespace();
        let start = self.pos;
        let kind = match self.peek() {
            Some(b'{') => return self.object(depth),
            Some(b'[') => return self.array(depth),
            Some(b'"') => JsonKind::String(self.string()?),
            Some(b't') => {
                self.expect_literal("true")?;
                JsonKind::Bool
            }
            Some(b'f') => {
                self.expect_literal("false")?;
                JsonKind::Bool
            }
            Some(b'n') => {
                self.expect_literal("null")?;
                JsonKind::Null
            }
            Some(b'-' | b'0'..=b'9') => JsonKind::Number(self.number()?),
            Some(_) => return Err(self.error("expected a JSON value")),
            None => return Err(self.error("unexpected end of input")),
        };
        Ok(Json { kind, start })
    }

    fn object(&mut self, depth: usize) -> Result<Json, MetricsError> {
        let start = self.pos;
        self.pos += 1; // '{'
        let mut fields = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json {
                kind: JsonKind::Object(fields),
                start,
            });
        }
        loop {
            self.skip_whitespace();
            if self.peek() != Some(b'"') {
                return Err(self.error("expected a string key"));
            }
            let key = self.string()?;
            self.skip_whitespace();
            if self.next_byte() != Some(b':') {
                return Err(self.error("expected ':' after object key"));
            }
            let value = self.value(depth + 1)?;
            fields.push((key, value));
            self.skip_whitespace();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b'}') => break,
                _ => return Err(self.error("expected ',' or '}' in object")),
            }
        }
        Ok(Json {
            kind: JsonKind::Object(fields),
            start,
        })
    }

    fn array(&mut self, depth: usize) -> Result<Json, MetricsError> {
        let start = self.pos;
        self.pos += 1; // '['
        self.skip_whitespace();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json {
                kind: JsonKind::Array,
                start,
            });
        }
        loop {
            // Report files never read array contents; parsing them is only
            // needed to validate the document and advance the cursor.
            self.value(depth + 1)?;
            self.skip_whitespace();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b']') => break,
                _ => return Err(self.error("expected ',' or ']' in array")),
            }
        }
        Ok(Json {
            kind: JsonKind::Array,
            start,
        })
    }

    fn string(&mut self) -> Result<String, MetricsError> {
        if self.peek() != Some(b'"') {
            return Err(self.error("expected a string"));
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let Some(character) = self.text[self.pos..].chars().next() else {
                return Err(self.error("unterminated string"));
            };
            match character {
                '"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                '\\' => {
                    self.pos += 1;
                    let Some(escape) = self.next_byte() else {
                        return Err(self.error("unterminated escape"));
                    };
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.hex4()?;
                            let code = if (0xd800..0xdc00).contains(&first) {
                                if self.next_byte() != Some(b'\\') || self.next_byte() != Some(b'u') {
                                    return Err(self.error("unpaired surrogate in string"));
                                }
                                let second = self.hex4()?;
                                if !(0xdc00..0xe000).contains(&second) {
                                    return Err(self.error("invalid surrogate pair in string"));
                                }
                                0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00)
                            } else if (0xdc00..0xe000).contains(&first) {
                                return Err(self.error("unexpected low surrogate in string"));
                            } else {
                                first
                            };
                            match char::from_u32(code) {
                                Some(decoded) => out.push(decoded),
                                None => {
                                    return Err(self.error("invalid unicode escape in string"))
                                }
                            }
                        }
                        _ => return Err(self.error("invalid escape in string")),
                    }
                }
                character if (character as u32) < 0x20 => {
                    return Err(self.error("raw control character in string"));
                }
                character => {
                    out.push(character);
                    self.pos += character.len_utf8();
                }
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, MetricsError> {
        let mut value = 0u32;
        for _ in 0..4 {
            let Some(byte) = self.next_byte() else {
                return Err(self.error("truncated unicode escape"));
            };
            let digit = match byte {
                b'0'..=b'9' => (byte - b'0') as u32,
                b'a'..=b'f' => (byte - b'a' + 10) as u32,
                b'A'..=b'F' => (byte - b'A' + 10) as u32,
                _ => return Err(self.error("invalid hex digit in unicode escape")),
            };
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn number(&mut self) -> Result<f64, MetricsError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.error("invalid number")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error("invalid number"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error("invalid number"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        self.text[start..self.pos]
            .parse::<f64>()
            .map_err(|_| MetricsError::at(self.text, start, "invalid number"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODULE_JSON: &str = r#"
{
  "skippableComposables": 53,
  "restartableComposables": 61,
  "readonlyComposables": 0,
  "totalComposables": 64,
  "skippableHotReloadComposables": 0,
  "totalIrFunctions": 205,
  "irFunctionsWithGroups": 96,
  "composableGroupFunctions": 96,
  "groups": 160,
  "irCalls": 1750,
  "irCallsWithUnknownLocation": 0,
  "irCallsWithUnknownGroup": 0,
  "module": {
    "name": "app",
    "package": "com.example.app"
  }
}
"#;

    const CLASSES_TXT: &str = r#"
stable class androidx.compose.material3.ButtonDefaults {
  stable val contentColor: androidx.compose.ui.graphics.Color
  stable val containerColor: androidx.compose.ui.graphics.Color
  unstable val elevation: androidx.compose.material3.ButtonElevation
  <runtime stability> = Stable
}
unstable class com.example.model.ScreenState {
  stable val title: String
  unstable var items: kotlin.collections.MutableList<String>
  <runtime stability> = Unstable
}
class com.example.model.Envelope<T> {
  stable val id: String
  <runtime stability> = Runtime(T)
}
"#;

    const COMPOSABLES_TXT: &str = r#"
restartable skippable scheme("[androidx.compose.ui.UiComposable]") fun Greeting(
  stable name: String,
  unstable colors: List<Color>,
  onClick: () -> Unit
)
restartable readonly fun RowScope.Chip(
  stable text: String = "chip, with comma",
  items: Map<String, Int> = mapOf(1 to 2, 3 to 4)
)
restartable fun Broken(
  unstable value: Foo
"#;

    #[test]
    fn stability_parse_understands_report_spellings() {
        assert_eq!(Stability::parse("Stable"), Stability::Stable);
        assert_eq!(Stability::parse("stable"), Stability::Stable);
        assert_eq!(Stability::parse(" Unstable "), Stability::Unstable);
        assert_eq!(Stability::parse("Runtime(T)"), Stability::Runtime);
        assert_eq!(Stability::parse("runtime"), Stability::Runtime);
        assert_eq!(Stability::parse(""), Stability::Unknown);
        assert_eq!(Stability::parse("sometimes"), Stability::Unknown);
        assert_eq!(Stability::Stable.label(), "stable");
        assert!(Stability::Stable.is_stable());
        assert!(!Stability::Runtime.is_stable());
        assert_eq!(Stability::Unstable.to_string(), "unstable");
    }

    #[test]
    fn module_json_reads_counts_and_identity() {
        let metrics = ModuleMetrics::parse(MODULE_JSON).expect("valid report");
        assert_eq!(metrics.module, "app");
        assert_eq!(metrics.package, "com.example.app");
        assert_eq!(metrics.skippable_composables, 53);
        assert_eq!(metrics.restartable_composables, 61);
        assert_eq!(metrics.readonly_composables, 0);
        assert_eq!(metrics.total_composables, 64);
        assert_eq!(metrics.total_ir_functions, 205);
        assert_eq!(metrics.groups, 160);
        let ratio = metrics.skippable_ratio().expect("total present");
        assert!((ratio - 53.0 / 64.0).abs() < f64::EPSILON);
        assert!((metrics.restartable_ratio().unwrap() - 61.0 / 64.0).abs() < f64::EPSILON);
    }

    #[test]
    fn module_json_tolerates_missing_fields() {
        let metrics = ModuleMetrics::parse("{}").expect("empty object is valid");
        assert_eq!(metrics, ModuleMetrics::default());
        assert_eq!(metrics.skippable_ratio(), None);

        let partial = ModuleMetrics::parse(r#"{"module": {"name": "lib"}, "groups": 3}"#)
            .expect("partial report");
        assert_eq!(partial.module, "lib");
        assert_eq!(partial.package, "");
        assert_eq!(partial.groups, 3);
        assert_eq!(partial.total_composables, 0);
    }

    #[test]
    fn module_json_requires_an_object() {
        let error = ModuleMetrics::parse("[]").expect_err("an array is not a module report");
        assert!(error.message.contains("JSON object"));
        assert_eq!(error.line, 1);
        assert_eq!(error.column, 1);
    }

    #[test]
    fn module_json_rejects_wrong_counter_types() {
        for text in [
            r#"{"skippableComposables": "many"}"#,
            r#"{"skippableComposables": -1}"#,
            r#"{"skippableComposables": 1.5}"#,
            r#"{"totalComposables": null}"#,
            r#"{"groups": {}}"#,
        ] {
            let error = ModuleMetrics::parse(text).expect_err("counter must be an integer");
            assert!(error.message.contains("non-negative integer"), "{text}");
        }
    }

    #[test]
    fn json_syntax_errors_carry_a_position() {
        let error = ModuleMetrics::parse("{\n  \"a\":\n}").expect_err("missing value");
        assert_eq!(error.line, 3);
        assert_eq!(error.column, 1);

        let error = ModuleMetrics::parse("{} {}").expect_err("trailing garbage");
        assert_eq!(error.line, 1);
        assert_eq!(error.column, 4);

        for text in [
            "{\"a\":",
            "{\"a\":1,}",
            "\"unterminated",
            "{\"a\": [1, 2}",
            "\"a\\q\"",
            "nul",
            "{\"a\" 1}",
        ] {
            let error = ModuleMetrics::parse(text).expect_err(text);
            assert!(!error.message.is_empty(), "{text}");
        }
    }

    #[test]
    fn json_deep_nesting_is_an_error_not_a_stack_overflow() {
        let text = "[".repeat(10_000);
        let error = ModuleMetrics::parse(&text).expect_err("too deep");
        assert!(error.message.contains("deeply"), "{}", error.message);

        let balanced = format!("{}{}", "[".repeat(100), "]".repeat(100));
        assert!(ModuleMetrics::parse(&balanced).is_err());
    }

    #[test]
    fn json_strings_decode_escapes_and_unicode() {
        let text = r#"{"module": {"name": "caf\u00e9 \ud83d\ude00", "package": "a\"b\\c\nd\te"}}"#;
        let metrics = ModuleMetrics::parse(text).expect("valid escapes");
        assert_eq!(metrics.module, "café 😀");
        assert_eq!(metrics.package, "a\"b\\c\nd\te");

        let raw = ModuleMetrics::parse(r#"{"module": {"name": "café"}}"#).expect("raw UTF-8");
        assert_eq!(raw.module, "café");
    }

    #[test]
    fn json_rejects_broken_unicode_escapes() {
        for text in [
            r#"{"module": {"name": "\ud83d"}}"#,
            r#"{"module": {"name": "\ude00"}}"#,
            r#"{"module": {"name": "\u12"}}"#,
            r#"{"module": {"name": "\uZZZZ"}}"#,
        ] {
            assert!(ModuleMetrics::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn json_numbers_accept_integral_shapes() {
        let metrics = ModuleMetrics::parse(
            r#"{"skippableComposables": 1e3, "restartableComposables": 0, "groups": 12.0}"#,
        )
        .expect("integral numbers");
        assert_eq!(metrics.skippable_composables, 1000);
        assert_eq!(metrics.restartable_composables, 0);
        assert_eq!(metrics.groups, 12);
    }

    #[test]
    fn classes_parse_stability_and_members() {
        let classes = parse_classes(CLASSES_TXT);
        assert_eq!(classes.len(), 3);

        let button = &classes[0];
        assert_eq!(button.name, "androidx.compose.material3.ButtonDefaults");
        assert_eq!(button.declared_stability, Stability::Stable);
        assert_eq!(button.runtime_stability, Some(Stability::Stable));
        assert_eq!(button.stability(), Stability::Stable);
        assert_eq!(button.members.len(), 3);
        assert_eq!(button.members[2].name, "elevation");
        assert_eq!(button.members[2].stability, Stability::Unstable);
        assert_eq!(button.unstable_members().len(), 1);

        let state = &classes[1];
        assert!(state.members[1].mutable);
        assert_eq!(state.members[1].type_name, "kotlin.collections.MutableList<String>");

        // Generic parameters are stripped from the class name.
        assert_eq!(classes[2].name, "com.example.model.Envelope");
        assert_eq!(classes[2].stability(), Stability::Runtime);
    }

    #[test]
    fn classes_runtime_stability_overrides_the_header() {
        let text = "unstable class Foo {\n  stable val id: String\n  <runtime stability> = Stable\n}\n";
        let classes = parse_classes(text);
        assert_eq!(classes.len(), 1);
        assert_eq!(classes[0].declared_stability, Stability::Unstable);
        assert_eq!(classes[0].stability(), Stability::Stable);
    }

    #[test]
    fn classes_survive_malformed_blocks() {
        let text = "\
stable class Open {
  stable val kept: Int
unstable class Next {
  unstable val also: Int
}
noise line
stable val orphan: Int
";
        let classes = parse_classes(text);
        assert_eq!(classes.len(), 2);
        assert_eq!(classes[0].name, "Open");
        assert_eq!(classes[0].members.len(), 1);
        assert_eq!(classes[1].name, "Next");

        assert!(parse_classes("").is_empty());
        assert!(parse_classes("stable class {").is_empty());
        assert!(parse_classes("stable val x: Int").is_empty());
        let partial = parse_classes("stable class Half {\n  stable val x: Int");
        assert_eq!(partial.len(), 1);
        assert_eq!(partial[0].members.len(), 1);
    }

    #[test]
    fn composables_parse_flags_scheme_and_parameters() {
        let composables = parse_composables(COMPOSABLES_TXT);
        assert_eq!(composables.len(), 3);

        let greeting = &composables[0];
        assert_eq!(greeting.name, "Greeting");
        assert!(greeting.restartable);
        assert!(greeting.skippable);
        assert!(!greeting.readonly);
        assert_eq!(
            greeting.scheme.as_deref(),
            Some("[androidx.compose.ui.UiComposable]")
        );
        assert_eq!(greeting.params.len(), 3);
        assert_eq!(greeting.params[0].name, "name");
        assert_eq!(greeting.params[0].stability, Stability::Stable);
        assert_eq!(greeting.params[1].stability, Stability::Unstable);
        assert_eq!(greeting.params[1].type_name, "List<Color>");
        assert_eq!(greeting.params[2].type_name, "() -> Unit");
        assert_eq!(greeting.unstable_parameters().len(), 1);
    }

    #[test]
    fn composables_keep_multiline_types_and_comma_defaults_together() {
        let composables = parse_composables(COMPOSABLES_TXT);
        let chip = &composables[1];
        assert_eq!(chip.name, "RowScope.Chip");
        assert!(chip.restartable);
        assert!(chip.readonly);
        assert!(!chip.skippable);
        assert_eq!(chip.params.len(), 2);
        assert_eq!(chip.params[0].default_value.as_deref(), Some("\"chip, with comma\""));
        assert_eq!(chip.params[1].type_name, "Map<String, Int>");
        assert_eq!(chip.params[1].default_value.as_deref(), Some("mapOf(1 to 2, 3 to 4)"));
    }

    #[test]
    fn composables_handle_generics_receivers_and_no_parameters() {
        let text = "\
restartable fun <T> Box(value: T)
skippable fun Modifier.Decorated()
readonly fun Empty(
)
";
        let composables = parse_composables(text);
        assert_eq!(composables.len(), 3);
        assert_eq!(composables[0].name, "Box");
        assert_eq!(composables[0].params.len(), 1);
        assert_eq!(composables[1].name, "Modifier.Decorated");
        assert_eq!(composables[1].params.len(), 0);
        assert_eq!(composables[2].name, "Empty");
        assert_eq!(composables[2].params.len(), 0);
    }

    #[test]
    fn composables_survive_unclosed_and_malformed_entries() {
        let composables = parse_composables(COMPOSABLES_TXT);
        let broken = &composables[2];
        assert_eq!(broken.name, "Broken");
        assert_eq!(broken.params.len(), 1);

        let text = "restartable fun A(\n  no colon here\n  unstable ok: Int\n";
        let composables = parse_composables(text);
        assert_eq!(composables.len(), 1);
        assert_eq!(composables[0].params.len(), 1);

        assert!(parse_composables("").is_empty());
        assert!(parse_composables("fun (").is_empty());
        assert!(parse_composables("not a function").is_empty());
    }

    #[test]
    fn report_locates_stability_by_name() {
        let report = Report::parse(Some(MODULE_JSON), CLASSES_TXT, COMPOSABLES_TXT)
            .expect("all three files parse");
        assert!(report.module.is_some());

        assert_eq!(
            report.stability_of("androidx.compose.material3.ButtonDefaults"),
            Some(Stability::Stable)
        );
        assert_eq!(
            report.stability_of("ButtonDefaults"),
            Some(Stability::Stable)
        );
        assert_eq!(
            report.stability_of("com.example.model.ScreenState"),
            Some(Stability::Unstable)
        );
        assert_eq!(
            report.stability_of("Envelope<Int>"),
            Some(Stability::Runtime)
        );
        assert_eq!(report.stability_of("Missing"), None);
        assert_eq!(report.stability_of(""), None);
    }

    #[test]
    fn report_reports_ambiguous_simple_names_as_none() {
        let classes = "\
stable class a.Foo {
}
unstable class b.Foo {
}
";
        let report = Report::parse(None, classes, "").expect("text reports parse");
        assert_eq!(report.stability_of("Foo"), None);
        assert_eq!(report.stability_of("a.Foo"), Some(Stability::Stable));
        assert_eq!(report.stability_of("b.Foo"), Some(Stability::Unstable));

        // Agreement is not ambiguity.
        let agreeing = "\
stable class a.Bar {
}
stable class b.Bar {
}
";
        let report = Report::parse(None, agreeing, "").expect("text reports parse");
        assert_eq!(report.stability_of("Bar"), Some(Stability::Stable));
    }

    #[test]
    fn report_lookup_handles_nullable_and_generic_queries() {
        let report = Report::parse(Some(MODULE_JSON), CLASSES_TXT, COMPOSABLES_TXT).unwrap();
        assert_eq!(report.stability_of("ButtonDefaults?"), Some(Stability::Stable));
        assert_eq!(
            report.stability_of("MutableList<ScreenState>"),
            None,
            "no MutableList class is in the sample report"
        );
    }

    #[test]
    fn report_collects_unstable_types_and_composables() {
        let report = Report::parse(Some(MODULE_JSON), CLASSES_TXT, COMPOSABLES_TXT).unwrap();

        let unstable: Vec<&str> = report
            .unstable_types()
            .iter()
            .map(|class| class.name.as_str())
            .collect();
        assert_eq!(
            unstable,
            vec!["com.example.model.ScreenState", "com.example.model.Envelope"]
        );

        let with_unstable: Vec<&str> = report
            .composables_with_unstable_parameters()
            .iter()
            .map(|composable| composable.name.as_str())
            .collect();
        assert_eq!(with_unstable, vec!["Greeting", "Broken"]);
        assert!(report.composable("RowScope.Chip").is_some());
        assert!(report.composable("Nope").is_none());
        assert!(report.class("ButtonDefaults").is_some());
    }

    #[test]
    fn report_summary_counts_everything() {
        let report = Report::parse(Some(MODULE_JSON), CLASSES_TXT, COMPOSABLES_TXT).unwrap();
        let summary = report.summary();
        assert_eq!(summary.classes, 3);
        assert_eq!(summary.stable_classes, 1);
        assert_eq!(summary.unstable_classes, 1);
        assert_eq!(summary.runtime_classes, 1);
        assert_eq!(summary.composables, 3);
        assert_eq!(summary.skippable_composables, 1);
        assert_eq!(summary.restartable_composables, 3);
        assert_eq!(summary.unstable_parameters, 2);

        let rendered = summary.to_string();
        assert!(rendered.contains("3 classes"));
        assert!(rendered.contains("3 composables"));
        assert!(rendered.contains("2 unstable parameters"));
    }

    #[test]
    fn report_parse_propagates_module_json_errors() {
        let error = Report::parse(Some("{"), "", "").expect_err("broken module json");
        assert!(!error.message.is_empty());
        assert_eq!(error.to_string().split(':').next(), Some("line 1, column 2"));
    }

    #[test]
    fn metrics_error_positions_are_clamped_and_char_aware() {
        let text = "é\nab";
        let error = MetricsError::at(text, usize::MAX, "end");
        assert_eq!(error.line, 2);
        assert_eq!(error.column, 3);

        let error = MetricsError::at("é", 1, "middle of a character");
        assert_eq!(error.line, 1);
        assert_eq!(error.column, 1);

        let error = MetricsError::at("", 10, "empty");
        assert_eq!(error.line, 1);
        assert_eq!(error.column, 1);
        assert_eq!(error.to_string(), "line 1, column 1: empty");
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "{",
            "}",
            "[",
            "]",
            "\"",
            "\\",
            "fun",
            "fun (",
            "stable class",
            "<runtime stability> =",
            "restartable fun Foo(",
            "\0",
            "😀{",
            "stable class X {\n  unstable val y: Map<String, List<Int>> = {}",
            "fun A(a: (Int) -> Unit = { it }, b: String",
        ];
        for sample in samples {
            let _ = ModuleMetrics::parse(sample);
            let _ = parse_classes(sample);
            let _ = parse_composables(sample);
            let _ = Report::parse(Some(sample), sample, sample);
            let _ = Report::parse(None, sample, sample);
        }
    }
}
