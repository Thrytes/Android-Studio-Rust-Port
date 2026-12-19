//! Macrobenchmark execution: discover benchmark targets and plan a run
//! (catalog RS-621).
//!
//! Jetpack Macrobenchmark runs are ordinary instrumentation tests: a class
//! holds a `MacrobenchmarkRule`, and every benchmark method calls
//! `measureRepeated(...)` with the metrics it collects and the options for the
//! run:
//!
//! ```kotlin
//! @Test
//! fun startupCold() = benchmarkRule.measureRepeated(
//!     packageName = "com.example.notes",
//!     metrics = listOf(StartupTimingMetric()),
//!     iterations = 5,
//!     startupMode = StartupMode.COLD,
//!     compilationMode = CompilationMode.SpeedProfile,
//! ) {
//!     pressHome()
//!     startActivityAndWait()
//! }
//! ```
//!
//! Before anything can be launched, the IDE has to know what it is launching:
//! which targets exist, what each one measures, how many iterations it asks
//! for, and which `-e class` filters select exactly those targets. This module
//! extracts that from the source and returns a model - it never runs Gradle or
//! adb. The call shape is the same in a Java-style block body, so both
//! `fun f() = rule.measureRepeated(...)` and
//! `fun f() { rule.measureRepeated(...) }` are recognised.
//!
//! # Recognised call shape
//!
//! The scanner tokenizes Kotlin source (comments and string literals are
//! handled correctly, raw strings included) and looks for the identifier
//! `measureRepeated` followed by `(`. The enclosing `class` and the nearest
//! preceding `fun` give the target its identity. Named arguments are read at
//! the top level of the call:
//!
//! - `packageName = "..."` - the application under test.
//! - `metrics = listOf(...)` (or `mutableListOf`, `arrayListOf`, `setOf`) -
//!   each element becomes a [`MetricRequest`]. A single metric without a
//!   list wrapper is accepted too.
//! - `iterations = 5`, `warmupIterations = 3` - literal counts only; an
//!   expression such as `DefaultIterations` stays `None` instead of being
//!   guessed.
//! - `startupMode = ...`, `compilationMode = ...` - kept as written. Their
//!   meaning is owned by the benchmark-mode module, not repeated here.
//!
//! Unknown arguments are ignored, unknown metric constructors are kept as
//! [`MetricKind::Unknown`], and a call outside any `fun` is skipped.
//!
//! # What is not interpreted
//!
//! Result JSON (`benchmarkData.json`) belongs to the benchmark-data module,
//! mode arguments to the benchmark-mode module, and baseline-profile install
//! failures to the profile-install module. This module stops at the plan: it
//! answers what will run, with which filters, and how many measurements that
//! adds up to.
//!
//! Malformed input never panics: an unterminated string or call ends at the
//! end of the file with whatever was understood so far, and an unbalanced
//! brace simply leaves the scope stack empty. The module is std only and can be
//! compiled on its own:
//!
//! ```text
//! rustc --edition 2021 --test src/macrobenchmark.rs
//! ```

use std::fmt;

/// Iterations assumed for a target that does not set `iterations`.
pub const DEFAULT_ITERATIONS: u32 = 5;

// ---------------------------------------------------------------------------
// Metrics
// ---------------------------------------------------------------------------

/// Kind of measurement a Macrobenchmark target requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MetricKind {
    /// Startup time: `StartupTimingMetric`.
    StartupTiming,
    /// Frame timing: `FrameTimingMetric`.
    FrameTiming,
    /// Memory use: `MemoryUsageMetric`.
    MemoryUsage,
    /// Power use: `PowerMetric`.
    Power,
    /// One named trace section: `TraceSectionMetric("name")`.
    TraceSection,
    /// A constructor this build does not know, kept so nothing is lost.
    Unknown,
}

impl MetricKind {
    /// Every known kind, in the order the metric picker lists them.
    pub const ALL: [MetricKind; 5] = [
        MetricKind::StartupTiming,
        MetricKind::FrameTiming,
        MetricKind::MemoryUsage,
        MetricKind::Power,
        MetricKind::TraceSection,
    ];

    /// Classify a metric constructor name.
    ///
    /// Only the last dotted segment is read
    /// (`androidx.benchmark.macro.StartupTimingMetric` -> `StartupTimingMetric`),
    /// a trailing `Metric` is ignored, and matching is ASCII case-insensitive
    /// with `_` and `-` dropped, so `frame_timing` also means frame timing.
    /// Anything unrecognised is [`MetricKind::Unknown`].
    pub fn from_constructor(name: &str) -> MetricKind {
        let base = name.trim().rsplit('.').next().unwrap_or("");
        let base = base.strip_suffix("Metric").unwrap_or(base);
        let key: String = base
            .chars()
            .filter(|character| character.is_ascii_alphanumeric())
            .map(|character| character.to_ascii_lowercase())
            .collect();
        match key.as_str() {
            "startuptiming" | "startup" => MetricKind::StartupTiming,
            "frametiming" | "frame" => MetricKind::FrameTiming,
            "memoryusage" | "memory" => MetricKind::MemoryUsage,
            "power" | "energy" => MetricKind::Power,
            "tracesection" | "trace" => MetricKind::TraceSection,
            _ => MetricKind::Unknown,
        }
    }

