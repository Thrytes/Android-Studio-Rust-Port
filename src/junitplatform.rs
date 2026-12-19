//! JUnit Platform engine selection for the Test Runner (catalog RS-626).
//!
//! A Gradle test task that uses the JUnit Platform shares one classpath
//! between several *engines*: `junit-jupiter` runs Jupiter tests,
//! `junit-vintage` runs the JUnit 4 tests that predate them,
//! `junit-platform-suite` runs `@Suite` classes, and custom engines (Spock,
//! Kotest, Cucumber) bring their own. A real Android project has a mix of
//! them, so "run the tests in this package" has to decide which engines
//! execute - otherwise the Vintage half silently disappears, or a class
//! visible to two engines runs twice.
//!
//! # Unique IDs
//!
//! The platform identifies every descriptor with a *unique ID*: one
//! bracketed segment per level, separated by `/`:
//!
//! ```text
//! [engine:junit-jupiter]/[class:com.example.CalculatorTest]/[method:addsTwoNumbers()]
//! [engine:junit-jupiter]/[class:com.example.CalculatorTest]/[nested-class:Negative]/[method:rejects()]
//! [engine:junit-jupiter]/[class:com.example.CalculatorTest]/[test-template:rejectsValues(int)]/[test-template-invocation:#1]
//! ```
//!
//! Within a segment value, `\]` and `\\` stand for a literal `]` and `\`.
//!
//! # Engine listings
//!
//! The console launcher prints the engines it found, one per line, with an
//! optional display name in parentheses:
//!
//! ```text
//! junit-jupiter (JUnit Jupiter)
//! junit-vintage (JUnit Vintage)
//! ```
//!
//! # Selection
//!
//! [`EngineSelection`] mirrors the launcher's repeatable
//! `--include-engine <id>` / `--exclude-engine <id>` options and Gradle's
//! `useJUnitPlatform { includeEngines(...) }` block. An empty include list
//! means every engine; an exclude always wins.
//!
//! This module is std-only and self-contained so it can be compiled and
//! tested on its own (`rustc --edition 2021 --test src/junitplatform.rs`).

use std::collections::{BTreeMap, HashSet};
use std::fmt;

/// Engine id of the JUnit Jupiter (JUnit 5) engine.
pub const JUPITER: &str = "junit-jupiter";
/// Engine id of the JUnit Vintage (JUnit 4) engine.
pub const VINTAGE: &str = "junit-vintage";
/// Engine id of the JUnit Platform Suite engine.
pub const SUITE: &str = "junit-platform-suite";

/// The family an engine id belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EngineKind {
    /// `junit-jupiter`, the JUnit 5 engine.
    Jupiter,
    /// `junit-vintage`, the JUnit 4 bridge.
    Vintage,
    /// `junit-platform-suite`, the `@Suite` engine.
    Suite,
    /// Any other engine (Spock, Kotest, Cucumber, a project's own engine).
    Custom,
}

/// Classify an engine id.
///
/// Matching is exact: engine ids are case-sensitive, so `JUnit-Jupiter` is a
/// different (custom) engine as far as the platform is concerned.
pub fn engine_kind(id: &str) -> EngineKind {
    match id {
        JUPITER => EngineKind::Jupiter,
        VINTAGE => EngineKind::Vintage,
        SUITE => EngineKind::Suite,
        _ => EngineKind::Custom,
    }
}

/// Whether `id` has the shape of a JUnit Platform engine id.
///
/// The platform uses lower-case ids made of letters, digits, `.`, `_` and
/// `-` (`junit-jupiter`, `junit-platform-suite`, `spock`). The first
/// character must be a lower-case letter, which also keeps bracketed unique
/// ID fragments and free text out of engine listings.
pub fn valid_engine_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// One bracketed segment of a unique ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// `[engine:junit-jupiter]` - always the first segment of a unique ID.
    Engine(String),
    /// `[class:com.example.CalculatorTest]`.
    Class(String),
    /// `[nested-class:NegativeCases]`.
    NestedClass(String),
    /// `[method:addsTwoNumbers()]`.
    Method(String),
    /// `[test-template:rejectsValues(int)]` - the container of a
    /// parameterized or repeated test.
    TestTemplate(String),
    /// `[test-template-invocation:#1]` - one concrete invocation of a
    /// template.
    Invocation(String),
    /// `[suite:com.example.AllTests]`.
    Suite(String),
    /// Any other segment (`config`, `dynamic-test`, `package`, ...), kept
    /// verbatim so unusual ids still round-trip.
    Other { kind: String, value: String },
}

