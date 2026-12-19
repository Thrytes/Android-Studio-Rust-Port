//! Instrumentation arguments for Android test runs (catalog RS-632).
//!
//! An instrumentation run is configured by a bundle of string key/value pairs
//! that travels through three encodings:
//!
//! 1. **adb / `am instrument`** - every pair is two words after `-e`:
//!
//!    ```text
//!    adb -s emulator-5554 shell am instrument -w -r \
//!      -e class com.example.notes.NoteValidatorTest -e size small \
//!      com.example.notes.test/androidx.test.runner.AndroidJUnitRunner
//!    ```
//!
//! 2. **Gradle** - every pair is one project property, either on the command
//!    line or in `gradle.properties`:
//!
//!    ```text
//!    -Pandroid.testInstrumentationRunnerArguments.class=com.example.notes.NoteValidatorTest
//!    android.testInstrumentationRunnerArguments.size=small
//!    ```
//!
//! 3. **Runner output** - the runner echoes its bundle back as
//!    `INSTRUMENTATION_STATUS: key=value` lines closed by
//!    `INSTRUMENTATION_STATUS_CODE: n`, and the final summary as
//!    `INSTRUMENTATION_RESULT: key=value` lines:
//!
//!    ```text
//!    INSTRUMENTATION_STATUS: class=com.example.notes.NoteValidatorTest
//!    INSTRUMENTATION_STATUS: test=rejectsBlankTitle
//!    INSTRUMENTATION_STATUS: stack=java.lang.AssertionError: expected:<false> but was:<true>
//!    	at org.junit.Assert.fail(Assert.java:89)
//!    INSTRUMENTATION_STATUS_CODE: -2
//!    ```
//!
//! [`InstrumentationArgs`] is the one ordered, duplicate-free representation;
//! values are kept verbatim, including spaces, `=` signs and non-ASCII text.
//! This module never quotes for a shell: it returns one argv token per word so
//! the caller can pass them to a process API, or quote them with the shell
//! quoting it already uses when it builds one command string.
//!
//! Nothing here panics on malformed input. Parsers keep what they understand
//! and report structural errors where the caller can act on them; the bundle
//! parser is deliberately lenient because a test run can be killed halfway
//! through a line.
//!
//! The module is std only and self-contained, so it compiles and tests on its
//! own with `rustc --test src/instrumentargs.rs`.

use std::fmt;

/// Prefix of the Gradle property that carries one instrumentation argument.
///
/// The full property is `android.testInstrumentationRunnerArguments.<key>`,
/// optionally preceded by `-P` on the Gradle command line.
pub const GRADLE_PREFIX: &str = "android.testInstrumentationRunnerArguments.";

/// AndroidJUnitRunner arguments the IDE itself generates or reads.
///
/// The list is deliberately not exhaustive: the runner accepts arbitrary
/// custom keys, so a key outside this list is normal, not an error.
pub const KNOWN_RUNNER_ARGS: &[&str] = &[
    "annotation",
    "class",
    "clearPackageData",
    "coverage",
    "coverageFile",
    "debug",
    "filter",
    "listener",
    "log",
    "notAnnotation",
    "numRetries",
    "numShards",
    "package",
    "shardIndex",
    "size",
];

/// Whether `key` is one of the AndroidJUnitRunner arguments the IDE knows.
pub fn is_known_runner_arg(key: &str) -> bool {
    KNOWN_RUNNER_ARGS.contains(&key)
}

/// An ordered, duplicate-free bundle of instrumentation arguments.
///
/// Insertion order is preserved so a generated command is stable and reads in
/// the order the developer entered the values. [`insert`](Self::insert)
/// replaces the value of an existing key in place.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstrumentationArgs {
    pairs: Vec<(String, String)>,
}

