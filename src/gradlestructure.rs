//! Light, evaluation-free parser for Android `build.gradle` / `build.gradle.kts`.
//!
//! The Android Gradle plugin describes a project as a matrix of build types and
//! product flavors, so Rust Studio needs that static shape for the variant
//! dropdown and the Project Structure view. This module reads the build script
//! text and extracts the declared plugins, Android settings, flavors, build
//! types and dependencies without running Gradle.
//!
//! The parser is deliberately shallow. It tracks braces and string literals to
//! keep block context, understands both spellings of the same declaration
//! (`applicationId "x"` in Groovy, `applicationId = "x"` in Kotlin), tolerates
//! comments and arbitrary whitespace, and ignores anything it does not model.
//! It never evaluates expressions: a value is kept exactly as written.

/// One declared dependency.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dependency {
    /// Gradle configuration, e.g. `implementation` or `testImplementation`.
    pub configuration: String,
    /// Maven coordinate (`group:artifact:version`) or project path.
    pub coordinate: String,
}

/// One product flavor with the settings the IDE shows per variant.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductFlavor {
    /// Flavor name, e.g. `free`.
    pub name: String,
    /// `applicationId`, when the flavor overrides it.
    pub application_id: Option<String>,
    /// `versionName`, when the flavor overrides it.
    pub version_name: Option<String>,
}

/// One build type with its toggles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildType {
    /// Build type name, e.g. `debug` or `release`.
    pub name: String,
    /// `debuggable` / `isDebuggable`, when declared.
    pub debuggable: Option<bool>,
    /// `minifyEnabled` / `isMinifyEnabled`, when declared.
    pub minify: Option<bool>,
}

/// Static model of one Android build script.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GradleModel {
    /// Plugin ids in declaration order, without duplicates.
    pub plugins: Vec<String>,
    /// `namespace`, when declared.
    pub namespace: Option<String>,
    /// Default `applicationId`, from `defaultConfig` (or top level).
    pub application_id: Option<String>,
    /// `compileSdk` / `compileSdkVersion`.
    pub compile_sdk: Option<String>,
    /// `minSdk` / `minSdkVersion`.
    pub min_sdk: Option<String>,
    /// `targetSdk` / `targetSdkVersion`.
    pub target_sdk: Option<String>,
    /// `versionCode`.
    pub version_code: Option<String>,
    /// Default `versionName`.
    pub version_name: Option<String>,
    /// Declared product flavors, in file order.
    pub flavors: Vec<ProductFlavor>,
    /// Declared build types, in file order.
    pub build_types: Vec<BuildType>,
    /// Declared dependencies, in file order.
    pub dependencies: Vec<Dependency>,
}

/// Build types Android declares implicitly when the script lists none.
const DEFAULT_BUILD_TYPES: [&str; 2] = ["debug", "release"];

/// Parse a `build.gradle` or `build.gradle.kts` document.
///
/// The scan is forgiving: an empty, truncated or half-written file still
/// produces the model found so far, and commented-out declarations are
/// ignored. Values are not evaluated, only unquoted.
pub fn parse(text: &str) -> GradleModel {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut parser = Parser::new();
    parser.scan(&strip_comments(text));
    parser.model
}

/// Flavor x build-type variant names, e.g. `freeDebug`.
///
/// Android always has `debug` and `release` build types, even when the script
/// does not declare them, so an empty build-type list expands to those two. An
/// empty flavor list yields the build types alone; otherwise every flavor is
/// combined with every build type, flavor-major, with the build type
/// capitalized the way Gradle names variants.
pub fn variant_names(model: &GradleModel) -> Vec<String> {
    let build_types: Vec<&str> = if model.build_types.is_empty() {
        DEFAULT_BUILD_TYPES.to_vec()
    } else {
        model
            .build_types
            .iter()
            .map(|build_type| build_type.name.as_str())
            .collect()
    };

    let mut names = Vec::new();
    if model.flavors.is_empty() {
        for build_type in build_types {
            names.push(build_type.to_string());
        }
    } else {
        for flavor in &model.flavors {
            for build_type in &build_types {
                names.push(format!("{}{}", flavor.name, capitalize(build_type)));
            }
        }
    }
    names
}

