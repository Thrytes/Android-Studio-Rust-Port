//! File type associations: which editor a file opens in (RS-765).
//!
//! Every document the IDE opens is routed to a file type, and the file type
//! decides its syntax highlighting, preview pane and inspections. Android
//! Studio keeps a table of associations - an extension or an exact file name
//! mapped to a type - and lets the user edit it: associate a custom extension
//! with XML, reopen one file under another type, or drop a rule again. This
//! module is the std-only model behind that settings page.
//!
//! # Resolution order
//!
//! A file name is matched against every rule and the most specific match
//! wins:
//!
//! 1. an exact file name (`CMakeLists.txt`) beats any extension;
//! 2. a longer extension (`.gradle.kts`) beats a shorter one (`.kts`);
//! 3. a user rule beats a built-in default of the same specificity;
//! 4. the most recently added rule wins a remaining tie.
//!
//! Matching is case-insensitive because the IDE runs on Windows, and a path
//! may use either separator (`C:\app\Main.kt` or `C:/app/Main.kt`). "Reopen
//! as" is a per-file override that beats the table until it is cleared; it is
//! session state, not saved settings.
//!
//! # Settings format
//!
//! Associations persist as one rule per line:
//!
//! ```text
//! # Rust Studio file type associations
//! kotlin = .kt
//! kotlin = .kts
//! xml = .xml
//! plain_text = .log
//! ```
//!
//! Blank lines and `#` / `//` comments are skipped. One line may list several
//! comma-separated patterns (`xml = .xml, .xsd`). A pattern is an extension
//! (`.kt`, or the equivalent `*.kt`) or an exact file name (`Makefile`); path
//! separators and wildcards beyond a leading `*.` are rejected. Malformed
//! lines are reported with their line number and skipped - the parser never
//! panics on bad input.
//!
//! This module uses only `std`, so it also compiles as its own crate root.

use std::collections::BTreeMap;
use std::fmt;

/// The file types the editor can open a document as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileType {
    /// Kotlin sources and scripts (`.kt`, `.kts`).
    Kotlin,
    /// Java sources (`.java`).
    Java,
    /// XML documents, layouts, manifests and resource files.
    Xml,
    /// JSON documents and configuration.
    Json,
    /// YAML documents (`.yml`, `.yaml`).
    Yaml,
    /// TOML documents.
    Toml,
    /// Java properties files.
    Properties,
    /// Gradle build scripts (`.gradle`).
    Gradle,
    /// Groovy sources and scripts.
    Groovy,
    /// Markdown documents.
    Markdown,
    /// SQL scripts and query files.
    Sql,
    /// ProGuard / R8 keep rules (`.pro`).
    Proguard,
    /// CMake build files (`CMakeLists.txt`, `.cmake`).
    Cmake,
    /// Ignore files (`.gitignore`, `.dockerignore`, `.ignore`).
    Ignore,
    /// The fallback: no highlighting or special behavior.
    PlainText,
}

impl FileType {
    /// Every type, in the order the settings page lists them.
    pub const ALL: [FileType; 15] = [
        FileType::Kotlin,
        FileType::Java,
        FileType::Xml,
        FileType::Json,
        FileType::Yaml,
        FileType::Toml,
        FileType::Properties,
        FileType::Gradle,
        FileType::Groovy,
        FileType::Markdown,
        FileType::Sql,
        FileType::Proguard,
        FileType::Cmake,
        FileType::Ignore,
        FileType::PlainText,
    ];

    /// Stable settings name, for example `plain_text`.
    pub fn name(self) -> &'static str {
        match self {
            FileType::Kotlin => "kotlin",
            FileType::Java => "java",
            FileType::Xml => "xml",
            FileType::Json => "json",
            FileType::Yaml => "yaml",
            FileType::Toml => "toml",
            FileType::Properties => "properties",
            FileType::Gradle => "gradle",
            FileType::Groovy => "groovy",
            FileType::Markdown => "markdown",
            FileType::Sql => "sql",
            FileType::Proguard => "proguard",
            FileType::Cmake => "cmake",
            FileType::Ignore => "ignore",
            FileType::PlainText => "plain_text",
        }
    }

    /// Human-readable label for menus and tooltips.
    pub fn label(self) -> &'static str {
        match self {
            FileType::Kotlin => "Kotlin",
            FileType::Java => "Java",
            FileType::Xml => "XML",
            FileType::Json => "JSON",
            FileType::Yaml => "YAML",
            FileType::Toml => "TOML",
            FileType::Properties => "Properties",
            FileType::Gradle => "Gradle",
            FileType::Groovy => "Groovy",
            FileType::Markdown => "Markdown",
            FileType::Sql => "SQL",
            FileType::Proguard => "ProGuard",
            FileType::Cmake => "CMake",
            FileType::Ignore => "Ignore file",
            FileType::PlainText => "Plain text",
        }
    }

    /// Parse a settings name; trimmed and case-insensitive.
    pub fn from_name(name: &str) -> Option<FileType> {
        let name = name.trim().to_ascii_lowercase();
        FileType::ALL
            .into_iter()
            .find(|file_type| file_type.name() == name)
    }

    /// Whether this is the fallback type with no editor behavior.
    pub fn is_plain_text(self) -> bool {
        self == FileType::PlainText
    }
}