impl InstrumentationArgs {
    /// An empty bundle.
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a bundle from key/value pairs.
    ///
    /// A repeated key keeps its first position and its last value, matching
    /// the way the runner's final bundle wins over an earlier echo.
    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut args = Self::new();
        for (key, value) in pairs {
            args.insert(key, value);
        }
        args
    }

    /// Set `key` to `value`, returning the previous value if the key existed.
    ///
    /// Nothing is rejected here: an unusable key is still stored so it can be
    /// shown to the user, and [`validate`](Self::validate) reports it.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) -> Option<String> {
        let key = key.into();
        let value = value.into();
        for (existing_key, existing_value) in self.pairs.iter_mut() {
            if existing_key.as_str() == key.as_str() {
                return Some(std::mem::replace(existing_value, value));
            }
        }
        self.pairs.push((key, value));
        None
    }

    /// The value of `key`, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(existing, _)| existing == key)
            .map(|(_, value)| value.as_str())
    }

    /// Remove `key`, returning its value.
    pub fn remove(&mut self, key: &str) -> Option<String> {
        let position = self.pairs.iter().position(|(existing, _)| existing == key)?;
        Some(self.pairs.remove(position).1)
    }

    /// Whether `key` is in the bundle.
    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Number of arguments.
    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    /// Whether the bundle has no arguments.
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// Iterate over `(key, value)` in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// Copy every argument of `other` into `self`; `other` wins on conflicts.
    pub fn merge(&mut self, other: &InstrumentationArgs) {
        for (key, value) in other.iter() {
            self.insert(key, value);
        }
    }

    /// Problems that stop the bundle from being passed on a command line.
    ///
    /// The bundle is checked as data, not as a specific command: an empty key,
    /// a key that the shell or `am` would split, and a value that cannot be one
    /// argv word are all reported. An empty list means every pair is encodable.
    pub fn validate(&self) -> Vec<ArgProblem> {
        let mut problems = Vec::new();
        for (key, value) in self.iter() {
            if key.is_empty() {
                problems.push(ArgProblem::EmptyKey);
            }
            if key.chars().any(char::is_whitespace) {
                problems.push(ArgProblem::KeyHasWhitespace {
                    key: key.to_string(),
                });
            }
            if key.contains('=') {
                problems.push(ArgProblem::KeyHasEquals {
                    key: key.to_string(),
                });
            }
            if key.starts_with('-') {
                problems.push(ArgProblem::KeyStartsWithDash {
                    key: key.to_string(),
                });
            }
            if value.contains('\0') {
                problems.push(ArgProblem::ValueHasNul {
                    key: key.to_string(),
                });
            }
            if value.contains(['\n', '\r']) {
                problems.push(ArgProblem::ValueHasLineBreak {
                    key: key.to_string(),
                });
            }
        }
        problems
    }

    /// The `-e key value` words of an `am instrument` command, in order.
    ///
    /// The words are returned unquoted; a value with spaces stays one word.
    pub fn am_pairs(&self) -> Vec<String> {
        let mut words = Vec::with_capacity(self.pairs.len() * 3);
        for (key, value) in self.iter() {
            words.push("-e".to_string());
            words.push(key.to_string());
            words.push(value.to_string());
        }
        words
    }

    /// The Gradle command-line properties (`-P...`) for this bundle.
    pub fn gradle_properties(&self) -> Vec<String> {
        self.pairs
            .iter()
            .map(|(key, value)| format!("-P{GRADLE_PREFIX}{key}={value}"))
            .collect()
    }

    /// The `gradle.properties` lines for this bundle (no `-P` prefix).
    pub fn gradle_properties_file(&self) -> Vec<String> {
        self.pairs
            .iter()
            .map(|(key, value)| format!("{GRADLE_PREFIX}{key}={value}"))
            .collect()
    }

    /// The Gradle DSL lines for this bundle.
    ///
    /// Renders `testInstrumentationRunnerArguments["key"] = "value"`, valid in
    /// both the Groovy and the Kotlin DSL. Backslashes, double quotes, control
    /// characters and `$` (Groovy interpolation) are escaped.
    pub fn gradle_dsl_lines(&self) -> Vec<String> {
        self.pairs
            .iter()
            .map(|(key, value)| {
                format!(
                    "testInstrumentationRunnerArguments[{}] = {}",
                    dsl_quote(key),
                    dsl_quote(value)
                )
            })
            .collect()
    }

    /// Total bytes of the `key=value` payloads, one separator byte per pair.
    ///
    /// This is the size that matters when comparing against a command-line
    /// budget; the caller adds the fixed `-e` words and argv overhead itself.
    pub fn encoded_len(&self) -> usize {
        self.pairs
            .iter()
            .map(|(key, value)| key.len() + value.len() + 1)
            .sum()
    }
}

/// Render one Gradle DSL string literal.
fn dsl_quote(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            '$' => quoted.push_str("\\$"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

impl fmt::Display for InstrumentationArgs {
    /// Space-joined `key=value` pairs for logs.
    ///
    /// The text is for humans: values with spaces make it ambiguous, so it is
    /// not an encoding that can be parsed back.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, (key, value)) in self.pairs.iter().enumerate() {
            if index > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{key}={value}")?;
        }
        Ok(())
    }
}

/// One reason an argument cannot be passed on a command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgProblem {
    /// The key is the empty string.
    EmptyKey,
    /// The key contains whitespace, so the shell or `am` would split it.
    KeyHasWhitespace { key: String },
    /// The key contains `=`, which clashes with the Gradle property form.
    KeyHasEquals { key: String },
    /// The key starts with `-`, so `am instrument` would read it as a flag.
    KeyStartsWithDash { key: String },
    /// The value contains a NUL byte, which no argv can carry.
    ValueHasNul { key: String },
    /// The value contains a line break.
    ValueHasLineBreak { key: String },
}