/// Block nesting the parser cares about; everything else is [`Frame::Other`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    Other,
    Plugins,
    Android,
    DefaultConfig,
    Flavors,
    BuildTypes,
    Dependencies,
    Flavor(usize),
    BuildType(usize),
}

/// Character scanner that turns the script into statements and block headers.
struct Parser {
    model: GradleModel,
    stack: Vec<Frame>,
    statement: String,
    paren_depth: i32,
    quote: Option<char>,
}

impl Parser {
    fn new() -> Self {
        Parser {
            model: GradleModel::default(),
            stack: Vec::new(),
            statement: String::new(),
            paren_depth: 0,
            quote: None,
        }
    }

    fn scan(&mut self, text: &str) {
        let mut chars = text.chars();
        while let Some(ch) = chars.next() {
            if let Some(quote) = self.quote {
                self.statement.push(ch);
                if ch == '\\' {
                    if let Some(escaped) = chars.next() {
                        self.statement.push(escaped);
                    }
                } else if ch == quote {
                    self.quote = None;
                }
                continue;
            }

            match ch {
                '"' | '\'' => {
                    self.quote = Some(ch);
                    self.statement.push(ch);
                }
                '{' => self.open_block(),
                '}' => self.close_block(),
                ';' if self.paren_depth == 0 => self.finish_statement(),
                '\n' => {
                    if self.paren_depth > 0 {
                        // A dependency can span lines inside its parentheses.
                        self.statement.push(' ');
                    } else {
                        self.finish_statement();
                    }
                }
                '(' | '[' => {
                    self.paren_depth += 1;
                    self.statement.push(ch);
                }
                ')' | ']' => {
                    self.paren_depth = (self.paren_depth - 1).max(0);
                    self.statement.push(ch);
                }
                _ => self.statement.push(ch),
            }
        }
        self.finish_statement();
    }

    /// `header {` - the header is both a possible statement and a block name.
    fn open_block(&mut self) {
        let header = std::mem::take(&mut self.statement);
        let header = header.trim().to_string();
        self.handle_statement(&header);
        let frame = self.frame_for_block(&header);
        self.stack.push(frame);
    }

    fn close_block(&mut self) {
        // `free { applicationId = "x" }`: the text before `}` belongs to the
        // block that is still open.
        self.finish_statement();
        self.stack.pop();
    }

    fn finish_statement(&mut self) {
        let statement = std::mem::take(&mut self.statement);
        let statement = statement.trim();
        if !statement.is_empty() {
            self.handle_statement(statement);
        }
    }

    fn frame_for_block(&mut self, header: &str) -> Frame {
        match header {
            "plugins" => return Frame::Plugins,
            "android" => return Frame::Android,
            "defaultConfig" => return Frame::DefaultConfig,
            "productFlavors" => return Frame::Flavors,
            "buildTypes" => return Frame::BuildTypes,
            "dependencies" => return Frame::Dependencies,
            _ => {}
        }

        // A named child of `productFlavors` / `buildTypes` opens a flavor or
        // build-type frame; named blocks anywhere else stay opaque.
        match self.stack.last().copied() {
            Some(Frame::Flavors) => {
                if let Some(name) = named_block(header) {
                    return Frame::Flavor(self.ensure_flavor(&name));
                }
            }
            Some(Frame::BuildTypes) => {
                if let Some(name) = named_block(header) {
                    return Frame::BuildType(self.ensure_build_type(&name));
                }
            }
            _ => {}
        }
        Frame::Other
    }

    fn ensure_flavor(&mut self, name: &str) -> usize {
        if let Some(index) = self
            .model
            .flavors
            .iter()
            .position(|flavor| flavor.name == name)
        {
            return index;
        }
        self.model.flavors.push(ProductFlavor {
            name: name.to_string(),
            application_id: None,
            version_name: None,
        });
        self.model.flavors.len() - 1
    }

    fn ensure_build_type(&mut self, name: &str) -> usize {
        if let Some(index) = self
            .model
            .build_types
            .iter()
            .position(|build_type| build_type.name == name)
        {
            return index;
        }
        self.model.build_types.push(BuildType {
            name: name.to_string(),
            debuggable: None,
            minify: None,
        });
        self.model.build_types.len() - 1
    }

