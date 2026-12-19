//! Benchmark run modes for Macrobenchmark (catalog RS-634, with the paired
//! startup mode of RS-635).
//!
//! Jetpack Macrobenchmark is configured through two instrumentation arguments
//! that decide how the application is compiled and which startup state is
//! measured:
//!
//! ```text
//! adb shell am instrument -w -r \
//!   -e androidx.benchmark.compilationMode speed-profile \
//!   -e androidx.benchmark.startupMode cold \
//!   com.example.benchmark.test/androidx.test.runner.AndroidJUnitRunner
//! ```
//!
//! - `androidx.benchmark.compilationMode` - `none`, `speed`, `speed-profile`
//!   or `full` ([`CompilationMode`], RS-634).
//! - `androidx.benchmark.startupMode` - `cold`, `warm` or `hot`
//!   ([`StartupMode`], RS-635); only startup benchmarks use it.
//!
//! The same pairs travel through Gradle, on the command line or in
//! `gradle.properties`:
//!
//! ```text
//! -Pandroid.testInstrumentationRunnerArguments.androidx.benchmark.compilationMode=speed-profile
//! ```
//!
//! and come back in the parameterized name of the benchmark result, where each
//! measurement keeps the mode it ran in:
//!
//! ```text
//! StartupBenchmark_startup[CompilationMode=SpeedProfile,StartupMode=Cold]
//! ```
//!
//! This module is the single model for all of those spellings. It parses them
//! ([`BenchmarkMode::from_instrumentation_command`],
//! [`BenchmarkMode::from_gradle_arguments`], [`NamedModes::parse`]), keeps the
//! defaults when an argument is absent, rejects a value the runner would
//! reject ([`ModeError`]), and writes the argument forms back
//! ([`BenchmarkMode::to_instrumentation_args`],
//! [`BenchmarkMode::to_gradle_arguments`],
//! [`BenchmarkMode::parameter_suffix`]). [`Measurement`] carries the mode next
//! to the number so a result table never mixes a cold run with a hot one.
//!
//! Everything is std only and no parser panics on malformed input: a bad
//! value returns an error, an unknown key is ignored, and an unterminated
//! quote simply runs to the end of the command.

use std::fmt;

/// Instrumentation argument that selects the compilation mode.
pub const COMPILATION_MODE_KEY: &str = "androidx.benchmark.compilationMode";

/// Instrumentation argument that selects the startup mode.
pub const STARTUP_MODE_KEY: &str = "androidx.benchmark.startupMode";

/// Prefix Gradle uses to forward arguments to the instrumentation runner.
pub const GRADLE_ARGUMENT_PREFIX: &str = "android.testInstrumentationRunnerArguments.";

/// How the application under benchmark is compiled before it runs.
///
/// Mirrors `androidx.benchmark.CompilationMode`; the argument value is the
/// lowercase spelling the runner accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CompilationMode {
    /// No AOT compilation; the app runs interpreted and JIT-compiled.
    None,
    /// AOT-compile every method.
    Speed,
    /// AOT-compile the methods a profile names.
    SpeedProfile,
    /// AOT-compile and keep the JIT enabled.
    Full,
}

impl CompilationMode {
    /// Every mode, in the order the runner's dropdown shows them.
    pub const ALL: [CompilationMode; 4] = [
        CompilationMode::None,
        CompilationMode::Speed,
        CompilationMode::SpeedProfile,
        CompilationMode::Full,
    ];

    /// The mode a run uses when no argument says otherwise.
    pub const DEFAULT: CompilationMode = CompilationMode::SpeedProfile;

