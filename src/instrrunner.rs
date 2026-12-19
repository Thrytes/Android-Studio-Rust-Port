//! Choosing the instrumentation runner for an Android test run (catalog RS-633).
//!
//! A connected device usually has more than one instrumentation installed,
//! because every test APK registers its runner. The device lists them with
//! `adb shell pm list instrumentation`:
//!
//! ```text
//! List of instrumentation on device:
//! instrumentation:com.example.notes.test/androidx.test.runner.AndroidJUnitRunner (target=com.example.notes)
//! instrumentation:com.example.notes.test/com.example.notes.test.CustomNotesRunner (target=com.example.notes)
//! instrumentation:com.example.other.test/androidx.test.runner.AndroidJUnitRunner (target=com.example.other)
//! ```
//!
//! Each entry is `instrumentation:<test-package>/<runner-class>`, optionally
//! followed by `(target=<application-package>)` and, when the listing was
//! taken with `-f`, the APK path:
//!
//! ```text
//! instrumentation:com.example.notes.test/androidx.test.runner.AndroidJUnitRunner (target=com.example.notes) /data/app/~~x/base.apk
//! ```
//!
//! The runner class is what `am instrument` needs (`<test-package>/<runner>`),
//! and the target package decides whether the runner can test the application
//! the user has open. [`parse_instrumentation_listing`] reads the output
//! leniently - adb banners, blank lines and half-written entries are skipped -
//! and [`choose`] applies the selection policy: an explicit preference wins,
//! then the standard [`ANDROID_JUNIT_RUNNER`], then any other `*JUnitRunner`,
//! and the rest is ordered deterministically so the same device always yields
//! the same choice. [`candidates`] exposes the ranked list for a dropdown.
//!
//! Nothing here panics on malformed input: a line that does not have the
//! documented shape is simply not a runner.
//!
//! The module is std only and self-contained, so it compiles and tests on its
//! own with `rustc --test src/instrrunner.rs`.

use std::fmt;

/// The standard Android instrumentation runner.
///
/// It is what Android Studio runs by default, and what most test APKs install.
pub const ANDROID_JUNIT_RUNNER: &str = "androidx.test.runner.AndroidJUnitRunner";

/// One instrumentation installed on a device.
///
/// Produced by [`parse_instrumentation_listing`] from a line such as
/// `instrumentation:com.example.notes.test/androidx.test.runner.AndroidJUnitRunner (target=com.example.notes)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledRunner {
    /// Package of the test APK that registers the instrumentation.
    pub package: String,
    /// Fully qualified runner class, e.g. `androidx.test.runner.AndroidJUnitRunner`.
    pub runner: String,
    /// Application package the runner targets, when the listing declares it.
    ///
    /// Older devices and hand-written output can omit the `(target=...)`
    /// part; [`choose`] treats such entries as a last-resort fallback.
    pub target: Option<String>,
    /// APK that provides the instrumentation, present only for `-f` listings.
    pub apk_path: Option<String>,
}

impl InstalledRunner {
    /// The `package/runner` component `am instrument` expects.
    ///
    /// ```text
    /// com.example.notes.test/androidx.test.runner.AndroidJUnitRunner
    /// ```
    pub fn component(&self) -> String {
        format!("{}/{}", self.package, self.runner)
    }

    /// The simple runner class name, i.e. the last dot-separated segment.
    ///
    /// `androidx.test.runner.AndroidJUnitRunner` -> `AndroidJUnitRunner`.
    pub fn runner_name(&self) -> &str {
        self.runner.rsplit('.').next().unwrap_or(&self.runner)
    }

    /// Whether this is the standard [`ANDROID_JUNIT_RUNNER`].
    pub fn is_android_junit_runner(&self) -> bool {
        self.runner == ANDROID_JUNIT_RUNNER
    }

    fn matches_component(&self, wanted: &str) -> bool {
        self.component() == wanted
    }

    fn matches_runner(&self, wanted: &str) -> bool {
        self.runner == wanted || self.runner_name() == wanted
    }