impl Segment {
    /// The segment type as written inside the brackets.
    pub fn kind(&self) -> &str {
        match self {
            Segment::Engine(_) => "engine",
            Segment::Class(_) => "class",
            Segment::NestedClass(_) => "nested-class",
            Segment::Method(_) => "method",
            Segment::TestTemplate(_) => "test-template",
            Segment::Invocation(_) => "test-template-invocation",
            Segment::Suite(_) => "suite",
            Segment::Other { kind, .. } => kind,
        }
    }

    /// The unescaped segment value, without the surrounding brackets.
    pub fn value(&self) -> &str {
        match self {
            Segment::Engine(value)
            | Segment::Class(value)
            | Segment::NestedClass(value)
            | Segment::Method(value)
            | Segment::TestTemplate(value)
            | Segment::Invocation(value)
            | Segment::Suite(value) => value,
            Segment::Other { value, .. } => value,
        }
    }
}

/// Build the typed segment for one `[kind:value]` pair.
fn segment_from(kind: &str, value: String) -> Segment {
    match kind {
        "engine" => Segment::Engine(value),
        "class" => Segment::Class(value),
        "nested-class" => Segment::NestedClass(value),
        "method" => Segment::Method(value),
        "test-template" => Segment::TestTemplate(value),
        "test-template-invocation" => Segment::Invocation(value),
        "suite" => Segment::Suite(value),
        _ => Segment::Other {
            kind: kind.to_string(),
            value,
        },
    }
}

/// A parsed JUnit Platform unique ID.
///
/// `engine` repeats the first segment for convenient filtering; `segments`
/// keeps the whole path so the id can be rendered back exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestId {
    /// Engine that discovered the test, e.g. `junit-jupiter`.
    pub engine: String,
    /// Every segment, starting with the engine segment.
    pub segments: Vec<Segment>,
}

impl TestId {
    /// Parse a unique ID such as
    /// `[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[method:addsTwoNumbers()]`.
    ///
    /// Segments are separated by `/`; inside a value `\]` and `\\` are
    /// unescaped. The first segment must be a valid `engine` segment.
    /// Malformed input (a missing bracket, a dangling escape, an empty
    /// engine, free text after the id) returns an error, never a panic.
    pub fn parse(text: &str) -> Result<TestId, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty test id".to_string());
        }

        let mut segments = Vec::new();
        let mut rest = text;
        loop {
            let (segment, used) = parse_segment(rest)?;
            segments.push(segment);
            rest = &rest[used..];
            if rest.is_empty() {
                break;
            }
            match rest.strip_prefix('/') {
                Some(after) => rest = after,
                None => {
                    return Err(format!(
                        "expected '/' between segments, found `{rest}`"
                    ))
                }
            }
        }

        let engine = match segments.first() {
            Some(Segment::Engine(id)) => id.clone(),
            Some(_) => return Err("a test id must start with an engine segment".to_string()),
            None => return Err("empty test id".to_string()),
        };
        if !valid_engine_id(&engine) {
            return Err(format!("invalid engine id `{engine}`"));
        }

        Ok(TestId { engine, segments })
    }

    /// The `[class:...]` value, e.g. `com.example.CalculatorTest`.
    pub fn class_name(&self) -> Option<&str> {
        self.segments.iter().find_map(|segment| match segment {
            Segment::Class(class) => Some(class.as_str()),
            _ => None,
        })
    }

    /// The method or template name, e.g. `addsTwoNumbers()` or
    /// `rejectsValues(int)`.
    pub fn method_name(&self) -> Option<&str> {
        self.segments.iter().find_map(|segment| match segment {
            Segment::Method(method) | Segment::TestTemplate(method) => Some(method.as_str()),
            _ => None,
        })
    }

    /// True when the id names a container (engine, class, template) rather
    /// than a leaf test (method, template invocation, dynamic test).
    pub fn is_container(&self) -> bool {
        self.segments.iter().all(|segment| match segment {
            Segment::Method(_) | Segment::Invocation(_) => false,
            Segment::Other { kind, .. } => kind != "dynamic-test",
            _ => true,
        })
    }

    /// The engine family of this id.
    pub fn engine_kind(&self) -> EngineKind {
        engine_kind(&self.engine)
    }

    /// Short human label for the Test Results tree, e.g.
    /// `CalculatorTest > addsTwoNumbers()`.
    ///
    /// Package prefixes are dropped from class and suite names because the
    /// tree already nests by package; nested classes, methods and template
    /// invocations are kept so sibling cases stay distinct.
    pub fn display_name(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for segment in &self.segments {
            match segment {
                Segment::Engine(_) => {}
                Segment::Class(class) => parts.push(short_name(class)),
                Segment::NestedClass(nested) => parts.push(nested.clone()),
                Segment::Method(method) | Segment::TestTemplate(method) => {
                    parts.push(method.clone())
                }
                Segment::Invocation(invocation) => parts.push(invocation.clone()),
                Segment::Suite(suite) => parts.push(short_name(suite)),
                Segment::Other { value, .. } => parts.push(value.clone()),
            }
        }
        if parts.is_empty() {
            self.engine.clone()
        } else {
            parts.join(" > ")
        }
    }
}