    /// Nearest frame that carries meaning; opaque closures are transparent so
    /// `dependencies { constraints { ... } }` still reads as dependencies.
    fn nearest(&self) -> Option<Frame> {
        self.stack
            .iter()
            .rev()
            .copied()
            .find(|frame| *frame != Frame::Other)
    }

    fn handle_statement(&mut self, statement: &str) {
        let statement = statement.trim().trim_end_matches(';').trim();
        if statement.is_empty() {
            return;
        }

        // `apply plugin: 'id'` is valid outside a plugins block.
        if let Some(plugin) = apply_plugin_id(statement) {
            add_plugin(&mut self.model.plugins, plugin);
            return;
        }

        let context = self.nearest();

        if context == Some(Frame::Plugins) {
            if let Some(plugin) = plugins_block_id(statement) {
                add_plugin(&mut self.model.plugins, plugin);
            }
            return;
        }

        if context == Some(Frame::Dependencies) {
            if let Some(dependency) = dependency_from_statement(statement) {
                self.model.dependencies.push(dependency);
            }
            return;
        }

        self.handle_property(statement, context);
    }

    fn handle_property(&mut self, statement: &str, context: Option<Frame>) {
        let Some((key, raw_value)) = assignment(statement) else {
            return;
        };
        let value = unquote(&raw_value);
        if value.is_empty() {
            return;
        }

        let flavor = match context {
            Some(Frame::Flavor(index)) => Some(index),
            _ => None,
        };
        let build_type = match context {
            Some(Frame::BuildType(index)) => Some(index),
            _ => None,
        };
        // SDK levels and versions inside a flavor/build type are overrides the
        // model does not carry; only the default values are kept.
        let is_default = flavor.is_none() && build_type.is_none();

        match key.as_str() {
            "namespace" => {
                if is_default {
                    self.model.namespace = Some(value);
                }
            }
            "applicationId" => {
                if let Some(index) = flavor {
                    self.model.flavors[index].application_id = Some(value);
                } else if build_type.is_none() {
                    self.model.application_id = Some(value);
                }
            }
            "compileSdk" | "compileSdkVersion" => {
                if is_default {
                    self.model.compile_sdk = Some(value);
                }
            }
            "minSdk" | "minSdkVersion" => {
                if is_default {
                    self.model.min_sdk = Some(value);
                }
            }
            "targetSdk" | "targetSdkVersion" => {
                if is_default {
                    self.model.target_sdk = Some(value);
                }
            }
            "versionCode" => {
                if is_default {
                    self.model.version_code = Some(value);
                }
            }
            "versionName" => {
                if let Some(index) = flavor {
                    self.model.flavors[index].version_name = Some(value);
                } else if build_type.is_none() {
                    self.model.version_name = Some(value);
                }
            }
            "debuggable" | "isDebuggable" => {
                if let (Some(index), Some(debuggable)) = (build_type, parse_bool(&value)) {
                    self.model.build_types[index].debuggable = Some(debuggable);
                }
            }
            "minifyEnabled" | "isMinifyEnabled" => {
                if let (Some(index), Some(minify)) = (build_type, parse_bool(&value)) {
                    self.model.build_types[index].minify = Some(minify);
                }
            }
            _ => {}
        }
    }
}

fn add_plugin(plugins: &mut Vec<String>, plugin: String) {
    if !plugins.iter().any(|existing| existing == &plugin) {
        plugins.push(plugin);
    }
}

fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Remove `//` and `/* */` comments while keeping string literals intact.
///
/// Newlines inside block comments are preserved so removing a comment never
/// merges two statements into one.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quote: Option<char> = None;
    let mut block = false;

    while let Some(ch) = chars.next() {
        if block {
            if ch == '*' && chars.peek() == Some(&'/') {
                chars.next();
                block = false;
            } else if ch == '\n' {
                out.push('\n');
            }
            continue;
        }

        if let Some(active) = quote {
            out.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if ch == active {
                quote = None;
            }
            continue;
        }

        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                out.push(ch);
            }
            '/' if chars.peek() == Some(&'/') => {
                while let Some(&next) = chars.peek() {
                    if next == '\n' {
                        break;
                    }
                    chars.next();
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                block = true;
            }
            _ => out.push(ch),
        }
    }
    out
}

/// `apply plugin: 'id'` -> `id`.
fn apply_plugin_id(statement: &str) -> Option<String> {
    let rest = statement.trim().strip_prefix("apply")?;
    let rest = rest.trim_start().strip_prefix("plugin")?;
    quoted(rest)
}

