//! Robolectric host test support: resolve the SDK levels a JVM test runs at,
//! plan one host run per level and compare outcomes across levels (parity item
//! RS-625).
//!
//! Robolectric runs Android behaviour tests on the host JVM. A test may request
//! several Android SDK levels, and Robolectric replays it once per level, which
//! is how SDK-dependent behaviour is caught without a device. The levels come
//! from several places and are resolved in a fixed order:
//!
//! 1. `@Config` on the test method
//! 2. `@Config` on the test class
//! 3. `@Config` on the package
//! 4. `robolectric.properties` (`sdk=...`)
//! 5. the project default
//!
//! The first source that names a level wins; sources never merge.
//!
//! ## `@Config` syntax
//!
//! Java writes arrays with braces and Kotlin with brackets:
//!
//! ```text
//! @Config(sdk = {28, 34})
//! @Config(sdk = [Build.VERSION_CODES.O, 34])
//! @Config(minSdk = 26, maxSdk = 30, qualifiers = "fr-rCA")
//! ```
//!
//! Keys are matched exactly, so `minSdk` is never mistaken for `sdk`. A level is
//! a decimal literal (underscores allowed), a hex literal or a
//! `Build.VERSION_CODES` name such as `O` or `TIRAMISU`.
//!
//! ## `robolectric.properties`
//!
//! One `key=value` per line; `#` or `!` starts a comment:
//!
//! ```text
//! sdk=34
//! qualifiers=w820dp-hdpi
//! ```
//!
//! ## Report lines
//!
//! Comparing levels needs per-SDK outcomes. [`parse_reports`] reads lines of
//! `sdk outcome name...`:
//!
//! ```text
//! 28 passed com.app.NoteValidatorTest#rejectsBlankTitle
//! 34 failed com.app.NoteValidatorTest#rejectsBlankTitle
//! ```
//!
//! Malformed input is skipped or ignored: no function in this module panics.

use std::collections::{BTreeMap, BTreeSet};

/// One Android SDK level, e.g. `34`.
pub type Sdk = u32;

/// Upper bound on how many levels a `minSdk`/`maxSdk` range may expand to.
///
/// A malformed annotation such as `maxSdk = 4294967295` must not allocate a
/// four-billion-element vector, so an over-wide range keeps its endpoints only.
const MAX_RANGE_LEVELS: u32 = 64;

/// The `@Config` values of one annotation occurrence.
///
/// Only the fields this module acts on are kept; `application`, `shadows` and
/// other keys are ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigAnnotation {
    /// Explicit `sdk = ...` levels, in source order, without duplicates.
    pub sdk: Vec<Sdk>,
    /// Lowest level of a `minSdk = ...` range.
    pub min_sdk: Option<Sdk>,
    /// Highest level of a `maxSdk = ...` range.
    pub max_sdk: Option<Sdk>,
    /// `qualifiers = "..."` resource qualifiers.
    pub qualifiers: Option<String>,
    /// `manifest = "..."` manifest override.
    pub manifest: Option<String>,
}

impl ConfigAnnotation {
    /// The SDK levels this annotation selects.
    ///
    /// An explicit `sdk` wins. Otherwise a `minSdk`/`maxSdk` pair expands to
    /// the inclusive range (endpoints only when it is wider than
    /// [`MAX_RANGE_LEVELS`]), and a lone bound is used as-is.
    pub fn levels(&self) -> Vec<Sdk> {
        if !self.sdk.is_empty() {
            return self.sdk.clone();
        }
        match (self.min_sdk, self.max_sdk) {
            (Some(min), Some(max)) if min <= max => {
                if max - min < MAX_RANGE_LEVELS {
                    (min..=max).collect()
                } else {
                    vec![min, max]
                }
            }
            (Some(min), Some(max)) => vec![max, min],
            (Some(min), None) => vec![min],
            (None, Some(max)) => vec![max],
            (None, None) => Vec::new(),
        }
    }
}