    fn matches_package(&self, wanted: &str) -> bool {
        self.package == wanted
    }
}

impl fmt::Display for InstalledRunner {
    /// `package/runner`, followed by ` (target=...)` when the target is known.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.component())?;
        if let Some(target) = &self.target {
            write!(formatter, " (target={target})")?;
        }
        Ok(())
    }
}

/// Why [`choose`] returned a particular runner.
///
/// The reason is meant for the status line of the run configuration: it
/// explains a default the user did not pick explicitly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionReason {
    /// The caller's preferred component, runner class, short name or package matched.
    Preferred,
    /// The standard AndroidJUnitRunner was the best runner for the target.
    AndroidJUnitRunner,
    /// The target package had exactly one runner.
    OnlyCandidate,
    /// Several runners were installed for the target; the ranking picked one.
    TargetMatch,
    /// No runner declared the target package, so a runner with unknown target was used.
    UnknownTarget,
}

/// The runner [`choose`] picked, plus why it was picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub runner: InstalledRunner,
    pub reason: SelectionReason,
}

impl Selection {
    /// The `package/runner` component of the selected runner.
    pub fn component(&self) -> String {
        self.runner.component()
    }
}

/// Split a `package/runner` component into its two parts.
///
/// Whitespace around either part is trimmed; an empty package, an empty
/// runner or a runner that itself contains `/` is rejected.
pub fn parse_component(component: &str) -> Option<(String, String)> {
    let (package, runner) = component.trim().split_once('/')?;
    let package = package.trim();
    let runner = runner.trim();
    if package.is_empty() || runner.is_empty() || runner.contains('/') {
        return None;
    }
    if package.chars().any(char::is_whitespace) || runner.chars().any(char::is_whitespace) {
        return None;
    }
    Some((package.to_string(), runner.to_string()))
}

/// Parse `adb shell pm list instrumentation` output.
///
/// Recognised lines are
/// `instrumentation:<package>/<runner> [(target=<package>)] [<apk path>]`;
/// everything else (the `List of instrumentation on device:` header, adb
/// daemon banners, blank lines, truncated entries) is skipped. Exact
/// duplicates are collapsed so a dropdown does not show the same runner
/// twice. Order is the device's order.
pub fn parse_instrumentation_listing(output: &str) -> Vec<InstalledRunner> {
    let mut runners: Vec<InstalledRunner> = Vec::new();
    for line in output.lines() {
        let Some(runner) = parse_listing_line(line) else {
            continue;
        };
        if !runners.contains(&runner) {
            runners.push(runner);
        }
    }
    runners
}

fn parse_listing_line(line: &str) -> Option<InstalledRunner> {
    let line = line.trim().trim_start_matches('\u{feff}').trim();
    let rest = line.strip_prefix("instrumentation:")?;
    let (component, suffix) = match rest.split_once(char::is_whitespace) {
        Some((component, suffix)) => (component, suffix.trim()),
        None => (rest, ""),
    };
    let (package, runner) = parse_component(component)?;
    Some(InstalledRunner {
        package,
        runner,
        target: parse_target(suffix),
        apk_path: parse_apk_path(suffix),
    })
}

/// `(target=com.example)` -> `com.example`; an empty or absent target is `None`.
fn parse_target(suffix: &str) -> Option<String> {
    const PREFIX: &str = "(target=";
    let start = suffix.find(PREFIX)? + PREFIX.len();
    let rest = &suffix[start..];
    let end = rest.find(')').unwrap_or(rest.len());
    let target = rest[..end].trim();
    if target.is_empty() {
        None
    } else {
        Some(target.to_string())
    }
}

/// The `-f` APK path that follows the target, when one is present.
fn parse_apk_path(suffix: &str) -> Option<String> {
    let rest = match suffix.find(')') {
        Some(index) => &suffix[index + 1..],
        None => suffix,
    };
    let path = rest.trim();
    if path.starts_with('/') {
        Some(path.to_string())
    } else {
        None
    }
}

