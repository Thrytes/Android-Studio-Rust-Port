//! Locate baseline profile install failures in test and benchmark output
//! (catalog RS-636, "Locate baseline profile install failure").
//!
//! A Macrobenchmark run installs the baseline profile of the app under test
//! before it measures anything. When that install fails, the run aborts and the
//! console is the only place with the reason: a benchmark exception, a
//! `ProfileInstaller` log line and the underlying `adb` failure can all be
//! present, and the affected package is often named on a different line than
//! the failure code. This module turns that console text into
//! [`InstallFailure`] records the IDE can show in a banner and link back to the
//! offending package.
//!
//! # Recognised output
//!
//! Input is the merged plain-console stream of one run, line based, with `\n`
//! or `\r\n` endings. A line is a *failure line* when it carries a failure
//! marker:
//!
//! - an `INSTALL_FAILED_*` or `INSTALL_PARSE_FAILED_*` code (any case),
//! - `Failure [`, `failed to install`, `unable to install`,
//! - `error installing`, `install error`, `installation failed`, or
//! - `ProfileInstallException`.
//!
//! A failure line is only reported when it belongs to a baseline profile
//! install: either the line itself mentions one, or a profile-related line
//! (for example `Installing baseline profile for com.example.app`) appeared
//! within the previous four lines. A plain APK install failure such as
//! `adb: failed to install app-debug.apk: Failure [INSTALL_FAILED_...]` is
//! therefore ignored unless the surrounding output is about a profile.
//!
//! # Extracted fields
//!
//! - **code** - the first `INSTALL_FAILED_*` / `INSTALL_PARSE_FAILED_*` token,
//!   normalized to upper case.
//! - **detail** - the text after the code (`Failure [CODE: detail]`).
//! - **package** - the most package-like token on the line. A token qualifies
//!   when it has at least two dot-separated segments, every segment is
//!   lowercase letters, digits or `_`, and it is not a framework namespace
//!   (`androidx.*`, `android.*`, `java.*`, ...) or a file name
//!   (`baseline-prof.txt`). A token following `package` or `for` wins over a
//!   generic one. When the failure line names no package, the package from the
//!   surrounding profile context is used.
//! - **reason** and **hint** - a short description of the code and a suggested
//!   fix ([`hint_for_code`]).
//! - **source** - which tool reported the line ([`FailureSource`]).
//!
//! Adjacent lines that describe one failure (an exception message followed by
//! its `Caused by: ...INSTALL_FAILED_...`) are merged into one record, with the
//! earlier line number and the later line's code.
//!
//! Nothing here panics: arbitrary bytes, truncated lines and unknown codes all
//! degrade to fewer fields or no failure at all. The module is std-only and can
//! be compiled on its own:
//!
//! ```text
//! rustc --edition 2021 --test src/profileinstall.rs
//! ```

/// How many lines a profile context stays valid for a following failure line.
const CONTEXT_LINES: usize = 4;

/// How far apart two lines may be and still describe the same failure.
const MERGE_LINES: usize = 2;