/// Parse every `@Config(...)` annotation in a Java or Kotlin source file.
///
/// Line and block comments and string literals are skipped, so a commented-out
/// or quoted `@Config` is not reported. An unterminated annotation consumes the
/// rest of the source and keeps whatever pairs were complete.
pub fn parse_config_annotations(source: &str) -> Vec<ConfigAnnotation> {
    let bytes = source.as_bytes();
    let mut annotations = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        // Line comment.
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment.
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        // String or char literal.
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"@Config") {
            let mut j = i + "@Config".len();
            // `@Configurable` is a different annotation.
            if j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                i = j;
                continue;
            }
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'(' {
                let (body, next) = take_balanced(source, j);
                annotations.push(parse_config_body(body));
                i = next;
                continue;
            }
            i = j;
            continue;
        }
        i += 1;
    }

    annotations
}

/// Return the text between the parenthesis at `open` and its match, plus the
/// position just after the closing parenthesis.
fn take_balanced(source: &str, open: usize) -> (&str, usize) {
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'(' => depth += 1,
                b')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return (&source[open + 1..i], i + 1);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }

    (&source[open + 1..], bytes.len())
}

/// Parse the inside of one `@Config(...)`.
fn parse_config_body(body: &str) -> ConfigAnnotation {
    let mut config = ConfigAnnotation::default();
    for part in split_top_level(body, ',') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "sdk" => config.sdk = parse_levels(value),
            "minSdk" => config.min_sdk = parse_levels(value).into_iter().min(),
            "maxSdk" => config.max_sdk = parse_levels(value).into_iter().max(),
            "qualifiers" => config.qualifiers = parse_string(value),
            "manifest" => config.manifest = parse_string(value),
            _ => {}
        }
    }
    config
}

/// Split on `delim` outside quotes and outside `()`, `[]` and `{}`.
fn split_top_level(text: &str, delim: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ if c == delim && depth <= 0 => {
                parts.push(&text[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Parse the value of `sdk`, `minSdk` or `maxSdk`: one level or an array.
fn parse_levels(value: &str) -> Vec<Sdk> {
    let mut inner = value.trim();
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let Some(rest) = inner.strip_prefix(open) {
            inner = rest;
        }
        if let Some(rest) = inner.strip_suffix(close) {
            inner = rest;
        }
    }

    let mut levels: Vec<Sdk> = Vec::new();
    for piece in inner.split(',') {
        if let Some(level) = parse_level(piece) {
            if !levels.contains(&level) {
                levels.push(level);
            }
        }
    }
    levels
}

/// Parse one level: `34`, `0x22`, `2_8` or `Build.VERSION_CODES.O`.
fn parse_level(text: &str) -> Option<Sdk> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // The symbolic name is the last path segment: `Build.VERSION_CODES.O` -> `O`.
    let name = text.rsplit('.').next().unwrap_or(text);

    if let Some(hex) = name.strip_prefix("0x").or_else(|| name.strip_prefix("0X")) {
        let digits = hex.replace('_', "");
        return Sdk::from_str_radix(&digits, 16).ok();
    }

    let decimal = name.replace('_', "");
    if !decimal.is_empty() && decimal.bytes().all(|b| b.is_ascii_digit()) {
        return decimal.parse().ok();
    }

    codename_level(name)
}

/// Quote-stripped value of a string attribute; unquoted text is kept as-is.
fn parse_string(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })
        .unwrap_or(trimmed);
    if unquoted.is_empty() {
        None
    } else {
        Some(unquoted.to_string())
    }
}

