//! Gradle dependency scope explanation (catalog RS-515).
//!
//! Every dependency in a Gradle module is declared against a
//! *configuration*. The configuration decides two things: whether the
//! dependency is published to the module's consumers at all, and on which
//! consumer classpath it lands.
//!
//! | Declared as | Consumer compile | Consumer runtime |
//! |---|:---:|:---:|
//! | `api` | yes | yes |
//! | `implementation` | no | yes |
//! | `compileOnlyApi` | yes | no |
//! | `compileOnly` | no | no |
//! | `runtimeOnly` | no | yes |
//! | `testImplementation`, `androidTestImplementation` | no | no |
//! | `kapt`, `ksp`, `annotationProcessor` | no | no |
//! | `classpath` (buildscript) | no | no |
//!
//! Variant-prefixed configurations (`debugImplementation`, `freeReleaseApi`,
//! ...) follow the same rule for their own variant: [`variant_of`] recovers
//! the prefix and [`consumer_classpaths_for_variant`] selects one variant.
//!
//! [`parse`] reads Groovy and Kotlin dependency blocks line by line. It
//! understands quoted coordinates, `project(":lib")`, `platform(...)`,
//! `enforcedPlatform(...)`, `files(...)`, `fileTree(...)` and version-catalog
//! accessors (`libs.androidx.core`), skips `//` and `/* */` comments (also
//! inside multi-line statements) and keeps the 1-based line of every
//! declaration. Malformed input is tolerated: an unterminated string,
//! comment or parenthesis yields the declarations seen so far instead of a
//! panic.
//!
//! Self-contained on purpose: std only, no crate references and no external
//! crates, so the file verifies on its own with
//! `rustc --edition 2021 --test src/dependencyscope.rs`.

/// A Maven/Gradle coordinate such as `androidx.core:core-ktx:1.12.0`.
///
/// The version is optional because Gradle accepts `group:artifact`
/// (a platform-managed or strictly declared version) and because project and
/// file dependencies have no coordinate at all.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Coordinate {
    pub group: String,
    pub artifact: String,
    pub version: Option<String>,
}

impl Coordinate {
    /// Parse `group:artifact[:version[:classifier...]]`.
    ///
    /// Extra segments after the version are accepted and ignored so a
    /// classifier does not turn a real dependency into `None`. Empty group or
    /// artifact segments are rejected.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let mut parts = text.split(':');
        let group = parts.next()?.trim();
        let artifact = parts.next()?.trim();
        if group.is_empty() || artifact.is_empty() {
            return None;
        }
        // Group and artifact ids never contain slashes or spaces; rejecting
        // them keeps a URL that happens to sit in a dependency call from
        // being mistaken for a coordinate.
        if group.chars().any(|c| c == '/' || c.is_whitespace())
            || artifact.chars().any(|c| c == '/' || c.is_whitespace())
        {
            return None;
        }
        let version = parts
            .next()
            .map(str::trim)
            .filter(|version| !version.is_empty())
            .map(str::to_string);
        Some(Self {
            group: group.to_string(),
            artifact: artifact.to_string(),
            version,
        })
    }

    /// `group:artifact` without the version, for grouping declarations.
    pub fn key(&self) -> String {
        format!("{}:{}", self.group, self.artifact)
    }

    /// Case-insensitive match of `query` against the group, artifact or
    /// full coordinate text.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return false;
        }
        self.group.to_ascii_lowercase().contains(&query)
            || self.artifact.to_ascii_lowercase().contains(&query)
            || self.to_string().to_ascii_lowercase().contains(&query)
    }
}

impl std::fmt::Display for Coordinate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.version {
            Some(version) => write!(formatter, "{}:{}:{}", self.group, self.artifact, version),
            None => write!(formatter, "{}:{}", self.group, self.artifact),
        }
    }
}

/// A parsed dependency notation.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Dependency {
    /// `group:artifact:version` from a quoted notation.
    External(Coordinate),
    /// `platform(...)` / `enforcedPlatform(...)`: a BOM or strict constraint.
    Platform(String),
    /// `project(":module:path")`.
    Project(String),
    /// `files(...)` or `fileTree(...)`.
    File(String),
    /// A version-catalog accessor such as `libs.androidx.core.ktx`.
    Catalog(String),
    /// Anything else, kept verbatim so nothing is silently lost.
    Unknown(String),
}

impl Dependency {
    /// Case-insensitive match against the rendered notation.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return false;
        }
        match self {
            Dependency::External(coordinate) => coordinate.matches(&query),
            other => other.to_string().to_ascii_lowercase().contains(&query),
        }
    }
}