impl fmt::Display for ArgProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArgProblem::EmptyKey => f.write_str("argument key is empty"),
            ArgProblem::KeyHasWhitespace { key } => {
                write!(f, "key {key:?} contains whitespace")
            }
            ArgProblem::KeyHasEquals { key } => write!(f, "key {key:?} contains '='"),
            ArgProblem::KeyStartsWithDash { key } => {
                write!(f, "key {key:?} starts with '-'")
            }
            ArgProblem::ValueHasNul { key } => {
                write!(f, "value of {key:?} contains a NUL byte")
            }
            ArgProblem::ValueHasLineBreak { key } => {
                write!(f, "value of {key:?} contains a line break")
            }
        }
    }
}

/// One parsed `am instrument` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentCommand {
    /// The `-e` arguments in the order they appeared.
    pub args: InstrumentationArgs,
    /// The `package/runner` component, when the line named one.
    pub component: Option<String>,
    /// Whether `-w` (wait for the run to finish) was present.
    pub wait: bool,
    /// Whether `-r` (raw output) was present.
    pub raw_output: bool,
}

/// A structural error in an `am instrument` argument list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    /// `-e` was the last word, so there is no key.
    MissingKey {
        /// Index of the `-e` token in the input.
        position: usize,
    },
    /// `-e key` was the end of the input, so the key has no value.
    MissingValue {
        /// The key that has no value.
        key: String,
    },
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommandError::MissingKey { position } => {
                write!(f, "`-e` at token {position} has no key")
            }
            CommandError::MissingValue { key } => {
                write!(f, "instrumentation argument {key:?} has no value")
            }
        }
    }
}

/// Parse an `am instrument` argument list.
///
/// The input may be the full `adb ... shell am instrument ...` line or just the
/// words after `instrument`; the verb is located after an `am` token so a value
/// that happens to be the word `instrument` is not mistaken for it. Unknown
/// flags are skipped, `-w` and `-r` are recorded, `-e key value` pairs become
/// the argument bundle, and the last bare word is the `package/runner`
/// component.
///
/// Tokens must already be split into argv words - this function does not
/// understand shell quotes.
pub fn parse_am_instrument<S: AsRef<str>>(
    tokens: &[S],
) -> Result<InstrumentCommand, CommandError> {
    let mut index = instrument_verb_end(tokens);
    let mut command = InstrumentCommand {
        args: InstrumentationArgs::new(),
        component: None,
        wait: false,
        raw_output: false,
    };

    while index < tokens.len() {
        let token = tokens[index].as_ref();
        match token {
            "-e" => {
                let Some(key) = tokens.get(index + 1).map(|t| t.as_ref()) else {
                    return Err(CommandError::MissingKey { position: index });
                };
                let Some(value) = tokens.get(index + 2).map(|t| t.as_ref()) else {
                    return Err(CommandError::MissingValue {
                        key: key.to_string(),
                    });
                };
                command.args.insert(key, value);
                index += 3;
            }
            "-w" => {
                command.wait = true;
                index += 1;
            }
            "-r" => {
                command.raw_output = true;
                index += 1;
            }
            other if other.starts_with('-') => index += 1,
            other => {
                command.component = Some(other.to_string());
                index += 1;
            }
        }
    }

    Ok(command)
}

/// Index of the first word after the `instrument` verb, or `0`.
///
/// Only `am instrument` (and a line that starts with `instrument`) counts:
/// searching for the bare word would misread a `-e name instrument` value.
fn instrument_verb_end<S: AsRef<str>>(tokens: &[S]) -> usize {
    if tokens.first().map(|t| t.as_ref()) == Some("instrument") {
        return 1;
    }
    let mut index = 0;
    while index + 1 < tokens.len() {
        if tokens[index].as_ref() == "am" && tokens[index + 1].as_ref() == "instrument" {
            return index + 2;
        }
        index += 1;
    }
    0
}

/// One Gradle instrumentation property that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GradleArgError {
    /// The original line, trimmed.
    pub token: String,
    /// Why the line was rejected.
    pub reason: GradleArgErrorReason,
}

/// Why a Gradle instrumentation property was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradleArgErrorReason {
    /// The property name after the prefix is empty.
    EmptyKey,
    /// The property has no `=`, so it carries no value.
    MissingValue,
}

impl fmt::Display for GradleArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.reason {
            GradleArgErrorReason::EmptyKey => {
                write!(f, "{}: instrumentation argument has an empty key", self.token)
            }
            GradleArgErrorReason::MissingValue => {
                write!(f, "{}: instrumentation argument has no value", self.token)
            }
        }
    }
}

