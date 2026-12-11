//! Context-aware completion for the Gradle DSL used by Android builds.
//!
//! A build script is just text until an editor decides what a cursor position
//! means. This module answers that with a brace-tracking scanner: it walks the
//! text before the cursor, skips comments and strings (so a `}` inside
//! `namespace = "com.example.{app}"` cannot close a block), and keeps a stack
//! of block names. The stack feeds a small static catalog of the Gradle DSL
//! constructs an Android editor should complete. Everything is std-only and
//! offsets are character offsets, so the module also works outside the rest of
//! the IDE.

/// One completion item offered to the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub label: String,
    pub detail: String,
    pub insert: String,
}

/// Block names that select a completion context; anything else is `"top"`.
const SECTIONS: [&str; 6] = [
    "plugins",
    "android",
    "dependencies",
    "repositories",
    "buildTypes",
    "defaultConfig",
];

/// Source text before the cursor as characters, capped at `offset`.
///
/// Characters rather than bytes because editor offsets are character based;
/// slicing UTF-8 by byte offset could split a multi-byte character.
fn chars_before(text: &str, offset: usize) -> Vec<char> {
    text.chars().take(offset).collect()
}

/// Identifier characters understood by the completion layer.
fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Skip a `//` comment, stopping at the newline that ends it.
fn skip_line_comment(chars: &[char], start: usize) -> usize {
    let mut index = start + 2;
    while index < chars.len() && chars[index] != '\n' {
        index += 1;
    }
    index
}

/// Skip a `/* ... */` comment, including newlines inside it.
fn skip_block_comment(chars: &[char], start: usize) -> usize {
    let mut index = start + 2;
    while index + 1 < chars.len() {
        if chars[index] == '*' && chars[index + 1] == '/' {
            return index + 2;
        }
        index += 1;
    }
    chars.len()
}

/// Skip a quoted string, honouring backslash escapes and triple quotes.
///
/// Triple quotes are Kotlin/Groovy raw strings: they span lines and contain
/// unescaped quotes, so the closing sequence is three quotes in a row.
fn skip_string(chars: &[char], start: usize, quote: char) -> usize {
    let triple = chars.get(start + 1) == Some(&quote) && chars.get(start + 2) == Some(&quote);
    if triple {
        let mut index = start + 3;
        while index + 2 < chars.len() {
            if chars[index] == quote && chars[index + 1] == quote && chars[index + 2] == quote {
                return index + 3;
            }
            index += 1;
        }
        return chars.len();
    }

    let mut index = start + 1;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            ch if ch == quote => return index + 1,
            _ => index += 1,
        }
    }
    chars.len()
}

/// Brace-tracking block stack of a build script prefix.
#[derive(Debug, Default)]
struct BlockScanner {
    blocks: Vec<String>,
    /// Last identifier seen. Whitespace keeps it alive so `android\n{` still
    /// names the block it opens; other punctuation drops it.
    word: String,
}

impl BlockScanner {
    fn scan(&mut self, chars: &[char]) {
        let mut index = 0;
        while index < chars.len() {
            let ch = chars[index];
            match ch {
                '/' if chars.get(index + 1) == Some(&'/') => {
                    index = skip_line_comment(chars, index);
                }
                '/' if chars.get(index + 1) == Some(&'*') => {
                    index = skip_block_comment(chars, index);
                }
                '"' | '\'' => {
                    index = skip_string(chars, index, ch);
                }
                '{' => {
                    self.blocks.push(std::mem::take(&mut self.word));
                    index += 1;
                }
                '}' => {
                    self.blocks.pop();
                    self.word.clear();
                    index += 1;
                }
                _ if is_ident_char(ch) => {
                    self.word.push(ch);
                    index += 1;
                }
                _ if ch.is_whitespace() => {
                    index += 1;
                }
                _ => {
                    self.word.clear();
                    index += 1;
                }
            }
        }
    }

    /// Innermost block that maps to a completion context.
    fn innermost_section(&self) -> String {
        self.blocks
            .iter()
            .rev()
            .find(|name| SECTIONS.contains(&name.as_str()))
            .cloned()
            .unwrap_or_else(|| "top".to_string())
    }
}

/// Innermost known Gradle block at `offset`, or `"top"` outside one.
///
/// Only blocks in [`SECTIONS`] select a context; an unknown nested block (for
/// example `buildscript`) falls through to the nearest known ancestor.
pub fn context(text: &str, offset: usize) -> String {
    let mut scanner = BlockScanner::default();
    scanner.scan(&chars_before(text, offset));
    scanner.innermost_section()
}