/// Drop the package prefix of a class name (`com.example.Foo` -> `Foo`).
fn short_name(class: &str) -> String {
    class.rsplit('.').next().unwrap_or(class).to_string()
}

/// Render a unique ID, escaping `\` and `]` in every value.
impl fmt::Display for TestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, segment) in self.segments.iter().enumerate() {
            if index > 0 {
                f.write_str("/")?;
            }
            write!(f, "[{}:{}]", segment.kind(), escape(segment.value()))?;
        }
        Ok(())
    }
}

/// Escape a segment value for the unique ID format.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if c == '\\' || c == ']' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Parse one `[kind:value]` segment; returns the segment and how many bytes
/// of `text` it consumed.
fn parse_segment(text: &str) -> Result<(Segment, usize), String> {
    let mut chars = text.char_indices().peekable();
    match chars.next() {
        Some((_, '[')) => {}
        _ => return Err("expected '[' at the start of a segment".to_string()),
    }

    let mut kind = String::new();
    loop {
        match chars.next() {
            Some((_, ':')) => break,
            Some((_, ']')) => {
                return Err(format!("segment `[{kind}]` has no ':'"));
            }
            Some((_, c)) => kind.push(c),
            None => return Err("unterminated segment".to_string()),
        }
    }
    if kind.is_empty() {
        return Err("segment has an empty type".to_string());
    }

    let mut value = String::new();
    let end;
    loop {
        match chars.next() {
            Some((_, '\\')) => match chars.next() {
                Some((_, escaped)) => value.push(escaped),
                None => return Err("segment ends in a dangling escape".to_string()),
            },
            Some((index, ']')) => {
                end = index + 1;
                break;
            }
            Some((_, c)) => value.push(c),
            None => return Err(format!("unterminated segment `[{kind}:...`")),
        }
    }

    Ok((segment_from(&kind, value), end))
}

/// One engine found on the test classpath.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engine {
    /// Engine id as it appears in unique IDs and launcher options.
    pub id: String,
    /// Human-readable name from a `--list-engines` line, when present.
    pub display_name: Option<String>,
}

impl Engine {
    /// The family this engine belongs to.
    pub fn kind(&self) -> EngineKind {
        engine_kind(&self.id)
    }
}

/// Parse one engine listing line: `junit-jupiter (JUnit Jupiter)`.
///
/// The display name in parentheses is optional. A leading bullet
/// (`-`, `*`, `•`) is tolerated; anything that is not a valid engine id
/// returns `None`.
pub fn parse_engine(text: &str) -> Option<Engine> {
    let text = text
        .trim()
        .trim_start_matches(|c: char| c == '-' || c == '*' || c == '•' || c == ' ');
    if text.is_empty() {
        return None;
    }

    let (id, display_name) = match text.find('(') {
        Some(open) if text.ends_with(')') => (
            text[..open].trim(),
            Some(text[open + 1..text.len() - 1].trim().to_string()),
        ),
        _ => (text, None),
    };

    if !valid_engine_id(id) {
        return None;
    }

    Some(Engine {
        id: id.to_string(),
        display_name: display_name.filter(|name| !name.is_empty()),
    })
}

/// Parse an engine listing (the console launcher's `--list-engines` output).
///
/// One engine per line; blank lines, duplicates and non-engine lines are
/// dropped while first-seen order is kept.
pub fn discover_engines(text: &str) -> Vec<Engine> {
    let mut seen = HashSet::new();
    let mut engines = Vec::new();
    for line in text.lines() {
        if let Some(engine) = parse_engine(line) {
            if seen.insert(engine.id.clone()) {
                engines.push(engine);
            }
        }
    }
    engines
}