/// A short description and a suggested fix for known install failure codes.
const CODE_HELP: &[(&str, &str, &str)] = &[
    (
        "INSTALL_FAILED_VERSION_DOWNGRADE",
        "the installed app is newer than the build under test",
        "Uninstall the installed copy (`adb uninstall <package>`) or raise the versionCode.",
    ),
    (
        "INSTALL_FAILED_UPDATE_INCOMPATIBLE",
        "the installed app has a different signature",
        "Uninstall the existing app first: `adb uninstall <package>`.",
    ),
    (
        "INSTALL_FAILED_INSUFFICIENT_STORAGE",
        "not enough free storage on the device",
        "Free space (`adb shell df /data`) or wipe the emulator.",
    ),
    (
        "INSTALL_FAILED_INVALID_APK",
        "the APK payload is invalid or corrupt",
        "Rebuild the benchmark app; the artifact is corrupt.",
    ),
    (
        "INSTALL_FAILED_DEXOPT",
        "the device could not dexopt the app",
        "Check the API level and storage; try a cold boot of the emulator.",
    ),
    (
        "INSTALL_FAILED_OLDER_SDK",
        "the device API level is below the app's minSdk",
        "Use a device or emulator with a newer API level.",
    ),
    (
        "INSTALL_FAILED_NO_MATCHING_ABIS",
        "the device ABI does not match the APK",
        "Build for the device ABI or use an x86_64 emulator.",
    ),
    (
        "INSTALL_FAILED_TEST_ONLY",
        "the artifact is marked testOnly",
        "Install with `adb install -t` or drop `testOnly` from the manifest.",
    ),
    (
        "INSTALL_FAILED_USER_RESTRICTED",
        "device installation is restricted",
        "Enable USB installation in developer options and confirm on the device.",
    ),
    (
        "INSTALL_FAILED_VERIFICATION_FAILURE",
        "package verification rejected the install",
        "Disable the package verifier on the test device.",
    ),
    (
        "INSTALL_FAILED_ABORTED",
        "the install was cancelled",
        "Rerun without stopping the task.",
    ),
    (
        "INSTALL_FAILED_CONFLICTING_PROVIDER",
        "a content provider authority is already installed",
        "Uninstall the app that owns the provider.",
    ),
    (
        "INSTALL_FAILED_MISSING_SHARED_LIBRARY",
        "a required shared library is missing",
        "Install the library APK or use a matching system image.",
    ),
    (
        "INSTALL_PARSE_FAILED_MANIFEST_MALFORMED",
        "the manifest is malformed",
        "Recheck the merged manifest of the benchmark app.",
    ),
    (
        "INSTALL_PARSE_FAILED_NO_CERTIFICATES",
        "the APK is unsigned",
        "Sign the benchmark build.",
    ),
];

/// Where a profile install failure was reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureSource {
    /// `adb install` or `pm install` output.
    Adb,
    /// An `androidx.benchmark` exception, e.g. `ProfileInstallException`.
    Benchmark,
    /// An `androidx.profileinstaller` log line.
    ProfileInstaller,
    /// Gradle or generic build output.
    Gradle,
    /// The line could not be attributed.
    Unknown,
}

impl FailureSource {
    /// Stable lower-case label, e.g. `"profile-installer"`.
    pub fn as_str(self) -> &'static str {
        match self {
            FailureSource::Adb => "adb",
            FailureSource::Benchmark => "benchmark",
            FailureSource::ProfileInstaller => "profile-installer",
            FailureSource::Gradle => "gradle",
            FailureSource::Unknown => "unknown",
        }
    }
}

/// One baseline profile install failure found in run output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallFailure {
    /// 1-based line number in the parsed output.
    pub line: usize,
    /// The package whose profile failed to install, when the output names it.
    pub package: Option<String>,
    /// Machine failure code, e.g. `INSTALL_FAILED_VERSION_DOWNGRADE`.
    pub code: Option<String>,
    /// Extra text the tool printed after the code, e.g. `Failed to extract native libraries`.
    pub detail: Option<String>,
    /// Short human-readable reason; never empty.
    pub reason: String,
    /// Suggested fix for a recognised code.
    pub hint: Option<&'static str>,
    /// Which tool reported the failure.
    pub source: FailureSource,
    /// The original line, trimmed.
    pub raw: String,
}

impl InstallFailure {
    /// The package name, or `"unknown package"` for display.
    pub fn package_label(&self) -> &str {
        self.package.as_deref().unwrap_or("unknown package")
    }

    /// Whether a fix is known for the failure code.
    pub fn has_hint(&self) -> bool {
        self.hint.is_some()
    }
}