/// Identifier fragment immediately before `offset`.
///
/// Dots and quotes are not part of an identifier, so `foo.bar` yields `bar`
/// and `id("` yields the empty string.
pub fn word_prefix(text: &str, offset: usize) -> String {
    let chars = chars_before(text, offset);
    let start = chars
        .iter()
        .rposition(|ch| !is_ident_char(*ch))
        .map(|index| index + 1)
        .unwrap_or(0);
    chars[start..].iter().collect()
}

const TOP: &[(&str, &str)] = &[
    ("plugins", "Apply Gradle plugins"),
    ("android", "Android build configuration"),
    ("dependencies", "Declare dependencies"),
    ("repositories", "Declare repositories"),
    ("tasks.register", "Register a Gradle task"),
];

const PLUGINS: &[(&str, &str)] = &[
    (
        "id(\"com.android.application\")",
        "Android application plugin",
    ),
    (
        "id(\"org.jetbrains.kotlin.android\")",
        "Kotlin Android plugin",
    ),
    (
        "alias(libs.plugins.android.application)",
        "Version-catalog plugin alias",
    ),
];

const ANDROID: &[(&str, &str)] = &[
    ("namespace", "Android namespace"),
    ("compileSdk", "Compile SDK level"),
    ("defaultConfig", "Default build configuration"),
    ("buildTypes", "Build type configuration"),
    ("compileOptions", "Java/Kotlin compiler options"),
    ("buildFeatures", "Toggle build features"),
];

const DEFAULT_CONFIG: &[(&str, &str)] = &[
    ("applicationId", "Application id"),
    ("minSdk", "Minimum SDK level"),
    ("targetSdk", "Target SDK level"),
    ("versionCode", "Version code"),
    ("versionName", "Version name"),
];

const BUILD_TYPES: &[(&str, &str)] = &[
    ("debug", "Debug build type"),
    ("release", "Release build type"),
    ("getByName(\"release\")", "Configure the release type by name"),
];

const DEPENDENCIES: &[(&str, &str)] = &[
    ("implementation", "Main dependency"),
    ("api", "Dependency exposed to consumers"),
    ("debugImplementation", "Debug-only dependency"),
    ("testImplementation", "Unit test dependency"),
    ("androidTestImplementation", "Instrumented test dependency"),
    ("ksp", "KSP processor dependency"),
];

const REPOSITORIES: &[(&str, &str)] = &[
    ("google()", "Google Maven repository"),
    ("mavenCentral()", "Maven Central repository"),
    ("gradlePluginPortal()", "Gradle plugin repository"),
];

/// Completion catalog for one context, as `(label, detail)` pairs.
fn entries(section: &str) -> &'static [(&'static str, &'static str)] {
    match section {
        "plugins" => PLUGINS,
        "android" => ANDROID,
        "defaultConfig" => DEFAULT_CONFIG,
        "buildTypes" => BUILD_TYPES,
        "dependencies" => DEPENDENCIES,
        "repositories" => REPOSITORIES,
        _ => TOP,
    }
}

/// Suggestions for the context at `offset`, filtered by the word prefix.
///
/// Matching is a case-insensitive prefix on the label; an empty prefix returns
/// the whole context catalog. Results are sorted by label and deduplicated.
pub fn complete(text: &str, offset: usize) -> Vec<Suggestion> {
    let section = context(text, offset);
    let prefix = word_prefix(text, offset).to_lowercase();
    let mut suggestions: Vec<Suggestion> = entries(&section)
        .iter()
        .filter(|(label, _)| label.to_lowercase().starts_with(&prefix))
        .map(|(label, detail)| Suggestion {
            label: (*label).to_string(),
            detail: (*detail).to_string(),
            insert: (*label).to_string(),
        })
        .collect();

    // Sorting first makes duplicate labels adjacent, so one pass dedupes them.
    suggestions.sort_by(|left, right| left.label.cmp(&right.label));
    suggestions.dedup_by(|left, right| left.label == right.label);
    suggestions
}