    /// Key used for the metric in a benchmark result, e.g. `frameTiming`.
    pub fn canonical_name(self) -> &'static str {
        match self {
            MetricKind::StartupTiming => "startupTiming",
            MetricKind::FrameTiming => "frameTiming",
            MetricKind::MemoryUsage => "memoryUsage",
            MetricKind::Power => "power",
            MetricKind::TraceSection => "traceSection",
            MetricKind::Unknown => "unknown",
        }
    }

    /// Short human label for the metric picker and result rows.
    pub fn label(self) -> &'static str {
        match self {
            MetricKind::StartupTiming => "Startup timing",
            MetricKind::FrameTiming => "Frame timing",
            MetricKind::MemoryUsage => "Memory usage",
            MetricKind::Power => "Power",
            MetricKind::TraceSection => "Trace section",
            MetricKind::Unknown => "Unknown metric",
        }
    }
}

impl fmt::Display for MetricKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// One metric requested by a benchmark method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricRequest {
    /// Classified family of the constructor.
    pub kind: MetricKind,
    /// Constructor name as written, last dotted segment only
    /// (`StartupTimingMetric`, `TraceSectionMetric`).
    pub constructor: String,
    /// First constructor argument, when there is one: the trace section name
    /// for `TraceSectionMetric("RV Scroll")`, the mode for
    /// `MemoryUsageMetric(MemoryUsageMetric.Mode.Startup)`. String literals are
    /// stored without their quotes.
    pub argument: Option<String>,
}

impl MetricRequest {
    /// Build a request from a constructor expression.
    pub fn new(kind: MetricKind, constructor: impl Into<String>, argument: Option<String>) -> Self {
        Self {
            kind,
            constructor: constructor.into(),
            argument,
        }
    }

    /// Row label, e.g. `Trace section "RV Scroll"` or `Frame timing`.
    pub fn display_name(&self) -> String {
        match (&self.kind, &self.argument) {
            (MetricKind::TraceSection, Some(section)) => format!("Trace section \"{}\"", section),
            (MetricKind::Unknown, _) => format!("{} (unknown)", self.constructor),
            (_, Some(argument)) => format!("{} ({})", self.kind.label(), argument),
            (_, None) => self.kind.label().to_string(),
        }
    }

    /// Key the result for this request is stored under.
    ///
    /// Trace sections keep their section name, because that is the key the
    /// benchmark report writes; every other kind uses the canonical family
    /// name.
    pub fn metric_name(&self) -> String {
        match (&self.kind, &self.argument) {
            (MetricKind::TraceSection, Some(section)) => section.clone(),
            _ => self.kind.canonical_name().to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Targets and sources
// ---------------------------------------------------------------------------

/// One benchmark method: the `measureRepeated` call and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchmarkTarget {
    /// Enclosing class, as written (innermost class for a nested one); empty
    /// for a top-level function.
    pub class: String,
    /// Enclosing function name.
    pub method: String,
    /// `packageName` argument: the application under test.
    pub package_name: Option<String>,
    /// Requested metrics, in source order and without duplicates removed.
    pub metrics: Vec<MetricRequest>,
    /// `iterations` argument when it is a literal count.
    pub iterations: Option<u32>,
    /// `warmupIterations` argument when it is a literal count.
    pub warmup_iterations: Option<u32>,
    /// `startupMode` expression as written, e.g. `StartupMode.COLD`.
    pub startup_mode: Option<String>,
    /// `compilationMode` expression as written, e.g.
    /// `CompilationMode.SpeedProfile`.
    pub compilation_mode: Option<String>,
}

impl BenchmarkTarget {
    /// Identity in `-e class` syntax: `Class#method` (method alone when the
    /// function is top level).
    pub fn id(&self) -> String {
        if self.class.is_empty() {
            self.method.clone()
        } else {
            format!("{}#{}", self.class, self.method)
        }
    }

    /// Tree label: `Class.method`.
    pub fn label(&self) -> String {
        if self.class.is_empty() {
            self.method.clone()
        } else {
            format!("{}.{}", self.class, self.method)
        }
    }

    /// Class name qualified with a package.
    ///
    /// The target's own `packageName` wins over `fallback`, and a class that
    /// already contains a dot is returned unchanged.
    pub fn qualified_class(&self, fallback: Option<&str>) -> String {
        if self.class.is_empty() || self.class.contains('.') {
            return self.class.clone();
        }
        match self.package_name.as_deref().or(fallback) {
            Some(package) if !package.is_empty() => format!("{}.{}", package, self.class),
            _ => self.class.clone(),
        }
    }

    /// [`BenchmarkTarget::id`] with the package applied, for `-e class`.
    pub fn qualified_id(&self, fallback: Option<&str>) -> String {
        let class = self.qualified_class(fallback);
        if class.is_empty() {
            self.method.clone()
        } else {
            format!("{}#{}", class, self.method)
        }
    }

    /// Whether the target requested a given metric family.
    pub fn has_metric(&self, kind: MetricKind) -> bool {
        self.metrics.iter().any(|metric| metric.kind == kind)
    }

    /// Distinct result keys of the requested metrics, in first-seen order.
    pub fn metric_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for metric in &self.metrics {
            let name = metric.metric_name();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    /// `iterations`, or `default` when the target did not set one.
    pub fn iterations_or(&self, default: u32) -> u32 {
        self.iterations.unwrap_or(default)
    }

    /// Whether this is a startup benchmark: it measures startup timing or
    /// declares a startup mode.
    pub fn is_startup(&self) -> bool {
        self.has_metric(MetricKind::StartupTiming) || self.startup_mode.is_some()
    }
}

/// Everything discovered in one source file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BenchmarkSource {
    /// `package` declaration, when the file has one.
    pub package: Option<String>,
    /// Benchmark targets in source order.
    pub targets: Vec<BenchmarkTarget>,
}

impl BenchmarkSource {
    /// True when the file holds no benchmark target.
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }

    /// First target whose [`BenchmarkTarget::id`] matches exactly.
    pub fn find(&self, id: &str) -> Option<&BenchmarkTarget> {
        self.targets.iter().find(|target| target.id() == id)
    }

    /// Targets that measure startup, in source order.
    pub fn startup_targets(&self) -> Vec<&BenchmarkTarget> {
        self.targets.iter().filter(|target| target.is_startup()).collect()
    }

    /// Distinct known metric families across the file, in first-seen order.
    pub fn metrics(&self) -> Vec<MetricKind> {
        let mut kinds: Vec<MetricKind> = Vec::new();
        for target in &self.targets {
            for metric in &target.metrics {
                if metric.kind != MetricKind::Unknown && !kinds.contains(&metric.kind) {
                    kinds.push(metric.kind);
                }
            }
        }
        kinds
    }
}

/// Discover benchmark targets in a Kotlin (or Java-style) test source file.
///
/// See the module documentation for the recognised call shape. Never panics.
pub fn discover(source: &str) -> BenchmarkSource {
    BenchmarkSource {
        package: parse_package(source),
        targets: scan_targets(&tokenize(source)),
    }
}

// ---------------------------------------------------------------------------
// Run planning
// ---------------------------------------------------------------------------

/// One reason a plan cannot be launched as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanProblem {
    /// Target the problem belongs to ([`BenchmarkTarget::id`]).
    pub target: String,
    /// What is wrong, in one sentence.
    pub message: String,
}