impl std::fmt::Display for Dependency {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Dependency::External(coordinate) => write!(formatter, "{}", coordinate),
            Dependency::Platform(coordinate) => write!(formatter, "platform({})", coordinate),
            Dependency::Project(path) => write!(formatter, "project({})", path),
            Dependency::File(path) => write!(formatter, "files({})", path),
            Dependency::Catalog(accessor) => write!(formatter, "{}", accessor),
            Dependency::Unknown(text) => write!(formatter, "{}", text),
        }
    }
}

/// One dependency declaration from a build script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    /// Configuration exactly as written, e.g. `debugImplementation`.
    pub configuration: String,
    /// Parsed notation.
    pub dependency: Dependency,
    /// 1-based line of the declaration's first line.
    pub line: usize,
}

impl Declaration {
    /// Coarse scope grouping for this declaration.
    pub fn scope(&self) -> Scope {
        scope(&self.configuration)
    }

    /// Consumer exposure implied by this declaration's configuration.
    pub fn exposure(&self) -> Exposure {
        consumer_exposure(&self.configuration)
    }

    /// Variant prefix (`debug` for `debugImplementation`), if any.
    pub fn variant(&self) -> Option<String> {
        variant_of(&self.configuration)
    }
}

/// Coarse grouping of Gradle configurations by their publishing role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// `api` - compile and runtime for consumers.
    Api,
    /// `compileOnlyApi` - compile only for consumers.
    CompileOnlyApi,
    /// `implementation` - runtime only for consumers.
    Implementation,
    /// `compileOnly` - this module only.
    CompileOnly,
    /// `runtimeOnly` - runtime for consumers.
    RuntimeOnly,
    /// Test configurations, which are never published.
    Test,
    /// `kapt`, `ksp`, `annotationProcessor`.
    AnnotationProcessor,
    /// The buildscript `classpath`.
    Classpath,
    /// Anything not recognised.
    Other,
}

impl Scope {
    /// Short name used in reports.
    pub fn label(self) -> &'static str {
        match self {
            Scope::Api => "api",
            Scope::CompileOnlyApi => "compileOnlyApi",
            Scope::Implementation => "implementation",
            Scope::CompileOnly => "compileOnly",
            Scope::RuntimeOnly => "runtimeOnly",
            Scope::Test => "test",
            Scope::AnnotationProcessor => "annotationProcessor",
            Scope::Classpath => "classpath",
            Scope::Other => "other",
        }
    }

    /// Exposure of the canonical configuration for this scope.
    pub fn consumer_exposure(self) -> Exposure {
        match self {
            Scope::Api => Exposure::BOTH,
            Scope::CompileOnlyApi => Exposure::COMPILE,
            Scope::Implementation | Scope::RuntimeOnly => Exposure::RUNTIME,
            Scope::CompileOnly
            | Scope::Test
            | Scope::AnnotationProcessor
            | Scope::Classpath
            | Scope::Other => Exposure::NONE,
        }
    }
}

/// Which consumer classpaths a dependency reaches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Exposure {
    /// Present on the consumer's compile classpath.
    pub compile: bool,
    /// Present on the consumer's runtime classpath.
    pub runtime: bool,
}

impl Exposure {
    pub const NONE: Exposure = Exposure {
        compile: false,
        runtime: false,
    };
    pub const COMPILE: Exposure = Exposure {
        compile: true,
        runtime: false,
    };
    pub const RUNTIME: Exposure = Exposure {
        compile: false,
        runtime: true,
    };
    pub const BOTH: Exposure = Exposure {
        compile: true,
        runtime: true,
    };

    /// True when neither classpath receives the dependency.
    pub fn is_empty(self) -> bool {
        !self.compile && !self.runtime
    }

    /// Human-readable classpath list.
    pub fn label(self) -> &'static str {
        match (self.compile, self.runtime) {
            (true, true) => "compile + runtime",
            (true, false) => "compile",
            (false, true) => "runtime",
            (false, false) => "not exposed",
        }
    }
}

/// Dependencies that reach each consumer classpath, in declaration order and
/// without duplicates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Classpaths {
    pub compile: Vec<Dependency>,
    pub runtime: Vec<Dependency>,
}

impl Classpaths {
    /// True when both classpaths are empty.
    pub fn is_empty(&self) -> bool {
        self.compile.is_empty() && self.runtime.is_empty()
    }
}

/// One declaration explained for a query, with the reason for its exposure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Explanation {
    pub configuration: String,
    pub dependency: Dependency,
    pub scope: Scope,
    pub exposure: Exposure,
    pub variant: Option<String>,
    pub reason: &'static str,
    pub line: usize,
}