    /// The value written after `-e androidx.benchmark.compilationMode`.
    pub fn arg_value(self) -> &'static str {
        match self {
            CompilationMode::None => "none",
            CompilationMode::Speed => "speed",
            CompilationMode::SpeedProfile => "speed-profile",
            CompilationMode::Full => "full",
        }
    }

    /// The name used inside a parameterized test name, matching the enum.
    pub fn variant_name(self) -> &'static str {
        match self {
            CompilationMode::None => "None",
            CompilationMode::Speed => "Speed",
            CompilationMode::SpeedProfile => "SpeedProfile",
            CompilationMode::Full => "Full",
        }
    }

    /// Human-readable label for the dropdown.
    pub fn label(self) -> &'static str {
        match self {
            CompilationMode::None => "None",
            CompilationMode::Speed => "Speed",
            CompilationMode::SpeedProfile => "Speed profile",
            CompilationMode::Full => "Full",
        }
    }

    /// One sentence describing what the mode does to the measured app.
    pub fn explain(self) -> &'static str {
        match self {
            CompilationMode::None => {
                "No AOT compilation; the app runs interpreted and JIT-compiled."
            }
            CompilationMode::Speed => "AOT-compile every method before the benchmark.",
            CompilationMode::SpeedProfile => {
                "AOT-compile the methods a profile names, like a Play-installed release."
            }
            CompilationMode::Full => "AOT-compile everything and keep the JIT enabled.",
        }
    }

    /// Parse an argument value.
    ///
    /// Comparison ignores case and surrounding whitespace; `_` and spaces are
    /// read as `-`, and the camel-case enum name (`SpeedProfile`) is accepted,
    /// because the value appears both in shell commands and in test names.
    pub fn from_arg_value(value: &str) -> Option<CompilationMode> {
        match normalize_value(value).as_str() {
            "none" => Some(CompilationMode::None),
            "speed" => Some(CompilationMode::Speed),
            "speed-profile" | "speedprofile" => Some(CompilationMode::SpeedProfile),
            "full" => Some(CompilationMode::Full),
            _ => None,
        }
    }
}

impl fmt::Display for CompilationMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.arg_value())
    }
}

/// Which startup state a startup benchmark measures.
///
/// Mirrors `androidx.benchmark.macro.StartupMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StartupMode {
    /// The process does not exist yet: full application startup.
    Cold,
    /// The process exists but the activity is recreated.
    Warm,
    /// The activity is already in memory.
    Hot,
}

impl StartupMode {
    /// Every mode, in the order the runner's dropdown shows them.
    pub const ALL: [StartupMode; 3] = [StartupMode::Cold, StartupMode::Warm, StartupMode::Hot];

    /// The mode a run uses when no argument says otherwise.
    pub const DEFAULT: StartupMode = StartupMode::Cold;

    /// The value written after `-e androidx.benchmark.startupMode`.
    pub fn arg_value(self) -> &'static str {
        match self {
            StartupMode::Cold => "cold",
            StartupMode::Warm => "warm",
            StartupMode::Hot => "hot",
        }
    }

    /// The name used inside a parameterized test name, matching the enum.
    pub fn variant_name(self) -> &'static str {
        match self {
            StartupMode::Cold => "Cold",
            StartupMode::Warm => "Warm",
            StartupMode::Hot => "Hot",
        }
    }

    /// Human-readable label for the dropdown.
    pub fn label(self) -> &'static str {
        match self {
            StartupMode::Cold => "Cold",
            StartupMode::Warm => "Warm",
            StartupMode::Hot => "Hot",
        }
    }

    /// One sentence describing what the mode measures.
    pub fn explain(self) -> &'static str {
        match self {
            StartupMode::Cold => "The process does not exist yet: full application startup.",
            StartupMode::Warm => "The process exists but the activity is recreated.",
            StartupMode::Hot => "The activity is already in memory; cheapest, least realistic.",
        }
    }

    /// Parse an argument value, ignoring case and surrounding whitespace.
    pub fn from_arg_value(value: &str) -> Option<StartupMode> {
        match normalize_value(value).as_str() {
            "cold" | "cold-start" => Some(StartupMode::Cold),
            "warm" | "warm-start" => Some(StartupMode::Warm),
            "hot" | "hot-start" => Some(StartupMode::Hot),
            _ => None,
        }
    }
}

impl fmt::Display for StartupMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.arg_value())
    }
}

/// The pair of modes one benchmark run executes with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BenchmarkMode {
    /// Compilation applied before the run (RS-634).
    pub compilation: CompilationMode,
    /// Startup state measured by the run (RS-635).
    pub startup: StartupMode,
}

impl BenchmarkMode {
    /// Build a mode from both halves.
    pub fn new(compilation: CompilationMode, startup: StartupMode) -> BenchmarkMode {
        BenchmarkMode {
            compilation,
            startup,
        }
    }

