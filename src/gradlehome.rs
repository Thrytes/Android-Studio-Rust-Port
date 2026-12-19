//! Gradle user home selection (catalog RS-520).
//!
//! Every Gradle invocation keeps its caches, downloaded wrapper distributions
//! and daemon state in one directory: the Gradle user home. Pointing a fixture
//! at a separate cache is how an isolated, warm or disk-limited build
//! environment is set up, and the IDE has to show which directory actually
//! won.
//!
//! The launcher resolves the directory in this order; the first usable value
//! wins:
//!
//! 1. `-g <dir>` / `--gradle-user-home <dir>` on the command line (Gradle
//!    turns the option into the system property, so the last occurrence wins),
//! 2. the `gradle.user.home` system property, usually written in a
//!    `gradle.properties` file,
//! 3. the `GRADLE_USER_HOME` environment variable,
//! 4. `~/.gradle` (`%USERPROFILE%\.gradle` on Windows).
//!
//! A relative path is a configuration error: Gradle would resolve it against
//! whatever directory the daemon happens to run in. This module rejects such
//! a value and falls through to the next candidate, but keeps the rejected
//! value in the [`Resolution`] so the UI can explain it instead of silently
//! ignoring it.
//!
//! Everything here is pure: values are passed in, nothing touches the file
//! system, and the only function that reads the process environment is the
//! explicit [`resolve_from_process`] convenience.

use std::path::{Component, Path, PathBuf};

/// Environment variable Gradle reads the user home from.
pub const ENV_VAR: &str = "GRADLE_USER_HOME";

/// System property Gradle reads the user home from.
pub const SYSTEM_PROPERTY: &str = "gradle.user.home";

/// Directory created under the user's home when nothing is configured.
pub const DEFAULT_DIR_NAME: &str = ".gradle";

/// Where a Gradle user home value came from.
///
/// The variants are declared highest precedence first, so the derived
/// ordering is the precedence order: `CommandLine < SystemProperty <
/// Environment < Default`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// `-g` or `--gradle-user-home` on the command line.
    CommandLine,
    /// The `gradle.user.home` system property.
    SystemProperty,
    /// The `GRADLE_USER_HOME` environment variable.
    Environment,
    /// `~/.gradle`, derived from the user's home directory.
    Default,
}

impl Source {
    /// Short label used in status text and explanations.
    pub fn label(self) -> &'static str {
        match self {
            Source::CommandLine => "command line",
            Source::SystemProperty => SYSTEM_PROPERTY,
            Source::Environment => ENV_VAR,
            Source::Default => "default",
        }
    }
}

/// The raw values a resolution looks at, in precedence order.
///
/// Every field is optional: a missing value simply lets the next source win.
/// Empty or whitespace-only strings are treated as missing.
#[derive(Debug, Clone, Default)]
pub struct Inputs<'a> {
    /// Command-line arguments, for example `["assembleDebug", "-g", "D:/cache"]`.
    pub args: &'a [String],
    /// Value of the `gradle.user.home` system property.
    pub system_property: Option<&'a str>,
    /// Value of `GRADLE_USER_HOME`.
    pub env: Option<&'a str>,
    /// The user's home directory, used to build the default.
    pub home: Option<&'a str>,
}

/// One value that was considered, kept even when it was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Which setting supplied the value.
    pub source: Source,
    /// The value as supplied, trimmed of surrounding whitespace.
    pub raw: String,
    /// The normalized absolute directory, or `None` when rejected.
    pub home: Option<PathBuf>,
    /// Why the value was rejected, or `None` when accepted.
    pub problem: Option<String>,
}

impl Candidate {
    /// Whether this candidate supplied a usable directory.
    pub fn is_usable(&self) -> bool {
        self.home.is_some()
    }
}