/// Map an Android API codename to its level.
///
/// Accepts the full modern list plus the `Build.VERSION_CODES` spellings:
/// `O` -> 26, `O_MR1` -> 27, `TIRAMISU` -> 33, `UPSIDE_DOWN_CAKE` -> 34.
/// Unknown names return [`None`].
pub fn codename_level(name: &str) -> Option<Sdk> {
    let level = match name.trim().to_ascii_uppercase().as_str() {
        "BASE" => 1,
        "BASE_1_1" => 2,
        "CUPCAKE" => 3,
        "DONUT" => 4,
        "ECLAIR" => 5,
        "ECLAIR_0_1" => 6,
        "ECLAIR_MR1" => 7,
        "FROYO" => 8,
        "GINGERBREAD" => 9,
        "GINGERBREAD_MR1" => 10,
        "HONEYCOMB" => 11,
        "HONEYCOMB_MR1" => 12,
        "HONEYCOMB_MR2" => 13,
        "ICE_CREAM_SANDWICH" => 14,
        "ICE_CREAM_SANDWICH_MR1" => 15,
        "JELLY_BEAN" => 16,
        "JELLY_BEAN_MR1" => 17,
        "JELLY_BEAN_MR2" => 18,
        "KITKAT" => 19,
        "KITKAT_WATCH" => 20,
        "LOLLIPOP" => 21,
        "LOLLIPOP_MR1" => 22,
        "M" => 23,
        "N" => 24,
        "N_MR1" => 25,
        "O" => 26,
        "O_MR1" => 27,
        "P" => 28,
        "Q" => 29,
        "R" => 30,
        "S" => 31,
        "S_V2" => 32,
        "TIRAMISU" => 33,
        "UPSIDE_DOWN_CAKE" => 34,
        "VANILLA_ICE_CREAM" => 35,
        "BAKLAVA" => 36,
        _ => return None,
    };
    Some(level)
}

/// The subset of `robolectric.properties` this module uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Properties {
    /// `sdk=...`: default level for the package or project.
    pub sdk: Option<Sdk>,
    /// `qualifiers=...`.
    pub qualifiers: Option<String>,
    /// `manifest=...`.
    pub manifest: Option<String>,
    /// `application=...`.
    pub application: Option<String>,
}

/// Parse a `robolectric.properties` file.
///
/// Blank lines and lines starting with `#` or `!` are ignored, `key=value` and
/// `key: value` are both accepted, and unknown keys are dropped. An invalid
/// `sdk` value is ignored, so a later valid line still wins.
pub fn parse_properties(text: &str) -> Properties {
    let mut properties = Properties::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((key, value)) = line.split_once('=').or_else(|| line.split_once(':')) else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "sdk" => {
                if let Ok(level) = value.parse::<Sdk>() {
                    properties.sdk = Some(level);
                }
            }
            "qualifiers" => properties.qualifiers = parse_string(value),
            "manifest" => properties.manifest = parse_string(value),
            "application" => properties.application = parse_string(value),
            _ => {}
        }
    }
    properties
}

/// One configuration source, in precedence order.
///
/// Callers pass them most specific first; [`resolve`] returns the levels of
/// the first non-empty source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// `@Config` on the test method.
    Method(Vec<Sdk>),
    /// `@Config` on the test class.
    Class(Vec<Sdk>),
    /// `@Config` on the package.
    Package(Vec<Sdk>),
    /// `robolectric.properties`.
    Properties(Sdk),
    /// The project default.
    Default(Sdk),
}

impl Source {
    /// Levels this source names.
    pub fn levels(&self) -> Vec<Sdk> {
        match self {
            Source::Method(levels) | Source::Class(levels) | Source::Package(levels) => {
                levels.clone()
            }
            Source::Properties(sdk) | Source::Default(sdk) => vec![*sdk],
        }
    }
}

/// Resolve the effective levels: the first source with any level wins.
///
/// The result is sorted and deduplicated. An empty vector means no source
/// named a level.
pub fn resolve(sources: &[Source]) -> Vec<Sdk> {
    for source in sources {
        let mut levels = source.levels();
        if !levels.is_empty() {
            levels.sort_unstable();
            levels.dedup();
            return levels;
        }
    }
    Vec::new()
}

/// One planned Robolectric host run at one SDK level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRun {
    /// The Robolectric SDK level this run enables.
    pub sdk: Sdk,
    /// Gradle task, e.g. `testDebugUnitTest`.
    pub task: String,
    /// `--tests` filter, when the run targets one class or method.
    pub filter: Option<String>,
    /// Full Gradle argument list.
    pub args: Vec<String>,
}

impl HostRun {
    /// The system property that restricts Robolectric to this run's level.
    pub fn property(&self) -> String {
        format!("robolectric.enabledSdks={}", self.sdk)
    }