/// `id("x")`, `id 'x'`, `kotlin("android")` or `alias(libs.plugins.x)`.
fn plugins_block_id(statement: &str) -> Option<String> {
    let statement = statement.trim();
    if let Some(rest) = statement.strip_prefix("id ") {
        return quoted(rest);
    }

    let open = statement.find('(')?;
    let name = statement[..open].trim();
    let inner = paren_content(&statement[open..])?;
    match name {
        "id" => quoted(&inner),
        "kotlin" => quoted(&inner).map(|id| format!("org.jetbrains.kotlin.{id}")),
        "alias" => {
            let inner = inner.trim();
            if inner.is_empty() {
                None
            } else {
                Some(inner.to_string())
            }
        }
        _ => None,
    }
}

/// Split a dependency statement into configuration and the rest.
fn split_configuration(statement: &str) -> Option<(&str, &str)> {
    let statement = statement.trim_start();
    let end = statement.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))?;
    if end == 0 {
        return None;
    }
    Some(statement.split_at(end))
}

fn is_configuration(token: &str) -> bool {
    matches!(
        token,
        "implementation"
            | "api"
            | "compileOnly"
            | "runtimeOnly"
            | "kapt"
            | "ksp"
            | "annotationProcessor"
            | "classpath"
            | "lintChecks"
            | "lintPublish"
            | "coreLibraryDesugaring"
    ) || token.ends_with("Implementation")
        || token.ends_with("Api")
        || token.ends_with("CompileOnly")
        || token.ends_with("RuntimeOnly")
        || token.ends_with("AnnotationProcessor")
}

fn dependency_from_statement(statement: &str) -> Option<Dependency> {
    let (configuration, rest) = split_configuration(statement)?;
    if !is_configuration(configuration) {
        return None;
    }
    let coordinate = dependency_coordinate(rest.trim())?;
    Some(Dependency {
        configuration: configuration.to_string(),
        coordinate,
    })
}

fn dependency_coordinate(rest: &str) -> Option<String> {
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }

    // Groovy map notation: `group: 'x', name: 'y', version: 'z'`.
    if rest.contains("group:") && rest.contains("name:") {
        let group = quoted_after(rest, "group:");
        let name = quoted_after(rest, "name:");
        let version = quoted_after(rest, "version:");
        if let (Some(group), Some(name)) = (group, name) {
            return Some(match version {
                Some(version) => format!("{group}:{name}:{version}"),
                None => format!("{group}:{name}"),
            });
        }
    }

    // Project dependencies keep the module path instead of a coordinate.
    if rest.contains("project(") {
        if let Some(path) = quoted(rest) {
            return Some(format!("project({path})"));
        }
    }

    if let Some(coordinate) = quoted(rest) {
        return Some(coordinate);
    }

    // Version catalogs and other expressions: keep the source text.
    let trimmed = rest.trim_matches(|c: char| matches!(c, '(' | ')' | '{' | '}' | ' '));
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn quoted_after(text: &str, key: &str) -> Option<String> {
    let index = text.find(key)?;
    quoted(&text[index + key.len()..])
}

/// First single- or double-quoted string in `text`, unescaped.
fn quoted(text: &str) -> Option<String> {
    let (start, quote) = text.char_indices().find_map(|(index, ch)| match ch {
        '\'' | '"' => Some((index, ch)),
        _ => None,
    })?;

    let mut out = String::new();
    let mut escaped = false;
    for ch in text[start + quote.len_utf8()..].chars() {
        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            ch if ch == quote => return Some(out),
            ch => out.push(ch),
        }
    }
    None
}