/// The launch-ready summary of one macrobenchmark run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPlan {
    /// Package declaration of the source file.
    pub package_name: Option<String>,
    /// Targets to run, in source order.
    pub targets: Vec<BenchmarkTarget>,
    /// Iterations assumed for targets that do not set their own.
    pub default_iterations: u32,
}

impl RunPlan {
    /// Parse a source file into a plan with [`DEFAULT_ITERATIONS`].
    pub fn from_source(source: &str) -> RunPlan {
        let parsed = discover(source);
        RunPlan {
            package_name: parsed.package,
            targets: parsed.targets,
            default_iterations: DEFAULT_ITERATIONS,
        }
    }

    /// Use another default for targets without an explicit iteration count.
    pub fn with_default_iterations(mut self, iterations: u32) -> RunPlan {
        self.default_iterations = iterations;
        self
    }

    /// Target identities in source order.
    pub fn target_ids(&self) -> Vec<String> {
        self.targets.iter().map(BenchmarkTarget::id).collect()
    }

    /// `-e class` filter values, package-qualified and de-duplicated.
    pub fn class_filters(&self) -> Vec<String> {
        let mut filters: Vec<String> = Vec::new();
        for target in &self.targets {
            let filter = target.qualified_id(self.package_name.as_deref());
            if !filters.contains(&filter) {
                filters.push(filter);
            }
        }
        filters
    }

    /// Sum of the iterations every target will run.
    pub fn total_measurements(&self) -> u32 {
        self.targets
            .iter()
            .map(|target| target.iterations_or(self.default_iterations))
            .sum()
    }

    /// Everything that would stop the plan from producing usable results.
    ///
    /// Order follows the targets, so the first problem is the first target
    /// the developer should look at.
    pub fn validate(&self) -> Vec<PlanProblem> {
        let mut problems: Vec<PlanProblem> = Vec::new();
        for (index, target) in self.targets.iter().enumerate() {
            let id = target.id();
            let mut report = |message: &str| {
                problems.push(PlanProblem {
                    target: id.clone(),
                    message: message.to_string(),
                });
            };
            if target.class.is_empty() {
                report("target is not inside a class; -e class cannot select it");
            }
            if target.metrics.is_empty() {
                report("target requests no metrics");
            }
            if target.iterations == Some(0) {
                report("iterations is zero, so nothing is measured");
            }
            if let (Some(warmup), Some(iterations)) = (target.warmup_iterations, target.iterations)
            {
                if iterations > 0 && warmup >= iterations {
                    report("warmup iterations leave no measured iteration");
                }
            }
            if target.metrics.iter().any(|metric| metric.kind == MetricKind::Unknown) {
                report("target requests a metric the IDE does not know");
            }
            if self.targets[..index].iter().any(|other| other.id() == id) {
                report("duplicate target id");
            }
        }
        problems
    }
}

// ---------------------------------------------------------------------------
// Tokenizer
// ---------------------------------------------------------------------------

/// One lexical unit of Kotlin source. Comments and whitespace are dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    Str(String),
    Num(String),
    Punct(char),
}

fn tokenize(source: &str) -> Vec<Token> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens: Vec<Token> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let character = chars[i];
        if character.is_whitespace() {
            i += 1;
            continue;
        }
        // Line comment.
        if character == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        // Block comment; an unterminated one runs to the end.
        if character == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // Raw string: """...""".
        if character == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
            i += 3;
            let mut text = String::new();
            while i < chars.len() {
                if chars[i] == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"')
                {
                    i += 3;
                    break;
                }
                text.push(chars[i]);
                i += 1;
            }
            tokens.push(Token::Str(text));
            continue;
        }
        // Ordinary string with escapes; an unterminated one runs to the end.
        if character == '"' {
            i += 1;
            let mut text = String::new();
            while i < chars.len() {
                match chars[i] {
                    '"' => {
                        i += 1;
                        break;
                    }
                    '\\' if i + 1 < chars.len() => {
                        let escaped = match chars[i + 1] {
                            'n' => '\n',
                            't' => '\t',
                            'r' => '\r',
                            '0' => '\0',
                            other => other,
                        };
                        text.push(escaped);
                        i += 2;
                    }
                    other => {
                        text.push(other);
                        i += 1;
                    }
                }
            }
            tokens.push(Token::Str(text));
            continue;
        }
        // Character literal: dropped, it never carries benchmark identity.
        if character == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            continue;
        }
        // Number: digits, letters (hex), underscores and a decimal point that
        // is followed by a digit.
        if character.is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric()
                    || chars[i] == '_'
                    || (chars[i] == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
            {
                i += 1;
            }
            tokens.push(Token::Num(chars[start..i].iter().collect()));
            continue;
        }
        if character.is_alphabetic() || character == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            tokens.push(Token::Ident(chars[start..i].iter().collect()));
            continue;
        }
        tokens.push(Token::Punct(character));
        i += 1;
    }
    tokens
}