/// Whether `path` names a Gradle build or settings script.
///
/// Only the final path segment matters, and both slash styles are accepted
/// because the editor runs on Windows as well as Unix.
pub fn is_build_script(path: &str) -> bool {
    let name = path
        .rsplit(|ch| ch == '/' || ch == '\\')
        .next()
        .unwrap_or(path);
    matches!(
        name,
        "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Character offset just past the first occurrence of `needle`.
    fn offset_after(text: &str, needle: &str) -> usize {
        let byte = text.find(needle).expect("needle in text") + needle.len();
        text[..byte].chars().count()
    }

    fn labels(suggestions: &[Suggestion]) -> Vec<&str> {
        suggestions
            .iter()
            .map(|suggestion| suggestion.label.as_str())
            .collect()
    }

    #[test]
    fn context_is_top_outside_known_blocks() {
        assert_eq!(context("", 0), "top");
        assert_eq!(context("plugins { }\n", 0), "top");
        assert_eq!(context("println \"hi\"", 999), "top");
        let text = "dependencies {\n}\nimplementation \"x\"";
        assert_eq!(context(text, text.chars().count()), "top");
    }

    #[test]
    fn context_tracks_dependencies() {
        let text = "dependencies {\n    implementation(\"x\")\n}\n";
        assert_eq!(context(text, offset_after(text, "implementation")), "dependencies");
    }

    #[test]
    fn context_nests_default_config_inside_android() {
        let text = "android {\n    defaultConfig {\n        minSdk = 24\n    }\n}\n";
        assert_eq!(
            context(text, offset_after(text, "minSdk")),
            "defaultConfig"
        );
        assert_eq!(context(text, offset_after(text, "android {")), "android");
    }

    #[test]
    fn context_ignores_braces_in_comments() {
        let text = "dependencies {\n    // }\n    /* } { */\n    implementation(\"x\")\n}\n";
        assert_eq!(
            context(text, offset_after(text, "implementation")),
            "dependencies"
        );
    }

    #[test]
    fn context_ignores_braces_in_strings() {
        let text = "android {\n    namespace = \"com.example.{app}\"\n    compileSdk = 34\n}\n";
        assert_eq!(context(text, offset_after(text, "compileSdk")), "android");

        // Triple-quoted raw strings span lines and may contain braces too.
        let text = "android {\n    field(\"\"\"{ }\"\"\")\n    compileSdk = 34\n}\n";
        assert_eq!(context(text, offset_after(text, "compileSdk")), "android");
    }

    #[test]
    fn offsets_are_character_offsets() {
        // The comment holds a multi-byte character, so byte and character
        // offsets differ here.
        let text = "android { // é\n    namespace";
        let offset = text.chars().count();
        assert_eq!(context(text, offset), "android");
        assert_eq!(word_prefix(text, offset), "namespace");
    }

    #[test]
    fn word_prefix_reads_identifier_before_offset() {
        assert_eq!(word_prefix("implementation", 14), "implementation");
        assert_eq!(word_prefix("foo.bar", 7), "bar");
        assert_eq!(word_prefix("versionCode", 11), "versionCode");
        assert_eq!(word_prefix("  ", 2), "");
    }

    #[test]
    fn complete_filters_by_prefix() {
        let text = "dependencies {\n    impl";
        assert_eq!(
            labels(&complete(text, text.chars().count())),
            vec!["implementation"]
        );

        // Prefix matching is case-insensitive.
        let text = "dependencies {\n    IMPL";
        assert_eq!(
            labels(&complete(text, text.chars().count())),
            vec!["implementation"]
        );
    }

    #[test]
    fn complete_returns_all_without_prefix() {
        let text = "dependencies {\n    ";
        assert_eq!(complete(text, text.chars().count()).len(), 6);
    }

    #[test]
    fn complete_in_plugins() {
        let text = "plugins {\n    ";
        assert_eq!(
            labels(&complete(text, text.chars().count())),
            vec![
                "alias(libs.plugins.android.application)",
                "id(\"com.android.application\")",
                "id(\"org.jetbrains.kotlin.android\")",
            ]
        );
    }

    #[test]
    fn complete_is_sorted_and_deduped() {
        let text = "repositories {\n";
        let suggestions = complete(text, text.chars().count());
        assert_eq!(
            labels(&suggestions),
            vec!["google()", "gradlePluginPortal()", "mavenCentral()"]
        );
        let mut unique: Vec<&str> = labels(&suggestions);
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), suggestions.len());
    }

    #[test]
    fn recognizes_build_scripts() {
        assert!(is_build_script("build.gradle"));
        assert!(is_build_script("build.gradle.kts"));
        assert!(is_build_script("settings.gradle"));
        assert!(is_build_script("settings.gradle.kts"));
        assert!(is_build_script("app/build.gradle.kts"));
        assert!(is_build_script("D:\\PROJECTS\\APP\\build.gradle"));
        assert!(!is_build_script("gradle.properties"));
        assert!(!is_build_script("build.gradle.bak"));
        assert!(!is_build_script("build.gradle.kts/"));
    }
}