/// What a pattern was matched against: an extension or a whole file name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pattern {
    /// An exact file name such as `Makefile` or `build.gradle`.
    Name(String),
    /// An extension including its leading dot, such as `.kt` or `.gradle.kts`.
    Extension(String),
}

impl Pattern {
    /// Parse one association pattern.
    ///
    /// `*.kt` and `.kt` both mean the extension `.kt`; anything without a
    /// leading dot or `*.` is an exact file name. Returns `None` for empty
    /// input, path separators, whitespace, a bare `*`, wildcards other than a
    /// leading `*.`, and characters that would break the settings format
    /// (`=`, `,`, a leading `#` or `//`).
    pub fn parse(text: &str) -> Option<Pattern> {
        let text = text.trim();
        if text.is_empty() || text.chars().all(|character| character == '.') {
            return None;
        }
        if text.starts_with('#') || text.starts_with("//") {
            return None;
        }
        if text.chars().any(|character| {
            matches!(
                character,
                '/' | '\\' | '\0' | '=' | ',' | '*' | '?' | '[' | ']'
            ) || character.is_whitespace()
        }) && !text.starts_with("*.")
        {
            return None;
        }
        if let Some(rest) = text.strip_prefix("*.") {
            if rest.is_empty()
                || rest
                    .chars()
                    .any(|character| matches!(character, '*' | '?' | '/' | '\\' | '\0' | '=' | ','))
                || rest.chars().any(char::is_whitespace)
            {
                return None;
            }
            return Some(Pattern::Extension(format!(".{rest}")));
        }
        if text.starts_with('.') {
            return Some(Pattern::Extension(text.to_string()));
        }
        if text.contains('*') || text.contains('?') {
            return None;
        }
        Some(Pattern::Name(text.to_string()))
    }

    /// The pattern as the settings file writes it.
    pub fn as_str(&self) -> &str {
        match self {
            Pattern::Name(name) => name,
            Pattern::Extension(extension) => extension,
        }
    }

    /// Case-folded identity used to compare two patterns.
    pub fn key(&self) -> String {
        self.as_str().to_lowercase()
    }

    /// Whether a single file name (no directory part) matches.
    ///
    /// Extensions match a suffix; because the dot is part of the pattern,
    /// `Main.kt` matches `.kt` while `Main.kts` and `notakt` do not.
    pub fn matches(&self, file_name: &str) -> bool {
        let file_name = file_name.to_lowercase();
        match self {
            Pattern::Name(name) => file_name == name.to_lowercase(),
            Pattern::Extension(extension) => file_name.ends_with(&extension.to_lowercase()),
        }
    }

    /// Higher is more specific: exact names first, then longer extensions.
    fn specificity(&self) -> (u8, usize) {
        match self {
            Pattern::Name(name) => (2, name.chars().count()),
            Pattern::Extension(extension) => (1, extension.chars().count()),
        }
    }
}

/// Where an association came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// Shipped with the IDE.
    Default,
    /// Added or changed by the user.
    User,
}

impl Source {
    /// Rank used when two rules are equally specific; user rules win.
    fn rank(self) -> u8 {
        match self {
            Source::Default => 0,
            Source::User => 1,
        }
    }
}

/// One pattern-to-type mapping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Association {
    /// The file name or extension being matched.
    pub pattern: Pattern,
    /// The type the editor opens matching files as.
    pub file_type: FileType,
    /// Whether the rule is built in or user made.
    pub source: Source,
}