/// Parse a whole run's output and return every profile install failure.
///
/// Records are in output order, with adjacent lines of one failure merged.
pub fn find_failures(output: &str) -> Vec<InstallFailure> {
    let lines: Vec<&str> = output.lines().collect();
    let mut failures = Vec::new();
    let mut context_line: Option<usize> = None;
    let mut context_package: Option<String> = None;

    for (index, raw) in lines.iter().enumerate() {
        let line_number = index + 1;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        let profile_here = is_profile_context(line);
        let context_fresh = context_line
            .map(|line| line_number.saturating_sub(line) <= CONTEXT_LINES)
            .unwrap_or(false);

        if profile_here {
            context_line = Some(line_number);
            if let Some(package) = package_in(line) {
                context_package = Some(package);
            }
        }

        if !has_failure_marker(line) || !(profile_here || context_fresh) {
            continue;
        }

        let code = failure_code(line);
        let detail = code
            .as_deref()
            .and_then(|code| detail_after_code(line, code));
        let package = package_in(line).or_else(|| context_package.clone());
        let source = source_of(line);
        let reason = reason_for(code.as_deref(), detail.as_deref());
        let hint = code.as_deref().and_then(hint_for_code);

        failures.push(InstallFailure {
            line: line_number,
            package,
            code,
            detail,
            reason,
            hint,
            source,
            raw: line.to_string(),
        });
    }

    merge_continuations(failures)
}

/// The first failure in the output, usually the one shown in a banner.
pub fn first_failure(output: &str) -> Option<InstallFailure> {
    find_failures(output).into_iter().next()
}

/// One-line summary for a status bar or notification.
pub fn summarize(failure: &InstallFailure) -> String {
    match failure.code.as_deref() {
        Some(code) => format!(
            "Baseline profile install failed for {} ({code})",
            failure.package_label()
        ),
        None => format!(
            "Baseline profile install failed for {}",
            failure.package_label()
        ),
    }
}

/// Every distinct package named by a set of failures, sorted.
pub fn affected_packages(failures: &[InstallFailure]) -> Vec<String> {
    let mut packages: Vec<String> = failures
        .iter()
        .filter_map(|failure| failure.package.clone())
        .collect();
    packages.sort();
    packages.dedup();
    packages
}

/// The first install failure code on a line, normalized to upper case.
///
/// Recognizes `INSTALL_FAILED_*` and `INSTALL_PARSE_FAILED_*` in any letter
/// case; a trailing underscore is dropped (`INSTALL_FAILED_` becomes
/// `INSTALL_FAILED`).
pub fn failure_code(line: &str) -> Option<String> {
    let upper = line.to_ascii_uppercase();
    let mut first: Option<usize> = None;
    for prefix in ["INSTALL_FAILED_", "INSTALL_PARSE_FAILED_"] {
        if let Some(position) = upper.find(prefix) {
            first = Some(first.map_or(position, |current| current.min(position)));
        }
    }
    let position = first?;
    let code: String = upper[position..]
        .chars()
        .take_while(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || *ch == '_')
        .collect();
    let code = code.trim_end_matches('_');
    if code.is_empty() {
        None
    } else {
        Some(code.to_string())
    }
}

/// The most package-like token on a line, e.g. `com.example.app`.
///
/// Framework namespaces (`androidx.*`, `android.*`, `java.*`, ...) and file
/// names (`baseline-prof.txt`) are not packages. Tokens following `package`
/// or `for` are preferred over generic ones.
pub fn package_in(line: &str) -> Option<String> {
    let mut best: Option<(u8, usize, String)> = None;
    let mut last_word = String::new();
    let mut token = String::new();
    let mut token_start = 0usize;

    for (index, ch) in line.char_indices() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' {
            if token.is_empty() {
                token_start = index;
            }
            token.push(ch);
        } else if !token.is_empty() {
            consider_token(&mut best, &mut last_word, &token, token_start);
            token.clear();
        }
    }
    consider_token(&mut best, &mut last_word, &token, token_start);

    best.map(|(_, _, candidate)| candidate)
}

/// Whether a line talks about a baseline profile or the profile installer.
pub fn is_profile_context(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    const KEYS: &[&str] = &[
        "baseline profile",
        "baseline-profile",
        "baseline_profile",
        "baselineprofile",
        "baseline-prof",
        "startup-prof",
        "startup_profile",
        "profileinstaller",
        "profile installer",
        "installing profile",
        "install profile",
        "profile install",
        "profile installation",
        "profile for ",
    ];
    KEYS.iter().any(|key| lower.contains(key))
}