    /// Human label, e.g. `NoteValidatorTest.rejectsBlankTitle @ SDK 28`.
    pub fn label(&self) -> String {
        match &self.filter {
            Some(filter) => format!("{filter} @ SDK {}", self.sdk),
            None => format!("{} @ SDK {}", self.task, self.sdk),
        }
    }

    /// Shell command line. `gradlew` is the wrapper; Windows callers use
    /// `gradlew.bat` instead.
    pub fn command_line(&self) -> String {
        format!("gradlew {}", self.args.join(" "))
    }
}

/// Plan one host run per SDK level.
///
/// Levels are sorted and deduplicated. Every run gets the task, the optional
/// `--tests` filter and `-Drobolectric.enabledSdks=<level>` so only that level
/// executes.
pub fn plan(levels: &[Sdk], task: &str, filter: Option<&str>) -> Vec<HostRun> {
    let mut levels = levels.to_vec();
    levels.sort_unstable();
    levels.dedup();

    levels
        .into_iter()
        .map(|sdk| {
            let mut args = vec![task.to_string()];
            if let Some(filter) = filter {
                args.push("--tests".to_string());
                args.push(filter.to_string());
            }
            args.push(format!("robolectric.enabledSdks={sdk}"));
            HostRun {
                sdk,
                task: task.to_string(),
                filter: filter.map(str::to_string),
                args,
            }
        })
        .collect()
}

/// The combined property for running several levels in one invocation, e.g.
/// `robolectric.enabledSdks=28,34`.
pub fn enabled_sdks_property(levels: &[Sdk]) -> String {
    let mut levels = levels.to_vec();
    levels.sort_unstable();
    levels.dedup();
    let joined: Vec<String> = levels.iter().map(Sdk::to_string).collect();
    format!("robolectric.enabledSdks={}", joined.join(","))
}

/// Outcome of one test case on one SDK level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    Passed,
    Failed,
    Skipped,
    Unknown,
}

/// Parse an outcome token, case-insensitively.
pub fn parse_outcome(text: &str) -> Outcome {
    match text.trim().to_ascii_lowercase().as_str() {
        "passed" | "pass" | "success" => Outcome::Passed,
        "failed" | "fail" | "failure" | "error" => Outcome::Failed,
        "skipped" | "skip" | "ignored" => Outcome::Skipped,
        _ => Outcome::Unknown,
    }
}

/// One test case outcome on one SDK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseOutcome {
    /// Test identity as written, e.g. `com.app.NoteValidatorTest#rejects`.
    pub name: String,
    pub outcome: Outcome,
}

/// The cases one SDK level ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkReport {
    pub sdk: Sdk,
    pub cases: Vec<CaseOutcome>,
}

/// Parse report lines of `sdk outcome name...`.
///
/// The name is the rest of the line, so it may contain spaces; runs of
/// whitespace inside it collapse. Lines with a non-numeric SDK, a missing
/// outcome or an empty name are skipped. Reports are returned ordered by SDK.
pub fn parse_reports(text: &str) -> Vec<SdkReport> {
    let mut reports: Vec<SdkReport> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(sdk), Some(outcome)) = (fields.next(), fields.next()) else {
            continue;
        };
        let Ok(sdk) = sdk.parse::<Sdk>() else {
            continue;
        };
        let outcome = parse_outcome(outcome);
        let name = fields.collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            continue;
        }
        let case = CaseOutcome { name, outcome };
        match reports.iter_mut().find(|report| report.sdk == sdk) {
            Some(report) => report.cases.push(case),
            None => reports.push(SdkReport {
                sdk,
                cases: vec![case],
            }),
        }
    }

    reports.sort_by_key(|report| report.sdk);
    reports
}

/// One case whose outcome is not the same on every SDK that ran it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Divergence {
    pub name: String,
    /// Every distinct `(sdk, outcome)` pair, ordered by SDK.
    pub outcomes: Vec<(Sdk, Outcome)>,
}