    /// Every combination, compilation mode outermost.
    pub fn all() -> Vec<BenchmarkMode> {
        let mut modes = Vec::with_capacity(CompilationMode::ALL.len() * StartupMode::ALL.len());
        for compilation in CompilationMode::ALL {
            for startup in StartupMode::ALL {
                modes.push(BenchmarkMode::new(compilation, startup));
            }
        }
        modes
    }

    /// Read the modes from key/value pairs.
    ///
    /// Keys may be the full instrumentation names, the bare `compilationMode`
    /// / `startupMode` names used in test names, or any case, `-` or `_`
    /// spelling of them. Unknown keys are ignored; a later pair wins over an
    /// earlier one; a recognized key with an unknown value is an error.
    pub fn from_pairs(pairs: &[(&str, &str)]) -> Result<BenchmarkMode, ModeError> {
        let mut mode = BenchmarkMode::default();
        for &(key, value) in pairs {
            match mode_key(key) {
                Some(ModeKey::Compilation) => {
                    mode.compilation = CompilationMode::from_arg_value(value)
                        .ok_or_else(|| ModeError::unknown_compilation(value))?;
                }
                Some(ModeKey::Startup) => {
                    mode.startup = StartupMode::from_arg_value(value)
                        .ok_or_else(|| ModeError::unknown_startup(value))?;
                }
                None => {}
            }
        }
        Ok(mode)
    }

    /// Read the modes out of an `am instrument` command line.
    ///
    /// Every `-e <key> <value>` triple is examined; other flags (`-w`, `-r`,
    /// `--user 0`, the runner component) are skipped. Quoted words are kept
    /// together, and an unterminated quote runs to the end of the line rather
    /// than failing. A `-e` without both following words is a
    /// [`ModeErrorKind::MissingValue`] error.
    pub fn from_instrumentation_command(command: &str) -> Result<BenchmarkMode, ModeError> {
        let words = split_words(command);
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        let mut index = 0;
        while index < words.len() {
            if words[index] == "-e" {
                match (words.get(index + 1), words.get(index + 2)) {
                    (Some(key), Some(value)) => {
                        pairs.push((key.as_str(), value.as_str()));
                        index += 3;
                    }
                    _ => return Err(ModeError::missing_value("-e")),
                }
            } else {
                index += 1;
            }
        }
        BenchmarkMode::from_pairs(&pairs)
    }

    /// Read the modes from Gradle arguments or `gradle.properties` text.
    ///
    /// Recognizes `-Pandroid.testInstrumentationRunnerArguments.<key>=<value>`
    /// on a command line and `<prefix><key>=<value>` lines in a properties
    /// file. Other properties and tasks are ignored.
    pub fn from_gradle_arguments(text: &str) -> Result<BenchmarkMode, ModeError> {
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        for raw in text.split(|character: char| {
            character.is_whitespace() || character == '"' || character == '\''
        }) {
            let token = raw.strip_prefix("-P").unwrap_or(raw);
            let Some(rest) = token.strip_prefix(GRADLE_ARGUMENT_PREFIX) else {
                continue;
            };
            let Some((key, value)) = rest.split_once('=') else {
                continue;
            };
            pairs.push((key, value.trim_end_matches('\\')));
        }
        BenchmarkMode::from_pairs(&pairs)
    }

    /// Read the modes from a parameterized test name.
    ///
    /// Returns `None` when the name carries no `[...]` parameter block;
    /// otherwise missing halves fall back to the defaults. A malformed block
    /// with an unknown value for a recognized key is an error.
    pub fn from_test_name(name: &str) -> Result<Option<BenchmarkMode>, ModeError> {
        let named = NamedModes::parse(name)?;
        if named.is_empty() {
            Ok(None)
        } else {
            Ok(Some(named.resolve(BenchmarkMode::default())))
        }
    }

    /// Arguments for `am instrument`, ready to append to the command.
    pub fn to_instrumentation_args(&self) -> Vec<String> {
        vec![
            "-e".to_string(),
            COMPILATION_MODE_KEY.to_string(),
            self.compilation.arg_value().to_string(),
            "-e".to_string(),
            STARTUP_MODE_KEY.to_string(),
            self.startup.arg_value().to_string(),
        ]
    }