/// A suggested fix for a known install failure code, case-insensitive.
pub fn hint_for_code(code: &str) -> Option<&'static str> {
    CODE_HELP
        .iter()
        .find(|(known, _, _)| known.eq_ignore_ascii_case(code.trim()))
        .map(|(_, _, hint)| *hint)
}

/// Whether a line carries any failure marker at all.
fn has_failure_marker(line: &str) -> bool {
    if failure_code(line).is_some() {
        return true;
    }
    let lower = line.to_ascii_lowercase();
    [
        "failure [",
        "failed to install",
        "unable to install",
        "install failed",
        "error installing",
        "install error",
        "installation failed",
        "profileinstallexception",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

/// Attribute a failure line to the tool that printed it.
fn source_of(line: &str) -> FailureSource {
    let lower = line.to_ascii_lowercase();
    if lower.contains("profileinstallexception")
        || lower.contains("androidx.benchmark")
        || lower.contains("baselineprofilemode")
        || lower.contains("benchmarkrule")
    {
        FailureSource::Benchmark
    } else if lower.contains("profileinstaller") || lower.contains("profile_installer") {
        FailureSource::ProfileInstaller
    } else if lower.contains("adb") || lower.contains("pm install") || lower.contains("failure [") {
        FailureSource::Adb
    } else if lower.contains("gradle") || lower.contains("> task") || lower.contains("execution failed")
    {
        FailureSource::Gradle
    } else {
        FailureSource::Unknown
    }
}

/// Human-readable reason for a code plus detail.
fn reason_for(code: Option<&str>, detail: Option<&str>) -> String {
    if let Some(code) = code {
        if let Some((_, description, _)) = CODE_HELP
            .iter()
            .find(|(known, _, _)| known.eq_ignore_ascii_case(code))
        {
            return (*description).to_string();
        }
        return format!("installation failed with {code}");
    }
    match detail {
        Some(detail) => format!("profile installation failed: {detail}"),
        None => "profile installation failed".to_string(),
    }
}

/// Text printed after the code, e.g. `Failed to extract native libraries, res=-2`.
fn detail_after_code(line: &str, code: &str) -> Option<String> {
    let upper = line.to_ascii_uppercase();
    let position = upper.find(&code.to_ascii_uppercase())?;
    let rest = &line[position + code.len()..];
    let rest = rest.strip_prefix(':').unwrap_or(rest);
    let detail = rest.split(']').next().unwrap_or(rest).trim();
    let detail = detail.trim_matches(|ch: char| ch == ',' || ch.is_whitespace());
    if detail.is_empty() {
        None
    } else {
        Some(detail.to_string())
    }
}

/// Merge adjacent records that describe one failure.
fn merge_continuations(failures: Vec<InstallFailure>) -> Vec<InstallFailure> {
    let mut merged: Vec<InstallFailure> = Vec::new();
    for failure in failures {
        let can_merge = merged.last().map_or(false, |last| {
            failure.line.saturating_sub(last.line) <= MERGE_LINES
                && packages_compatible(&last.package, &failure.package)
                && (last.code.is_none()
                    || failure.code.is_none()
                    || last.code == failure.code)
        });
        if !can_merge {
            merged.push(failure);
            continue;
        }
        let last = merged.last_mut().expect("checked above");
        if last.code.is_none() {
            last.code = failure.code;
        }
        if last.detail.is_none() {
            last.detail = failure.detail;
        }
        if last.package.is_none() {
            last.package = failure.package;
        }
        if last.source == FailureSource::Unknown {
            last.source = failure.source;
        }
        last.hint = last.code.as_deref().and_then(hint_for_code);
        last.reason = reason_for(last.code.as_deref(), last.detail.as_deref());
    }
    merged
}

/// Two records may merge when their packages agree or one is unknown.
fn packages_compatible(left: &Option<String>, right: &Option<String>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        _ => true,
    }
}

/// Record one token as a package candidate and remember it as the last word.
fn consider_token(
    best: &mut Option<(u8, usize, String)>,
    last_word: &mut String,
    token: &str,
    start: usize,
) {
    if token.is_empty() {
        return;
    }
    if let Some(candidate) = package_candidate(token) {
        let score = if is_package_keyword(last_word) {
            3
        } else if candidate.matches('.').count() >= 2 {
            1
        } else {
            0
        };
        if score > 0 {
            let better = match best {
                Some((best_score, best_start, _)) => {
                    score > *best_score || (score == *best_score && start < *best_start)
                }
                None => true,
            };
            if better {
                *best = Some((score, start, candidate));
            }
        }
    }
    *last_word = token.to_ascii_lowercase();
}

/// Words after which a package name is expected.
fn is_package_keyword(word: &str) -> bool {
    matches!(word, "package" | "for" | "to" | "of")
}

/// Check one dot-separated token and return it in canonical form.
fn package_candidate(token: &str) -> Option<String> {
    let token = token.trim_matches('.');
    if token.is_empty() {
        return None;
    }
    let segments: Vec<&str> = token.split('.').collect();
    if segments.len() < 2 {
        return None;
    }
    if segments.iter().any(|segment| segment.is_empty()) {
        return None;
    }
    let valid_segment = |segment: &str| {
        segment
            .chars()
            .next()
            .map(|ch| ch.is_ascii_lowercase() || ch == '_')
            .unwrap_or(false)
            && segment
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
    };
    if !segments.iter().all(|segment| valid_segment(segment)) {
        return None;
    }
    let last = *segments.last().expect("non-empty");
    if FILE_EXTENSIONS.contains(&last) {
        return None;
    }
    let lower = token.to_ascii_lowercase();
    if FRAMEWORK_PREFIXES
        .iter()
        .any(|prefix| lower == *prefix || lower.starts_with(&format!("{prefix}.")))
    {
        return None;
    }
    Some(token.to_string())
}

/// Final segments that mark a token as a file name, not a package.
const FILE_EXTENSIONS: &[&str] = &[
    "txt", "json", "xml", "apk", "jar", "prof", "log", "kt", "java", "class", "dex", "aab",
    "zip", "md", "gradle", "toml", "properties", "so", "png", "jpg", "jpeg", "mp4", "html",
    "tmp", "exe", "dll", "bat", "sh",
];

/// Namespaces that belong to the toolchain, not to the app under test.
const FRAMEWORK_PREFIXES: &[&str] = &[
    "androidx",
    "android",
    "java",
    "javax",
    "kotlin",
    "kotlinx",
    "dalvik",
    "sun",
    "jdk",
    "com.android",
    "com.google.android",
    "org.junit",
    "org.gradle",
    "org.jetbrains",
    "org.opentest4j",
    "org.hamcrest",
    "org.mockito",
    "org.robolectric",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A benchmark exception: the message names the package, the cause names
    /// the code two lines later.
    const BENCHMARK_EXCEPTION: &str = "\
> Task :benchmark:connectedBenchmarkAndroidTest
Starting 3 tests on Pixel 6 - 13

com.example.notes.StartupBenchmark > startup[CompilationMode=SpeedProfile,StartupMode=Cold]
java.lang.Exception: Baseline profile install failed for com.example.app
\tat androidx.benchmark.macro.BaselineProfileMode.install(BaselineProfileMode.kt:88)
Caused by: androidx.benchmark.profileinstaller.ProfileInstallException: INSTALL_FAILED_VERSION_DOWNGRADE
\tat androidx.benchmark.profileinstaller.ProfileInstaller.install(ProfileInstaller.kt:41)
";

    const ADB_INSTALL: &str = "adb: failed to install C:\\Users\\dev\\Notes\\benchmark\\build\\outputs\\baseline-prof.txt: Failure [INSTALL_FAILED_INVALID_APK: Failed to extract native libraries, res=-2]";

    #[test]
    fn benchmark_exception_yields_package_and_code() {
        let failures = find_failures(BENCHMARK_EXCEPTION);
        assert_eq!(failures.len(), 1, "cause merged into message: {failures:?}");
        let failure = &failures[0];
        assert_eq!(failure.line, 5);
        assert_eq!(failure.package.as_deref(), Some("com.example.app"));
        assert_eq!(
            failure.code.as_deref(),
            Some("INSTALL_FAILED_VERSION_DOWNGRADE")
        );
        assert_eq!(failure.source, FailureSource::Benchmark);
        assert!(failure.has_hint());
        assert!(failure.reason.contains("newer"));
    }

    #[test]
    fn adb_profile_install_line() {
        let failures = find_failures(ADB_INSTALL);
        assert_eq!(failures.len(), 1);
        let failure = &failures[0];
        assert_eq!(failure.package, None);
        assert_eq!(failure.code.as_deref(), Some("INSTALL_FAILED_INVALID_APK"));
        assert_eq!(failure.source, FailureSource::Adb);
        assert_eq!(
            failure.detail.as_deref(),
            Some("Failed to extract native libraries, res=-2")
        );
        assert_eq!(
            summarize(failure),
            "Baseline profile install failed for unknown package (INSTALL_FAILED_INVALID_APK)"
        );
    }

    #[test]
    fn profile_installer_log_line() {
        let line =
            "E/ProfileInstaller: Error installing profile for com.example.notes: INSTALL_FAILED_DEXOPT";
        let failures = find_failures(line);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].package.as_deref(), Some("com.example.notes"));
        assert_eq!(failures[0].code.as_deref(), Some("INSTALL_FAILED_DEXOPT"));
        assert_eq!(failures[0].source, FailureSource::ProfileInstaller);
    }

    #[test]
    fn plain_apk_install_failure_is_not_a_profile_failure() {
        let output =
            "adb: failed to install app-debug.apk: Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]";
        assert!(find_failures(output).is_empty());
    }

    #[test]
    fn failure_after_context_line_inherits_package() {
        let output = "\
Installing baseline profile for com.example.app
Performing Streamed Install
Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE]
";
        let failures = find_failures(output);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].line, 3);
        assert_eq!(failures[0].package.as_deref(), Some("com.example.app"));
        assert_eq!(failures[0].source, FailureSource::Adb);
    }

    #[test]
    fn multiple_failures_keep_order_and_packages() {
        let output = "\
Installing baseline profile for com.example.alpha
Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]
BUILD FAILED in 12s
Installing baseline profile for com.example.beta
Failure [INSTALL_FAILED_VERSION_DOWNGRADE]
";
        let failures = find_failures(output);
        assert_eq!(failures.len(), 2);
        assert_eq!(failures[0].package.as_deref(), Some("com.example.alpha"));
        assert_eq!(failures[1].package.as_deref(), Some("com.example.beta"));
        assert_eq!(
            affected_packages(&failures),
            vec!["com.example.alpha".to_string(), "com.example.beta".to_string()]
        );
        assert_eq!(first_failure(output).map(|failure| failure.line), Some(2));
    }

    #[test]
    fn package_extraction() {
        assert_eq!(
            package_in("package: com.example.app"),
            Some("com.example.app".to_string())
        );
        assert_eq!(
            package_in("for com.example.app.test: INSTALL_FAILED_X"),
            Some("com.example.app.test".to_string())
        );
        assert_eq!(
            package_in("adb: failed to install com.example.app-debug.apk"),
            Some("com.example.app".to_string())
        );
        assert_eq!(package_in("baseline-prof.txt"), None);
        assert_eq!(
            package_in("androidx.benchmark.profileinstaller.ProfileInstaller"),
            None
        );
        assert_eq!(package_in("192.168.1.1:5555"), None);
        assert_eq!(package_in("v1.2.3"), None);
        assert_eq!(package_in(""), None);
    }

    #[test]
    fn failure_codes_are_normalized() {
        assert_eq!(
            failure_code("Failure [install_failed_version_downgrade]").as_deref(),
            Some("INSTALL_FAILED_VERSION_DOWNGRADE")
        );
        assert_eq!(
            failure_code("INSTALL_PARSE_FAILED_NO_CERTIFICATES: x").as_deref(),
            Some("INSTALL_PARSE_FAILED_NO_CERTIFICATES")
        );
        assert_eq!(
            failure_code("INSTALL_FAILED_").as_deref(),
            Some("INSTALL_FAILED")
        );
        assert_eq!(failure_code("nothing here"), None);
    }

    #[test]
    fn hints_cover_known_codes_case_insensitively() {
        assert!(hint_for_code("INSTALL_FAILED_VERSION_DOWNGRADE").is_some());
        assert!(hint_for_code("install_failed_version_downgrade").is_some());
        assert_eq!(hint_for_code("INSTALL_FAILED_NOT_A_REAL_CODE"), None);
    }

    #[test]
    fn profile_context_detection() {
        assert!(is_profile_context(
            "Installing baseline profile for com.example.app"
        ));
        assert!(is_profile_context(
            "E/ProfileInstaller: Error installing profile"
        ));
        assert!(is_profile_context(
            "adb: failed to install .../baseline-prof.txt"
        ));
        assert!(is_profile_context(
            "Caused by: androidx.benchmark.profileinstaller.ProfileInstallException"
        ));
        assert!(!is_profile_context(
            "adb: failed to install app-debug.apk"
        ));
        assert!(!is_profile_context("BUILD SUCCESSFUL in 3s"));
    }

    #[test]
    fn code_less_failure_is_still_located() {
        let output = "Error: Unable to install baseline profile for com.example.app";
        let failures = find_failures(output);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].package.as_deref(), Some("com.example.app"));
        assert_eq!(failures[0].code, None);
        assert_eq!(failures[0].reason, "profile installation failed");
        assert_eq!(failures[0].hint, None);
        assert_eq!(
            summarize(&failures[0]),
            "Baseline profile install failed for com.example.app"
        );
    }

    #[test]
    fn crlf_input_and_line_numbers() {
        let output =
            "Installing baseline profile for com.example.app\r\n\r\nFailure [INSTALL_FAILED_ABORTED]\r\n";
        let failures = find_failures(output);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].line, 3);
    }

    #[test]
    fn distant_code_is_not_merged_into_message() {
        let output = "\
java.lang.Exception: Baseline profile install failed
one
two
three
INSTALL_FAILED_VERSION_DOWNGRADE";
        let failures = find_failures(output);
        assert_eq!(failures.len(), 2, "{failures:?}");
        assert_eq!(failures[0].code, None);
        assert_eq!(
            failures[1].code.as_deref(),
            Some("INSTALL_FAILED_VERSION_DOWNGRADE")
        );
    }

    #[test]
    fn duplicate_adjacent_lines_merge() {
        let output = "\
Installing baseline profile for com.example.app
Failure [INSTALL_FAILED_ABORTED]
Failure [INSTALL_FAILED_ABORTED]";
        let failures = find_failures(output);
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert_eq!(failures[0].package.as_deref(), Some("com.example.app"));
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "\r\n\r\n",
            "Failure [",
            "INSTALL_FAILED_",
            "baseline profile \u{1F4A5}\u{0}üñï",
            "adb: failed to install : Failure [",
            "for .",
            "...",
            "cf.example.\u{0301}",
            "::::::::",
            "baseline-profile-for",
        ];
        for sample in samples {
            let _ = find_failures(sample);
            let _ = first_failure(sample);
            let _ = package_in(sample);
            let _ = failure_code(sample);
            let _ = is_profile_context(sample);
        }
    }

    #[test]
    fn long_line_never_panics() {
        let mut line = String::from("baseline profile ");
        line.push_str(&"a.".repeat(50_000));
        line.push_str(" INSTALL_FAILED_X");
        let failures = find_failures(&line);
        assert!(!failures.is_empty());
        assert_eq!(failures[0].code.as_deref(), Some("INSTALL_FAILED_X"));
    }

    #[test]
    fn empty_output_has_no_failures() {
        assert!(find_failures("").is_empty());
        assert_eq!(first_failure("BUILD SUCCESSFUL in 3s"), None);
        assert!(affected_packages(&[]).is_empty());
    }
}
