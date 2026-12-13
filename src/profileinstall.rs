//! Surface baseline profile installation failures.
//!
//! A benchmark that fails to install its baseline profile reports the problem
//! in one of three shapes, depending on which tool logged it:
//!
//! ```text
//! Error installing profile for com.app: reason
//! INSTALL_FAILED_PROFILE_INSTALL com.app reason
//! ProfileInstaller: com.app failed: reason
//! ```
//!
//! [`parse`] finds the first reported failure, keeping the affected package and
//! the reason together so callers can show them, summarize a batch, or retry
//! the compile for one package.

/// One profile installation failure: the affected package and the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub package: String,
    pub message: String,
}

/// First log shape: the framework's profile installer message.
const FRAMEWORK_MARKER: &str = "Error installing profile for ";
/// Second log shape: an `adb`/package-manager status line.
const INSTALL_MARKER: &str = "INSTALL_FAILED_PROFILE_INSTALL";
/// Third log shape: the `ProfileInstaller` logcat tag.
const TAG_MARKER: &str = "ProfileInstaller: ";

/// Parse the first profile installation failure in `text`.
///
/// Lines are scanned in order and the three known shapes are tried in the
/// order above, so the earliest reported failure wins. Lines that do not
/// match, or that name only a package without a reason, are skipped.
pub fn parse(text: &str) -> Option<Failure> {
    text.lines().find_map(parse_line)
}

/// Try each known shape on one log line.
fn parse_line(line: &str) -> Option<Failure> {
    if let Some(rest) = after_marker(line, FRAMEWORK_MARKER) {
        // `com.app: reason` - split on the first colon so a reason may itself
        // contain colons (for example a wrapped exception message).
        if let Some((package, message)) = rest.split_once(':') {
            return failure(package, message);
        }
    }
    if let Some(rest) = after_marker(line, INSTALL_MARKER) {
        // `com.app reason` - the package is one token, the reason is the rest.
        if let Some((package, message)) = rest.split_once(char::is_whitespace) {
            return failure(package, message);
        }
    }
    if let Some(rest) = after_marker(line, TAG_MARKER) {
        // `com.app failed: reason`.
        if let Some((package, message)) = rest.split_once(" failed:") {
            return failure(package, message);
        }
    }
    None
}

/// Text after `marker`, or `None` when the marker is absent or trailing.
///
/// Searching instead of requiring a prefix keeps logcat timestamps and tags in
/// front of the message from hiding the failure.
fn after_marker<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = line.split_once(marker)?.1.trim_start();
    if rest.is_empty() {
        None
    } else {
        Some(rest)
    }
}

/// Build a failure, rejecting partial lines.
///
/// Why: a failure without a package cannot be retried and one without a reason
/// cannot be surfaced, so both parts must be present.
fn failure(package: &str, message: &str) -> Option<Failure> {
    let package = package.trim();
    let message = message.trim();
    if package.is_empty() || message.is_empty() {
        return None;
    }
    Some(Failure {
        package: package.to_string(),
        message: message.to_string(),
    })
}

/// Render a failure for the user: `profile install failed for com.app: reason`.
pub fn surface(failure: &Failure) -> String {
    format!(
        "profile install failed for {}: {}",
        failure.package, failure.message
    )
}

/// The command that recompiles a package's profile, keeping the result.
pub fn retry_command(package: &str) -> String {
    format!("adb shell cmd package compile -m speed-profile -f {package}")
}

/// The command that clears a package's compiled profile before a fresh run.
pub fn reset_command(package: &str) -> String {
    format!("adb shell cmd package compile --reset {package}")
}

/// One-line overview: `2 failure(s): com.app, com.other`.
pub fn summary(failures: &[Failure]) -> String {
    // Why: an empty list would otherwise render a dangling `: `.
    if failures.is_empty() {
        return "0 failure(s)".to_string();
    }
    let packages: Vec<&str> = failures
        .iter()
        .map(|failure| failure.package.as_str())
        .collect();
    format!(
        "{} failure(s): {}",
        failures.len(),
        packages.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(package: &str, message: &str) -> Failure {
        Failure {
            package: package.to_string(),
            message: message.to_string(),
        }
    }

    #[test]
    fn parses_framework_message() {
        assert_eq!(
            parse("Error installing profile for com.app: reason"),
            Some(failure("com.app", "reason"))
        );
    }

    #[test]
    fn parses_install_failed_status() {
        assert_eq!(
            parse("INSTALL_FAILED_PROFILE_INSTALL com.app reason"),
            Some(failure("com.app", "reason"))
        );
    }

    #[test]
    fn parses_profile_installer_tag() {
        assert_eq!(
            parse("ProfileInstaller: com.app failed: reason"),
            Some(failure("com.app", "reason"))
        );
    }

    #[test]
    fn parses_none_when_no_shape_matches() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("I/ActivityManager: Start proc com.app"), None);
        assert_eq!(parse("Error installing profile for com.app"), None);
        assert_eq!(parse("ProfileInstaller: com.app"), None);
    }

    #[test]
    fn first_match_wins() {
        let text = "\
ProfileInstaller: com.other failed: second
Error installing profile for com.app: first
";
        assert_eq!(parse(text), Some(failure("com.other", "second")));
    }

    #[test]
    fn surfaces_failure_for_user() {
        assert_eq!(
            surface(&failure("com.app", "reason")),
            "profile install failed for com.app: reason"
        );
    }

    #[test]
    fn retry_command_compiles_with_speed_profile() {
        assert_eq!(
            retry_command("com.app"),
            "adb shell cmd package compile -m speed-profile -f com.app"
        );
    }

    #[test]
    fn reset_command_resets_compilation() {
        assert_eq!(
            reset_command("com.app"),
            "adb shell cmd package compile --reset com.app"
        );
    }

    #[test]
    fn summary_lists_affected_packages() {
        let failures = [failure("com.app", "reason"), failure("com.other", "boom")];
        assert_eq!(summary(&failures), "2 failure(s): com.app, com.other");
    }

    #[test]
    fn empty_input_is_handled() {
        assert_eq!(parse(""), None);
        assert_eq!(summary(&[]), "0 failure(s)");
    }
}