/// A pattern associated with more than one file type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The shared pattern, as it was first written.
    pub pattern: String,
    /// Every distinct type claimed by the pattern, sorted.
    pub types: Vec<FileType>,
}

/// Why one pattern could not be associated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssociationError {
    /// The rejected input.
    pub pattern: String,
    /// What the caller should fix.
    pub message: String,
}

impl fmt::Display for AssociationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "`{}`: {}", self.pattern, self.message)
    }
}

/// The association table plus per-file "reopen as" overrides.
#[derive(Clone, Debug)]
pub struct Associations {
    rules: Vec<Association>,
    reopened: BTreeMap<String, FileType>,
}

impl Associations {
    /// A registry with Android Studio's built-in associations.
    pub fn new() -> Self {
        Self {
            rules: Self::default_rules(),
            reopened: BTreeMap::new(),
        }
    }

    /// A registry with no rules at all; everything opens as plain text.
    pub fn empty() -> Self {
        Self {
            rules: Vec::new(),
            reopened: BTreeMap::new(),
        }
    }

    /// The built-in associations, in table order.
    pub fn default_rules() -> Vec<Association> {
        let mut rules = Vec::new();
        let mut add = |patterns: &[&str], file_type: FileType| {
            for text in patterns {
                if let Some(pattern) = Pattern::parse(text) {
                    rules.push(Association {
                        pattern,
                        file_type,
                        source: Source::Default,
                    });
                }
            }
        };
        add(&["CMakeLists.txt", ".cmake"], FileType::Cmake);
        add(&["Makefile"], FileType::PlainText);
        add(&[".kt", ".kts"], FileType::Kotlin);
        add(&[".java"], FileType::Java);
        add(&[".xml"], FileType::Xml);
        add(&[".json"], FileType::Json);
        add(&[".yml", ".yaml"], FileType::Yaml);
        add(&[".toml"], FileType::Toml);
        add(&[".properties"], FileType::Properties);
        add(&[".gradle"], FileType::Gradle);
        add(&[".groovy"], FileType::Groovy);
        add(&[".md", ".markdown"], FileType::Markdown);
        add(&[".sql"], FileType::Sql);
        add(&[".pro"], FileType::Proguard);
        add(&[".gitignore", ".dockerignore", ".ignore"], FileType::Ignore);
        add(&[".txt", ".log"], FileType::PlainText);
        rules
    }

    /// Every rule, defaults and user rules, in table order.
    pub fn rules(&self) -> &[Association] {
        &self.rules
    }

    /// Just the rules the user added or changed.
    pub fn user_rules(&self) -> Vec<&Association> {
        self.rules
            .iter()
            .filter(|rule| rule.source == Source::User)
            .collect()
    }

    /// Number of rules in the table.
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// Whether the table has no rules.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Associate a pattern with a type, replacing an existing rule for the
    /// same pattern in place.
    ///
    /// Returns the parsed pattern, or an error explaining why the text is not
    /// a usable pattern. A rejected call leaves the table unchanged.
    pub fn associate(
        &mut self,
        text: &str,
        file_type: FileType,
    ) -> Result<Pattern, AssociationError> {
        let pattern = Pattern::parse(text).ok_or_else(|| AssociationError {
            pattern: text.to_string(),
            message: "expected an extension (`.kt`, `*.kt`) or an exact file name \
                      (`Makefile`) without path separators or wildcards"
                .to_string(),
        })?;
        let key = pattern.key();
        if let Some(rule) = self
            .rules
            .iter_mut()
            .find(|rule| rule.pattern.key() == key)
        {
            rule.file_type = file_type;
            rule.source = Source::User;
        } else {
            self.rules.push(Association {
                pattern: pattern.clone(),
                file_type,
                source: Source::User,
            });
        }
        Ok(pattern)
    }

    /// Drop every rule for a pattern. Returns whether anything was removed.
    pub fn remove(&mut self, text: &str) -> bool {
        let Some(pattern) = Pattern::parse(text) else {
            return false;
        };
        let key = pattern.key();
        let before = self.rules.len();
        self.rules.retain(|rule| rule.pattern.key() != key);
        self.rules.len() != before
    }

    /// Reset the table to the built-in associations and forget every
    /// "reopen as" override.
    pub fn restore_defaults(&mut self) {
        self.rules = Self::default_rules();
        self.reopened.clear();
    }