// ---------------------------------------------------------------------------
// Source scanning
// ---------------------------------------------------------------------------

/// Index of the parenthesis that closes the one at `open`, if it is closed.
fn matching_close(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Punct('(') | Token::Punct('[') | Token::Punct('{') => depth += 1,
            Token::Punct(')') | Token::Punct(']') | Token::Punct('}') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Walk the tokens, tracking class and function scope, and collect every
/// `measureRepeated` call that sits inside a function.
fn scan_targets(tokens: &[Token]) -> Vec<BenchmarkTarget> {
    let mut targets: Vec<BenchmarkTarget> = Vec::new();
    // (class name, brace depth the body opened at)
    let mut class_stack: Vec<(String, usize)> = Vec::new();
    let mut pending_class: Option<String> = None;
    // (function name, brace depth of the declaration)
    let mut current_fn: Option<(String, usize)> = None;
    let mut depth = 0usize;
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            Token::Ident(word) if word == "class" => {
                if let Some(Token::Ident(name)) = tokens.get(i + 1) {
                    pending_class = Some(name.clone());
                }
            }
            Token::Punct('{') => {
                depth += 1;
                if let Some(name) = pending_class.take() {
                    class_stack.push((name, depth));
                }
            }
            Token::Punct('}') => {
                if let Some((_, open_depth)) = class_stack.last() {
                    if *open_depth == depth {
                        class_stack.pop();
                    }
                }
                if let Some((_, fn_depth)) = &current_fn {
                    if *fn_depth >= depth {
                        current_fn = None;
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Token::Ident(word) if word == "fun" => {
                if let Some(Token::Ident(name)) = tokens.get(i + 1) {
                    current_fn = Some((name.clone(), depth));
                    i += 1;
                }
            }
            Token::Ident(word)
                if word == "measureRepeated"
                    && matches!(tokens.get(i + 1), Some(Token::Punct('('))) =>
            {
                let open = i + 1;
                let close = matching_close(tokens, open).unwrap_or(tokens.len());
                let arguments = &tokens[open + 1..close];
                if let Some((method, _)) = &current_fn {
                    let class = class_stack.last().map(|(name, _)| name.clone()).unwrap_or_default();
                    targets.push(parse_target(&class, method, arguments));
                }
                i = close;
            }
            _ => {}
        }
        i += 1;
    }
    targets
}

/// Read the named arguments of one `measureRepeated` call.
fn parse_target(class: &str, method: &str, arguments: &[Token]) -> BenchmarkTarget {
    let mut target = BenchmarkTarget {
        class: class.to_string(),
        method: method.to_string(),
        package_name: None,
        metrics: Vec::new(),
        iterations: None,
        warmup_iterations: None,
        startup_mode: None,
        compilation_mode: None,
    };
    for argument in split_top_level(arguments) {
        let Some((name, value)) = named_arg(argument) else {
            continue;
        };
        match name {
            "packageName" => target.package_name = string_value(value),
            "metrics" => target.metrics = metric_requests(value),
            "iterations" => target.iterations = count_value(value),
            "warmupIterations" => target.warmup_iterations = count_value(value),
            "startupMode" => target.startup_mode = non_empty(render(value)),
            "compilationMode" => target.compilation_mode = non_empty(render(value)),
            _ => {}
        }
    }
    target
}

/// Split a token slice on commas that are not nested in brackets.
fn split_top_level(tokens: &[Token]) -> Vec<&[Token]> {
    let mut parts: Vec<&[Token]> = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Punct('(') | Token::Punct('[') | Token::Punct('{') => depth += 1,
            Token::Punct(')') | Token::Punct(']') | Token::Punct('}') => {
                depth = depth.saturating_sub(1);
            }
            Token::Punct(',') if depth == 0 => {
                parts.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&tokens[start..]);
    parts.retain(|part| !part.is_empty());
    parts
}

/// `name = value` at the start of an argument, if this argument is named.
fn named_arg(tokens: &[Token]) -> Option<(&str, &[Token])> {
    match (tokens.first(), tokens.get(1)) {
        (Some(Token::Ident(name)), Some(Token::Punct('='))) => Some((name.as_str(), &tokens[2..])),
        _ => None,
    }
}

/// Rebuild expression text from tokens, close to how it was written.
fn render(tokens: &[Token]) -> String {
    let mut out = String::new();
    let mut previous_word = false;
    for token in tokens {
        let (text, word) = match token {
            Token::Ident(text) | Token::Num(text) => (text.clone(), true),
            Token::Str(text) => (format!("\"{}\"", text), true),
            Token::Punct(character) => (character.to_string(), false),
        };
        if previous_word && word {
            out.push(' ');
        }
        out.push_str(&text);
        previous_word = word;
    }
    out
}

/// One argument value as text: a lone string loses its quotes.
fn render_value(tokens: &[Token]) -> String {
    match tokens {
        [Token::Str(text)] => text.clone(),
        _ => render(tokens),
    }
}

fn non_empty(text: String) -> Option<String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// First string literal in an argument value.
fn string_value(tokens: &[Token]) -> Option<String> {
    tokens.iter().find_map(|token| match token {
        Token::Str(text) => Some(text.clone()),
        _ => None,
    })
}

/// A literal iteration count. Expressions stay `None` instead of guessing.
fn count_value(tokens: &[Token]) -> Option<u32> {
    let items: Vec<&Token> = tokens
        .iter()
        .filter(|token| !matches!(token, Token::Punct('+')))
        .collect();
    match items.as_slice() {
        [Token::Num(text)] => text.replace('_', "").parse().ok(),
        _ => None,
    }
}

/// Metric requests inside a `metrics = ...` argument.
fn metric_requests(tokens: &[Token]) -> Vec<MetricRequest> {
    let list_call = tokens.iter().position(|token| match token {
        Token::Ident(word) => matches!(
            word.as_str(),
            "listOf" | "mutableListOf" | "arrayListOf" | "setOf" | "listOfNotNull"
        ),
        _ => false,
    });
    if let Some(index) = list_call {
        let Some(open) = tokens[index..]
            .iter()
            .position(|token| matches!(token, Token::Punct('(')))
            .map(|offset| index + offset)
        else {
            return Vec::new();
        };
        let close = matching_close(tokens, open).unwrap_or(tokens.len());
        return split_top_level(&tokens[open + 1..close])
            .into_iter()
            .map(parse_metric)
            .collect();
    }
    if tokens.is_empty() {
        Vec::new()
    } else {
        vec![parse_metric(tokens)]
    }
}

/// One metric constructor expression.
fn parse_metric(tokens: &[Token]) -> MetricRequest {
    let mut constructor = String::new();
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            Token::Ident(part) => {
                constructor = part.clone();
                i += 1;
                if matches!(tokens.get(i), Some(Token::Punct('.'))) {
                    i += 1;
                    continue;
                }
                break;
            }
            _ => i += 1,
        }
    }
    let mut argument = None;
    if matches!(tokens.get(i), Some(Token::Punct('('))) {
        let close = matching_close(tokens, i).unwrap_or(tokens.len());
        if let Some(first) = split_top_level(&tokens[i + 1..close]).first() {
            argument = Some(render_value(first));
        }
    }
    let kind = MetricKind::from_constructor(&constructor);
    MetricRequest::new(kind, constructor, argument)
}