/// Ranking of a runner: standard runner first, then other `*JUnitRunner`s,
/// then everything else.
fn priority(runner: &InstalledRunner) -> u8 {
    if runner.is_android_junit_runner() {
        0
    } else if runner.runner.ends_with("JUnitRunner") {
        1
    } else {
        2
    }
}

/// Total order used everywhere: priority, then runner class, then package.
fn sort_key(runner: &InstalledRunner) -> (u8, &str, &str) {
    (priority(runner), runner.runner.as_str(), runner.package.as_str())
}

/// Runners installed for `target`, best first.
///
/// Only entries whose declared target is exactly `target` are returned;
/// runners with an unknown target are not mixed into the list.
pub fn candidates<'a>(runners: &'a [InstalledRunner], target: &str) -> Vec<&'a InstalledRunner> {
    let mut matches: Vec<&InstalledRunner> = runners
        .iter()
        .filter(|runner| runner.target.as_deref() == Some(target))
        .collect();
    matches.sort_by(|left, right| sort_key(left).cmp(&sort_key(right)));
    matches
}

/// Pick the instrumentation runner for `target`.
///
/// `preferred` is the user's explicit choice and is matched against, in
/// order, the full `package/runner` component, the runner class (or its short
/// name) and the test package. A preference that matches nothing is ignored.
/// Without a match the ranking decides: [`ANDROID_JUNIT_RUNNER`], then any
/// other `*JUnitRunner`, then the remaining runners, ties broken by class and
/// package. When no runner declares `target`, runners with an unknown target
/// are considered instead. Returns `None` when the device has no usable runner.
pub fn choose(
    runners: &[InstalledRunner],
    target: &str,
    preferred: Option<&str>,
) -> Option<Selection> {
    let exact = candidates(runners, target);
    let (pool, unknown_target) = if exact.is_empty() {
        let mut pool: Vec<&InstalledRunner> = runners
            .iter()
            .filter(|runner| runner.target.is_none())
            .collect();
        pool.sort_by(|left, right| sort_key(left).cmp(&sort_key(right)));
        (pool, true)
    } else {
        (exact, false)
    };
    let first: &InstalledRunner = *pool.first()?;

    if let Some(preferred) = preferred.map(str::trim).filter(|value| !value.is_empty()) {
        // More specific matches win: component, then class, then package.
        let matchers: [fn(&InstalledRunner, &str) -> bool; 3] = [
            InstalledRunner::matches_component,
            InstalledRunner::matches_runner,
            InstalledRunner::matches_package,
        ];
        for matches in matchers {
            let mut matching: Vec<&InstalledRunner> = pool
                .iter()
                .copied()
                .filter(|runner| matches(runner, preferred))
                .collect();
            if !matching.is_empty() {
                matching.sort_by(|left, right| sort_key(left).cmp(&sort_key(right)));
                let runner = (**matching.first()?).clone();
                return Some(Selection {
                    runner,
                    reason: SelectionReason::Preferred,
                });
            }
        }
    }

    let reason = if unknown_target {
        SelectionReason::UnknownTarget
    } else if first.is_android_junit_runner() {
        SelectionReason::AndroidJUnitRunner
    } else if pool.len() == 1 {
        SelectionReason::OnlyCandidate
    } else {
        SelectionReason::TargetMatch
    };
    Some(Selection {
        runner: first.clone(),
        reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "List of instrumentation on device:\n\
instrumentation:com.example.notes.test/androidx.test.runner.AndroidJUnitRunner (target=com.example.notes)\n\
instrumentation:com.example.notes.test/com.example.notes.test.CustomNotesRunner (target=com.example.notes)\n\
instrumentation:com.example.other.test/androidx.test.runner.AndroidJUnitRunner (target=com.example.other)\n";

    #[test]
    fn parses_a_device_listing() {
        let runners = parse_instrumentation_listing(LISTING);
        assert_eq!(runners.len(), 3);
        assert_eq!(runners[0].package, "com.example.notes.test");
        assert_eq!(runners[0].runner, ANDROID_JUNIT_RUNNER);
        assert_eq!(runners[0].target.as_deref(), Some("com.example.notes"));
        assert_eq!(runners[0].apk_path, None);
        assert!(runners[0].is_android_junit_runner());
        assert!(!runners[1].is_android_junit_runner());
        assert_eq!(
            runners[0].component(),
            "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner"
        );
    }

    #[test]
    fn runner_name_is_the_last_segment() {
        let runners = parse_instrumentation_listing(LISTING);
        assert_eq!(runners[0].runner_name(), "AndroidJUnitRunner");
        assert_eq!(runners[1].runner_name(), "CustomNotesRunner");
    }

    #[test]
    fn display_shows_component_and_known_target() {
        let runners = parse_instrumentation_listing(LISTING);
        assert_eq!(
            runners[0].to_string(),
            "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner (target=com.example.notes)"
        );
        let bare = parse_instrumentation_listing("instrumentation:pkg.test/a.Runner");
        assert_eq!(bare[0].to_string(), "pkg.test/a.Runner");
    }

    #[test]
    fn parses_apk_path_with_crlf_and_adb_noise() {
        let output = "adb server version (41) doesn't match this client (39); killing...\r\n\
* daemon started successfully\r\n\
instrumentation:com.example.notes.test/androidx.test.runner.AndroidJUnitRunner (target=com.example.notes) /data/app/~~abc==/com.example.notes.test-xyz==/base.apk\r\n";
        let runners = parse_instrumentation_listing(output);
        assert_eq!(runners.len(), 1);
        assert_eq!(
            runners[0].apk_path.as_deref(),
            Some("/data/app/~~abc==/com.example.notes.test-xyz==/base.apk")
        );
        assert_eq!(runners[0].target.as_deref(), Some("com.example.notes"));
    }

    #[test]
    fn missing_or_empty_target_is_none() {
        let runners =
            parse_instrumentation_listing("instrumentation:pkg.test/a.Runner\ninstrumentation:pkg.test/b.Runner (target=)");
        assert_eq!(runners.len(), 2);
        assert_eq!(runners[0].target, None);
        assert_eq!(runners[1].target, None);
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let garbage = "instrumentation:\n\
instrumentation:only-one-part\n\
instrumentation:/no.package\n\
instrumentation:no.runner/\n\
not instrumentation at all\n\
\n\
   \n";
        assert!(parse_instrumentation_listing(garbage).is_empty());
    }

    #[test]
    fn duplicate_entries_are_collapsed() {
        let line = "instrumentation:pkg.test/a.Runner (target=com.app)";
        let runners = parse_instrumentation_listing(&format!("{line}\n{line}\n"));
        assert_eq!(runners.len(), 1);
    }

    #[test]
    fn choose_prefers_the_standard_runner() {
        let runners = parse_instrumentation_listing(LISTING);
        let selection = choose(&runners, "com.example.notes", None).expect("a runner");
        assert_eq!(selection.runner.runner, ANDROID_JUNIT_RUNNER);
        assert_eq!(selection.reason, SelectionReason::AndroidJUnitRunner);
        assert_eq!(
            selection.component(),
            "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner"
        );
    }

    #[test]
    fn preferred_component_wins_over_the_default() {
        let runners = parse_instrumentation_listing(LISTING);
        let wanted = "com.example.notes.test/com.example.notes.test.CustomNotesRunner";
        let selection = choose(&runners, "com.example.notes", Some(wanted)).expect("a runner");
        assert_eq!(selection.runner.runner, "com.example.notes.test.CustomNotesRunner");
        assert_eq!(selection.reason, SelectionReason::Preferred);
    }

    #[test]
    fn preferred_short_runner_name_wins() {
        let runners = parse_instrumentation_listing(LISTING);
        let selection = choose(&runners, "com.example.notes", Some("CustomNotesRunner"))
            .expect("a runner");
        assert_eq!(selection.runner.runner, "com.example.notes.test.CustomNotesRunner");
        assert_eq!(selection.reason, SelectionReason::Preferred);
    }

    #[test]
    fn unknown_preference_falls_back_to_the_ranking() {
        let runners = parse_instrumentation_listing(LISTING);
        let selection =
            choose(&runners, "com.example.notes", Some("com.absent/NoRunner")).expect("a runner");
        assert_eq!(selection.runner.runner, ANDROID_JUNIT_RUNNER);
        assert_eq!(selection.reason, SelectionReason::AndroidJUnitRunner);
    }

    #[test]
    fn runners_for_another_target_are_not_chosen() {
        let runners = parse_instrumentation_listing(LISTING);
        assert!(choose(&runners, "com.example.absent", None).is_none());
        assert!(candidates(&runners, "com.example.absent").is_empty());
    }

    #[test]
    fn unknown_target_is_a_last_resort() {
        let runners = parse_instrumentation_listing("instrumentation:pkg.test/a.Runner");
        let selection = choose(&runners, "com.example.notes", None).expect("a runner");
        assert_eq!(selection.reason, SelectionReason::UnknownTarget);
        assert_eq!(selection.runner.component(), "pkg.test/a.Runner");
    }

    #[test]
    fn single_runner_is_the_only_candidate() {
        let runners = parse_instrumentation_listing(
            "instrumentation:pkg.test/com.example.CustomRunner (target=com.app)",
        );
        let selection = choose(&runners, "com.app", None).expect("a runner");
        assert_eq!(selection.reason, SelectionReason::OnlyCandidate);
    }

    #[test]
    fn several_custom_runners_get_a_deterministic_choice() {
        let runners = parse_instrumentation_listing(
            "instrumentation:b.test/z.Runner (target=com.app)\n\
instrumentation:a.test/y.Runner (target=com.app)",
        );
        let selection = choose(&runners, "com.app", None).expect("a runner");
        assert_eq!(selection.reason, SelectionReason::TargetMatch);
        assert_eq!(selection.runner.component(), "a.test/y.Runner");
    }

    #[test]
    fn candidates_are_ranked_best_first() {
        let runners = parse_instrumentation_listing(LISTING);
        let matches = candidates(&runners, "com.example.notes");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].runner, ANDROID_JUNIT_RUNNER);
        assert_eq!(matches[1].runner, "com.example.notes.test.CustomNotesRunner");
    }

    #[test]
    fn parse_component_accepts_and_rejects() {
        assert_eq!(
            parse_component("pkg.test/runner.Class"),
            Some(("pkg.test".to_string(), "runner.Class".to_string()))
        );
        assert_eq!(
            parse_component(" pkg.test / runner.Class "),
            Some(("pkg.test".to_string(), "runner.Class".to_string()))
        );
        assert_eq!(parse_component(""), None);
        assert_eq!(parse_component("pkg.test"), None);
        assert_eq!(parse_component("/runner"), None);
        assert_eq!(parse_component("pkg/"), None);
        assert_eq!(parse_component("pkg/a/b"), None);
        assert_eq!(parse_component("pkg/run ner"), None);
    }

    #[test]
    fn tabs_separate_the_target() {
        let runners =
            parse_instrumentation_listing("instrumentation:pkg.test/a.Runner\t (target=com.app)");
        assert_eq!(runners.len(), 1);
        assert_eq!(runners[0].target.as_deref(), Some("com.app"));
    }

    #[test]
    fn hostile_input_never_panics() {
        let long = format!("instrumentation:pkg/{}", "r".repeat(100_000));
        let inputs = [
            "\0\0\0",
            "instrumentation:\u{1F600}",
            "instrumentation:pkg/runner (target=",
            "instrumentation:pkg/runner (target=com.app",
            "instrumentation:pkg/runner)(",
            "instrumentation: / ",
            long.as_str(),
        ];
        for input in inputs {
            let runners = parse_instrumentation_listing(input);
            for runner in &runners {
                let _ = runner.component();
                let _ = runner.runner_name();
                let _ = runner.to_string();
            }
            let _ = choose(&runners, "com.app", Some("anything"));
            let _ = candidates(&runners, "com.app");
        }
    }
}