    /// `-P` arguments for a Gradle invocation.
    pub fn to_gradle_arguments(&self) -> Vec<String> {
        vec![
            format!(
                "-P{GRADLE_ARGUMENT_PREFIX}{COMPILATION_MODE_KEY}={}",
                self.compilation.arg_value()
            ),
            format!(
                "-P{GRADLE_ARGUMENT_PREFIX}{STARTUP_MODE_KEY}={}",
                self.startup.arg_value()
            ),
        ]
    }

    /// The `[CompilationMode=...,StartupMode=...]` suffix of a test name.
    pub fn parameter_suffix(&self) -> String {
        format!(
            "[CompilationMode={},StartupMode={}]",
            self.compilation.variant_name(),
            self.startup.variant_name()
        )
    }

    /// Short description for a status line, e.g.
    /// `speed-profile compilation, cold startup`.
    pub fn describe(&self) -> String {
        format!(
            "{} compilation, {} startup",
            self.compilation.arg_value(),
            self.startup.arg_value()
        )
    }

    /// Attach this mode to one measurement of a benchmark.
    pub fn record(
        &self,
        benchmark: impl Into<String>,
        metric: impl Into<String>,
        value: f64,
    ) -> Measurement {
        Measurement {
            benchmark: benchmark.into(),
            metric: metric.into(),
            value,
            mode: *self,
        }
    }
}

impl Default for BenchmarkMode {
    fn default() -> BenchmarkMode {
        BenchmarkMode {
            compilation: CompilationMode::DEFAULT,
            startup: StartupMode::DEFAULT,
        }
    }
}

impl fmt::Display for BenchmarkMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.describe())
    }
}

/// Modes named by a parameterized test name; `None` means the name did not
/// mention that half.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NamedModes {
    /// Compilation mode named in the parameters, if any.
    pub compilation: Option<CompilationMode>,
    /// Startup mode named in the parameters, if any.
    pub startup: Option<StartupMode>,
}

impl NamedModes {
    /// Parse the last `[...]` block of a test name.
    ///
    /// The block is a comma-separated `key=value` list, as JUnit writes for a
    /// parameterized case. A name without a complete block yields the empty
    /// value; a recognized key with an unknown value is an error; unknown
    /// keys and fragments without `=` are ignored.
    pub fn parse(name: &str) -> Result<NamedModes, ModeError> {
        let Some(open) = name.rfind('[') else {
            return Ok(NamedModes::default());
        };
        let Some(close_offset) = name[open..].rfind(']') else {
            return Ok(NamedModes::default());
        };
        let close = open + close_offset;
        if close < open + 1 {
            return Ok(NamedModes::default());
        }

        let mut named = NamedModes::default();
        for part in name[open + 1..close].split(',') {
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            match mode_key(key) {
                Some(ModeKey::Compilation) => {
                    named.compilation = Some(
                        CompilationMode::from_arg_value(value)
                            .ok_or_else(|| ModeError::unknown_compilation(value))?,
                    );
                }
                Some(ModeKey::Startup) => {
                    named.startup = Some(
                        StartupMode::from_arg_value(value)
                            .ok_or_else(|| ModeError::unknown_startup(value))?,
                    );
                }
                None => {}
            }
        }
        Ok(named)
    }

    /// True when the name mentioned neither half.
    pub fn is_empty(&self) -> bool {
        self.compilation.is_none() && self.startup.is_none()
    }

    /// Fill the missing halves from `defaults`.
    pub fn resolve(&self, defaults: BenchmarkMode) -> BenchmarkMode {
        BenchmarkMode {
            compilation: self.compilation.unwrap_or(defaults.compilation),
            startup: self.startup.unwrap_or(defaults.startup),
        }
    }
}

/// One benchmark measurement together with the mode it was taken in.
///
/// Keeping the mode on the row is what lets the results table compare a cold
/// run against a warm one instead of averaging them.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    /// Benchmark method the row belongs to.
    pub benchmark: String,
    /// Metric name, e.g. `timeToInitialDisplayMs`.
    pub metric: String,
    /// Measured value in the metric's own unit.
    pub value: f64,
    /// Mode the run executed with.
    pub mode: BenchmarkMode,
}