/// The effective Gradle user home plus everything that lost to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    /// Normalized absolute directory; `None` when nothing could be resolved.
    pub home: Option<PathBuf>,
    /// The setting the directory came from.
    pub source: Option<Source>,
    /// Every candidate in precedence order, including rejected values.
    pub candidates: Vec<Candidate>,
}

impl Resolution {
    /// Whether a directory was resolved.
    pub fn is_set(&self) -> bool {
        self.home.is_some()
    }

    /// The effective directory.
    pub fn effective(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// The candidate that supplied the effective directory.
    pub fn winner(&self) -> Option<&Candidate> {
        let source = self.source?;
        self.candidates
            .iter()
            .find(|candidate| candidate.source == source && candidate.is_usable())
    }
}

/// Resolve the Gradle user home from already-collected values.
///
/// Each source contributes at most one candidate, in precedence order. A
/// candidate that fails [`normalize_home`] does not stop the search: the next
/// source is tried, and the failure is recorded on the candidate.
pub fn resolve(inputs: &Inputs<'_>) -> Resolution {
    let mut candidates = Vec::new();

    if let Some(value) = cli_user_home_values(inputs.args).last() {
        candidates.push(candidate(Source::CommandLine, value));
    }
    if let Some(value) = inputs.system_property {
        candidates.push(candidate(Source::SystemProperty, value));
    }
    if let Some(value) = inputs.env {
        candidates.push(candidate(Source::Environment, value));
    }
    if let Some(home) = inputs.home.map(str::trim).filter(|home| !home.is_empty()) {
        let default = Path::new(home).join(DEFAULT_DIR_NAME);
        candidates.push(candidate(Source::Default, &default.to_string_lossy()));
    }

    let winner = candidates.iter().find(|candidate| candidate.is_usable());
    Resolution {
        home: winner.and_then(|candidate| candidate.home.clone()),
        source: winner.map(|candidate| candidate.source),
        candidates,
    }
}

/// Resolve using the real process environment.
///
/// `args` is the command line that will be run. The environment supplies
/// `GRADLE_USER_HOME` and the home directory for the default; the
/// `gradle.user.home` system property belongs to the Gradle JVM and is not
/// visible here, so it is left unset.
pub fn resolve_from_process(args: &[String]) -> Resolution {
    let env = std::env::var(ENV_VAR).ok();
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok();
    let inputs = Inputs {
        args,
        system_property: None,
        env: env.as_deref(),
        home: home.as_deref(),
    };
    resolve(&inputs)
}

/// Every Gradle user home value on a command line, in order.
///
/// Three spellings are recognized: `-g <dir>`, `--gradle-user-home <dir>` and
/// `--gradle-user-home=<dir>`. Later occurrences override earlier ones, which
/// matches Gradle's option parsing. An option at the end of the line without
/// a value contributes nothing.
pub fn cli_user_home_values(args: &[String]) -> Vec<String> {
    let mut values = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "-g" || arg == "--gradle-user-home" {
            if let Some(value) = args.get(index + 1) {
                values.push(value.clone());
                index += 2;
                continue;
            }
        } else if let Some(value) = arg.strip_prefix("--gradle-user-home=") {
            values.push(value.to_string());
        }
        index += 1;
    }
    values
}

/// All assignments in Java-properties style text, in file order.
///
/// The accepted format is the subset Gradle files use:
///
/// - one assignment per line, lines ending in LF, CRLF or a lone CR,
/// - `#` or `!` at the first non-blank character starts a comment,
/// - the key ends at the first unescaped `=`, `:` or run of whitespace; after
///   whitespace one further `=` or `:` is skipped, so `key = value` works,
/// - leading whitespace of a value is dropped and trailing whitespace is
///   trimmed, one pair of matching surrounding quotes is removed,
/// - `\` is literal: it still shields the next character from separator
///   detection, but escape sequences are not expanded, so a Windows path like
///   `C:\Users\dev\.gradle` survives unchanged.
///
/// Duplicate keys are all returned; [`property_user_home`] keeps the last,
/// like `java.util.Properties`. Malformed lines are simply skipped or read as
/// a key with an empty value; the parser never panics.
pub fn properties(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for line in physical_lines(text) {
        if let Some(pair) = parse_property_line(line) {
            pairs.push(pair);
        }
    }
    pairs
}