/// Totals for a build script.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Number of parsed declarations.
    pub declarations: usize,
    /// Distinct dependency notations.
    pub unique_dependencies: usize,
    /// Distinct dependencies on the main consumer's compile classpath.
    pub exposed_compile: usize,
    /// Distinct dependencies on the main consumer's runtime classpath.
    pub exposed_runtime: usize,
    /// Declarations in test configurations.
    pub test_declarations: usize,
}

/// Parse every dependency declaration in a Groovy or Kotlin build script.
///
/// Statements may span lines while parentheses stay open. Comments are
/// removed first, so a commented-out declaration is never reported and a
/// `//` inside a quoted URL is not mistaken for a comment.
pub fn parse(text: &str) -> Vec<Declaration> {
    let cleaned = strip_comments(text);
    let lines: Vec<&str> = cleaned.lines().collect();
    let mut declarations = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let Some((configuration, rest)) = start_of_declaration(lines[index]) else {
            index += 1;
            continue;
        };
        let line = index + 1;
        let mut statement = rest.to_string();
        while paren_balance(&statement) > 0 && index + 1 < lines.len() {
            index += 1;
            statement.push(' ');
            statement.push_str(lines[index].trim());
        }
        if let Some(dependency) = parse_dependency(&statement) {
            declarations.push(Declaration {
                configuration: configuration.to_string(),
                dependency,
                line,
            });
        }
        index += 1;
    }
    declarations
}

/// Coarse scope of a configuration name.
pub fn scope(configuration: &str) -> Scope {
    if is_test_configuration(configuration) {
        return Scope::Test;
    }
    let lower = configuration.to_ascii_lowercase();
    if lower.starts_with("kapt") || lower.starts_with("ksp") {
        return Scope::AnnotationProcessor;
    }
    match base_configuration(configuration).as_str() {
        "api" => Scope::Api,
        "compileonlyapi" => Scope::CompileOnlyApi,
        "implementation" => Scope::Implementation,
        "compileonly" => Scope::CompileOnly,
        "runtimeonly" => Scope::RuntimeOnly,
        "annotationprocessor" => Scope::AnnotationProcessor,
        "classpath" => Scope::Classpath,
        _ => Scope::Other,
    }
}

/// Consumer exposure of one configuration.
///
/// Test configurations win over the suffix rule: `testImplementation` is
/// never published even though it ends in `implementation`.
pub fn consumer_exposure(configuration: &str) -> Exposure {
    if is_test_configuration(configuration) {
        return Exposure::NONE;
    }
    let lower = configuration.to_ascii_lowercase();
    if lower.starts_with("kapt") || lower.starts_with("ksp") {
        return Exposure::NONE;
    }
    match base_configuration(configuration).as_str() {
        "api" => Exposure::BOTH,
        "implementation" | "runtimeonly" => Exposure::RUNTIME,
        "compileonlyapi" => Exposure::COMPILE,
        _ => Exposure::NONE,
    }
}

/// True when a configuration belongs to a test source set.
///
/// Any name containing `test` (`testImplementation`,
/// `androidTestImplementation`, `testFixturesApi`, ...) is treated as
/// test-only. Test-fixture variants are technically published, but they are
/// not on the main consumer classpath, which is what this model reports.
pub fn is_test_configuration(configuration: &str) -> bool {
    configuration.to_ascii_lowercase().contains("test")
}

/// Variant prefix of a configuration, if it has one.
///
/// `debugImplementation` yields `Some("debug")`, `implementation` yields
/// `None`, and test configurations yield `None` because their prefix is a
/// test source set rather than a build variant.
pub fn variant_of(configuration: &str) -> Option<String> {
    if is_test_configuration(configuration) {
        return None;
    }
    let lower = configuration.to_ascii_lowercase();
    for base in SUFFIX_BASES {
        if let Some(prefix) = lower.strip_suffix(base) {
            if !prefix.is_empty() {
                return Some(prefix.to_string());
            }
            return None;
        }
    }
    None
}

/// Classpaths of one named consumer variant.
///
/// A declaration applies when it has no variant prefix (main) or when its
/// prefix matches `variant`, case-insensitively.
pub fn consumer_classpaths_for_variant(
    declarations: &[Declaration],
    variant: &str,
) -> Classpaths {
    classpaths(declarations, Some(variant))
}

/// Classpaths of the main variant (no variant prefix).
pub fn consumer_classpaths(declarations: &[Declaration]) -> Classpaths {
    classpaths(declarations, None)
}

/// Explain every declaration matching `query`.
///
/// An empty query matches nothing; otherwise the query is matched
/// case-insensitively against the dependency notation.
pub fn explain(declarations: &[Declaration], query: &str) -> Vec<Explanation> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    declarations
        .iter()
        .filter(|declaration| declaration.dependency.matches(query))
        .map(|declaration| Explanation {
            configuration: declaration.configuration.clone(),
            dependency: declaration.dependency.clone(),
            scope: declaration.scope(),
            exposure: declaration.exposure(),
            variant: declaration.variant(),
            reason: reason_for(declaration.scope(), declaration.exposure()),
            line: declaration.line,
        })
        .collect()
}