impl Measurement {
    /// Build a measurement.
    pub fn new(
        benchmark: impl Into<String>,
        metric: impl Into<String>,
        value: f64,
        mode: BenchmarkMode,
    ) -> Measurement {
        Measurement {
            benchmark: benchmark.into(),
            metric: metric.into(),
            value,
            mode,
        }
    }

    /// Display text: `StartupBenchmark_startup timeToInitialDisplayMs =
    /// 412.30 (speed-profile compilation, cold startup)`.
    pub fn label(&self) -> String {
        format!(
            "{} {} = {:.2} ({})",
            self.benchmark,
            self.metric,
            self.value,
            self.mode.describe()
        )
    }

    /// Group measurements by mode, keeping first-appearance order.
    ///
    /// Rows of one group can be compared with each other without mixing a
    /// cold and a hot number.
    pub fn group_by_mode(measurements: &[Measurement]) -> Vec<(BenchmarkMode, Vec<&Measurement>)> {
        let mut groups: Vec<(BenchmarkMode, Vec<&Measurement>)> = Vec::new();
        for measurement in measurements {
            if let Some((_, members)) = groups
                .iter_mut()
                .find(|(mode, _)| *mode == measurement.mode)
            {
                members.push(measurement);
            } else {
                groups.push((measurement.mode, vec![measurement]));
            }
        }
        groups
    }
}

/// Why a mode value could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeErrorKind {
    /// A compilation mode value that is not one of the four.
    UnknownCompilationMode,
    /// A startup mode value that is not one of the three.
    UnknownStartupMode,
    /// `-e` appeared without both a key and a value.
    MissingValue,
}

/// A rejected benchmark mode argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeError {
    /// What went wrong.
    pub kind: ModeErrorKind,
    /// Argument key involved, or the flag for a missing value.
    pub key: String,
    /// The rejected value; empty for a missing value.
    pub value: String,
}

impl ModeError {
    fn unknown_compilation(value: &str) -> ModeError {
        ModeError {
            kind: ModeErrorKind::UnknownCompilationMode,
            key: COMPILATION_MODE_KEY.to_string(),
            value: value.trim().to_string(),
        }
    }

    fn unknown_startup(value: &str) -> ModeError {
        ModeError {
            kind: ModeErrorKind::UnknownStartupMode,
            key: STARTUP_MODE_KEY.to_string(),
            value: value.trim().to_string(),
        }
    }

    fn missing_value(flag: &str) -> ModeError {
        ModeError {
            kind: ModeErrorKind::MissingValue,
            key: flag.to_string(),
            value: String::new(),
        }
    }
}

impl fmt::Display for ModeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            ModeErrorKind::UnknownCompilationMode => write!(
                formatter,
                "unknown compilation mode {:?} for {}",
                self.value, self.key
            ),
            ModeErrorKind::UnknownStartupMode => write!(
                formatter,
                "unknown startup mode {:?} for {}",
                self.value, self.key
            ),
            ModeErrorKind::MissingValue => write!(formatter, "missing value after {:?}", self.key),
        }
    }
}

impl std::error::Error for ModeError {}

/// Which of the two modes a key names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModeKey {
    Compilation,
    Startup,
}

/// Normalize a key: drop the instrumentation prefix and all separators.
fn mode_key(key: &str) -> Option<ModeKey> {
    let lowered = key.trim().to_ascii_lowercase();
    let without_prefix = lowered
        .strip_prefix("androidx.benchmark.")
        .unwrap_or(lowered.as_str());
    let compact: String = without_prefix
        .chars()
        .filter(|character| *character != '-' && *character != '_')
        .collect();
    match compact.as_str() {
        "compilationmode" => Some(ModeKey::Compilation),
        "startupmode" => Some(ModeKey::Startup),
        _ => None,
    }
}

/// Lowercase, trim, and read `_` and spaces as `-`.
fn normalize_value(value: &str) -> String {
    value
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-")
        .replace(' ', "-")
}