/// Read instrumentation arguments from Gradle properties.
///
/// Each line may be `-Pandroid.testInstrumentationRunnerArguments.k=v` (the
/// command-line form) or `android.testInstrumentationRunnerArguments.k=v` (the
/// `gradle.properties` form); surrounding whitespace is ignored, and comment
/// or unrelated lines are skipped. Everything after the first `=` is the
/// value, so a value may itself contain `=`. Returns the accepted arguments
/// and the rejected lines; a rejected line never discards the others.
pub fn from_gradle_properties<I, S>(lines: I) -> (InstrumentationArgs, Vec<GradleArgError>)
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut args = InstrumentationArgs::new();
    let mut errors = Vec::new();

    for line in lines {
        let line = line.as_ref().trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let property = line.strip_prefix("-P").unwrap_or(line);
        let Some(rest) = property.strip_prefix(GRADLE_PREFIX) else {
            continue;
        };
        match rest.split_once('=') {
            Some((key, value)) if !key.is_empty() => {
                args.insert(key, value);
            }
            Some(_) => errors.push(GradleArgError {
                token: line.to_string(),
                reason: GradleArgErrorReason::EmptyKey,
            }),
            None => errors.push(GradleArgError {
                token: line.to_string(),
                reason: GradleArgErrorReason::MissingValue,
            }),
        }
    }

    (args, errors)
}

/// Which marker opened a bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleKind {
    /// A `INSTRUMENTATION_STATUS:` block, one per test step.
    Status,
    /// The final `INSTRUMENTATION_RESULT:` block.
    Result,
}

/// One bundle printed by `am instrument`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusBundle {
    /// Whether this is a status or the final result block.
    pub kind: BundleKind,
    /// Every `key=value` entry, with multi-line values kept.
    pub entries: InstrumentationArgs,
    /// The value of `INSTRUMENTATION_STATUS_CODE`, for status bundles.
    pub code: Option<i32>,
}

impl StatusBundle {
    /// An empty bundle of `kind`.
    pub fn new(kind: BundleKind) -> Self {
        Self {
            kind,
            entries: InstrumentationArgs::new(),
            code: None,
        }
    }

    /// Add one `key=value` line, or append it to the previous value.
    ///
    /// A line whose text before `=` is a plain key starts a new entry; any
    /// other line (a stack frame, a message, a blank line) is a continuation.
    fn apply(&mut self, text: &str) {
        match text.split_once('=') {
            Some((key, value)) if is_entry_key(key) => {
                self.entries.insert(key, value);
            }
            _ => self.continue_value(text),
        }
    }

    /// Append `line` to the last value, separated by a newline.
    fn continue_value(&mut self, line: &str) {
        if let Some((_, value)) = self.entries.pairs.last_mut() {
            value.push('\n');
            value.push_str(line);
        }
    }
}

/// A key the bundle format can carry: ASCII letters, digits, `_`, `.`, `-`.
fn is_entry_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
}

const STATUS_MARKER: &str = "INSTRUMENTATION_STATUS:";
const RESULT_MARKER: &str = "INSTRUMENTATION_RESULT:";
const CODE_MARKER: &str = "INSTRUMENTATION_STATUS_CODE:";

/// Parse the bundles of an `am instrument -r` output stream.
///
/// The parser follows the protocol markers and keeps every entry:
///
/// - `INSTRUMENTATION_STATUS: key=value` opens or extends a status bundle.
/// - `INSTRUMENTATION_STATUS_CODE: n` closes it with the parsed code.
/// - `INSTRUMENTATION_RESULT: key=value` opens the result bundle.
/// - Lines that are not markers continue the previous value (stack traces),
///   and other `INSTRUMENTATION_*` markers are ignored.
///
/// A truncated stream yields the bundle that was open when it ended, with no
/// code. Unparseable codes are dropped, unknown lines are skipped, and no input
/// makes the parser panic.
pub fn parse_bundles(output: &str) -> Vec<StatusBundle> {
    let mut bundles = Vec::new();
    let mut current: Option<StatusBundle> = None;

    for line in output.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);

        if let Some(rest) = line.strip_prefix(STATUS_MARKER) {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            if !matches!(&current, Some(bundle) if bundle.kind == BundleKind::Status) {
                flush_bundle(&mut bundles, &mut current);
                current = Some(StatusBundle::new(BundleKind::Status));
            }
            if let Some(bundle) = current.as_mut() {
                bundle.apply(rest);
            }
        } else if let Some(rest) = line.strip_prefix(RESULT_MARKER) {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            if !matches!(&current, Some(bundle) if bundle.kind == BundleKind::Result) {
                flush_bundle(&mut bundles, &mut current);
                current = Some(StatusBundle::new(BundleKind::Result));
            }
            if let Some(bundle) = current.as_mut() {
                bundle.apply(rest);
            }
        } else if let Some(rest) = line.strip_prefix(CODE_MARKER) {
            let code = rest.trim().parse::<i32>().ok();
            match current.as_mut() {
                Some(bundle) if bundle.kind == BundleKind::Status => bundle.code = code,
                _ => {}
            }
            flush_bundle(&mut bundles, &mut current);
        } else if line.starts_with("INSTRUMENTATION_") {
            // `INSTRUMENTATION_CODE:`, `INSTRUMENTATION_FAILED:`, ... carry no
            // bundle entries and must not leak into the previous value.
        } else if let Some(bundle) = current.as_mut() {
            bundle.continue_value(line);
        }
    }

    flush_bundle(&mut bundles, &mut current);
    bundles
}