/// Totals for a build script.
pub fn summary(declarations: &[Declaration]) -> Summary {
    let main = consumer_classpaths(declarations);
    let mut unique: Vec<&Dependency> = Vec::new();
    for declaration in declarations {
        if !unique.contains(&&declaration.dependency) {
            unique.push(&declaration.dependency);
        }
    }
    Summary {
        declarations: declarations.len(),
        unique_dependencies: unique.len(),
        exposed_compile: main.compile.len(),
        exposed_runtime: main.runtime.len(),
        test_declarations: declarations
            .iter()
            .filter(|declaration| declaration.scope() == Scope::Test)
            .count(),
    }
}

fn classpaths(declarations: &[Declaration], variant: Option<&str>) -> Classpaths {
    let mut compile: Vec<Dependency> = Vec::new();
    let mut runtime: Vec<Dependency> = Vec::new();
    for declaration in declarations {
        if !applies_to(&declaration.configuration, variant) {
            continue;
        }
        let exposure = consumer_exposure(&declaration.configuration);
        if exposure.compile && !compile.contains(&declaration.dependency) {
            compile.push(declaration.dependency.clone());
        }
        if exposure.runtime && !runtime.contains(&declaration.dependency) {
            runtime.push(declaration.dependency.clone());
        }
    }
    Classpaths { compile, runtime }
}

fn applies_to(configuration: &str, variant: Option<&str>) -> bool {
    match variant_of(configuration) {
        None => true,
        Some(declared) => variant.map_or(false, |wanted| wanted.eq_ignore_ascii_case(&declared)),
    }
}

fn reason_for(scope: Scope, exposure: Exposure) -> &'static str {
    match scope {
        Scope::Api => "api: visible on the consumer's compile and runtime classpath",
        Scope::CompileOnlyApi => "compileOnlyApi: visible on the consumer's compile classpath only",
        Scope::Implementation => "implementation: visible on the consumer's runtime classpath only",
        Scope::CompileOnly => "compileOnly: used to compile this module, not exposed to consumers",
        Scope::RuntimeOnly => {
            "runtimeOnly: packaged for consumers but absent from their compile classpath"
        }
        Scope::Test => "test configuration: never published to consumers",
        Scope::AnnotationProcessor => {
            "annotation processor: build-time only, never published to consumers"
        }
        Scope::Classpath => "buildscript classpath: affects the build, not the module's consumers",
        Scope::Other => match (exposure.compile, exposure.runtime) {
            (true, true) => "unrecognised configuration: exposed on both consumer classpaths",
            (true, false) => "unrecognised configuration: exposed on the consumer compile classpath",
            (false, true) => "unrecognised configuration: exposed on the consumer runtime classpath",
            (false, false) => "unrecognised configuration: not exposed to consumers by default",
        },
    }
}

/// Base configuration names, longest first so `compileOnlyApi` wins over
/// `compileOnly` and `api`.
const SUFFIX_BASES: &[&str] = &[
    "annotationprocessor",
    "compileonlyapi",
    "implementation",
    "compileonly",
    "runtimeonly",
    "classpath",
    "api",
];

fn base_configuration(configuration: &str) -> String {
    let lower = configuration.to_ascii_lowercase();
    for base in SUFFIX_BASES {
        if lower.ends_with(base) {
            return (*base).to_string();
        }
    }
    lower
}

/// True when the identifier can start a dependency declaration.
fn is_configuration_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("kapt") || lower.starts_with("ksp") {
        return true;
    }
    if lower == "classpath" || lower == "corelibrarydesugaring" || lower.starts_with("lint") {
        return true;
    }
    SUFFIX_BASES.iter().any(|base| lower.ends_with(base))
}