/// Which engines a test run may use.
///
/// Mirrors `--include-engine` / `--exclude-engine`: an empty include list
/// means every engine, and an exclude always wins over an include.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EngineSelection {
    include: Vec<String>,
    exclude: Vec<String>,
}

impl EngineSelection {
    /// Run every engine (the default).
    pub fn all() -> Self {
        EngineSelection::default()
    }

    /// Build a selection from raw lists.
    ///
    /// Entries are trimmed, empties dropped and duplicates collapsed while
    /// order is kept. Ids are not validated here: an unknown id simply never
    /// matches, and [`unknown`](EngineSelection::unknown) can report it.
    pub fn from_lists(include: &[&str], exclude: &[&str]) -> Self {
        EngineSelection {
            include: normalize(include),
            exclude: normalize(exclude),
        }
    }

    /// Run only the listed engines.
    pub fn only(ids: &[&str]) -> Self {
        EngineSelection::from_lists(ids, &[])
    }

    /// Run every engine except the listed ones.
    pub fn without(ids: &[&str]) -> Self {
        EngineSelection::from_lists(&[], ids)
    }

    /// Engine ids that must be present, in order.
    pub fn include(&self) -> &[String] {
        &self.include
    }

    /// Engine ids that must not run, in order.
    pub fn exclude(&self) -> &[String] {
        &self.exclude
    }

    /// Whether `engine` runs under this selection.
    pub fn selects(&self, engine: &str) -> bool {
        if self.exclude.iter().any(|id| id == engine) {
            return false;
        }
        self.include.is_empty() || self.include.iter().any(|id| id == engine)
    }

    /// True when nothing is filtered out.
    pub fn is_all(&self) -> bool {
        self.include.is_empty() && self.exclude.is_empty()
    }

    /// Console launcher arguments: one `--include-engine <id>` per include,
    /// then one `--exclude-engine <id>` per exclude.
    pub fn console_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        for id in &self.include {
            args.push("--include-engine".to_string());
            args.push(id.clone());
        }
        for id in &self.exclude {
            args.push("--exclude-engine".to_string());
            args.push(id.clone());
        }
        args
    }

    /// The equivalent Gradle configuration block.
    ///
    /// With no filters this is plain `useJUnitPlatform()`; otherwise the
    /// include and exclude lists are written as `includeEngines` and
    /// `excludeEngines` calls.
    pub fn gradle_snippet(&self) -> String {
        if self.is_all() {
            return "useJUnitPlatform()".to_string();
        }
        let mut snippet = String::from("useJUnitPlatform {\n");
        if !self.include.is_empty() {
            snippet.push_str(&format!("    includeEngines({})\n", quoted(&self.include)));
        }
        if !self.exclude.is_empty() {
            snippet.push_str(&format!("    excludeEngines({})\n", quoted(&self.exclude)));
        }
        snippet.push('}');
        snippet
    }

    /// One-line description: `all engines`, `junit-jupiter` or
    /// `all engines except junit-vintage`.
    ///
    /// Includes removed by an exclude are not repeated, so a contradictory
    /// selection reads as `no engines`.
    pub fn describe(&self) -> String {
        if self.include.is_empty() {
            if self.exclude.is_empty() {
                return "all engines".to_string();
            }
            return format!("all engines except {}", self.exclude.join(", "));
        }
        let effective: Vec<&str> = self
            .include
            .iter()
            .map(String::as_str)
            .filter(|id| !self.exclude.iter().any(|excluded| excluded == id))
            .collect();
        if effective.is_empty() {
            "no engines".to_string()
        } else {
            effective.join(", ")
        }
    }

    /// Included engine ids that were not discovered on the classpath.
    ///
    /// Selecting an engine that is not installed is a silent no-test run, so
    /// the Test Runner surfaces these before starting.
    pub fn unknown(&self, available: &[Engine]) -> Vec<String> {
        self.include
            .iter()
            .filter(|id| !available.iter().any(|engine| &engine.id == *id))
            .cloned()
            .collect()
    }
}

/// Trim, drop empties and dedupe while keeping order.
fn normalize(ids: &[&str]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        let id = id.trim();
        if !id.is_empty() && seen.insert(id) {
            out.push(id.to_string());
        }
    }
    out
}