/// Push the open bundle if it carries anything.
fn flush_bundle(bundles: &mut Vec<StatusBundle>, current: &mut Option<StatusBundle>) {
    if let Some(bundle) = current.take() {
        if !bundle.entries.is_empty() || bundle.code.is_some() {
            bundles.push(bundle);
        }
    }
}

/// Every argument the runner echoed back, later bundles overriding earlier ones.
///
/// Status bundles repeat keys per test (and carry per-test stacks), so this is
/// a flat view for reading a delivered argument by name, not a per-test model.
pub fn delivered_args(output: &str) -> InstrumentationArgs {
    let mut args = InstrumentationArgs::new();
    for bundle in parse_bundles(output) {
        args.merge(&bundle.entries);
    }
    args
}

/// The last value the runner echoed for `key`, if any.
pub fn delivered_value(output: &str, key: &str) -> Option<String> {
    delivered_args(output).get(key).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> InstrumentationArgs {
        let mut args = InstrumentationArgs::new();
        args.insert("class", "com.example.notes.NoteValidatorTest");
        args.insert("size", "small");
        args
    }

    const FULL_COMMAND: &[&str] = &[
        "adb",
        "-s",
        "emulator-5554",
        "shell",
        "am",
        "instrument",
        "-w",
        "-r",
        "-e",
        "class",
        "com.example.notes.NoteValidatorTest",
        "-e",
        "size",
        "small",
        "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner",
    ];

    const STATUS_OUTPUT: &str = "\
INSTRUMENTATION_STATUS: class=com.example.notes.NoteValidatorTest
INSTRUMENTATION_STATUS: current=1
INSTRUMENTATION_STATUS: id=AndroidJUnitRunner
INSTRUMENTATION_STATUS: numtests=2
INSTRUMENTATION_STATUS: stream=
INSTRUMENTATION_STATUS: test=rejectsBlankTitle
INSTRUMENTATION_STATUS: stack=java.lang.AssertionError: expected:<false> but was:<true>
\tat org.junit.Assert.fail(Assert.java:89)
\tat com.example.notes.NoteValidatorTest.rejectsBlankTitle(NoteValidatorTest.kt:14)
INSTRUMENTATION_STATUS_CODE: -2
INSTRUMENTATION_STATUS: class=com.example.notes.NoteValidatorTest
INSTRUMENTATION_STATUS: current=2
INSTRUMENTATION_STATUS: test=acceptsTitle
INSTRUMENTATION_STATUS_CODE: 0
INSTRUMENTATION_RESULT: stream=

Time: 1.234

OK (2 tests)
INSTRUMENTATION_RESULT: numtests=2
INSTRUMENTATION_CODE: -1
";

    #[test]
    fn new_is_empty() {
        let args = InstrumentationArgs::new();
        assert!(args.is_empty());
        assert_eq!(args.len(), 0);
        assert_eq!(args.iter().count(), 0);
        assert_eq!(args, InstrumentationArgs::default());
    }

    #[test]
    fn insert_and_get() {
        let mut args = InstrumentationArgs::new();
        assert_eq!(args.insert("class", "com.example.Foo"), None);
        assert_eq!(args.get("class"), Some("com.example.Foo"));
        assert_eq!(args.get("missing"), None);
        assert!(args.contains_key("class"));
        assert!(!args.contains_key("missing"));
        assert_eq!(args.len(), 1);
    }

    #[test]
    fn insert_replaces_value_and_keeps_position() {
        let mut args = InstrumentationArgs::new();
        args.insert("a", "1");
        args.insert("b", "2");
        assert_eq!(args.insert("a", "3"), Some("1".to_string()));
        let keys: Vec<&str> = args.iter().map(|(key, _)| key).collect();
        assert_eq!(keys, vec!["a", "b"]);
        assert_eq!(args.get("a"), Some("3"));
        assert_eq!(args.len(), 2);
    }

    #[test]
    fn remove_returns_value() {
        let mut args = sample();
        assert_eq!(args.remove("size"), Some("small".to_string()));
        assert_eq!(args.remove("size"), None);
        assert_eq!(args.len(), 1);
    }

    #[test]
    fn from_pairs_keeps_last_value_per_key() {
        let args = InstrumentationArgs::from_pairs([("a", "1"), ("b", "2"), ("a", "3")]);
        assert_eq!(args.len(), 2);
        assert_eq!(args.get("a"), Some("3"));
        let keys: Vec<&str> = args.iter().map(|(key, _)| key).collect();
        assert_eq!(keys, vec!["a", "b"]);
    }

    #[test]
    fn merge_lets_the_other_side_win() {
        let mut base = InstrumentationArgs::from_pairs([("class", "A"), ("size", "small")]);
        let overrides = InstrumentationArgs::from_pairs([("class", "B"), ("debug", "true")]);
        base.merge(&overrides);
        assert_eq!(base.get("class"), Some("B"));
        assert_eq!(base.get("size"), Some("small"));
        assert_eq!(base.get("debug"), Some("true"));
        assert_eq!(base.len(), 3);
    }

    #[test]
    fn am_pairs_are_e_key_value_triples() {
        assert_eq!(
            sample().am_pairs(),
            vec![
                "-e",
                "class",
                "com.example.notes.NoteValidatorTest",
                "-e",
                "size",
                "small"
            ]
        );
    }

    #[test]
    fn am_pairs_keep_values_verbatim() {
        let mut args = InstrumentationArgs::new();
        args.insert("filter", "Foo#bar=baz");
        args.insert("note", "two words");
        args.insert("empty", "");
        args.insert("unicode", "café ☕");
        assert_eq!(
            args.am_pairs(),
            vec![
                "-e", "filter", "Foo#bar=baz", "-e", "note", "two words", "-e", "empty", "",
                "-e", "unicode", "café ☕"
            ]
        );
    }

    #[test]
    fn encoded_len_counts_key_value_bytes_plus_separators() {
        let args = InstrumentationArgs::from_pairs([("ab", "123"), ("x", "")]);
        assert_eq!(args.encoded_len(), 6 + 2);
    }

    #[test]
    fn validate_accepts_plain_arguments() {
        assert!(sample().validate().is_empty());
    }

    #[test]
    fn validate_reports_each_broken_field() {
        let mut args = InstrumentationArgs::new();
        args.insert("", "v");
        args.insert("has space", "v");
        args.insert("has=equals", "v");
        args.insert("-flag", "v");
        args.insert("nul", "a\0b");
        args.insert("multi", "a\nb");

        let problems = args.validate();
        assert_eq!(
            problems,
            vec![
                ArgProblem::EmptyKey,
                ArgProblem::KeyHasWhitespace {
                    key: "has space".to_string()
                },
                ArgProblem::KeyHasEquals {
                    key: "has=equals".to_string()
                },
                ArgProblem::KeyStartsWithDash {
                    key: "-flag".to_string()
                },
                ArgProblem::ValueHasNul {
                    key: "nul".to_string()
                },
                ArgProblem::ValueHasLineBreak {
                    key: "multi".to_string()
                },
            ]
        );
    }

    #[test]
    fn validate_message_is_human_readable() {
        let message = ArgProblem::KeyHasWhitespace {
            key: "a b".to_string(),
        }
        .to_string();
        assert!(message.contains("a b"));
        assert!(message.contains("whitespace"));
    }

    #[test]
    fn display_is_a_flat_log_line() {
        assert_eq!(
            sample().to_string(),
            "class=com.example.notes.NoteValidatorTest size=small"
        );
        assert_eq!(InstrumentationArgs::new().to_string(), "");
    }

    #[test]
    fn parse_full_adb_command() {
        let command = parse_am_instrument(FULL_COMMAND).unwrap();
        assert!(command.wait);
        assert!(command.raw_output);
        assert_eq!(
            command.component.as_deref(),
            Some("com.example.notes.test/androidx.test.runner.AndroidJUnitRunner")
        );
        assert_eq!(
            command.args.get("class"),
            Some("com.example.notes.NoteValidatorTest")
        );
        assert_eq!(command.args.get("size"), Some("small"));
        assert_eq!(command.args.len(), 2);
    }

    #[test]
    fn parse_accepts_arguments_without_the_verb() {
        let command =
            parse_am_instrument(&["-e", "class", "com.example.Foo", "pkg/runner"]).unwrap();
        assert!(!command.wait);
        assert!(!command.raw_output);
        assert_eq!(command.args.get("class"), Some("com.example.Foo"));
        assert_eq!(command.component.as_deref(), Some("pkg/runner"));
    }

    #[test]
    fn parse_empty_token_list() {
        let command = parse_am_instrument::<&str>(&[]).unwrap();
        assert!(command.args.is_empty());
        assert_eq!(command.component, None);
        assert!(!command.wait);
        assert!(!command.raw_output);
    }

    #[test]
    fn parse_dangling_e_is_an_error() {
        assert_eq!(
            parse_am_instrument(&["-e"]),
            Err(CommandError::MissingKey { position: 0 })
        );
    }

    #[test]
    fn parse_e_without_value_is_an_error() {
        assert_eq!(
            parse_am_instrument(&["-e", "class"]),
            Err(CommandError::MissingValue {
                key: "class".to_string()
            })
        );
    }

    #[test]
    fn parse_unknown_flags_are_skipped() {
        let command =
            parse_am_instrument(&["--no-window-animation", "-e", "debug", "true", "pkg/runner"])
                .unwrap();
        assert_eq!(command.args.get("debug"), Some("true"));
        assert_eq!(command.component.as_deref(), Some("pkg/runner"));
    }

    #[test]
    fn a_value_named_instrument_is_not_mistaken_for_the_verb() {
        let command = parse_am_instrument(&["-e", "name", "instrument"]).unwrap();
        assert_eq!(command.args.get("name"), Some("instrument"));
        assert_eq!(command.component, None);
    }

    #[test]
    fn parse_round_trips_with_am_pairs() {
        let args = InstrumentationArgs::from_pairs([
            ("class", "com.example.FooTest"),
            ("filter", "a b=c"),
            ("empty", ""),
        ]);
        let mut tokens = args.am_pairs();
        tokens.push("pkg/runner".to_string());
        let token_refs: Vec<&str> = tokens.iter().map(String::as_str).collect();
        let command = parse_am_instrument(&token_refs).unwrap();
        assert_eq!(command.args, args);
    }

    #[test]
    fn parse_duplicate_e_pairs_keep_the_last_value() {
        let command = parse_am_instrument(&["-e", "class", "A", "-e", "class", "B"]).unwrap();
        assert_eq!(command.args.get("class"), Some("B"));
        assert_eq!(command.args.len(), 1);
    }

    #[test]
    fn gradle_properties_use_the_android_prefix() {
        assert_eq!(
            sample().gradle_properties(),
            vec![
                "-Pandroid.testInstrumentationRunnerArguments.class=com.example.notes.NoteValidatorTest",
                "-Pandroid.testInstrumentationRunnerArguments.size=small",
            ]
        );
    }

    #[test]
    fn gradle_properties_file_form_has_no_dash_p() {
        assert_eq!(
            sample().gradle_properties_file(),
            vec![
                "android.testInstrumentationRunnerArguments.class=com.example.notes.NoteValidatorTest",
                "android.testInstrumentationRunnerArguments.size=small",
            ]
        );
    }

    #[test]
    fn gradle_arguments_round_trip() {
        let args =
            InstrumentationArgs::from_pairs([("filter", "Foo#bar=baz"), ("note", "two words")]);
        let (parsed, errors) = from_gradle_properties(args.gradle_properties());
        assert!(errors.is_empty());
        assert_eq!(parsed, args);
    }

    #[test]
    fn gradle_parse_accepts_file_form_and_ignores_other_properties() {
        let lines = [
            "org.gradle.jvmargs=-Xmx2g",
            "# android.testInstrumentationRunnerArguments.commented=out",
            "android.testInstrumentationRunnerArguments.class=com.example.Foo",
            "",
            "-Pandroid.testInstrumentationRunnerArguments.size=medium",
        ];
        let (args, errors) = from_gradle_properties(lines);
        assert!(errors.is_empty());
        assert_eq!(args.get("class"), Some("com.example.Foo"));
        assert_eq!(args.get("size"), Some("medium"));
        assert_eq!(args.len(), 2);
    }

    #[test]
    fn gradle_value_may_contain_equals_signs() {
        let (args, errors) =
            from_gradle_properties(["-Pandroid.testInstrumentationRunnerArguments.filter=Mode=Test"]);
        assert!(errors.is_empty());
        assert_eq!(args.get("filter"), Some("Mode=Test"));
    }

    #[test]
    fn gradle_property_without_value_is_reported() {
        let (args, errors) =
            from_gradle_properties(["-Pandroid.testInstrumentationRunnerArguments.class"]);
        assert!(args.is_empty());
        assert_eq!(
            errors,
            vec![GradleArgError {
                token: "-Pandroid.testInstrumentationRunnerArguments.class".to_string(),
                reason: GradleArgErrorReason::MissingValue,
            }]
        );
        assert!(errors[0].to_string().contains("no value"));
    }

    #[test]
    fn gradle_property_with_empty_key_is_reported() {
        let (args, errors) =
            from_gradle_properties(["-Pandroid.testInstrumentationRunnerArguments.=value"]);
        assert!(args.is_empty());
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].reason, GradleArgErrorReason::EmptyKey);
        assert!(errors[0].to_string().contains("empty key"));
    }

    #[test]
    fn gradle_dsl_lines_quote_and_escape() {
        let mut args = InstrumentationArgs::new();
        args.insert("filter", "a \"b\" $c\\d\n");
        assert_eq!(
            args.gradle_dsl_lines(),
            vec![
                r#"testInstrumentationRunnerArguments["filter"] = "a \"b\" \$c\\d\n""#
                    .to_string()
            ]
        );
    }

    #[test]
    fn parse_status_bundles_keeps_identity_and_code() {
        let bundles = parse_bundles(STATUS_OUTPUT);
        assert_eq!(bundles[0].kind, BundleKind::Status);
        assert_eq!(
            bundles[0].entries.get("class"),
            Some("com.example.notes.NoteValidatorTest")
        );
        assert_eq!(bundles[0].entries.get("test"), Some("rejectsBlankTitle"));
        assert_eq!(bundles[0].code, Some(-2));
        assert_eq!(bundles[1].code, Some(0));
    }

    #[test]
    fn parse_status_bundles_keeps_multiline_stack() {
        let bundles = parse_bundles(STATUS_OUTPUT);
        let stack = bundles[0].entries.get("stack").unwrap();
        assert!(stack.starts_with("java.lang.AssertionError: expected:<false> but was:<true>"));
        assert!(stack.contains("\tat org.junit.Assert.fail(Assert.java:89)"));
        assert!(stack.contains("NoteValidatorTest.kt:14"));
    }

    #[test]
    fn parse_bundles_reads_the_result_block() {
        let bundles = parse_bundles(STATUS_OUTPUT);
        let result = bundles.last().unwrap();
        assert_eq!(result.kind, BundleKind::Result);
        assert_eq!(result.entries.get("numtests"), Some("2"));
        assert_eq!(result.code, None);
    }

    #[test]
    fn parse_bundles_without_code_still_returns_the_partial_bundle() {
        let bundles = parse_bundles("INSTRUMENTATION_STATUS: class=com.example.Foo\n");
        assert_eq!(bundles.len(), 1);
        assert_eq!(bundles[0].entries.get("class"), Some("com.example.Foo"));
        assert_eq!(bundles[0].code, None);
    }

    #[test]
    fn parse_bundles_ignores_garbage_and_never_panics() {
        let garbage = "not instrumentation at all\n\
            INSTRUMENTATION_STATUS:\n\
            INSTRUMENTATION_STATUS_CODE: not-a-number\n\
            \u{0}\u{1}bin\n\
            INSTRUMENTATION_FAILED: com.example.test/androidx.test.runner.AndroidJUnitRunner\n";
        let bundles = parse_bundles(garbage);
        assert!(bundles.is_empty());
    }

    #[test]
    fn continuation_before_any_entry_is_ignored() {
        let bundles = parse_bundles("INSTRUMENTATION_STATUS: =value\norphan line\n");
        assert!(bundles.is_empty());
    }

    #[test]
    fn bundle_value_keeps_equals_signs() {
        let bundles = parse_bundles("INSTRUMENTATION_STATUS: filter=Foo=Bar\n");
        assert_eq!(bundles[0].entries.get("filter"), Some("Foo=Bar"));
    }

    #[test]
    fn delivered_value_finds_a_custom_argument() {
        let output = "INSTRUMENTATION_STATUS: myArg=first\n\
            INSTRUMENTATION_STATUS_CODE: 1\n\
            INSTRUMENTATION_RESULT: myArg=second\n";
        assert_eq!(delivered_value(output, "myArg"), Some("second".to_string()));
        assert_eq!(delivered_value(output, "missing"), None);
    }

    #[test]
    fn delivered_args_merge_every_bundle_in_order() {
        let output = "INSTRUMENTATION_STATUS: a=1\n\
            INSTRUMENTATION_STATUS: b=2\n\
            INSTRUMENTATION_STATUS_CODE: 0\n\
            INSTRUMENTATION_RESULT: b=3\n\
            INSTRUMENTATION_RESULT: c=4\n";
        let args = delivered_args(output);
        assert_eq!(args.get("a"), Some("1"));
        assert_eq!(args.get("b"), Some("3"));
        assert_eq!(args.get("c"), Some("4"));
        assert_eq!(args.len(), 3);
    }

    #[test]
    fn known_runner_arguments_are_recognised() {
        assert!(is_known_runner_arg("class"));
        assert!(is_known_runner_arg("annotation"));
        assert!(is_known_runner_arg("shardIndex"));
        assert!(!is_known_runner_arg("myCustomArg"));
    }

    #[test]
    fn empty_value_is_preserved() {
        let mut args = InstrumentationArgs::new();
        args.insert("stream", "");
        assert_eq!(args.get("stream"), Some(""));
        assert!(args.validate().is_empty());
    }

    #[test]
    fn unicode_key_and_value_round_trip() {
        let args = InstrumentationArgs::from_pairs([("filtre", "café ☕")]);
        let words = args.am_pairs();
        let command = parse_am_instrument(&words).unwrap();
        assert_eq!(command.args, args);
        assert_eq!(command.args.get("filtre"), Some("café ☕"));
    }
}