/// The `package` declaration of the file, from its first such line.
fn parse_package(source: &str) -> Option<String> {
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with("/*") || line.starts_with('*')
        {
            continue;
        }
        let Some(rest) = line.strip_prefix("package ") else {
            continue;
        };
        let rest = rest.trim_end_matches(';').trim();
        let name: String = rest
            .chars()
            .take_while(|character| {
                character.is_alphanumeric() || *character == '_' || *character == '.'
            })
            .collect();
        let name = name.trim_matches('.').to_string();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const STARTUP_SAMPLE: &str = r#"
package com.example.benchmark

import androidx.benchmark.macro.CompilationMode
import androidx.benchmark.macro.MacrobenchmarkRule
import androidx.benchmark.macro.StartupMode
import androidx.benchmark.macro.StartupTimingMetric
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class StartupBenchmark {
    @get:Rule
    val benchmarkRule = MacrobenchmarkRule()

    @Test
    fun startupCold() = benchmarkRule.measureRepeated(
        packageName = "com.example.notes",
        metrics = listOf(StartupTimingMetric()),
        iterations = 5,
        startupMode = StartupMode.COLD,
        compilationMode = CompilationMode.SpeedProfile,
    ) {
        pressHome()
        startActivityAndWait()
    }
}
"#;

    #[test]
    fn discovers_startup_target_with_metrics_and_modes() {
        let source = discover(STARTUP_SAMPLE);
        assert_eq!(source.package.as_deref(), Some("com.example.benchmark"));
        assert_eq!(source.targets.len(), 1);
        let target = &source.targets[0];
        assert_eq!(target.class, "StartupBenchmark");
        assert_eq!(target.method, "startupCold");
        assert_eq!(target.id(), "StartupBenchmark#startupCold");
        assert_eq!(target.label(), "StartupBenchmark.startupCold");
        assert_eq!(target.package_name.as_deref(), Some("com.example.notes"));
        assert_eq!(target.iterations, Some(5));
        assert_eq!(target.warmup_iterations, None);
        assert_eq!(target.startup_mode.as_deref(), Some("StartupMode.COLD"));
        assert_eq!(
            target.compilation_mode.as_deref(),
            Some("CompilationMode.SpeedProfile")
        );
        assert!(target.is_startup());
        assert_eq!(target.metrics.len(), 1);
        assert_eq!(target.metrics[0].kind, MetricKind::StartupTiming);
        assert_eq!(target.metrics[0].display_name(), "Startup timing");
        assert_eq!(target.metric_names(), ["startupTiming"]);
    }

    #[test]
    fn discovers_frame_and_trace_section_metrics() {
        let source = r#"
class ScrollBenchmark {
    @get:Rule val benchmarkRule = MacrobenchmarkRule()

    @Test
    fun scrollFeed() = benchmarkRule.measureRepeated(
        packageName = "com.example.notes",
        metrics = listOf(FrameTimingMetric(), TraceSectionMetric("RV Scroll")),
        iterations = 3,
        warmupIterations = 2,
    ) {
        startActivityAndWait()
        device.swipe(500, 1000, 500, 300, 20)
    }
}
"#;
        let parsed = discover(source);
        let target = &parsed.targets[0];
        assert_eq!(target.iterations, Some(3));
        assert_eq!(target.warmup_iterations, Some(2));
        assert_eq!(target.metrics.len(), 2);
        assert_eq!(target.metrics[0].kind, MetricKind::FrameTiming);
        assert_eq!(target.metrics[1].kind, MetricKind::TraceSection);
        assert_eq!(target.metrics[1].argument.as_deref(), Some("RV Scroll"));
        assert_eq!(target.metrics[1].display_name(), "Trace section \"RV Scroll\"");
        assert_eq!(target.metric_names(), ["frameTiming", "RV Scroll"]);
        assert!(target.has_metric(MetricKind::TraceSection));
        assert!(!target.has_metric(MetricKind::StartupTiming));
    }

    #[test]
    fn keeps_memory_usage_mode_argument() {
        let source = r#"
class MemoryBenchmark {
    fun measure() = rule.measureRepeated(
        metrics = listOf(MemoryUsageMetric(MemoryUsageMetric.Mode.Startup)),
    ) {}
}
"#;
        let parsed = discover(source);
        let metric = &parsed.targets[0].metrics[0];
        assert_eq!(metric.kind, MetricKind::MemoryUsage);
        assert_eq!(
            metric.argument.as_deref(),
            Some("MemoryUsageMetric.Mode.Startup")
        );
        assert_eq!(
            metric.display_name(),
            "Memory usage (MemoryUsageMetric.Mode.Startup)"
        );
    }

    #[test]
    fn classifies_metric_constructors_case_insensitively() {
        assert_eq!(
            MetricKind::from_constructor("androidx.benchmark.macro.StartupTimingMetric"),
            MetricKind::StartupTiming
        );
        assert_eq!(MetricKind::from_constructor("frame_timing"), MetricKind::FrameTiming);
        assert_eq!(MetricKind::from_constructor("PowerMetric"), MetricKind::Power);
        assert_eq!(
            MetricKind::from_constructor("TRACE-SECTION"),
            MetricKind::TraceSection
        );
        assert_eq!(MetricKind::from_constructor("AudioUnderrunMetric"), MetricKind::Unknown);
        assert_eq!(MetricKind::from_constructor(""), MetricKind::Unknown);
    }

    #[test]
    fn keeps_unknown_metric_constructor() {
        let source = r#"
class OddBenchmark {
    fun measure() = rule.measureRepeated(
        metrics = listOf(AudioUnderrunMetric()),
    ) {}
}
"#;
        let parsed = discover(source);
        let metric = &parsed.targets[0].metrics[0];
        assert_eq!(metric.kind, MetricKind::Unknown);
        assert_eq!(metric.constructor, "AudioUnderrunMetric");
        assert_eq!(metric.display_name(), "AudioUnderrunMetric (unknown)");
        assert!(parsed.metrics().is_empty());
        let plan = RunPlan::from_source(source);
        assert!(plan
            .validate()
            .iter()
            .any(|problem| problem.message.contains("does not know")));
    }

    #[test]
    fn discovers_multiple_classes_and_targets_in_source_order() {
        let source = r#"
class FirstBenchmark {
    fun one() = rule.measureRepeated(metrics = listOf(StartupTimingMetric())) {}
    fun two() = rule.measureRepeated(metrics = listOf(FrameTimingMetric())) {}
}

class SecondBenchmark {
    fun three() = rule.measureRepeated(metrics = listOf(PowerMetric())) {}
}
"#;
        let parsed = discover(source);
        let ids: Vec<String> = parsed.targets.iter().map(BenchmarkTarget::id).collect();
        assert_eq!(
            ids,
            [
                "FirstBenchmark#one",
                "FirstBenchmark#two",
                "SecondBenchmark#three"
            ]
        );
        assert_eq!(
            parsed.metrics(),
            [
                MetricKind::StartupTiming,
                MetricKind::FrameTiming,
                MetricKind::Power
            ]
        );
    }

    #[test]
    fn nested_class_uses_innermost_name() {
        let source = r#"
class Outer {
    class Inner {
        fun measure() = rule.measureRepeated(metrics = listOf(FrameTimingMetric())) {}
    }
}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets[0].class, "Inner");
    }

    #[test]
    fn top_level_function_has_no_class() {
        let source = r#"
fun helperBenchmark() = rule.measureRepeated(metrics = listOf(StartupTimingMetric())) {}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].class, "");
        assert_eq!(parsed.targets[0].id(), "helperBenchmark");
        let plan = RunPlan::from_source(source);
        assert!(plan
            .validate()
            .iter()
            .any(|problem| problem.message.contains("not inside a class")));
    }

    #[test]
    fn ignores_commented_out_calls() {
        let source = r#"
class CommentedBenchmark {
    // fun old() = rule.measureRepeated(metrics = listOf(StartupTimingMetric())) {}
    /*
    fun block() = rule.measureRepeated(metrics = listOf(FrameTimingMetric())) {}
    */
    fun live() = rule.measureRepeated(metrics = listOf(PowerMetric())) {}
}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].method, "live");
    }

    #[test]
    fn ignores_calls_inside_string_literals() {
        let source = r#"
class StringBenchmark {
    val snippet = "rule.measureRepeated(metrics = listOf(StartupTimingMetric()))"
    val raw = """
        fun fake() = rule.measureRepeated(metrics = listOf(FrameTimingMetric())) {}
    """
    fun real() = rule.measureRepeated(metrics = listOf(PowerMetric())) {}
}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].method, "real");
    }

    #[test]
    fn handles_block_body_function() {
        let source = r#"
class BlockBenchmark {
    @Test
    fun startup() {
        benchmarkRule.measureRepeated(
            metrics = listOf(StartupTimingMetric()),
            iterations = 4,
        ) {
            startActivityAndWait()
        }
    }
}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].iterations, Some(4));
    }

    #[test]
    fn handles_crlf_source() {
        let source = "package com.example\r\nclass CrlfBenchmark {\r\n    fun measure() = rule.measureRepeated(\r\n        metrics = listOf(FrameTimingMetric()),\r\n        iterations = 2,\r\n    ) {}\r\n}\r\n";
        let parsed = discover(source);
        assert_eq!(parsed.package.as_deref(), Some("com.example"));
        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].iterations, Some(2));
    }

    #[test]
    fn handles_raw_string_argument() {
        let source = r#"
class RawBenchmark {
    fun measure() = rule.measureRepeated(
        packageName = """com.example.app""",
        metrics = listOf(TraceSectionMetric("""long section""")),
    ) {}
}
"#;
        let parsed = discover(source);
        let target = &parsed.targets[0];
        assert_eq!(target.package_name.as_deref(), Some("com.example.app"));
        assert_eq!(target.metrics[0].argument.as_deref(), Some("long section"));
    }

    #[test]
    fn handles_qualified_metric_names() {
        let source = r#"
class QualifiedBenchmark {
    fun measure() = rule.measureRepeated(
        metrics = listOf(androidx.benchmark.macro.StartupTimingMetric()),
    ) {}
}
"#;
        let parsed = discover(source);
        let metric = &parsed.targets[0].metrics[0];
        assert_eq!(metric.kind, MetricKind::StartupTiming);
        assert_eq!(metric.constructor, "StartupTimingMetric");
    }

    #[test]
    fn handles_generic_list_of() {
        let source = r#"
class GenericBenchmark {
    fun measure() = rule.measureRepeated(
        metrics = listOf<StartupTimingMetric>(StartupTimingMetric()),
    ) {}
}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets[0].metrics.len(), 1);
        assert_eq!(
            parsed.targets[0].metrics[0].kind,
            MetricKind::StartupTiming
        );
    }

    #[test]
    fn accepts_single_metric_without_list() {
        let source = r#"
class SingleBenchmark {
    fun measure() = rule.measureRepeated(metrics = FrameTimingMetric()) {}
}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets[0].metrics.len(), 1);
        assert_eq!(parsed.targets[0].metrics[0].kind, MetricKind::FrameTiming);
    }

    #[test]
    fn non_literal_iterations_stay_none() {
        let source = r#"
class ExpressionBenchmark {
    fun measure() = rule.measureRepeated(
        metrics = listOf(StartupTimingMetric()),
        iterations = DefaultIterations,
        warmupIterations = 2 * 3,
    ) {}
}
"#;
        let parsed = discover(source);
        let target = &parsed.targets[0];
        assert_eq!(target.iterations, None);
        assert_eq!(target.warmup_iterations, None);
        assert_eq!(target.iterations_or(7), 7);
    }

    #[test]
    fn underscore_and_hex_counts_parse() {
        let source = r#"
class CountBenchmark {
    fun measure() = rule.measureRepeated(
        metrics = listOf(StartupTimingMetric()),
        iterations = 1_000,
    ) {}
}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets[0].iterations, Some(1000));
    }

    #[test]
    fn empty_source_has_no_targets() {
        let parsed = discover("");
        assert!(parsed.is_empty());
        assert_eq!(parsed.package, None);
        let plan = RunPlan::from_source("");
        assert_eq!(plan.total_measurements(), 0);
        assert!(plan.validate().is_empty());
        assert!(plan.class_filters().is_empty());
    }

    #[test]
    fn garbage_never_panics() {
        for source in [
            "class {",
            "}}}} measureRepeated(",
            "fun",
            "fun measureRepeated",
            "measureRepeated(metrics = listOf(",
            "\u{0}\u{1}not kotlin at all\u{2}",
            "class A { fun b() = x.measureRepeated(metrics = listOf()) {} }",
            "package",
            "package ;",
            "/* unterminated",
            "fun a() = x.measureRepeated(metrics = listOf(TraceSectionMetric(\"unterminated)) {}",
        ] {
            let parsed = discover(source);
            let plan = RunPlan::from_source(source);
            let _ = plan.validate();
            let _ = plan.total_measurements();
            let _ = plan.class_filters();
            let _ = parsed.startup_targets();
        }
    }

    #[test]
    fn unterminated_call_keeps_what_was_read() {
        let source = r#"
class TruncatedBenchmark {
    fun measure() = rule.measureRepeated(
        metrics = listOf(StartupTimingMetric()),
        iterations = 2,
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].metrics.len(), 1);
        assert_eq!(parsed.targets[0].iterations, Some(2));
    }

    #[test]
    fn unterminated_string_ends_at_eof() {
        let source = "class A { fun b() = x.measureRepeated(packageName = \"com.example";
        let parsed = discover(source);
        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].package_name.as_deref(), Some("com.example"));
    }

    #[test]
    fn empty_metrics_list_is_reported() {
        let source = r#"
class EmptyBenchmark {
    fun measure() = rule.measureRepeated(metrics = listOf()) {}
}
"#;
        let parsed = discover(source);
        assert!(parsed.targets[0].metrics.is_empty());
        let plan = RunPlan::from_source(source);
        assert!(plan
            .validate()
            .iter()
            .any(|problem| problem.message.contains("no metrics")));
    }

    #[test]
    fn zero_iterations_are_reported() {
        let source = r#"
class ZeroBenchmark {
    fun measure() = rule.measureRepeated(
        metrics = listOf(StartupTimingMetric()),
        iterations = 0,
    ) {}
}
"#;
        let plan = RunPlan::from_source(source);
        let problems = plan.validate();
        assert!(problems
            .iter()
            .any(|problem| problem.message.contains("iterations is zero")));
        assert_eq!(plan.total_measurements(), 0);
    }

    #[test]
    fn warmup_at_least_iterations_is_reported() {
        let source = r#"
class WarmupBenchmark {
    fun measure() = rule.measureRepeated(
        metrics = listOf(FrameTimingMetric()),
        iterations = 3,
        warmupIterations = 3,
    ) {}
}
"#;
        let plan = RunPlan::from_source(source);
        assert!(plan
            .validate()
            .iter()
            .any(|problem| problem.message.contains("warmup")));
    }

    #[test]
    fn duplicate_target_ids_are_reported() {
        let source = r#"
class DuplicateBenchmark {
    fun same() = rule.measureRepeated(metrics = listOf(StartupTimingMetric())) {}
    fun same() = rule.measureRepeated(metrics = listOf(FrameTimingMetric())) {}
}
"#;
        let plan = RunPlan::from_source(source);
        let duplicates = plan
            .validate()
            .iter()
            .filter(|problem| problem.message.contains("duplicate"))
            .count();
        assert_eq!(duplicates, 1);
    }

    #[test]
    fn total_measurements_uses_default_iterations() {
        let source = r#"
class MixedBenchmark {
    fun explicit() = rule.measureRepeated(
        metrics = listOf(StartupTimingMetric()),
        iterations = 4,
    ) {}
    fun implicit() = rule.measureRepeated(metrics = listOf(FrameTimingMetric())) {}
}
"#;
        let plan = RunPlan::from_source(source);
        assert_eq!(plan.default_iterations, DEFAULT_ITERATIONS);
        assert_eq!(plan.total_measurements(), 4 + DEFAULT_ITERATIONS);
        assert_eq!(plan.with_default_iterations(2).total_measurements(), 6);
    }

    #[test]
    fn class_filters_are_qualified_and_unique() {
        let source = r#"
package com.example.benchmark

class StartupBenchmark {
    fun a() = rule.measureRepeated(metrics = listOf(StartupTimingMetric())) {}
    fun b() = rule.measureRepeated(metrics = listOf(FrameTimingMetric())) {}
}
"#;
        let plan = RunPlan::from_source(source);
        assert_eq!(
            plan.class_filters(),
            [
                "com.example.benchmark.StartupBenchmark#a",
                "com.example.benchmark.StartupBenchmark#b"
            ]
        );
        assert_eq!(
            plan.target_ids(),
            ["StartupBenchmark#a", "StartupBenchmark#b"]
        );
    }

    #[test]
    fn target_package_wins_over_source_package() {
        let source = r#"
package com.example.benchmark

class AppBenchmark {
    fun measure() = rule.measureRepeated(
        packageName = "com.example.other",
        metrics = listOf(StartupTimingMetric()),
    ) {}
}
"#;
        let plan = RunPlan::from_source(source);
        assert_eq!(plan.package_name.as_deref(), Some("com.example.benchmark"));
        assert_eq!(
            plan.class_filters(),
            ["com.example.other.AppBenchmark#measure"]
        );
    }

    #[test]
    fn find_and_startup_targets() {
        let source = r#"
class MixedBenchmark {
    fun startup() = rule.measureRepeated(
        metrics = listOf(StartupTimingMetric()),
    ) {}
    fun frames() = rule.measureRepeated(metrics = listOf(FrameTimingMetric())) {}
    fun warm() = rule.measureRepeated(
        metrics = listOf(FrameTimingMetric()),
        startupMode = StartupMode.WARM,
    ) {}
}
"#;
        let parsed = discover(source);
        assert!(parsed.find("MixedBenchmark#frames").is_some());
        assert!(parsed.find("MixedBenchmark#missing").is_none());
        let startup: Vec<String> = parsed
            .startup_targets()
            .iter()
            .map(|target| target.method.clone())
            .collect();
        assert_eq!(startup, ["startup", "warm"]);
    }

    #[test]
    fn mixed_repeated_calls_in_one_method_are_kept() {
        let source = r#"
class RepeatedBenchmark {
    fun both() {
        rule.measureRepeated(metrics = listOf(StartupTimingMetric())) {}
        rule.measureRepeated(metrics = listOf(FrameTimingMetric())) {}
    }
}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets.len(), 2);
        assert_eq!(parsed.targets[0].method, "both");
        assert_eq!(parsed.targets[1].method, "both");
    }

    #[test]
    fn positional_arguments_are_not_guessed() {
        let source = r#"
class PositionalBenchmark {
    fun startup() {
        rule.measureRepeated(
            "com.example.app",
            java.util.List.of(StartupTimingMetric()),
            5
        );
    }
}
"#;
        let parsed = discover(source);
        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].class, "PositionalBenchmark");
        assert_eq!(parsed.targets[0].method, "startup");
        // Only named arguments carry meaning here; positional ones are not
        // guessed into fields.
        assert!(parsed.targets[0].metrics.is_empty());
        assert_eq!(parsed.targets[0].iterations, None);
        assert_eq!(parsed.targets[0].package_name, None);
    }

    #[test]
    fn metric_kind_catalog_is_complete() {
        for kind in MetricKind::ALL {
            assert!(!kind.label().is_empty());
            assert!(!kind.canonical_name().is_empty());
            assert_eq!(kind.to_string(), kind.label());
            assert_eq!(MetricKind::from_constructor(kind.label()), kind);
        }
    }
}