/// Quote engine ids for a Kotlin/Groovy `includeEngines(...)` call.
fn quoted(ids: &[String]) -> String {
    ids.iter()
        .map(|id| format!("\"{id}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Parse a discovery dump into unique IDs.
///
/// One id per line; lines that do not start with `[engine:` and ids that do
/// not parse are skipped, because a dump can interleave logs and a listener
/// may print a descriptor while its id is still incomplete. Duplicates are
/// kept - see [`duplicate_names`] for why they matter.
pub fn discover(text: &str) -> Vec<TestId> {
    let mut tests = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with("[engine:") {
            continue;
        }
        if let Ok(id) = TestId::parse(line) {
            tests.push(id);
        }
    }
    tests
}

/// The result of applying a selection to a discovery dump.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// Tests whose engine the selection keeps.
    pub selected: Vec<TestId>,
    /// Tests whose engine the selection drops.
    pub excluded: Vec<TestId>,
}

/// Split discovered tests by a selection, keeping document order.
pub fn apply(selection: &EngineSelection, tests: &[TestId]) -> Selection {
    let mut result = Selection::default();
    for test in tests {
        if selection.selects(&test.engine) {
            result.selected.push(test.clone());
        } else {
            result.excluded.push(test.clone());
        }
    }
    result
}

/// Engine ids present in a test list, sorted by id.
pub fn engines_present(tests: &[TestId]) -> Vec<String> {
    counts_by_engine(tests)
        .into_iter()
        .map(|(engine, _)| engine)
        .collect()
}

/// True when a discovery dump contains tests from more than one engine - the
/// "mixed fixture" the engine selection exists for.
pub fn is_mixed(tests: &[TestId]) -> bool {
    engines_present(tests).len() > 1
}

/// Test count per engine, sorted by engine id.
pub fn counts_by_engine(tests: &[TestId]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for test in tests {
        *counts.entry(test.engine.clone()).or_insert(0) += 1;
    }
    counts.into_iter().collect()
}

/// Group tests by engine, sorted by engine id; order within a group is the
/// document order of the dump.
pub fn group_by_engine(tests: &[TestId]) -> Vec<(String, Vec<TestId>)> {
    let mut groups: BTreeMap<String, Vec<TestId>> = BTreeMap::new();
    for test in tests {
        groups.entry(test.engine.clone()).or_default().push(test.clone());
    }
    groups.into_iter().collect()
}

/// Display names that appear more than once in a dump, sorted.
///
/// A class annotated for both Jupiter and Vintage is discovered twice; the
/// tree would show two identical rows and the suite would run twice. Template
/// invocations are not duplicates because their invocation segment makes each
/// display name distinct.
pub fn duplicate_names(tests: &[TestId]) -> Vec<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for test in tests {
        *counts.entry(test.display_name()).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(name, _)| name)
        .collect()
}