/// Content between the first `(` and its matching `)`.
fn paren_content(text: &str) -> Option<String> {
    let text = text.trim_start();
    if !text.starts_with('(') {
        return None;
    }

    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in text.char_indices() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(text[1..index].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// Name of a `name { ... }` block, or of `create("name")`-style calls.
fn named_block(header: &str) -> Option<String> {
    let header = header.trim();
    if header.is_empty() {
        return None;
    }

    if let Some(open) = header.find('(') {
        let call = header[..open].trim();
        if matches!(
            call,
            "create" | "register" | "getByName" | "maybeCreate" | "named"
        ) {
            return quoted(&header[open..]);
        }
        return None;
    }

    if header
        .chars()
        .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
    {
        // Collection helpers are not flavor/build-type declarations.
        if matches!(
            header,
            "all" | "each" | "configureEach" | "whenObjectAdded" | "whenObjectRemoved"
        ) {
            return None;
        }
        return Some(header.to_string());
    }
    None
}

/// Split a declaration into a key and its raw value.
///
/// Handles `key = value`, `key value` (Groovy) and `key(value)` (Kotlin
/// function-style setters such as `minSdkVersion(24)`).
fn assignment(statement: &str) -> Option<(String, String)> {
    let statement = statement.trim().trim_end_matches(';').trim();
    if statement.is_empty() {
        return None;
    }

    // `val minSdk = 24`, `private var x = ...`: keep the property name.
    let mut rest = statement;
    loop {
        let stripped = [
            "val ",
            "var ",
            "private ",
            "public ",
            "internal ",
            "protected ",
            "override ",
            "const ",
            "lateinit ",
        ]
        .iter()
        .find_map(|prefix| rest.strip_prefix(prefix));
        match stripped {
            Some(stripped) => rest = stripped.trim_start(),
            None => break,
        }
    }

    if let Some(index) = assignment_eq(rest) {
        let key = rest[..index].trim();
        if !key.is_empty() {
            return Some((key.to_string(), rest[index + 1..].trim().to_string()));
        }
    }

    if let Some(open) = rest.find('(') {
        let key = rest[..open].trim();
        if !key.is_empty() {
            if let Some(inner) = paren_content(&rest[open..]) {
                return Some((key.to_string(), inner.trim().to_string()));
            }
        }
    }

    let mut parts = rest.splitn(2, char::is_whitespace);
    let key = parts.next()?.trim();
    if key.is_empty() {
        return None;
    }
    Some((
        key.to_string(),
        parts.next().unwrap_or("").trim().to_string(),
    ))
}

/// Index of the assignment `=` (not `==`, `!=`, `<=`, `>=`).
fn assignment_eq(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        if byte != b'=' {
            continue;
        }
        let before = if index == 0 { b' ' } else { bytes[index - 1] };
        let after = bytes.get(index + 1).copied().unwrap_or(b' ');
        if matches!(before, b'=' | b'!' | b'<' | b'>') || after == b'=' {
            continue;
        }
        return Some(index);
    }
    None
}

fn unquote(value: &str) -> String {
    let value = value.trim().trim_end_matches(';').trim();
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if (first == '"' || first == '\'') && value.len() >= 2 && value.ends_with(first) {
        return value[first.len_utf8()..value.len() - 1].to_string();
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(configuration: &str, coordinate: &str) -> Dependency {
        Dependency {
            configuration: configuration.to_string(),
            coordinate: coordinate.to_string(),
        }
    }

    const KTS: &str = r#"
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.example.shop"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.example.shop"
        minSdk = 24
        targetSdk = 34
        versionCode = 12
        versionName = "2.1.0"
    }

    buildTypes {
        debug {
            isDebuggable = true
        }
        release {
            isMinifyEnabled = true
            isDebuggable = false
        }
    }

    productFlavors {
        create("free") {
            applicationId = "com.example.shop.free"
            versionName = "2.1.0-free"
        }
        create("paid") {
            applicationId = "com.example.shop.paid"
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.12.0")
    implementation("androidx.appcompat:appcompat")
    testImplementation("junit:junit:4.13.2")
}
"#;

    const GROOVY: &str = r#"
apply plugin: 'com.android.application'

buildscript {
    dependencies {
        classpath 'com.android.tools.build:gradle:8.1.0'
    }
}

android {
    namespace 'com.example.legacy'
    compileSdkVersion 33

    defaultConfig {
        applicationId "com.example.legacy"
        minSdkVersion 21
        targetSdkVersion 33
        versionCode 4
        versionName "0.4"
    }

    productFlavors {
        demo {
            applicationId "com.example.legacy.demo"
        }
        full {
            versionName "0.4-full"
        }
    }

    buildTypes {
        release {
            minifyEnabled true
            debuggable false
        }
    }
}

dependencies {
    implementation 'androidx.core:core-ktx:1.10.0'
    implementation project(':core')
}
"#;

    #[test]
    fn parses_a_realistic_kotlin_dsl_file() {
        let model = parse(KTS);

        assert_eq!(
            model.plugins,
            vec!["com.android.application", "org.jetbrains.kotlin.android"]
        );
        assert_eq!(model.namespace.as_deref(), Some("com.example.shop"));
        assert_eq!(model.application_id.as_deref(), Some("com.example.shop"));
        assert_eq!(model.compile_sdk.as_deref(), Some("34"));
        assert_eq!(model.min_sdk.as_deref(), Some("24"));
        assert_eq!(model.target_sdk.as_deref(), Some("34"));
        assert_eq!(model.version_code.as_deref(), Some("12"));
        assert_eq!(model.version_name.as_deref(), Some("2.1.0"));

        assert_eq!(model.flavors.len(), 2);
        assert_eq!(model.flavors[0].name, "free");
        assert_eq!(
            model.flavors[0].application_id.as_deref(),
            Some("com.example.shop.free")
        );
        assert_eq!(model.flavors[0].version_name.as_deref(), Some("2.1.0-free"));
        assert_eq!(model.flavors[1].name, "paid");
        assert_eq!(
            model.flavors[1].application_id.as_deref(),
            Some("com.example.shop.paid")
        );

        assert_eq!(model.build_types.len(), 2);
        assert_eq!(model.build_types[0].name, "debug");
        assert_eq!(model.build_types[0].debuggable, Some(true));
        assert_eq!(model.build_types[1].name, "release");
        assert_eq!(model.build_types[1].minify, Some(true));
        assert_eq!(model.build_types[1].debuggable, Some(false));

        assert_eq!(model.dependencies.len(), 3);
        assert_eq!(
            model.dependencies[0],
            dep("implementation", "androidx.core:core-ktx:1.12.0")
        );
        assert_eq!(
            model.dependencies[1],
            dep("implementation", "androidx.appcompat:appcompat")
        );
        assert_eq!(
            model.dependencies[2],
            dep("testImplementation", "junit:junit:4.13.2")
        );
    }

    #[test]
    fn parses_a_realistic_groovy_file() {
        let model = parse(GROOVY);

        assert_eq!(model.plugins, vec!["com.android.application"]);
        assert_eq!(model.namespace.as_deref(), Some("com.example.legacy"));
        assert_eq!(model.application_id.as_deref(), Some("com.example.legacy"));
        assert_eq!(model.compile_sdk.as_deref(), Some("33"));
        assert_eq!(model.min_sdk.as_deref(), Some("21"));
        assert_eq!(model.target_sdk.as_deref(), Some("33"));
        assert_eq!(model.version_code.as_deref(), Some("4"));
        assert_eq!(model.version_name.as_deref(), Some("0.4"));

        assert_eq!(model.flavors.len(), 2);
        assert_eq!(model.flavors[0].name, "demo");
        assert_eq!(
            model.flavors[0].application_id.as_deref(),
            Some("com.example.legacy.demo")
        );
        assert_eq!(model.flavors[1].name, "full");
        assert_eq!(model.flavors[1].version_name.as_deref(), Some("0.4-full"));

        assert_eq!(model.build_types.len(), 1);
        assert_eq!(model.build_types[0].name, "release");
        assert_eq!(model.build_types[0].minify, Some(true));
        assert_eq!(model.build_types[0].debuggable, Some(false));

        // classpath from buildscript first, then the app dependencies.
        assert_eq!(model.dependencies.len(), 3);
        assert_eq!(
            model.dependencies[0],
            dep("classpath", "com.android.tools.build:gradle:8.1.0")
        );
        assert_eq!(
            model.dependencies[1],
            dep("implementation", "androidx.core:core-ktx:1.10.0")
        );
        assert_eq!(
            model.dependencies[2],
            dep("implementation", "project(:core)")
        );
    }

    #[test]
    fn variant_names_combine_flavors_and_build_types() {
        let model = parse(KTS);

        assert_eq!(
            variant_names(&model),
            vec!["freeDebug", "freeRelease", "paidDebug", "paidRelease"]
        );
    }

    #[test]
    fn variant_names_default_to_debug_and_release() {
        let model = parse("android { compileSdk = 34 }");

        assert_eq!(variant_names(&model), vec!["debug", "release"]);
    }

    #[test]
    fn variant_names_use_declared_build_types_without_flavors() {
        let model = parse(r#"android { buildTypes { qa { } } }"#);

        assert_eq!(model.build_types.len(), 1);
        assert_eq!(variant_names(&model), vec!["qa"]);
    }

    #[test]
    fn dependencies_with_and_without_versions() {
        let model = parse(
            r#"
dependencies {
    implementation("androidx.core:core-ktx:1.12.0")
    implementation("androidx.appcompat:appcompat")
    implementation(project(":feature:checkout"))
    kapt("com.google.dagger:dagger-compiler:2.48")
    implementation group: 'com.squareup.okhttp3', name: 'okhttp', version: '4.12.0'
}
"#,
        );

        assert_eq!(
            model.dependencies,
            vec![
                dep("implementation", "androidx.core:core-ktx:1.12.0"),
                dep("implementation", "androidx.appcompat:appcompat"),
                dep("implementation", "project(:feature:checkout)"),
                dep("kapt", "com.google.dagger:dagger-compiler:2.48"),
                dep("implementation", "com.squareup.okhttp3:okhttp:4.12.0"),
            ]
        );
    }

    #[test]
    fn multiline_dependency_declaration() {
        let model = parse(
            r#"
dependencies {
    implementation(
        "androidx.compose.ui:ui:1.6.0"
    )
}
"#,
        );

        assert_eq!(
            model.dependencies,
            vec![dep("implementation", "androidx.compose.ui:ui:1.6.0")]
        );
    }

    #[test]
    fn comments_hide_fake_entries() {
        let model = parse(
            r#"
// implementation("commented:out:1.0")
// applicationId = "com.comment"
/*
productFlavors {
    create("ghost") {
        applicationId = "com.ghost"
    }
}
compileSdk = 99
*/

android {
    namespace = "com.real" // namespace = "com.fake"
    compileSdk = 34
}

dependencies {
    // implementation("also:commented:2.0")
    implementation("com.real:lib:1.0") // implementation("trailing:fake:9.9")
}
"#,
        );

        assert_eq!(model.namespace.as_deref(), Some("com.real"));
        assert_eq!(model.application_id, None);
        assert_eq!(model.compile_sdk.as_deref(), Some("34"));
        assert!(model.flavors.is_empty());
        assert_eq!(
            model.dependencies,
            vec![dep("implementation", "com.real:lib:1.0")]
        );
    }

    #[test]
    fn comment_markers_inside_strings_are_kept() {
        let model = parse(r#"android { namespace = "com.example//not-a-comment" }"#);

        assert_eq!(
            model.namespace.as_deref(),
            Some("com.example//not-a-comment")
        );
    }

    #[test]
    fn one_line_blocks_are_parsed() {
        let model = parse(
            r#"android { namespace = "com.compact"; productFlavors { free { applicationId = "com.compact.free" } } }"#,
        );

        assert_eq!(model.namespace.as_deref(), Some("com.compact"));
        assert_eq!(model.flavors.len(), 1);
        assert_eq!(model.flavors[0].name, "free");
        assert_eq!(
            model.flavors[0].application_id.as_deref(),
            Some("com.compact.free")
        );
    }

    #[test]
    fn function_style_sdk_setters() {
        let model = parse(
            r#"
android {
    defaultConfig {
        minSdkVersion(24)
        targetSdkVersion(36)
        compileSdkVersion(36)
    }
}
"#,
        );

        assert_eq!(model.min_sdk.as_deref(), Some("24"));
        assert_eq!(model.target_sdk.as_deref(), Some("36"));
        assert_eq!(model.compile_sdk.as_deref(), Some("36"));
    }

    #[test]
    fn flavor_application_id_does_not_overwrite_the_default() {
        let model = parse(
            r#"
android {
    defaultConfig {
        applicationId = "com.base"
    }
    productFlavors {
        free { applicationId = "com.base.free" }
    }
}
"#,
        );

        assert_eq!(model.application_id.as_deref(), Some("com.base"));
        assert_eq!(
            model.flavors[0].application_id.as_deref(),
            Some("com.base.free")
        );
    }

    #[test]
    fn empty_input_gives_the_default_model() {
        let model = parse("");

        assert_eq!(model, GradleModel::default());
        assert_eq!(variant_names(&model), vec!["debug", "release"]);
    }
}
