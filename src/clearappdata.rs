//! Clear application data for the Device Manager (RS-591).
//!
//! Resetting one fixture package is a two-step check: `pm clear` wipes the
//! package's preferences, then the next launch is inspected to confirm nothing
//! survived. This module builds the adb commands, parses the dumped preference
//! pairs, and turns the before/after state into a one-line summary. Everything
//! is std only and free of crate references, so the file can be compiled and
//! tested on its own as a crate root.

/// adb command that clears all data of `package` on the selected device.
pub fn clear_command(serial: &str, package: &str) -> String {
    format!("adb -s {serial} shell pm clear {package}")
}

/// adb command that removes `package` entirely, the fallback when clearing
/// leaves state behind that a fixture must not keep.
pub fn uninstall_command(serial: &str, package: &str) -> String {
    format!("adb -s {serial} uninstall {package}")
}

/// Parse dumped `key=value` preference lines, sorted by key.
///
/// Blank lines and lines without a separator are ignored: device dumps often
/// carry headers or stray output that is not a preference. Splitting on the
/// first `=` keeps values that themselves contain `=`.
pub fn parse_prefs(text: &str) -> Vec<(String, String)> {
    let mut prefs: Vec<(String, String)> = text
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            if key.is_empty() {
                return None;
            }
            Some((key.to_string(), value.trim().to_string()))
        })
        .collect();
    // A stable order makes dumps from different runs comparable.
    prefs.sort_by(|a, b| a.0.cmp(&b.0));
    prefs
}

/// Whether the package is verifiably clean after a clear attempt.
///
/// An empty list alone is not proof: the dump must also have happened after a
/// reported clear, otherwise "no prefs" could just mean the package was never
/// launched or the dump failed.
pub fn empty_after_clear(prefs: &[(String, String)], cleared: bool) -> bool {
    cleared && prefs.is_empty()
}

/// Whether the device output reports a successful operation.
pub fn result_ok(output: &str) -> bool {
    output.contains("Success")
}

/// Outcome of one clear-and-relaunch check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// `pm clear` reported success.
    pub cleared: bool,
    /// Preferences still present on the next launch.
    pub remaining: Vec<(String, String)>,
    /// True only when the clear succeeded and nothing survived.
    pub verified: bool,
    /// One-line description.
    pub summary: String,
}

/// Decide whether a fixture reset worked.
///
/// `before` is the preference dump before the clear, `after` the dump from the
/// next launch and `output` the `pm clear` answer. A failed clear or any
/// surviving preference is not verified.
pub fn outcome(
    before: &[(String, String)],
    after: &[(String, String)],
    output: &str,
) -> Outcome {
    let cleared = result_ok(output);
    let remaining = after.to_vec();
    let verified = empty_after_clear(&remaining, cleared);
    Outcome {
        cleared,
        summary: summary(before, verified),
        remaining,
        verified,
    }
}

/// One-line outcome for the fixture check.
pub fn summary(before: &[(String, String)], cleared: bool) -> String {
    if cleared {
        format!("{} preference(s) cleared", before.len())
    } else {
        format!("{} preference(s) still present", before.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn clear_command_targets_the_serial_and_package() {
        assert_eq!(
            clear_command("emulator-5554", "com.example.fixture"),
            "adb -s emulator-5554 shell pm clear com.example.fixture"
        );
    }

    #[test]
    fn uninstall_command_targets_the_serial_and_package() {
        assert_eq!(
            uninstall_command("emulator-5554", "com.example.fixture"),
            "adb -s emulator-5554 uninstall com.example.fixture"
        );
    }

    #[test]
    fn parse_prefs_sorts_by_key_and_skips_non_pairs() {
        let text = "\nzeta=last\nalpha=first\nmalformed\nbeta=a=b\n";
        assert_eq!(
            parse_prefs(text),
            vec![
                ("alpha".to_string(), "first".to_string()),
                ("beta".to_string(), "a=b".to_string()),
                ("zeta".to_string(), "last".to_string()),
            ]
        );
    }

    #[test]
    fn empty_after_clear_is_true_for_a_cleared_empty_list() {
        assert!(empty_after_clear(&[], true));
    }

    #[test]
    fn empty_after_clear_is_false_when_prefs_remain() {
        assert!(!empty_after_clear(&prefs(&[("theme", "dark")]), true));
    }

    #[test]
    fn empty_after_clear_is_false_when_not_cleared() {
        assert!(!empty_after_clear(&[], false));
    }

    #[test]
    fn result_ok_accepts_success_output() {
        assert!(result_ok("Success"));
    }

    #[test]
    fn result_ok_rejects_error_output() {
        assert!(!result_ok("Error: package not installed"));
    }

    #[test]
    fn summary_reports_cleared_preferences() {
        let before = prefs(&[("a", "1"), ("b", "2"), ("c", "3")]);
        assert_eq!(summary(&before, true), "3 preference(s) cleared");
    }

    #[test]
    fn summary_reports_remaining_preferences() {
        let before = prefs(&[("a", "1"), ("b", "2"), ("c", "3")]);
        assert_eq!(summary(&before, false), "3 preference(s) still present");
    }

    #[test]
    fn summary_of_empty_prefs_reports_zero() {
        assert_eq!(summary(&[], true), "0 preference(s) cleared");
    }

    #[test]
    fn outcome_verifies_a_successful_clear_with_no_survivors() {
        let before = prefs(&[("theme", "dark"), ("n", "1")]);
        let result = outcome(&before, &[], "Success");
        assert!(result.cleared);
        assert!(result.verified);
        assert!(result.remaining.is_empty());
        assert_eq!(result.summary, "2 preference(s) cleared");
    }

    #[test]
    fn outcome_rejects_survivors_or_a_failed_clear() {
        let before = prefs(&[("theme", "dark")]);
        let survivors = prefs(&[("theme", "dark")]);
        let result = outcome(&before, &survivors, "Success");
        assert!(!result.verified);
        assert_eq!(result.remaining, survivors);
        assert_eq!(result.summary, "1 preference(s) still present");

        // An empty dump after a failed clear is not proof either.
        let failed = outcome(&before, &[], "Error: package not installed");
        assert!(!failed.cleared);
        assert!(!failed.verified);
    }
}