/// Status-line summary: `6 test(s): junit-jupiter 4, junit-vintage 1`.
pub fn summary(tests: &[TestId]) -> String {
    if tests.is_empty() {
        return "0 tests".to_string();
    }
    let parts: Vec<String> = counts_by_engine(tests)
        .into_iter()
        .map(|(engine, count)| format!("{engine} {count}"))
        .collect();
    format!("{} test(s): {}", tests.len(), parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mixed Jupiter / Vintage / Suite discovery dump.
    const DISCOVERY: &str = r#"[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[method:addsTwoNumbers()]
[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[method:dividesByZero()]
[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[nested-class:NegativeCases]/[method:rejectsNegative()]
[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[test-template:rejectsValues(int)]/[test-template-invocation:#1]
[engine:junit-vintage]/[class:com.example.LegacyValidatorTest]/[method:testLegacyRules]
[engine:junit-platform-suite]/[suite:com.example.AllTests]
"#;

    fn id(text: &str) -> TestId {
        TestId::parse(text).expect("valid unique id")
    }

    fn fixture() -> Vec<TestId> {
        discover(DISCOVERY)
    }

    #[test]
    fn parse_simple_test_id() {
        let test = id("[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[method:addsTwoNumbers()]");
        assert_eq!(test.engine, JUPITER);
        assert_eq!(test.segments.len(), 3);
        assert_eq!(test.class_name(), Some("com.example.CalculatorTest"));
        assert_eq!(test.method_name(), Some("addsTwoNumbers()"));
        assert!(!test.is_container());
        assert_eq!(test.engine_kind(), EngineKind::Jupiter);
    }

    #[test]
    fn parse_engine_only_id_is_a_container() {
        let test = id("[engine:junit-jupiter]");
        assert_eq!(test.engine, JUPITER);
        assert_eq!(test.class_name(), None);
        assert_eq!(test.method_name(), None);
        assert!(test.is_container());
        assert_eq!(test.display_name(), "junit-jupiter");
    }

    #[test]
    fn parse_nested_class_and_parameterized_invocation() {
        let nested = id("[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[nested-class:NegativeCases]/[method:rejectsNegative()]");
        assert_eq!(nested.class_name(), Some("com.example.CalculatorTest"));
        assert_eq!(nested.method_name(), Some("rejectsNegative()"));
        assert!(!nested.is_container());

        let template = id("[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[test-template:rejectsValues(int)]/[test-template-invocation:#1]");
        assert_eq!(template.method_name(), Some("rejectsValues(int)"));
        assert_eq!(
            template.display_name(),
            "CalculatorTest > rejectsValues(int) > #1"
        );
        assert!(!template.is_container());
    }

    #[test]
    fn parse_unescapes_brackets_and_backslashes() {
        let test = id(r"[engine:junit-jupiter]/[class:com.example.Array\]Test]/[method:handles(a\\b)]");
        assert_eq!(test.class_name(), Some("com.example.Array]Test"));
        assert_eq!(test.method_name(), Some("handles(a\\b)"));
        // Rendering re-escapes, so the id round-trips.
        assert_eq!(
            test.to_string(),
            r"[engine:junit-jupiter]/[class:com.example.Array\]Test]/[method:handles(a\\b)]"
        );
    }

    #[test]
    fn fixture_ids_round_trip() {
        for line in DISCOVERY.lines() {
            let parsed = TestId::parse(line).expect(line);
            assert_eq!(parsed.to_string(), line);
        }
    }

    #[test]
    fn parse_rejects_empty_and_blank() {
        assert!(TestId::parse("").is_err());
        assert!(TestId::parse("   ").is_err());
    }

    #[test]
    fn parse_rejects_ids_without_a_leading_engine() {
        assert!(TestId::parse("[class:com.example.Foo]").is_err());
        assert!(TestId::parse("[method:works()]").is_err());
    }

    #[test]
    fn parse_rejects_unterminated_segments() {
        assert!(TestId::parse("[engine:junit-jupiter").is_err());
        assert!(TestId::parse("[engine:junit-jupiter]/[class:Unclosed").is_err());
        assert!(TestId::parse("[engine:junit-jupiter]/[class:Foo] trailing").is_err());
        assert!(TestId::parse("[engine:junit-jupiter][class:Foo]").is_err());
    }

    #[test]
    fn parse_never_panics_on_garbage() {
        let garbage = [
            "",
            "   ",
            "[",
            "[]",
            "[engine",
            "[engine:",
            "[engine:]",
            "[engine:JUPITER]",
            "[engine:junit-jupiter]/",
            "[engine:junit-jupiter]//[class:Foo]",
            "[engine:junit-jupiter]/[class:Unclosed",
            "[class:Foo]",
            "/",
            "///",
            "[engine:junit-jupiter]/[method:x\\]",
            "[engine:junit-jupiter]/[::]",
        ];
        for text in garbage {
            // The only contract is that this returns instead of panicking.
            let _ = TestId::parse(text);
        }
    }

    #[test]
    fn segments_expose_kind_and_value() {
        let test = id("[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[method:addsTwoNumbers()]");
        let kinds: Vec<&str> = test.segments.iter().map(Segment::kind).collect();
        assert_eq!(kinds, ["engine", "class", "method"]);
        assert_eq!(test.segments[2].value(), "addsTwoNumbers()");
    }

    #[test]
    fn unknown_segment_kinds_are_kept() {
        let test = id("[engine:junit-jupiter]/[config:foo=bar]/[dynamic-test:#7]");
        assert_eq!(
            test.segments[1],
            Segment::Other {
                kind: "config".to_string(),
                value: "foo=bar".to_string(),
            }
        );
        // A dynamic test is a leaf even though its segment type is unknown.
        assert!(!test.is_container());
    }

    #[test]
    fn display_name_shapes() {
        assert_eq!(
            id("[engine:junit-jupiter]/[class:com.example.CalculatorTest]/[method:addsTwoNumbers()]")
                .display_name(),
            "CalculatorTest > addsTwoNumbers()"
        );
        assert_eq!(
            id("[engine:junit-platform-suite]/[suite:com.example.AllTests]").display_name(),
            "AllTests"
        );
        assert_eq!(
            id("[engine:junit-jupiter]/[class:com.example.OuterTest]/[nested-class:Inner]/[method:works()]")
                .display_name(),
            "OuterTest > Inner > works()"
        );
    }

    #[test]
    fn engine_kind_classifies_known_engines() {
        assert_eq!(engine_kind(JUPITER), EngineKind::Jupiter);
        assert_eq!(engine_kind(VINTAGE), EngineKind::Vintage);
        assert_eq!(engine_kind(SUITE), EngineKind::Suite);
        assert_eq!(engine_kind("spock"), EngineKind::Custom);
    }

    #[test]
    fn valid_engine_id_rules() {
        assert!(valid_engine_id("junit-jupiter"));
        assert!(valid_engine_id("spock"));
        assert!(valid_engine_id("my.engine_2-test"));
        assert!(!valid_engine_id(""));
        assert!(!valid_engine_id("Junit-Jupiter"));
        assert!(!valid_engine_id("junit jupiter"));
        assert!(!valid_engine_id("-junit"));
        assert!(!valid_engine_id("[engine]"));
    }

    #[test]
    fn parse_engine_listing_lines() {
        let jupiter = parse_engine("junit-jupiter (JUnit Jupiter)").expect("engine");
        assert_eq!(jupiter.id, JUPITER);
        assert_eq!(jupiter.display_name.as_deref(), Some("JUnit Jupiter"));
        assert_eq!(jupiter.kind(), EngineKind::Jupiter);

        let bare = parse_engine("  spock  ").expect("engine");
        assert_eq!(bare.id, "spock");
        assert_eq!(bare.display_name, None);

        let bulleted = parse_engine("* junit-platform-suite (JUnit Platform Suite)").expect("engine");
        assert_eq!(bulleted.id, SUITE);

        assert!(parse_engine("JUnit Jupiter").is_none());
        assert!(parse_engine("").is_none());
        assert!(parse_engine("[engine:junit-jupiter]").is_none());
    }

    #[test]
    fn discover_engines_skips_junk_and_dedupes() {
        let text = "\
junit-jupiter (JUnit Jupiter)
junit-vintage (JUnit Vintage)
junit-jupiter (JUnit Jupiter)
[engine:junit-jupiter]/[class:Foo]
";
        let engines = discover_engines(text);
        assert_eq!(engines.len(), 2);
        assert_eq!(engines[0].id, JUPITER);
        assert_eq!(engines[1].id, VINTAGE);
    }

    #[test]
    fn selection_all_selects_everything() {
        let selection = EngineSelection::all();
        assert!(selection.is_all());
        assert!(selection.selects(JUPITER));
        assert!(selection.selects("spock"));
        assert_eq!(selection.describe(), "all engines");
    }

    #[test]
    fn selection_only_keeps_listed_engines() {
        let selection = EngineSelection::only(&[JUPITER]);
        assert!(selection.selects(JUPITER));
        assert!(!selection.selects(VINTAGE));
        assert!(!selection.is_all());
    }

    #[test]
    fn selection_exclude_wins_over_include() {
        let selection = EngineSelection::from_lists(&[JUPITER, VINTAGE], &[VINTAGE]);
        assert!(selection.selects(JUPITER));
        assert!(!selection.selects(VINTAGE));
    }

    #[test]
    fn selection_normalizes_input() {
        let selection = EngineSelection::only(&[" junit-jupiter ", JUPITER, ""]);
        assert_eq!(selection.include(), ["junit-jupiter"]);
        assert!(selection.exclude().is_empty());
    }

    #[test]
    fn selection_console_args() {
        let selection = EngineSelection::from_lists(&[JUPITER, "spock"], &[VINTAGE]);
        assert_eq!(
            selection.console_args(),
            vec![
                "--include-engine",
                JUPITER,
                "--include-engine",
                "spock",
                "--exclude-engine",
                VINTAGE,
            ]
        );
        assert!(EngineSelection::all().console_args().is_empty());
    }

    #[test]
    fn selection_gradle_snippet() {
        assert_eq!(
            EngineSelection::all().gradle_snippet(),
            "useJUnitPlatform()"
        );
        assert_eq!(
            EngineSelection::only(&[JUPITER]).gradle_snippet(),
            "useJUnitPlatform {\n    includeEngines(\"junit-jupiter\")\n}"
        );
        assert_eq!(
            EngineSelection::from_lists(&[JUPITER], &[VINTAGE]).gradle_snippet(),
            "useJUnitPlatform {\n    includeEngines(\"junit-jupiter\")\n    excludeEngines(\"junit-vintage\")\n}"
        );
    }

    #[test]
    fn selection_describe_variants() {
        assert_eq!(
            EngineSelection::only(&[JUPITER, "spock"]).describe(),
            "junit-jupiter, spock"
        );
        assert_eq!(
            EngineSelection::without(&[VINTAGE]).describe(),
            "all engines except junit-vintage"
        );
        assert_eq!(
            EngineSelection::from_lists(&[JUPITER], &[JUPITER]).describe(),
            "no engines"
        );
    }

    #[test]
    fn selection_unknown_engines() {
        let available =
            discover_engines("junit-jupiter (JUnit Jupiter)\njunit-vintage (JUnit Vintage)");
        let selection = EngineSelection::only(&[JUPITER, "spock"]);
        assert_eq!(selection.unknown(&available), ["spock"]);
        assert!(EngineSelection::all().unknown(&available).is_empty());
        assert!(EngineSelection::only(&[JUPITER]).unknown(&available).is_empty());
    }

    #[test]
    fn apply_splits_a_mixed_fixture() {
        let tests = fixture();
        let report = apply(&EngineSelection::only(&[JUPITER]), &tests);
        assert_eq!(report.selected.len(), 4);
        assert_eq!(report.excluded.len(), 2);
        assert!(report.selected.iter().all(|test| test.engine == JUPITER));
        assert!(report
            .excluded
            .iter()
            .all(|test| test.engine != JUPITER));

        let everything = apply(&EngineSelection::all(), &tests);
        assert_eq!(everything.selected.len(), 6);
        assert!(everything.excluded.is_empty());
    }

    #[test]
    fn counts_by_engine_are_sorted() {
        assert_eq!(
            counts_by_engine(&fixture()),
            vec![
                (JUPITER.to_string(), 4),
                (SUITE.to_string(), 1),
                (VINTAGE.to_string(), 1),
            ]
        );
        assert!(counts_by_engine(&[]).is_empty());
    }

    #[test]
    fn group_by_engine_keeps_document_order() {
        let groups = group_by_engine(&fixture());
        assert_eq!(groups.len(), 3);
        let jupiter = groups
            .iter()
            .find(|(engine, _)| engine == JUPITER)
            .expect("jupiter group");
        assert_eq!(jupiter.1.len(), 4);
        assert_eq!(jupiter.1[0].method_name(), Some("addsTwoNumbers()"));
        assert_eq!(jupiter.1[3].method_name(), Some("rejectsValues(int)"));
    }

    #[test]
    fn duplicates_flag_the_same_test_in_two_engines() {
        let mixed = discover(
            "[engine:junit-jupiter]/[class:com.example.SharedTest]/[method:shared()]\n\
             [engine:junit-vintage]/[class:com.example.SharedTest]/[method:shared()]\n",
        );
        assert_eq!(duplicate_names(&mixed), ["SharedTest > shared()"]);
        assert!(duplicate_names(&fixture()).is_empty());
    }

    #[test]
    fn parameterized_invocations_are_not_duplicates() {
        let tests = discover(
            "[engine:junit-jupiter]/[class:com.example.PTest]/[test-template:values(int)]/[test-template-invocation:#1]\n\
             [engine:junit-jupiter]/[class:com.example.PTest]/[test-template:values(int)]/[test-template-invocation:#2]\n",
        );
        assert_eq!(tests.len(), 2);
        assert!(duplicate_names(&tests).is_empty());
    }

    #[test]
    fn summary_line_and_mixed_detection() {
        assert_eq!(
            summary(&fixture()),
            "6 test(s): junit-jupiter 4, junit-platform-suite 1, junit-vintage 1"
        );
        assert_eq!(summary(&[]), "0 tests");

        assert!(is_mixed(&fixture()));
        assert_eq!(engines_present(&fixture()), [JUPITER, SUITE, VINTAGE]);
        assert!(!is_mixed(&discover(
            "[engine:junit-jupiter]/[class:Foo]/[method:a()]\n"
        )));
        assert!(!is_mixed(&[]));
    }

    #[test]
    fn discover_skips_malformed_lines() {
        let text = "\
not a test
[engine:junit-jupiter]/[class:com.example.OkTest]/[method:works()]
[engine:junit-jupiter]/[class:Broken
[engine:]/[class:NoEngine]
[engine:junit-jupiter]/[class:Foo] trailing
  [engine:junit-vintage]/[class:com.example.LegacyTest]/[method:testLegacy]
";
        let tests = discover(text);
        assert_eq!(tests.len(), 2);
        assert_eq!(tests[0].class_name(), Some("com.example.OkTest"));
        assert_eq!(tests[1].engine, VINTAGE);
    }
}