/// The last `gradle.user.home` assignment in properties text.
///
/// Returns `Some("")` for a bare `gradle.user.home` line, because that is a
/// key with an empty value; [`normalize_home`] then rejects it like any other
/// empty setting.
pub fn property_user_home(text: &str) -> Option<String> {
    properties(text)
        .into_iter()
        .filter(|(key, _)| key == SYSTEM_PROPERTY)
        .map(|(_, value)| value)
        .last()
}

/// Validate and normalize one configured directory.
///
/// The value is trimmed, one pair of matching surrounding quotes is removed
/// and then the path must be absolute and non-empty. Accepted paths are
/// normalized lexically: `.` parts disappear, `..` cancels a preceding normal
/// component, duplicate separators collapse and the platform separator is
/// used. No file system access happens, so a path can be normalized before it
/// exists.
///
/// `~` and `%VARIABLE%` are not expanded; the caller has to do that, because
/// only it knows which shell conventions apply.
pub fn normalize_home(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty value".to_string());
    }
    let unquoted = unquote(trimmed);
    if unquoted.is_empty() {
        return Err("empty value".to_string());
    }
    let path = Path::new(unquoted);
    if !path.is_absolute() {
        return Err(format!("not an absolute path: {unquoted}"));
    }
    Ok(normalize_path(path))
}

/// The standard subdirectories Gradle creates under its user home.
///
/// Returned in a stable order with a short label each. Nothing is created or
/// checked: the paths are plain joins.
pub fn cache_layout(home: &Path) -> Vec<(&'static str, PathBuf)> {
    vec![
        ("caches", home.join("caches")),
        ("wrapper distributions", home.join("wrapper").join("dists")),
        ("daemon", home.join("daemon")),
        ("JDKs", home.join("jdks")),
        ("native", home.join("native")),
        ("init scripts", home.join("init.d")),
        ("notifications", home.join("notifications")),
    ]
}

/// Whether two directories name the same location.
///
/// Both sides are normalized first, so trailing separators, `.` parts and
/// mixed `/`/`\` separators compare equal. Windows file names are
/// case-insensitive, so ASCII case is folded there; elsewhere the comparison
/// is exact.
pub fn paths_equal(left: &Path, right: &Path) -> bool {
    let left = normalize_path(left);
    let right = normalize_path(right);
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}

/// Whether the resolution points at `expected`.
///
/// This is the acceptance check for RS-520: point a fixture at a separate
/// cache and verify the effective location.
pub fn is_effective_at(resolution: &Resolution, expected: &Path) -> bool {
    resolution
        .home
        .as_deref()
        .is_some_and(|home| paths_equal(home, expected))
}

/// One status line per candidate, for a tooltip or a settings page.
///
/// The winner says `using`, a usable loser says `overridden`, a rejected value
/// says `ignoring` with the reason, and an empty resolution ends with a hint
/// naming the three settings that could fix it.
pub fn explain(resolution: &Resolution) -> Vec<String> {
    let mut lines = Vec::new();
    for candidate in &resolution.candidates {
        match (&candidate.home, &candidate.problem) {
            (Some(home), _) if resolution.source == Some(candidate.source) => lines.push(format!(
                "using {} from {}",
                home.display(),
                candidate.source.label()
            )),
            (Some(home), _) => lines.push(format!(
                "overridden: {} from {}",
                home.display(),
                candidate.source.label()
            )),
            (None, Some(problem)) => lines.push(format!(
                "ignoring \"{}\" from {}: {}",
                candidate.raw,
                candidate.source.label(),
                problem
            )),
            (None, None) => {}
        }
    }
    if resolution.home.is_none() {
        lines.push(
            "no Gradle user home: set -g, gradle.user.home or GRADLE_USER_HOME".to_string(),
        );
    }
    lines
}