/// Split `implementation("...")` into the configuration and the rest.
fn start_of_declaration(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start();
    let mut end = 0;
    for (index, character) in trimmed.char_indices() {
        if character.is_ascii_alphanumeric() || character == '_' {
            end = index + character.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let name = &trimmed[..end];
    if !is_configuration_name(name) {
        return None;
    }
    let rest = &trimmed[end..];
    let rest_trimmed = rest.trim_start();
    // A configuration block (`lint { ... }`, `kapt { ... }`) is not a
    // dependency declaration; only a call or a Groovy-style argument is.
    if rest_trimmed.starts_with('{') {
        return None;
    }
    let starts_call = rest_trimmed.starts_with('(')
        || rest
            .chars()
            .next()
            .map_or(false, |character| character.is_whitespace());
    if !starts_call {
        return None;
    }
    Some((name, rest_trimmed))
}

/// One dependency argument out of a declaration statement.
fn parse_dependency(statement: &str) -> Option<Dependency> {
    let lower = statement.to_ascii_lowercase();

    if let Some(at) = lower.find("project(") {
        if let Some(path) = first_string(&statement[at + "project(".len()..]) {
            return Some(Dependency::Project(path));
        }
    }
    if let Some(at) = lower.find("filetree(") {
        if let Some(path) = first_string(&statement[at + "filetree(".len()..]) {
            return Some(Dependency::File(path));
        }
    }
    if let Some(at) = lower.find("files(") {
        if let Some(path) = first_string(&statement[at + "files(".len()..]) {
            return Some(Dependency::File(path));
        }
    }
    if let Some(at) = lower.find("enforcedplatform(") {
        if let Some(coordinate) = first_string(&statement[at + "enforcedplatform(".len()..]) {
            return Some(Dependency::Platform(coordinate));
        }
    }
    if let Some(at) = lower.find("platform(") {
        if let Some(coordinate) = first_string(&statement[at + "platform(".len()..]) {
            return Some(Dependency::Platform(coordinate));
        }
    }
    if let Some(quoted) = first_string(statement) {
        return Some(match Coordinate::parse(&quoted) {
            Some(coordinate) => Dependency::External(coordinate),
            None => Dependency::Unknown(quoted),
        });
    }
    if let Some(at) = lower.find("libs.") {
        let tail = &statement[at..];
        let end = tail
            .find(|character: char| {
                !(character.is_ascii_alphanumeric() || character == '.' || character == '_')
            })
            .unwrap_or(tail.len());
        if end > "libs.".len() {
            return Some(Dependency::Catalog(tail[..end].to_string()));
        }
    }
    None
}

/// First single- or double-quoted string in `text`, unescaped.
fn first_string(text: &str) -> Option<String> {
    let mut indices = text.char_indices();
    while let Some((index, character)) = indices.next() {
        if character != '"' && character != '\'' {
            continue;
        }
        let quote = character;
        let start = index + character.len_utf8();
        let mut escaped = false;
        for (inner, inner_character) in indices.by_ref() {
            if escaped {
                escaped = false;
            } else if inner_character == '\\' {
                escaped = true;
            } else if inner_character == quote {
                return Some(unescape(&text[start..inner]));
            }
        }
        return None;
    }
    None
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match characters.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Remove `//` and `/* */` comments while leaving quoted strings intact.
///
/// Newlines inside block comments are kept so line numbers stay correct.
/// Kotlin raw strings (`"""..."""`) are honoured; an unterminated string or
/// comment simply runs to the end of the input.
fn strip_comments(text: &str) -> String {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Code,
        Line,
        Block,
        Quoted(char),
        Raw,
    }

    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut state = State::Code;
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        match state {
            State::Code => {
                if character == '/' && characters.get(index + 1) == Some(&'/') {
                    state = State::Line;
                    index += 2;
                } else if character == '/' && characters.get(index + 1) == Some(&'*') {
                    state = State::Block;
                    index += 2;
                } else if character == '"'
                    && characters.get(index + 1) == Some(&'"')
                    && characters.get(index + 2) == Some(&'"')
                {
                    out.push_str("\"\"\"");
                    state = State::Raw;
                    index += 3;
                } else if character == '"' || character == '\'' {
                    out.push(character);
                    state = State::Quoted(character);
                    index += 1;
                } else {
                    out.push(character);
                    index += 1;
                }
            }
            State::Line => {
                if character == '\n' {
                    out.push('\n');
                    state = State::Code;
                }
                index += 1;
            }
            State::Block => {
                if character == '*' && characters.get(index + 1) == Some(&'/') {
                    state = State::Code;
                    index += 2;
                } else {
                    if character == '\n' {
                        out.push('\n');
                    }
                    index += 1;
                }
            }
            State::Quoted(quote) => {
                out.push(character);
                if character == '\\' {
                    if let Some(&next) = characters.get(index + 1) {
                        out.push(next);
                        index += 2;
                    } else {
                        index += 1;
                    }
                } else {
                    if character == quote {
                        state = State::Code;
                    }
                    index += 1;
                }
            }
            State::Raw => {
                if character == '"'
                    && characters.get(index + 1) == Some(&'"')
                    && characters.get(index + 2) == Some(&'"')
                {
                    out.push_str("\"\"\"");
                    state = State::Code;
                    index += 3;
                } else {
                    out.push(character);
                    index += 1;
                }
            }
        }
    }
    out
}

/// Parenthesis depth of `text`, ignoring parentheses inside quoted strings.
fn paren_balance(text: &str) -> i32 {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for character in text.chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == open {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
    }
    depth
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOTLIN: &str = r#"
plugins { id("com.android.library") }

dependencies {
    // Compose
    implementation("androidx.compose.ui:ui:1.6.0")
    api(project(":core:model"))
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.1.5")
    kapt("com.google.dagger:dagger-compiler:2.50")
    compileOnly("javax.annotation:javax.annotation-api:1.3.2")
    runtimeOnly("org.slf4j:slf4j-simple:2.0.9")
    debugImplementation("com.squareup.leakcanary:leakcanary-android:2.12")
    implementation(platform("androidx.compose:compose-bom:2024.01.00"))
    implementation(libs.androidx.core.ktx)
}
"#;

    fn declaration(configuration: &str, notation: &str) -> Declaration {
        Declaration {
            configuration: configuration.to_string(),
            dependency: match Coordinate::parse(notation) {
                Some(coordinate) => Dependency::External(coordinate),
                None => Dependency::Unknown(notation.to_string()),
            },
            line: 1,
        }
    }

    #[test]
    fn parses_kotlin_dependency_block() {
        let declarations = parse(KOTLIN);
        assert_eq!(declarations.len(), 10);
        assert_eq!(declarations[0].configuration, "implementation");
        assert_eq!(
            declarations[0].dependency,
            Dependency::External(Coordinate {
                group: "androidx.compose.ui".into(),
                artifact: "ui".into(),
                version: Some("1.6.0".into()),
            })
        );
        // The first declaration sits on line 6 of the raw string.
        assert_eq!(declarations[0].line, 6);
    }

    #[test]
    fn parses_groovy_without_parentheses() {
        let text = "dependencies {\n  implementation 'com.google.code.gson:gson:2.10.1'\n  api \"androidx.annotation:annotation:1.7.0\"\n}\n";
        let declarations = parse(text);
        assert_eq!(declarations.len(), 2);
        assert_eq!(declarations[0].configuration, "implementation");
        assert_eq!(declarations[1].configuration, "api");
        assert_eq!(declarations[0].line, 2);
    }

    #[test]
    fn exposure_rules_match_gradle_semantics() {
        assert_eq!(consumer_exposure("implementation"), Exposure::RUNTIME);
        assert_eq!(consumer_exposure("api"), Exposure::BOTH);
        assert_eq!(consumer_exposure("compileOnlyApi"), Exposure::COMPILE);
        assert_eq!(consumer_exposure("compileOnly"), Exposure::NONE);
        assert_eq!(consumer_exposure("runtimeOnly"), Exposure::RUNTIME);
        assert_eq!(consumer_exposure("testImplementation"), Exposure::NONE);
        assert_eq!(consumer_exposure("androidTestImplementation"), Exposure::NONE);
        assert_eq!(consumer_exposure("kapt"), Exposure::NONE);
        assert_eq!(consumer_exposure("kspDebug"), Exposure::NONE);
        assert_eq!(consumer_exposure("classpath"), Exposure::NONE);
    }

    #[test]
    fn classpaths_split_by_consumer() {
        let declarations = vec![
            declaration("implementation", "g:runtime:1"),
            declaration("api", "g:compile:1"),
            declaration("compileOnly", "g:private:1"),
            declaration("runtimeOnly", "g:runtime-only:1"),
            declaration("testImplementation", "g:test:1"),
        ];
        let classpaths = consumer_classpaths(&declarations);
        let compile: Vec<String> = classpaths.compile.iter().map(|d| d.to_string()).collect();
        let runtime: Vec<String> = classpaths.runtime.iter().map(|d| d.to_string()).collect();
        assert_eq!(compile, vec!["g:compile:1"]);
        assert_eq!(
            runtime,
            vec!["g:runtime:1", "g:compile:1", "g:runtime-only:1"]
        );
    }

    #[test]
    fn duplicates_appear_once() {
        let declarations = vec![
            declaration("implementation", "g:a:1"),
            declaration("implementation", "g:a:1"),
            declaration("api", "g:a:1"),
        ];
        let classpaths = consumer_classpaths(&declarations);
        assert_eq!(classpaths.compile.len(), 1);
        assert_eq!(classpaths.runtime.len(), 1);
    }

    #[test]
    fn variant_configurations_belong_to_their_variant() {
        let declarations = vec![
            declaration("implementation", "g:shared:1"),
            declaration("debugImplementation", "g:debug:1"),
            declaration("releaseImplementation", "g:release:1"),
            declaration("freeDebugApi", "g:free-debug:1"),
        ];
        assert_eq!(variant_of("debugImplementation"), Some("debug".into()));
        assert_eq!(variant_of("freeDebugApi"), Some("freedebug".into()));
        assert_eq!(variant_of("implementation"), None);
        assert_eq!(variant_of("testImplementation"), None);

        let main = consumer_classpaths(&declarations);
        assert_eq!(main.runtime, vec![declaration("", "g:shared:1").dependency]);

        let debug = consumer_classpaths_for_variant(&declarations, "debug");
        let debug_runtime: Vec<String> = debug.runtime.iter().map(|d| d.to_string()).collect();
        assert_eq!(debug_runtime, vec!["g:shared:1", "g:debug:1"]);

        let free_debug = consumer_classpaths_for_variant(&declarations, "freeDebug");
        let free_compile: Vec<String> =
            free_debug.compile.iter().map(|d| d.to_string()).collect();
        assert_eq!(free_compile, vec!["g:free-debug:1"]);
    }

    #[test]
    fn project_file_and_platform_notations() {
        let text = r#"
dependencies {
    implementation(project(":feature:login"))
    implementation(files("libs/local.jar"))
    implementation(fileTree("libs"))
    implementation(platform("com.example:bom:1.0"))
    implementation(enforcedPlatform("com.example:strict-bom:2.0"))
    implementation(libs.retrofit.core)
}
"#;
        let declarations = parse(text);
        assert_eq!(declarations.len(), 6);
        assert_eq!(
            declarations[0].dependency,
            Dependency::Project(":feature:login".into())
        );
        assert_eq!(declarations[1].dependency, Dependency::File("libs/local.jar".into()));
        assert_eq!(declarations[2].dependency, Dependency::File("libs".into()));
        assert_eq!(
            declarations[3].dependency,
            Dependency::Platform("com.example:bom:1.0".into())
        );
        assert_eq!(
            declarations[4].dependency,
            Dependency::Platform("com.example:strict-bom:2.0".into())
        );
        assert_eq!(
            declarations[5].dependency,
            Dependency::Catalog("libs.retrofit.core".into())
        );
    }

    #[test]
    fn comments_are_removed_but_strings_are_kept() {
        let text = r#"
dependencies {
    // implementation("commented:out:1")
    implementation("com.example:real:1") // trailing note
    /* implementation("also:commented:1")
       api("multi:line:1") */
    implementation("com.example:url:1")
}
"#;
        let declarations = parse(text);
        assert_eq!(declarations.len(), 2);
        assert_eq!(declarations[0].dependency.to_string(), "com.example:real:1");
        assert_eq!(declarations[1].dependency.to_string(), "com.example:url:1");
    }

    #[test]
    fn slash_slash_inside_a_string_is_not_a_comment() {
        let text = "dependencies {\n    implementation(\"https://example.com/repo:artifact:1\")\n}\n";
        let declarations = parse(text);
        assert_eq!(declarations.len(), 1);
        assert_eq!(
            declarations[0].dependency,
            Dependency::Unknown("https://example.com/repo:artifact:1".into())
        );
    }

    #[test]
    fn multiline_declaration_is_joined() {
        let text = r#"
dependencies {
    implementation(
        "androidx.core:core-ktx:1.12.0"
    )
    api(
        project(":lib")
    )
}
"#;
        let declarations = parse(text);
        assert_eq!(declarations.len(), 2);
        assert_eq!(declarations[0].line, 3);
        assert_eq!(declarations[0].dependency.to_string(), "androidx.core:core-ktx:1.12.0");
        assert_eq!(declarations[1].dependency, Dependency::Project(":lib".into()));
    }

    #[test]
    fn kotlin_raw_strings_do_not_confuse_comment_stripping() {
        let text = "val note = \"\"\"// not a comment\"\"\"\ndependencies {\n    implementation(\"g:a:1\")\n}\n";
        let declarations = parse(text);
        assert_eq!(declarations.len(), 1);
        assert_eq!(declarations[0].dependency.to_string(), "g:a:1");
    }

    #[test]
    fn crlf_input_is_accepted() {
        let text = "dependencies {\r\n    implementation(\"g:a:1\")\r\n}\r\n";
        let declarations = parse(text);
        assert_eq!(declarations.len(), 1);
        assert_eq!(declarations[0].line, 2);
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "implementation(",
            "implementation(\"unterminated",
            "/* unterminated comment\nimplementation(\"g:a:1\")",
            "\"\"\"unterminated raw\napi('x",
            "dependencies { (((( }}}}",
            "implementation()",
            "api(:::)",
            "kapt",
            "\u{0}\u{1}\u{2} implementation(\"g:a:1\")",
        ];
        for sample in samples {
            let declarations = parse(sample);
            let _ = explain(&declarations, "g");
            let _ = summary(&declarations);
            let _ = consumer_classpaths(&declarations);
            let _ = consumer_classpaths_for_variant(&declarations, "debug");
        }
    }

    #[test]
    fn empty_input_yields_empty_model() {
        assert!(parse("").is_empty());
        assert!(parse("   \n\n").is_empty());
        let summary = summary(&[]);
        assert_eq!(summary, Summary::default());
        assert!(consumer_classpaths(&[]).is_empty());
    }

    #[test]
    fn coordinate_parsing_edges() {
        assert_eq!(
            Coordinate::parse("g:a"),
            Some(Coordinate {
                group: "g".into(),
                artifact: "a".into(),
                version: None
            })
        );
        assert_eq!(Coordinate::parse("g:a:1:classifier").unwrap().version, Some("1".into()));
        assert_eq!(Coordinate::parse("  g : a : 1  ").unwrap().to_string(), "g:a:1");
        assert_eq!(Coordinate::parse(""), None);
        assert_eq!(Coordinate::parse(":a:1"), None);
        assert_eq!(Coordinate::parse("g:"), None);
        assert_eq!(Coordinate::parse("single"), None);
        assert_eq!(Coordinate::parse("g:a:1").unwrap().key(), "g:a");
    }

    #[test]
    fn explain_reports_each_matching_declaration() {
        let declarations = parse(KOTLIN);
        let explanations = explain(&declarations, "junit");
        assert_eq!(explanations.len(), 2);
        assert_eq!(explanations[0].configuration, "testImplementation");
        assert_eq!(explanations[0].scope, Scope::Test);
        assert!(explanations[0].exposure.is_empty());
        assert_eq!(explanations[1].configuration, "androidTestImplementation");
    }

    #[test]
    fn explain_empty_query_returns_nothing() {
        let declarations = parse(KOTLIN);
        assert!(explain(&declarations, "").is_empty());
        assert!(explain(&declarations, "   ").is_empty());
    }

    #[test]
    fn explain_api_is_exposed_to_both_classpaths() {
        let declarations = vec![declaration("api", "com.example:model:1.0")];
        let explanations = explain(&declarations, "model");
        assert_eq!(explanations.len(), 1);
        assert_eq!(explanations[0].exposure, Exposure::BOTH);
        assert_eq!(explanations[0].scope, Scope::Api);
        assert!(explanations[0].reason.contains("api"));
    }

    #[test]
    fn summary_counts_exposed_and_test_declarations() {
        let declarations = vec![
            declaration("implementation", "g:runtime:1"),
            declaration("api", "g:compile:1"),
            declaration("testImplementation", "g:test:1"),
            declaration("testImplementation", "g:test:1"),
            declaration("debugImplementation", "g:debug:1"),
        ];
        let summary = summary(&declarations);
        assert_eq!(summary.declarations, 5);
        assert_eq!(summary.unique_dependencies, 4);
        assert_eq!(summary.exposed_compile, 1);
        assert_eq!(summary.exposed_runtime, 2);
        assert_eq!(summary.test_declarations, 2);
    }

    #[test]
    fn scope_labels_cover_every_configuration() {
        assert_eq!(scope("api"), Scope::Api);
        assert_eq!(scope("freeDebugApi"), Scope::Api);
        assert_eq!(scope("compileOnlyApi"), Scope::CompileOnlyApi);
        assert_eq!(scope("implementation"), Scope::Implementation);
        assert_eq!(scope("debugImplementation"), Scope::Implementation);
        assert_eq!(scope("compileOnly"), Scope::CompileOnly);
        assert_eq!(scope("runtimeOnly"), Scope::RuntimeOnly);
        assert_eq!(scope("testImplementation"), Scope::Test);
        assert_eq!(scope("kapt"), Scope::AnnotationProcessor);
        assert_eq!(scope("kspDebug"), Scope::AnnotationProcessor);
        assert_eq!(scope("classpath"), Scope::Classpath);
        assert_eq!(scope("lintChecks"), Scope::Other);
        for scope in [
            Scope::Api,
            Scope::CompileOnlyApi,
            Scope::Implementation,
            Scope::CompileOnly,
            Scope::RuntimeOnly,
            Scope::Test,
            Scope::AnnotationProcessor,
            Scope::Classpath,
            Scope::Other,
        ] {
            assert!(!scope.label().is_empty());
            let _ = scope.consumer_exposure();
        }
    }

    #[test]
    fn exposure_labels_are_stable() {
        assert_eq!(Exposure::NONE.label(), "not exposed");
        assert_eq!(Exposure::COMPILE.label(), "compile");
        assert_eq!(Exposure::RUNTIME.label(), "runtime");
        assert_eq!(Exposure::BOTH.label(), "compile + runtime");
        assert!(Exposure::NONE.is_empty());
        assert!(!Exposure::RUNTIME.is_empty());
    }
}