    /// The type the table assigns to a path, ignoring "reopen as".
    pub fn lookup(&self, path: &str) -> FileType {
        let file_name = file_name(path);
        if file_name.is_empty() {
            return FileType::PlainText;
        }
        let mut best: Option<((u8, usize, u8, usize), FileType)> = None;
        for (index, rule) in self.rules.iter().enumerate() {
            if !rule.pattern.matches(file_name) {
                continue;
            }
            let (kind, length) = rule.pattern.specificity();
            let score = (kind, length, rule.source.rank(), index);
            if best.map_or(true, |(best_score, _)| score > best_score) {
                best = Some((score, rule.file_type));
            }
        }
        best.map_or(FileType::PlainText, |(_, file_type)| file_type)
    }

    /// The name part of a path, for either separator. A directory path (one
    /// ending in a separator) has an empty name.
    pub fn file_name(path: &str) -> &str {
        path.rsplit(|character| character == '/' || character == '\\')
            .next()
            .unwrap_or("")
            .trim()
    }

    /// Patterns that are associated with more than one file type.
    ///
    /// Duplicates of the same pair are not a conflict; two different types
    /// for one pattern are, because which one wins would depend on order.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut by_pattern: BTreeMap<String, (String, Vec<FileType>)> = BTreeMap::new();
        for rule in &self.rules {
            let entry = by_pattern
                .entry(rule.pattern.key())
                .or_insert_with(|| (rule.pattern.as_str().to_string(), Vec::new()));
            if !entry.1.contains(&rule.file_type) {
                entry.1.push(rule.file_type);
            }
        }
        by_pattern
            .into_values()
            .filter(|(_, types)| types.len() > 1)
            .map(|(pattern, mut types)| {
                types.sort();
                Conflict { pattern, types }
            })
            .collect()
    }

    /// Reopen one file under a chosen type. The path is normalized
    /// (separators, case), so the same file matches on every spelling.
    pub fn reopen(&mut self, path: &str, file_type: FileType) {
        let key = path_key(path);
        if key.is_empty() {
            return;
        }
        self.reopened.insert(key, file_type);
    }

    /// Forget a "reopen as" override. Returns whether one existed.
    pub fn clear_reopen(&mut self, path: &str) -> bool {
        self.reopened.remove(&path_key(path)).is_some()
    }

    /// Forget every "reopen as" override.
    pub fn clear_reopens(&mut self) {
        self.reopened.clear();
    }

    /// The per-file overrides, keyed by normalized path.
    pub fn reopened(&self) -> &BTreeMap<String, FileType> {
        &self.reopened
    }

    /// The type a file actually opens as: "reopen as" first, then the table.
    pub fn effective_type(&self, path: &str) -> FileType {
        self.reopened
            .get(&path_key(path))
            .copied()
            .unwrap_or_else(|| self.lookup(path))
    }

    /// Apply settings text on top of the current table.
    ///
    /// Parsed rules become user rules (so they override defaults of equal
    /// specificity) and every problem is collected, never thrown: a settings
    /// file written by another IDE version may contain types this build does
    /// not know. Returns one entry per malformed line or pattern.
    pub fn apply_settings(&mut self, text: &str) -> Vec<SettingsError> {
        let mut errors = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line = index + 1;
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
                continue;
            }
            let Some((left, right)) = trimmed.split_once('=') else {
                errors.push(SettingsError {
                    line,
                    message: format!("expected `<file type> = <pattern>`, found `{trimmed}`"),
                });
                continue;
            };
            let Some(file_type) = FileType::from_name(left) else {
                errors.push(SettingsError {
                    line,
                    message: format!("unknown file type `{}`", left.trim()),
                });
                continue;
            };
            if right.trim().is_empty() {
                errors.push(SettingsError {
                    line,
                    message: "no patterns after `=`".to_string(),
                });
                continue;
            }
            for part in right.split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                match Pattern::parse(part) {
                    Some(pattern) => self.rules.push(Association {
                        pattern,
                        file_type,
                        source: Source::User,
                    }),
                    None => errors.push(SettingsError {
                        line,
                        message: format!("invalid pattern `{part}`"),
                    }),
                }
            }
        }
        errors
    }

    /// Serialize every rule as settings text, one rule per line.
    ///
    /// The output round-trips through [`Associations::apply_settings`]; the
    /// header documents the format for a human editing the file by hand.
    pub fn to_settings(&self) -> String {
        let mut out = String::from(
            "# Rust Studio file type associations\n\
             # <file type> = <pattern>[, <pattern>...]\n",
        );
        for rule in &self.rules {
            out.push_str(rule.file_type.name());
            out.push_str(" = ");
            out.push_str(rule.pattern.as_str());
            out.push('\n');
        }
        out
    }

    /// One-line status for the settings page footer.
    pub fn summary(&self) -> String {
        let user = self
            .rules
            .iter()
            .filter(|rule| rule.source == Source::User)
            .count();
        let default = self.rules.len() - user;
        format!(
            "{} association(s): {user} user, {default} default; {} reopened file(s); {} conflict(s)",
            self.rules.len(),
            self.reopened.len(),
            self.conflicts().len()
        )
    }
}