/// One-line status, for a status bar or the settings summary.
pub fn describe(resolution: &Resolution) -> String {
    match (&resolution.home, resolution.source) {
        (Some(home), Some(source)) => {
            format!("Gradle user home: {} ({})", home.display(), source.label())
        }
        _ => "Gradle user home: not set".to_string(),
    }
}

fn candidate(source: Source, raw: &str) -> Candidate {
    let raw = raw.trim().to_string();
    match normalize_home(&raw) {
        Ok(home) => Candidate {
            source,
            raw,
            home: Some(home),
            problem: None,
        },
        Err(problem) => Candidate {
            source,
            raw,
            home: None,
            problem: Some(problem),
        },
    }
}

/// Split text into physical lines on LF, CRLF and lone CR.
fn physical_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                lines.push(&text[start..index]);
                index += 1;
                start = index;
            }
            b'\r' => {
                lines.push(&text[start..index]);
                index += 1;
                if index < bytes.len() && bytes[index] == b'\n' {
                    index += 1;
                }
                start = index;
            }
            _ => index += 1,
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Parse one logical properties line.
fn parse_property_line(line: &str) -> Option<(String, String)> {
    let line = line.trim_start_matches(is_property_space);
    if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
        return None;
    }

    let mut escaped = false;
    let mut separator = None;
    for (offset, character) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '=' | ':' => {
                separator = Some((offset, character.len_utf8(), false));
                break;
            }
            character if is_property_space(character) => {
                separator = Some((offset, character.len_utf8(), true));
                break;
            }
            _ => {}
        }
    }

    let (key, value) = match separator {
        None => (line, ""),
        Some((offset, width, was_space)) => {
            let key = &line[..offset];
            let mut rest = &line[offset + width..];
            // Java properties skips whitespace after any separator, so
            // `key: value` and `key= value` both yield `value`.
            rest = rest.trim_start_matches(is_property_space);
            if was_space {
                if let Some(first) = rest.chars().next() {
                    if first == '=' || first == ':' {
                        rest = &rest[first.len_utf8()..];
                    }
                }
                rest = rest.trim_start_matches(is_property_space);
            }
            (key, rest)
        }
    };

    let value = unquote(value.trim_end_matches(is_property_space));
    Some((key.to_string(), value.to_string()))
}

fn is_property_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\u{000C}')
}

/// Drop one pair of matching surrounding quotes.
fn unquote(value: &str) -> &str {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' || first == b'\'') && first == last {
            // Quotes are ASCII, so both cut points are char boundaries.
            return &value[1..value.len() - 1];
        }
    }
    value
}