/// Split a command line into words, honoring `'` and `"` quotes.
///
/// A backslash escapes the next character. An unterminated quote keeps the
/// rest of the text as one word instead of failing.
fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for character in text.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' | '\'' if quote == Some(character) => quote = None,
            '"' | '\'' if quote.is_none() => quote = Some(character),
            other if other.is_whitespace() && quote.is_none() => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if escaped {
        current.push('\\');
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADB_COMMAND: &str = "adb -s emulator-5554 shell am instrument -w -r \
        -e androidx.benchmark.compilationMode speed-profile \
        -e androidx.benchmark.startupMode cold \
        -e class com.example.benchmark.StartupBenchmark \
        com.example.benchmark.test/androidx.test.runner.AndroidJUnitRunner";

    const GRADLE_COMMAND: &str = "./gradlew :benchmark:connectedCheck \
        -Pandroid.testInstrumentationRunnerArguments.androidx.benchmark.compilationMode=speed-profile \
        -Pandroid.testInstrumentationRunnerArguments.androidx.benchmark.startupMode=warm";

    const GRADLE_PROPERTIES: &str = "org.gradle.jvmargs=-Xmx2g\n\
        android.testInstrumentationRunnerArguments.androidx.benchmark.compilationMode=full\n\
        android.testInstrumentationRunnerArguments.androidx.benchmark.startupMode=hot\n";

    #[test]
    fn defaults_are_speed_profile_and_cold() {
        let mode = BenchmarkMode::default();
        assert_eq!(mode.compilation, CompilationMode::SpeedProfile);
        assert_eq!(mode.startup, StartupMode::Cold);
        assert_eq!(mode.describe(), "speed-profile compilation, cold startup");
    }

    #[test]
    fn every_compilation_value_round_trips() {
        for compilation in CompilationMode::ALL {
            assert_eq!(
                CompilationMode::from_arg_value(compilation.arg_value()),
                Some(compilation)
            );
            assert_eq!(
                CompilationMode::from_arg_value(compilation.variant_name()),
                Some(compilation)
            );
        }
    }

    #[test]
    fn every_startup_value_round_trips() {
        for startup in StartupMode::ALL {
            assert_eq!(
                StartupMode::from_arg_value(startup.arg_value()),
                Some(startup)
            );
            assert_eq!(StartupMode::from_arg_value(startup.variant_name()), Some(startup));
        }
    }

    #[test]
    fn values_ignore_case_spaces_and_underscores() {
        assert_eq!(
            CompilationMode::from_arg_value("  SPEED_PROFILE "),
            Some(CompilationMode::SpeedProfile)
        );
        assert_eq!(
            CompilationMode::from_arg_value("speed profile"),
            Some(CompilationMode::SpeedProfile)
        );
        assert_eq!(
            CompilationMode::from_arg_value("speedprofile"),
            Some(CompilationMode::SpeedProfile)
        );
        assert_eq!(CompilationMode::from_arg_value("turbo"), None);
        assert_eq!(CompilationMode::from_arg_value(""), None);
        assert_eq!(StartupMode::from_arg_value("Cold-Start"), Some(StartupMode::Cold));
        assert_eq!(StartupMode::from_arg_value("lukewarm"), None);
    }

    #[test]
    fn parses_a_real_adb_instrumentation_command() {
        let mode = BenchmarkMode::from_instrumentation_command(ADB_COMMAND).expect("valid command");
        assert_eq!(mode.compilation, CompilationMode::SpeedProfile);
        assert_eq!(mode.startup, StartupMode::Cold);
    }

    #[test]
    fn instrumentation_command_without_benchmark_args_uses_defaults() {
        let mode = BenchmarkMode::from_instrumentation_command(
            "adb shell am instrument -w -e class com.example.NotesTest \
             com.example.test/androidx.test.runner.AndroidJUnitRunner",
        )
        .expect("valid command");
        assert_eq!(mode, BenchmarkMode::default());
    }

    #[test]
    fn quoted_words_stay_together_and_unterminated_quotes_do_not_fail() {
        let mode = BenchmarkMode::from_instrumentation_command(
            "am instrument -e \"androidx.benchmark.compilationMode\" 'speed' \
             -e androidx.benchmark.startupMode \"hot",
        )
        .expect("lenient parse");
        assert_eq!(mode.compilation, CompilationMode::Speed);
        assert_eq!(mode.startup, StartupMode::Hot);
    }

    #[test]
    fn a_dangling_dash_e_is_a_missing_value() {
        let error = BenchmarkMode::from_instrumentation_command(
            "am instrument -w -e androidx.benchmark.startupMode",
        )
        .expect_err("missing value");
        assert_eq!(error.kind, ModeErrorKind::MissingValue);
        assert_eq!(error.key, "-e");
        assert!(error.to_string().contains("-e"));
    }

    #[test]
    fn unknown_compilation_value_names_key_and_value() {
        let error = BenchmarkMode::from_instrumentation_command(
            "am instrument -e androidx.benchmark.compilationMode turbo com.example.test/Runner",
        )
        .expect_err("unknown mode");
        assert_eq!(error.kind, ModeErrorKind::UnknownCompilationMode);
        assert_eq!(error.key, COMPILATION_MODE_KEY);
        assert_eq!(error.value, "turbo");
        assert!(error.to_string().contains("turbo"));
    }

    #[test]
    fn unknown_startup_value_names_key_and_value() {
        let error = BenchmarkMode::from_pairs(&[(STARTUP_MODE_KEY, "lukewarm")])
            .expect_err("unknown startup mode");
        assert_eq!(error.kind, ModeErrorKind::UnknownStartupMode);
        assert_eq!(error.key, STARTUP_MODE_KEY);
        assert_eq!(error.value, "lukewarm");
    }

    #[test]
    fn a_later_pair_wins() {
        let mode = BenchmarkMode::from_pairs(&[
            (COMPILATION_MODE_KEY, "speed"),
            ("compilationMode", "full"),
        ])
        .expect("valid pairs");
        assert_eq!(mode.compilation, CompilationMode::Full);
    }

    #[test]
    fn parses_gradle_command_line() {
        let mode = BenchmarkMode::from_gradle_arguments(GRADLE_COMMAND).expect("valid gradle");
        assert_eq!(mode.compilation, CompilationMode::SpeedProfile);
        assert_eq!(mode.startup, StartupMode::Warm);
    }

    #[test]
    fn parses_gradle_properties_file() {
        let mode = BenchmarkMode::from_gradle_arguments(GRADLE_PROPERTIES).expect("valid properties");
        assert_eq!(mode.compilation, CompilationMode::Full);
        assert_eq!(mode.startup, StartupMode::Hot);
    }

    #[test]
    fn gradle_text_without_runner_arguments_keeps_defaults() {
        let mode = BenchmarkMode::from_gradle_arguments(
            "-Porg.gradle.parallel=true -Pandroid.testInstrumentationRunnerArguments.size=small",
        )
        .expect("valid gradle");
        assert_eq!(mode, BenchmarkMode::default());
    }

    #[test]
    fn parameterized_names_carry_both_modes() {
        let named = NamedModes::parse(
            "StartupBenchmark_startup[CompilationMode=SpeedProfile,StartupMode=Cold]",
        )
        .expect("valid name");
        assert_eq!(named.compilation, Some(CompilationMode::SpeedProfile));
        assert_eq!(named.startup, Some(StartupMode::Cold));
        assert!(!named.is_empty());
    }

    #[test]
    fn parameterized_names_accept_spacing_and_lowercase() {
        let named = NamedModes::parse("startup[compilationMode=speed, startupMode=warm]")
            .expect("valid name");
        assert_eq!(named.compilation, Some(CompilationMode::Speed));
        assert_eq!(named.startup, Some(StartupMode::Warm));
    }

    #[test]
    fn a_plain_test_name_names_no_modes() {
        assert_eq!(NamedModes::parse("StartupBenchmark_startup"), Ok(NamedModes::default()));
        assert_eq!(
            BenchmarkMode::from_test_name("StartupBenchmark_startup"),
            Ok(None)
        );
        // An unclosed block is treated as absent, not as an error.
        assert_eq!(NamedModes::parse("startup[CompilationMode=Speed"), Ok(NamedModes::default()));
    }

    #[test]
    fn a_partial_name_fills_the_other_half_from_defaults() {
        let named = NamedModes::parse("startup[StartupMode=Hot]").expect("valid name");
        let resolved = named.resolve(BenchmarkMode::default());
        assert_eq!(resolved.startup, StartupMode::Hot);
        assert_eq!(resolved.compilation, CompilationMode::SpeedProfile);

        let mode = BenchmarkMode::from_test_name("startup[CompilationMode=Full]")
            .expect("valid name")
            .expect("some modes");
        assert_eq!(mode.compilation, CompilationMode::Full);
        assert_eq!(mode.startup, StartupMode::Cold);
    }

    #[test]
    fn a_bad_value_in_a_name_is_reported() {
        let error = NamedModes::parse("startup[StartupMode=Molten]").expect_err("bad mode");
        assert_eq!(error.kind, ModeErrorKind::UnknownStartupMode);
        assert_eq!(error.value, "Molten");
    }

    #[test]
    fn instrumentation_arguments_round_trip() {
        for mode in BenchmarkMode::all() {
            let command = format!(
                "adb shell am instrument -w -r {} com.example.test/androidx.test.runner.AndroidJUnitRunner",
                mode.to_instrumentation_args().join(" ")
            );
            assert_eq!(
                BenchmarkMode::from_instrumentation_command(&command),
                Ok(mode)
            );
        }
    }

    #[test]
    fn gradle_arguments_round_trip() {
        for mode in BenchmarkMode::all() {
            let command = format!("./gradlew :benchmark:connectedCheck {}", mode.to_gradle_arguments().join(" "));
            assert_eq!(BenchmarkMode::from_gradle_arguments(&command), Ok(mode));
        }
    }

    #[test]
    fn parameter_suffix_round_trips() {
        for mode in BenchmarkMode::all() {
            let name = format!("StartupBenchmark_startup{}", mode.parameter_suffix());
            assert_eq!(BenchmarkMode::from_test_name(&name), Ok(Some(mode)));
        }
    }

    #[test]
    fn measurements_keep_their_mode_and_group_by_it() {
        let cold = BenchmarkMode::new(CompilationMode::SpeedProfile, StartupMode::Cold);
        let warm = BenchmarkMode::new(CompilationMode::SpeedProfile, StartupMode::Warm);
        let measurements = vec![
            cold.record("StartupBenchmark_startup", "timeToInitialDisplayMs", 412.3),
            warm.record("StartupBenchmark_startup", "timeToInitialDisplayMs", 180.1),
            cold.record("StartupBenchmark_startup", "timeToFullDisplayMs", 623.0),
        ];

        let groups = Measurement::group_by_mode(&measurements);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, cold);
        assert_eq!(groups[0].1.len(), 2);
        assert_eq!(groups[1].0, warm);
        assert_eq!(groups[1].1.len(), 1);
        assert_eq!(groups[0].1[0].metric, "timeToInitialDisplayMs");
    }

    #[test]
    fn measurement_label_shows_value_and_mode() {
        let mode = BenchmarkMode::new(CompilationMode::None, StartupMode::Hot);
        let measurement = Measurement::new("StartupBenchmark_startup", "startupMs", 12.345, mode);
        assert_eq!(
            measurement.label(),
            "StartupBenchmark_startup startupMs = 12.35 (none compilation, hot startup)"
        );
    }

    #[test]
    fn labels_and_explanations_are_available_for_every_value() {
        for compilation in CompilationMode::ALL {
            assert!(!compilation.label().is_empty());
            assert!(!compilation.explain().is_empty());
        }
        for startup in StartupMode::ALL {
            assert!(!startup.label().is_empty());
            assert!(!startup.explain().is_empty());
        }
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "   ",
            "-e",
            "-e androidx.benchmark.compilationMode",
            "-e androidx.benchmark.compilationMode \"unterminated",
            "'",
            "\"",
            "\\",
            "[",
            "]",
            "[]",
            "[=",
            "[=]",
            "[CompilationMode=]",
            "[=Cold]",
            "[CompilationMode=Nonsense]",
            "[CompilationMode=Speed,StartupMode=Nope]",
            "[[[[",
            "]]]]",
            "-P",
            "-Pandroid.testInstrumentationRunnerArguments.=",
            "androidx.benchmark.compilationMode=",
            "Ünïcode[StartupMode=Hot]",
            "\u{0}\u{1}",
            "CompilationMode=Speed,StartupMode=Hot",
        ];
        for input in inputs {
            let _ = BenchmarkMode::from_instrumentation_command(input);
            let _ = BenchmarkMode::from_gradle_arguments(input);
            let _ = NamedModes::parse(input);
            let _ = BenchmarkMode::from_test_name(input);
            let _ = split_words(input);
        }
    }
}