impl Default for Associations {
    fn default() -> Self {
        Self::new()
    }
}

/// One problem found while reading settings text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsError {
    /// 1-based line number in the settings text.
    pub line: usize,
    /// What is wrong with that line.
    pub message: String,
}

impl fmt::Display for SettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "line {}: {}", self.line, self.message)
    }
}

/// The outcome of parsing a complete settings file.
#[derive(Clone, Debug)]
pub struct SettingsImport {
    /// The parsed table; every rule is a user rule.
    pub associations: Associations,
    /// Malformed lines and patterns, in file order.
    pub errors: Vec<SettingsError>,
}

/// Parse a complete settings file into a fresh registry.
///
/// This is [`Associations::apply_settings`] on an empty table, so the result
/// contains exactly the rules in the text - the caller decides whether to use
/// it as is or merge it into a live table.
pub fn from_settings(text: &str) -> SettingsImport {
    let mut associations = Associations::empty();
    let errors = associations.apply_settings(text);
    SettingsImport {
        associations,
        errors,
    }
}

/// Normalize a path for "reopen as": forward slashes, no trailing separator,
/// lowercase (Windows paths are case-insensitive).
fn path_key(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

/// The name part of a path, trimmed.
fn file_name(path: &str) -> &str {
    Associations::file_name(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_round_trips_through_its_name() {
        for file_type in FileType::ALL {
            assert_eq!(FileType::from_name(file_type.name()), Some(file_type));
            assert_eq!(
                FileType::from_name(&format!("  {}  ", file_type.name().to_uppercase())),
                Some(file_type)
            );
            assert!(!file_type.label().is_empty());
        }
        assert_eq!(FileType::from_name("nope"), None);
        assert_eq!(FileType::from_name(""), None);
    }

    #[test]
    fn defaults_cover_common_android_files() {
        let associations = Associations::new();
        for (path, expected) in [
            ("app/src/main/AndroidManifest.xml", FileType::Xml),
            ("app/src/main/java/com/app/MainActivity.kt", FileType::Kotlin),
            ("app/src/main/java/com/app/Main.java", FileType::Java),
            ("build.gradle", FileType::Gradle),
            ("settings.gradle", FileType::Gradle),
            ("gradle.properties", FileType::Properties),
            ("README.md", FileType::Markdown),
            ("build.gradle.kts", FileType::Kotlin),
            ("CMakeLists.txt", FileType::Cmake),
            ("proguard-rules.pro", FileType::Proguard),
            (".gitignore", FileType::Ignore),
            ("res/values/strings.xml", FileType::Xml),
            ("network_security_config.json", FileType::Json),
            ("queries.sql", FileType::Sql),
            ("notes.log", FileType::PlainText),
        ] {
            assert_eq!(associations.lookup(path), expected, "{path}");
        }
    }

    #[test]
    fn lookup_is_case_insensitive_and_accepts_both_separators() {
        let associations = Associations::new();
        assert_eq!(
            associations.lookup("C:\\Work\\APP\\MAIN.KT"),
            FileType::Kotlin
        );
        assert_eq!(
            associations.lookup("c:/work/app/Main.Kt"),
            FileType::Kotlin
        );
        assert_eq!(
            associations.lookup("C:\\repo\\README.MD"),
            FileType::Markdown
        );
    }

    #[test]
    fn longest_extension_wins() {
        let mut associations = Associations::new();
        // `.kts` beats nothing here: build.gradle.kts only ends in `.kts`.
        assert_eq!(
            associations.lookup("app/build.gradle.kts"),
            FileType::Kotlin
        );
        // An even longer user extension is more specific than `.kts`.
        associations.associate(".gradle.kts", FileType::Gradle).unwrap();
        assert_eq!(
            associations.lookup("app/build.gradle.kts"),
            FileType::Gradle
        );
        assert_eq!(associations.lookup("script.kts"), FileType::Kotlin);
    }

    #[test]
    fn exact_name_beats_extension() {
        let associations = Associations::new();
        // CMakeLists.txt is an exact-name rule; .txt alone is plain text.
        assert_eq!(associations.lookup("CMakeLists.txt"), FileType::Cmake);
        assert_eq!(associations.lookup("sub/dir/CMakeLists.txt"), FileType::Cmake);
        assert_eq!(associations.lookup("notes.txt"), FileType::PlainText);
        // Case-insensitive exact names too.
        assert_eq!(associations.lookup("cmakelists.TXT"), FileType::Cmake);
    }

    #[test]
    fn dotfiles_match_their_own_pattern() {
        let associations = Associations::new();
        assert_eq!(associations.lookup(".gitignore"), FileType::Ignore);
        assert_eq!(associations.lookup(".dockerignore"), FileType::Ignore);
        assert_eq!(associations.lookup("module/.ignore"), FileType::Ignore);
    }

    #[test]
    fn unknown_and_empty_paths_are_plain_text() {
        let associations = Associations::new();
        for path in ["", ".", "..", "C:\\dir\\", "notes", "weird.unknownext"] {
            assert_eq!(associations.lookup(path), FileType::PlainText, "{path:?}");
        }
    }

    #[test]
    fn extension_needs_the_dot() {
        let associations = Associations::new();
        assert_eq!(associations.lookup("x.kt"), FileType::Kotlin);
        assert_eq!(associations.lookup("notakt"), FileType::PlainText);
        assert_eq!(associations.lookup("x.kts"), FileType::Kotlin);
    }

    #[test]
    fn unicode_file_names_match() {
        let associations = Associations::new();
        assert_eq!(associations.lookup("héllo.kt"), FileType::Kotlin);
        assert_eq!(associations.lookup("数据.json"), FileType::Json);
        assert_eq!(associations.lookup("Über.MD"), FileType::Markdown);
        assert_eq!(associations.lookup("😀.xml"), FileType::Xml);
    }

    #[test]
    fn weird_paths_never_panic() {
        let associations = Associations::new();
        let long = "x".repeat(10_000);
        for path in [
            "\0",
            "\\\\",
            "////",
            "a\\b\\c",
            "con:",
            "\u{202e}.kt",
            long.as_str(),
        ] {
            let _ = associations.lookup(path);
            let _ = associations.effective_type(path);
            let _ = Associations::file_name(path);
        }
    }

    #[test]
    fn associate_adds_a_user_rule() {
        let mut associations = Associations::new();
        let pattern = associations
            .associate(".myext", FileType::Json)
            .expect("valid pattern");
        assert_eq!(pattern, Pattern::Extension(".myext".to_string()));
        assert_eq!(associations.lookup("conf.myext"), FileType::Json);
        assert_eq!(associations.user_rules().len(), 1);
        assert_eq!(associations.user_rules()[0].file_type, FileType::Json);
    }

    #[test]
    fn associate_replaces_the_existing_rule_in_place() {
        let mut associations = Associations::new();
        let before = associations.len();
        associations.associate(".kt", FileType::PlainText).unwrap();
        assert_eq!(associations.len(), before);
        assert_eq!(associations.lookup("Main.kt"), FileType::PlainText);
        // The sibling extension is untouched.
        assert_eq!(associations.lookup("Main.kts"), FileType::Kotlin);
        assert!(associations.conflicts().is_empty());
        // Case variants are the same pattern, not a second rule.
        associations.associate(".KT", FileType::Xml).unwrap();
        assert_eq!(associations.len(), before);
        assert_eq!(associations.lookup("Main.kt"), FileType::Xml);
    }

    #[test]
    fn associate_rejects_invalid_patterns() {
        let mut associations = Associations::new();
        let before = associations.len();
        for bad in [
            "", "   ", ".", "..", "...", "*.", "*", "**", "a/b", "a\\b", "a b", "foo?",
            "#note", "//note", "a=b", "a,b", "*.tar*", "*.a b",
        ] {
            assert!(
                associations.associate(bad, FileType::Xml).is_err(),
                "{bad:?} must be rejected"
            );
        }
        assert_eq!(associations.len(), before, "a rejection must not change the table");
        // The error explains the input.
        let error = associations.associate("a/b", FileType::Xml).unwrap_err();
        assert_eq!(error.pattern, "a/b");
        assert!(error.to_string().contains("a/b"));
    }

    #[test]
    fn star_form_normalizes_to_extension() {
        assert_eq!(
            Pattern::parse("*.foo"),
            Some(Pattern::Extension(".foo".to_string()))
        );
        assert_eq!(
            Pattern::parse(".foo"),
            Some(Pattern::Extension(".foo".to_string()))
        );
        assert_eq!(
            Pattern::parse("Makefile"),
            Some(Pattern::Name("Makefile".to_string()))
        );
        assert_eq!(
            Pattern::parse("  *.KT  ").map(|p| p.key()),
            Some(".kt".to_string())
        );
    }

    #[test]
    fn pattern_matching_rules() {
        let name = Pattern::parse("Makefile").unwrap();
        assert!(name.matches("makefile"));
        assert!(name.matches("MAKEFILE"));
        assert!(!name.matches("Makefile.bak"));

        let extension = Pattern::parse(".kt").unwrap();
        assert!(extension.matches("A.kt"));
        assert!(extension.matches("A.KT"));
        assert!(!extension.matches("A.kts"));
        assert!(!extension.matches("Akt"));

        let compound = Pattern::parse(".gradle.kts").unwrap();
        assert!(compound.matches("build.gradle.kts"));
        assert!(!compound.matches("build.kts"));
    }

    #[test]
    fn remove_drops_the_rule() {
        let mut associations = Associations::new();
        assert!(associations.remove(".kt"));
        assert_eq!(associations.lookup("A.kt"), FileType::PlainText);
        assert!(!associations.remove(".kt"));
        assert!(!associations.remove("a/b"));
        // Case variants address the same rule.
        assert!(associations.remove(".XML"));
        assert_eq!(associations.lookup("a.xml"), FileType::PlainText);
    }

    #[test]
    fn restore_defaults_resets_rules_and_reopens() {
        let mut associations = Associations::new();
        associations.remove(".kt");
        associations.associate(".kt", FileType::Xml).unwrap();
        associations.reopen("C:\\p\\A.kt", FileType::Json);
        assert_eq!(associations.effective_type("C:\\p\\A.kt"), FileType::Json);
        associations.restore_defaults();
        assert_eq!(associations.lookup("A.kt"), FileType::Kotlin);
        assert_eq!(associations.effective_type("C:\\p\\A.kt"), FileType::Kotlin);
        assert!(associations.reopened().is_empty());
        assert!(associations.user_rules().is_empty());
    }

    #[test]
    fn reopen_overrides_until_cleared() {
        let mut associations = Associations::new();
        associations.reopen("C:\\App\\Main.kt", FileType::Xml);
        assert_eq!(associations.effective_type("c:/app/main.kt"), FileType::Xml);
        assert_eq!(associations.effective_type("C:\\App\\Main.kt"), FileType::Xml);
        // The table itself is unchanged.
        assert_eq!(associations.lookup("C:\\App\\Main.kt"), FileType::Kotlin);
        assert!(associations.clear_reopen("C:/APP/Main.KT"));
        assert!(!associations.clear_reopen("C:/APP/Main.KT"));
        assert_eq!(associations.effective_type("C:\\App\\Main.kt"), FileType::Kotlin);

        associations.reopen("A.kt", FileType::Sql);
        associations.reopen("B.kt", FileType::Json);
        associations.clear_reopens();
        assert!(associations.reopened().is_empty());
    }

    #[test]
    fn reopen_ignores_an_empty_path() {
        let mut associations = Associations::new();
        associations.reopen("", FileType::Xml);
        associations.reopen("   ", FileType::Xml);
        assert!(associations.reopened().is_empty());
        assert_eq!(associations.effective_type(""), FileType::PlainText);
    }

    #[test]
    fn user_rule_beats_default_on_a_tie() {
        let mut associations = Associations::new();
        let errors = associations.apply_settings("kotlin = .md");
        assert!(errors.is_empty());
        // Same specificity as the default `.md -> markdown`, user wins.
        assert_eq!(associations.lookup("README.md"), FileType::Kotlin);
        // A more specific default still wins over a short user extension.
        assert_eq!(associations.lookup("CMakeLists.txt"), FileType::Cmake);
    }

    #[test]
    fn conflicts_report_one_pattern_with_two_types() {
        let import = from_settings("kotlin = .kt\nplain_text = .kt\nxml = .xml, .xml");
        assert!(import.errors.is_empty());
        let conflicts = import.associations.conflicts();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].pattern, ".kt");
        assert_eq!(
            conflicts[0].types,
            vec![FileType::Kotlin, FileType::PlainText]
        );
    }

    #[test]
    fn settings_parse_rules_and_skip_comments() {
        let text = "# associations\n// same\n\nkotlin = .kt, *.kts\nxml = .xml\n";
        let import = from_settings(text);
        assert!(import.errors.is_empty(), "{:?}", import.errors);
        assert_eq!(import.associations.len(), 3);
        assert_eq!(import.associations.lookup("A.kt"), FileType::Kotlin);
        assert_eq!(import.associations.lookup("A.kts"), FileType::Kotlin);
        assert_eq!(import.associations.lookup("A.xml"), FileType::Xml);
    }

    #[test]
    fn settings_parse_reports_errors_with_line_numbers() {
        let text = "\nunknown = .foo\nkotlin .kt\nxml = .\njson = .json\n= .bar\nkotlin =\n";
        let import = from_settings(text);
        assert_eq!(import.associations.lookup("a.json"), FileType::Json);
        let lines: Vec<usize> = import.errors.iter().map(|error| error.line).collect();
        assert_eq!(lines, vec![2, 3, 4, 6, 7]);
        for error in &import.errors {
            assert!(!error.to_string().is_empty());
        }
    }

    #[test]
    fn settings_round_trip() {
        let mut associations = Associations::empty();
        associations.associate(".kt", FileType::Kotlin).unwrap();
        associations.associate(".myext", FileType::Json).unwrap();
        associations.associate("Makefile", FileType::PlainText).unwrap();
        associations.associate(".gradle.kts", FileType::Gradle).unwrap();
        let text = associations.to_settings();
        let import = from_settings(&text);
        assert!(import.errors.is_empty(), "{:?}", import.errors);
        assert_eq!(import.associations.rules(), associations.rules());
        // And a second round trip is stable.
        assert_eq!(import.associations.to_settings(), text);
    }

    #[test]
    fn malformed_settings_never_panic() {
        let texts = [
            "\0\0\0".to_string(),
            "= = =".to_string(),
            "kotlin = ".to_string(),
            "= .kt".to_string(),
            "kotlin = , ,".to_string(),
            "😀 = 😀".to_string(),
            format!("xml = {}", ".".repeat(5000)),
            "kotlin = .kt\r\nxml = .xml\r\n".to_string(),
            "\u{feff}kotlin = .kt".to_string(),
        ];
        for text in texts {
            let import = from_settings(&text);
            let _ = import.associations.lookup("anything.kt");
            let _ = import.associations.summary();
            let _ = import.associations.to_settings();
        }
    }

    #[test]
    fn summary_counts_rules_reopens_and_conflicts() {
        let mut associations = Associations::new();
        associations.reopen("A.kt", FileType::Xml);
        associations.apply_settings("json = .kt");
        let summary = associations.summary();
        assert!(summary.contains("association"), "{summary}");
        assert!(summary.contains("1 reopened"), "{summary}");
        assert!(summary.contains("1 conflict"), "{summary}");
    }

    #[test]
    fn empty_registry_is_plain_text() {
        let associations = Associations::empty();
        assert!(associations.is_empty());
        assert_eq!(associations.lookup("Main.kt"), FileType::PlainText);
        let import = from_settings(&associations.to_settings());
        assert!(import.errors.is_empty());
        assert!(import.associations.is_empty());
    }

    #[test]
    fn more_specific_extension_wins_regardless_of_insertion_order() {
        let mut first = Associations::empty();
        first.associate(".kts", FileType::PlainText).unwrap();
        first.associate(".gradle.kts", FileType::Gradle).unwrap();
        assert_eq!(first.lookup("build.gradle.kts"), FileType::Gradle);

        let mut second = Associations::empty();
        second.associate(".gradle.kts", FileType::Gradle).unwrap();
        second.associate(".kts", FileType::PlainText).unwrap();
        assert_eq!(second.lookup("build.gradle.kts"), FileType::Gradle);
        assert_eq!(second.lookup("script.kts"), FileType::PlainText);
    }
}