/// Lexical normalization without touching the file system.
fn normalize_path(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(parts.last(), Some(Component::Normal(_))) {
                    parts.pop();
                } else if !matches!(
                    parts.last(),
                    Some(Component::Prefix(_)) | Some(Component::RootDir)
                ) {
                    parts.push(component);
                }
            }
            other => parts.push(other),
        }
    }
    let mut normalized = PathBuf::new();
    for part in parts {
        normalized.push(part.as_os_str());
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn inputs<'a>(
        args: &'a [String],
        system_property: Option<&'a str>,
        env: Option<&'a str>,
        home: Option<&'a str>,
    ) -> Inputs<'a> {
        Inputs {
            args,
            system_property,
            env,
            home,
        }
    }

    #[test]
    fn cli_collects_every_spelling() {
        let line = args(&[
            "assembleDebug",
            "-g",
            r"D:\first",
            "--gradle-user-home",
            r"D:\second",
            r"--gradle-user-home=D:\third",
        ]);
        assert_eq!(
            cli_user_home_values(&line),
            vec![r"D:\first", r"D:\second", r"D:\third"]
        );
    }

    #[test]
    fn cli_last_value_wins_and_missing_value_is_ignored() {
        let line = args(&["-g", r"D:\old", "build", "-g", r"D:\new"]);
        let resolution = resolve(&inputs(&line, None, None, None));
        assert_eq!(resolution.home.as_deref(), Some(Path::new(r"D:\new")));

        // A trailing option has no value and contributes nothing.
        let dangling = args(&["build", "--gradle-user-home"]);
        assert!(cli_user_home_values(&dangling).is_empty());
        assert!(resolve(&inputs(&dangling, None, None, None)).home.is_none());
    }

    #[test]
    fn command_line_beats_property_env_and_default() {
        let line = args(&["-g", r"C:\cli-cache"]);
        let resolution = resolve(&inputs(
            &line,
            Some(r"C:\prop-cache"),
            Some(r"C:\env-cache"),
            Some(r"C:\Users\dev"),
        ));
        assert_eq!(resolution.source, Some(Source::CommandLine));
        assert_eq!(resolution.home.as_deref(), Some(Path::new(r"C:\cli-cache")));
    }

    #[test]
    fn property_beats_environment() {
        let resolution = resolve(&inputs(
            &[],
            Some(r"C:\prop-cache"),
            Some(r"C:\env-cache"),
            Some(r"C:\Users\dev"),
        ));
        assert_eq!(resolution.source, Some(Source::SystemProperty));
        assert_eq!(resolution.home.as_deref(), Some(Path::new(r"C:\prop-cache")));
    }

    #[test]
    fn environment_beats_default() {
        let resolution = resolve(&inputs(
            &[],
            None,
            Some(r"C:\env-cache"),
            Some(r"C:\Users\dev"),
        ));
        assert_eq!(resolution.source, Some(Source::Environment));
        assert_eq!(resolution.home.as_deref(), Some(Path::new(r"C:\env-cache")));
    }

    #[test]
    fn default_is_dot_gradle_under_home() {
        let resolution = resolve(&inputs(&[], None, None, Some(r"C:\Users\dev")));
        assert_eq!(resolution.source, Some(Source::Default));
        assert_eq!(
            resolution.home.as_deref(),
            Some(Path::new(r"C:\Users\dev\.gradle"))
        );
    }

    #[test]
    fn nothing_configured_resolves_to_nothing() {
        let resolution = resolve(&Inputs::default());
        assert!(!resolution.is_set());
        assert_eq!(resolution.effective(), None);
        assert!(resolution.candidates.is_empty());
    }

    #[test]
    fn empty_values_fall_through() {
        let resolution = resolve(&inputs(
            &[],
            Some("   "),
            Some(""),
            Some(r"C:\Users\dev"),
        ));
        assert_eq!(resolution.source, Some(Source::Default));
        // Both empty settings are still listed, with their reason.
        assert_eq!(resolution.candidates.len(), 3);
        assert_eq!(resolution.candidates[0].problem.as_deref(), Some("empty value"));
        assert_eq!(resolution.candidates[1].problem.as_deref(), Some("empty value"));
    }

    #[test]
    fn relative_value_is_recorded_and_skipped() {
        let resolution = resolve(&inputs(
            &[],
            None,
            Some("gradle-cache"),
            Some(r"C:\Users\dev"),
        ));
        assert_eq!(resolution.source, Some(Source::Default));
        let rejected = &resolution.candidates[0];
        assert_eq!(rejected.source, Source::Environment);
        assert!(!rejected.is_usable());
        assert_eq!(
            rejected.problem.as_deref(),
            Some("not an absolute path: gradle-cache")
        );
    }

    #[test]
    fn quoted_values_are_accepted() {
        let resolution = resolve(&inputs(
            &[],
            Some("\"C:\\Program Files\\gradle\""),
            None,
            None,
        ));
        assert_eq!(
            resolution.home.as_deref(),
            Some(Path::new(r"C:\Program Files\gradle"))
        );
    }

    #[test]
    fn normalize_is_lexical() {
        assert_eq!(
            normalize_home(r"C:\a\.\b\..\c\\").unwrap(),
            PathBuf::from(r"C:\a\c")
        );
        assert_eq!(normalize_home(r"C:\a\..\..").unwrap(), PathBuf::from(r"C:\"));
    }

    #[test]
    fn normalize_rejects_empty_and_relative() {
        assert_eq!(normalize_home("").unwrap_err(), "empty value");
        assert_eq!(normalize_home("   ").unwrap_err(), "empty value");
        assert_eq!(normalize_home("\"\"").unwrap_err(), "empty value");
        assert!(normalize_home("cache").is_err());
    }

    #[test]
    fn drive_relative_path_is_rejected() {
        // `C:cache` is relative to the drive's current directory, not absolute.
        let error = normalize_home("C:cache").unwrap_err();
        assert!(error.contains("not an absolute path"), "{error}");
    }

    #[test]
    fn properties_parse_usual_forms() {
        let text = "\
# a comment
! another comment
org.gradle.parallel=true
org.gradle.caching: true
spaced value with spaces
empty=
quoted=\"C:\\Program Files\\gradle\"
";
        let pairs = properties(text);
        assert_eq!(
            pairs,
            vec![
                ("org.gradle.parallel".to_string(), "true".to_string()),
                ("org.gradle.caching".to_string(), "true".to_string()),
                ("spaced".to_string(), "value with spaces".to_string()),
                ("empty".to_string(), String::new()),
                (
                    "quoted".to_string(),
                    r"C:\Program Files\gradle".to_string()
                ),
            ]
        );
    }

    #[test]
    fn property_user_home_last_assignment_wins() {
        let text = "gradle.user.home=C:\\first\ngradle.user.home=D:/second\n";
        assert_eq!(
            property_user_home(text).as_deref(),
            Some("D:/second")
        );
        assert_eq!(property_user_home("org.gradle.parallel=true\n"), None);
    }

    #[test]
    fn properties_keep_windows_backslashes_literal() {
        // Not unescaped: `\U`, `\d` and `\.` are not escape sequences, and the
        // documented policy keeps every backslash so the path round-trips.
        let text = r"gradle.user.home=C:\Users\dev\.gradle";
        assert_eq!(
            property_user_home(text).as_deref(),
            Some(r"C:\Users\dev\.gradle")
        );
    }

    #[test]
    fn properties_handle_all_line_endings() {
        assert_eq!(
            properties("a=1\r\nb=2\rc=3\n"),
            vec![
                ("a".to_string(), "1".to_string()),
                ("b".to_string(), "2".to_string()),
                ("c".to_string(), "3".to_string()),
            ]
        );
    }

    #[test]
    fn malformed_properties_never_panic() {
        let samples = [
            "",
            "\n\n",
            "=",
            ":",
            "   ",
            "\\",
            "key",
            "key=\u{feff}",
            "a=b\r\nc:d\re f",
            "gradle.user.home",
            "gradle.user.home=\"unclosed",
            "\u{0}\u{1}\u{7f}",
            "ключ=значение",
        ];
        for sample in samples {
            let _ = properties(sample);
            let _ = property_user_home(sample);
        }
        // A bare key is a key with an empty value, not a crash.
        assert_eq!(property_user_home("gradle.user.home"), Some(String::new()));
    }

    #[test]
    fn malformed_paths_never_panic() {
        for sample in ["", "\"", "'", "..", r"C:\..\..\..", "\\\\", "\\"] {
            let _ = normalize_home(sample);
        }
        // A root-relative path is not absolute on Windows.
        assert!(normalize_home(r"\gradle").is_err());
    }

    #[test]
    fn cache_layout_lists_standard_directories() {
        let home = Path::new(r"C:\gradle-cache");
        let layout = cache_layout(home);
        let names: Vec<&str> = layout.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            vec![
                "caches",
                "wrapper distributions",
                "daemon",
                "JDKs",
                "native",
                "init scripts",
                "notifications"
            ]
        );
        assert_eq!(layout[0].1, home.join("caches"));
        assert_eq!(layout[1].1, home.join("wrapper").join("dists"));
    }

    #[test]
    fn paths_equal_normalizes_and_folds_case_on_windows() {
        // Trailing separator, `.` part and separator style are ignored.
        assert!(paths_equal(
            Path::new(r"C:\a\b\"),
            Path::new("C:/a/./b")
        ));
        // Case folding only applies on a case-insensitive file system.
        assert_eq!(
            paths_equal(Path::new(r"C:\Cache"), Path::new(r"c:\cache")),
            cfg!(windows)
        );
    }

    #[test]
    fn is_effective_at_checks_the_winner() {
        let resolution = resolve(&inputs(&[], Some(r"C:\prop-cache"), None, None));
        assert!(is_effective_at(&resolution, Path::new(r"C:\prop-cache")));
        assert!(!is_effective_at(&resolution, Path::new(r"C:\env-cache")));
        assert!(!is_effective_at(&resolve(&Inputs::default()), Path::new(r"C:\x")));
    }

    #[test]
    fn explain_reports_using_overridden_and_ignored() {
        let line = args(&["-g", "relative-cache"]);
        let resolution = resolve(&inputs(
            &line,
            Some(r"C:\prop-cache"),
            Some(r"C:\env-cache"),
            Some(r"C:\Users\dev"),
        ));
        let lines = explain(&resolution);
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(
            lines[0].starts_with("ignoring \"relative-cache\" from command line:"),
            "{lines:?}"
        );
        assert!(
            lines[1].starts_with(r"using C:\prop-cache from gradle.user.home"),
            "{lines:?}"
        );
        assert!(
            lines[2].starts_with(r"overridden: C:\env-cache from GRADLE_USER_HOME"),
            "{lines:?}"
        );
        assert!(
            lines[3].starts_with(r"overridden: C:\Users\dev\.gradle from default"),
            "{lines:?}"
        );
    }

    #[test]
    fn explain_empty_resolution_ends_with_a_hint() {
        let lines = explain(&resolve(&Inputs::default()));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("GRADLE_USER_HOME"));
    }

    #[test]
    fn describe_one_line_status() {
        let resolution = resolve(&inputs(&[], None, Some(r"C:\env-cache"), None));
        assert_eq!(
            describe(&resolution),
            format!(r"Gradle user home: C:\env-cache ({ENV_VAR})")
        );
        assert_eq!(describe(&resolve(&Inputs::default())), "Gradle user home: not set");
    }

    #[test]
    fn source_order_is_precedence_order() {
        assert!(Source::CommandLine < Source::SystemProperty);
        assert!(Source::SystemProperty < Source::Environment);
        assert!(Source::Environment < Source::Default);
    }

    #[test]
    fn resolve_from_process_prefers_cli() {
        // The command line beats whatever the machine's environment holds, so
        // this assertion is independent of the environment running the test.
        let line = args(&["-g", r"C:\cli-cache"]);
        let resolution = resolve_from_process(&line);
        assert_eq!(resolution.source, Some(Source::CommandLine));
        assert_eq!(
            resolution.home.as_deref(),
            Some(Path::new(r"C:\cli-cache"))
        );
    }

    #[test]
    fn winner_points_at_the_winning_candidate() {
        let resolution = resolve(&inputs(
            &[],
            None,
            Some(r"C:\env-cache"),
            Some(r"C:\Users\dev"),
        ));
        let winner = resolution.winner().expect("a winner");
        assert_eq!(winner.source, Source::Environment);
        assert_eq!(winner.home.as_deref(), Some(Path::new(r"C:\env-cache")));
        assert!(resolve(&Inputs::default()).winner().is_none());
    }
}