/// Cases with more than one distinct outcome across the reports.
///
/// A case that ran on only one SDK cannot diverge; duplicates of the same
/// `(sdk, outcome)` pair are collapsed. Results keep first-appearance order.
pub fn divergences(reports: &[SdkReport]) -> Vec<Divergence> {
    let mut order: Vec<String> = Vec::new();
    let mut by_name: BTreeMap<String, Vec<(Sdk, Outcome)>> = BTreeMap::new();

    for report in reports {
        for case in &report.cases {
            if !by_name.contains_key(&case.name) {
                order.push(case.name.clone());
            }
            by_name
                .entry(case.name.clone())
                .or_default()
                .push((report.sdk, case.outcome));
        }
    }

    let mut divergences = Vec::new();
    for name in order {
        let mut outcomes = by_name.remove(&name).unwrap_or_default();
        outcomes.sort_by_key(|(sdk, _)| *sdk);
        outcomes.dedup();
        let distinct: BTreeSet<Outcome> = outcomes.iter().map(|(_, outcome)| *outcome).collect();
        if distinct.len() > 1 {
            divergences.push(Divergence { name, outcomes });
        }
    }
    divergences
}

/// One-line status for a set of SDK reports.
pub fn summary(reports: &[SdkReport]) -> String {
    if reports.is_empty() {
        return "no SDK reports".to_string();
    }
    let sdks: Vec<String> = reports.iter().map(|report| report.sdk.to_string()).collect();
    let total: usize = reports.iter().map(|report| report.cases.len()).sum();
    let failed = reports
        .iter()
        .flat_map(|report| &report.cases)
        .filter(|case| case.outcome == Outcome::Failed)
        .count();
    let skipped = reports
        .iter()
        .flat_map(|report| &report.cases)
        .filter(|case| case.outcome == Outcome::Skipped)
        .count();
    let divergent = divergences(reports).len();

    format!(
        "{} SDK(s) [{}]: {} case(s), {} failed, {} skipped, {} divergent",
        reports.len(),
        sdks.join(", "),
        total,
        failed,
        skipped,
        divergent
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_java_brace_array() {
        let source = r#"
            import org.robolectric.annotation.Config;

            @Config(sdk = {28, 34}, manifest = "src/main/AndroidManifest.xml")
            public class NoteValidatorTest {}
        "#;
        let annotations = parse_config_annotations(source);
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].sdk, vec![28, 34]);
        assert_eq!(
            annotations[0].manifest.as_deref(),
            Some("src/main/AndroidManifest.xml")
        );
        assert_eq!(annotations[0].levels(), vec![28, 34]);
    }

    #[test]
    fn parses_kotlin_bracket_array_and_codenames() {
        let source = r#"
            @Config(sdk = [Build.VERSION_CODES.O, 34])
            class NoteValidatorTest
        "#;
        let annotations = parse_config_annotations(source);
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].sdk, vec![26, 34]);
    }

    #[test]
    fn parses_single_level_and_qualifiers() {
        let source = r#"@Config(sdk = 33, qualifiers = "fr-rCA") class T"#;
        let annotations = parse_config_annotations(source);
        assert_eq!(annotations[0].sdk, vec![33]);
        assert_eq!(annotations[0].qualifiers.as_deref(), Some("fr-rCA"));
    }

    #[test]
    fn min_sdk_is_not_sdk() {
        let source = "@Config(minSdk = 26, maxSdk = 30) class T";
        let annotations = parse_config_annotations(source);
        assert_eq!(annotations[0].sdk, Vec::<Sdk>::new());
        assert_eq!(annotations[0].min_sdk, Some(26));
        assert_eq!(annotations[0].max_sdk, Some(30));
        assert_eq!(annotations[0].levels(), vec![26, 27, 28, 29, 30]);
    }

    #[test]
    fn explicit_sdk_beats_range() {
        let annotation = ConfigAnnotation {
            sdk: vec![28],
            min_sdk: Some(26),
            max_sdk: Some(30),
            qualifiers: None,
            manifest: None,
        };
        assert_eq!(annotation.levels(), vec![28]);
    }

    #[test]
    fn over_wide_range_keeps_endpoints() {
        let annotation = ConfigAnnotation {
            sdk: Vec::new(),
            min_sdk: Some(1),
            max_sdk: Some(10_000),
            qualifiers: None,
            manifest: None,
        };
        assert_eq!(annotation.levels(), vec![1, 10_000]);
    }

    #[test]
    fn inverted_range_is_normalized() {
        let annotation = ConfigAnnotation {
            sdk: Vec::new(),
            min_sdk: Some(34),
            max_sdk: Some(28),
            qualifiers: None,
            manifest: None,
        };
        assert_eq!(annotation.levels(), vec![28, 34]);
    }

    #[test]
    fn ignores_comments_strings_and_configurable() {
        let source = r#"
            // @Config(sdk = 99)
            /* @Config(sdk = 98) */
            String quoted = "@Config(sdk = 97)";
            @Configurable(sdk = 96)
            @Config(sdk = 28)
            class Real {}
        "#;
        let annotations = parse_config_annotations(source);
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].sdk, vec![28]);
    }

    #[test]
    fn unterminated_annotation_keeps_what_it_saw() {
        let source = "@Config(sdk = {28, 30";
        let annotations = parse_config_annotations(source);
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].sdk, vec![28, 30]);
    }

    #[test]
    fn malformed_values_are_ignored() {
        let source = "@Config(sdk = {, 28, nope, -1, 99999999999999}) class T";
        let annotations = parse_config_annotations(source);
        assert_eq!(annotations[0].sdk, vec![28]);
    }

    #[test]
    fn config_without_parenthesis_is_ignored() {
        assert!(parse_config_annotations("@Config class T").is_empty());
    }

    #[test]
    fn codenames_cover_modern_levels() {
        assert_eq!(codename_level("O"), Some(26));
        assert_eq!(codename_level("O_MR1"), Some(27));
        assert_eq!(codename_level("Tiramisu"), Some(33));
        assert_eq!(codename_level("UPSIDE_DOWN_CAKE"), Some(34));
        assert_eq!(codename_level("nope"), None);
    }

    #[test]
    fn parses_properties() {
        let text = "# Robolectric defaults\nsdk=34\nqualifiers = w820dp-hdpi\nmanifest=src/main/AndroidManifest.xml\napplication=com.example.App\nunknown=key\n";
        let properties = parse_properties(text);
        assert_eq!(properties.sdk, Some(34));
        assert_eq!(properties.qualifiers.as_deref(), Some("w820dp-hdpi"));
        assert_eq!(
            properties.manifest.as_deref(),
            Some("src/main/AndroidManifest.xml")
        );
        assert_eq!(properties.application.as_deref(), Some("com.example.App"));
    }

    #[test]
    fn invalid_property_sdk_does_not_erase_valid_one() {
        let properties = parse_properties("sdk=28\nsdk=not-a-number\n");
        assert_eq!(properties.sdk, Some(28));
    }

    #[test]
    fn property_colon_separator_and_crlf() {
        let properties = parse_properties("sdk: 33\r\nqualifiers: en-rUS\r\n");
        assert_eq!(properties.sdk, Some(33));
        assert_eq!(properties.qualifiers.as_deref(), Some("en-rUS"));
    }

    #[test]
    fn garbage_properties_do_not_panic() {
        let properties = parse_properties("\u{0}\n=\n:::\nsdk=\n");
        assert_eq!(properties, Properties::default());
    }

    #[test]
    fn resolve_uses_first_non_empty_source() {
        let sources = [
            Source::Method(Vec::new()),
            Source::Class(vec![34, 28, 34]),
            Source::Properties(30),
            Source::Default(21),
        ];
        assert_eq!(resolve(&sources), vec![28, 34]);
    }

    #[test]
    fn resolve_falls_back_to_default() {
        let sources = [Source::Method(Vec::new()), Source::Default(21)];
        assert_eq!(resolve(&sources), vec![21]);
    }

    #[test]
    fn resolve_without_sources_is_empty() {
        assert_eq!(resolve(&[]), Vec::<Sdk>::new());
    }

    #[test]
    fn plan_one_run_per_level_sorted_and_deduped() {
        let runs = plan(&[34, 28, 34], "testDebugUnitTest", None);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].sdk, 28);
        assert_eq!(runs[1].sdk, 34);
        assert_eq!(
            runs[0].args,
            vec!["testDebugUnitTest", "robolectric.enabledSdks=28"]
        );
    }

    #[test]
    fn plan_with_filter() {
        let runs = plan(&[33], "testDebugUnitTest", Some("NoteValidatorTest"));
        assert_eq!(
            runs[0].args,
            vec![
                "testDebugUnitTest",
                "--tests",
                "NoteValidatorTest",
                "robolectric.enabledSdks=33"
            ]
        );
    }

    #[test]
    fn plan_without_levels_is_empty() {
        assert!(plan(&[], "testDebugUnitTest", None).is_empty());
    }

    #[test]
    fn host_run_helpers() {
        let runs = plan(&[28], "testDebugUnitTest", Some("NoteValidatorTest.rejects"));
        let run = &runs[0];
        assert_eq!(run.property(), "robolectric.enabledSdks=28");
        assert_eq!(run.label(), "NoteValidatorTest.rejects @ SDK 28");
        assert_eq!(
            run.command_line(),
            "gradlew testDebugUnitTest --tests NoteValidatorTest.rejects robolectric.enabledSdks=28"
        );
    }

    #[test]
    fn combined_property_lists_all_levels() {
        assert_eq!(
            enabled_sdks_property(&[34, 28, 28]),
            "robolectric.enabledSdks=28,34"
        );
    }

    #[test]
    fn outcomes_parse_case_insensitively() {
        assert_eq!(parse_outcome("PASSED"), Outcome::Passed);
        assert_eq!(parse_outcome("failure"), Outcome::Failed);
        assert_eq!(parse_outcome(" Ignored "), Outcome::Skipped);
        assert_eq!(parse_outcome("weird"), Outcome::Unknown);
    }

    #[test]
    fn reports_group_by_sdk_and_sort() {
        let text = "\
            34 failed com.app.NoteValidatorTest#rejectsBlankTitle\n\
            28 passed com.app.NoteValidatorTest#rejectsBlankTitle\n\
            28 passed com.app.NoteValidatorTest#acceptsTitle\n\
        ";
        let reports = parse_reports(text);
        assert_eq!(reports.len(), 2);
        assert_eq!(reports[0].sdk, 28);
        assert_eq!(reports[0].cases.len(), 2);
        assert_eq!(reports[1].sdk, 34);
        assert_eq!(reports[1].cases[0].outcome, Outcome::Failed);
    }

    #[test]
    fn report_name_may_contain_spaces() {
        let reports = parse_reports("28 passed com.app.T#rejects blank title");
        assert_eq!(reports[0].cases[0].name, "com.app.T#rejects blank title");
    }

    #[test]
    fn malformed_report_lines_are_skipped() {
        let text = "junk line here\n28\n28 passed\n\n# comment\n28 passed ok";
        let reports = parse_reports(text);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].cases.len(), 1);
        assert_eq!(reports[0].cases[0].name, "ok");
    }

    #[test]
    fn divergences_report_only_differing_cases() {
        let reports = parse_reports(
            "28 passed A#x\n34 failed A#x\n28 passed A#y\n34 passed A#y\n28 skipped A#z\n",
        );
        let divergences = divergences(&reports);
        assert_eq!(divergences.len(), 1);
        assert_eq!(divergences[0].name, "A#x");
        assert_eq!(
            divergences[0].outcomes,
            vec![(28, Outcome::Passed), (34, Outcome::Failed)]
        );
    }

    #[test]
    fn missing_sdk_is_not_a_divergence() {
        let reports = parse_reports("28 passed A#x\n34 passed B#y\n");
        assert!(divergences(&reports).is_empty());
    }

    #[test]
    fn summary_counts_and_lists_sdks() {
        let reports = parse_reports(
            "28 passed A#x\n34 failed A#x\n34 skipped A#y\n",
        );
        let text = summary(&reports);
        assert!(text.contains("2 SDK(s) [28, 34]"), "{text}");
        assert!(text.contains("3 case(s)"), "{text}");
        assert!(text.contains("1 failed"), "{text}");
        assert!(text.contains("1 skipped"), "{text}");
        assert!(text.contains("1 divergent"), "{text}");
    }

    #[test]
    fn summary_of_nothing() {
        assert_eq!(summary(&[]), "no SDK reports");
    }
}
