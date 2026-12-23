//! Choose the profiling process before a capture starts.
//!
//! A profiler attaches to one process on one device. Getting that wrong is
//! expensive: the trace is recorded, the user analyses it, and only then does
//! the wrong PID become obvious. This module parses candidate targets, picks
//! the one the user named, and validates package/PID/serial as a triple before
//! a recorder is allowed to start.

/// One attachable process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Application id, e.g. `com.example.app`.
    pub package: String,
    /// Process id on the device.
    pub pid: u32,
    /// Device serial the process runs on.
    pub serial: String,
}

/// Parse candidate target lines.
///
/// Columns may be separated by spaces, tabs, `|`, `,` or `;` and may appear in
/// any order, because the text comes from different tools. Each line must
/// carry a serial, an application id and a numeric PID; header lines and
/// incomplete lines are skipped rather than guessed at.
pub fn parse(text: &str) -> Vec<Target> {
    text.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<Target> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let tokens = line
        .split(|c: char| c.is_whitespace() || matches!(c, '|' | ',' | ';'))
        .map(|token| token.trim_matches('"'))
        .filter(|token| !token.is_empty());

    let mut pid = None;
    let mut package = None;
    let mut serial = None;
    for token in tokens {
        if pid.is_none() && token.bytes().all(|byte| byte.is_ascii_digit()) {
            if let Ok(value) = token.parse::<u32>() {
                pid = Some(value);
                continue;
            }
        }
        // A package is the only column with dots that is not a pure number;
        // this keeps version-like tokens such as `1.0` from being mistaken
        // for application ids.
        if package.is_none() && token.contains('.') && token.chars().any(|c| c.is_alphabetic()) {
            package = Some(token.to_string());
            continue;
        }
        // The serial is whatever remains. Device serials do not contain dots,
        // while packages always do, so the two cannot be confused.
        if serial.is_none() && !token.contains('.') {
            serial = Some(token.to_string());
        }
    }

    Some(Target {
        package: package?,
        pid: pid?,
        serial: serial?,
    })
}

/// The target for `package`, if one was listed.
///
/// Matching is exact. A prefix match would attach to
/// `com.example.app.debug` or `com.example.app:remote` when the user asked
/// for `com.example.app`, which is exactly the silent target change this
/// selector exists to prevent.
pub fn choose<'a>(targets: &'a [Target], package: &str) -> Option<&'a Target> {
    targets.iter().find(|target| target.package == package)
}

/// Check that a target is complete enough to start a capture.
pub fn validate(target: &Target) -> Result<(), String> {
    let package = target.package.trim();
    if package.is_empty() {
        return Err("package is empty".to_string());
    }
    if !package.contains('.') || package.chars().any(char::is_whitespace) {
        return Err(format!("`{package}` is not an application id"));
    }
    if target.pid == 0 {
        return Err(format!("{package} has no process id"));
    }
    let serial = target.serial.trim();
    if serial.is_empty() {
        return Err(format!("{package} has no device serial"));
    }
    if serial.chars().any(char::is_whitespace) {
        return Err(format!("device serial `{serial}` contains whitespace"));
    }
    Ok(())
}

/// One-line description of the candidate list.
pub fn summary(targets: &[Target]) -> String {
    if targets.is_empty() {
        return "no profiling targets".to_string();
    }
    let list = targets
        .iter()
        .map(|target| {
            format!(
                "{} (pid {} on {})",
                target.package, target.pid, target.serial
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} profiling target(s): {list}", targets.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(package: &str, pid: u32, serial: &str) -> Target {
        Target {
            package: package.to_string(),
            pid,
            serial: serial.to_string(),
        }
    }

    #[test]
    fn parses_columns_in_any_order() {
        let text = "\
emulator-5554 com.example.app 4321
com.example.other 99 emulator-5556
777 | com.example.third | emulator-5558";
        assert_eq!(
            parse(text),
            vec![
                target("com.example.app", 4321, "emulator-5554"),
                target("com.example.other", 99, "emulator-5556"),
                target("com.example.third", 777, "emulator-5558"),
            ]
        );
    }

    #[test]
    fn incomplete_and_header_lines_are_skipped() {
        let text = "\
# targets
Serial Package PID
emulator-5554 com.example.app
com.example.app 4321
emulator-5554 4321
";
        assert!(parse(text).is_empty(), "{:?}", parse(text));
    }

    #[test]
    fn version_like_tokens_are_not_packages() {
        // The `1.0` column must not win over the real application id.
        let parsed = parse("emulator-5554 1.0 com.example.app 42");
        assert_eq!(parsed, vec![target("com.example.app", 42, "emulator-5554")]);
    }

    #[test]
    fn choose_requires_an_exact_package() {
        let targets = vec![
            target("com.example.app.debug", 1, "emulator-5554"),
            target("com.example.app", 2, "emulator-5554"),
        ];
        assert_eq!(choose(&targets, "com.example.app").map(|t| t.pid), Some(2));
        assert_eq!(choose(&targets, "com.example"), None);
    }

    #[test]
    fn validate_accepts_a_complete_target() {
        assert_eq!(
            validate(&target("com.example.app", 42, "emulator-5554")),
            Ok(())
        );
    }

    #[test]
    fn validate_rejects_incomplete_targets() {
        assert!(validate(&target("", 42, "emulator-5554"))
            .unwrap_err()
            .contains("empty"));
        assert!(validate(&target("notapackage", 42, "emulator-5554"))
            .unwrap_err()
            .contains("application id"));
        assert!(validate(&target("com.example.app", 0, "emulator-5554"))
            .unwrap_err()
            .contains("process id"));
        assert!(validate(&target("com.example.app", 42, " "))
            .unwrap_err()
            .contains("device serial"));
    }

    #[test]
    fn summary_lists_the_triples() {
        assert_eq!(summary(&[]), "no profiling targets");
        let targets = vec![
            target("com.example.app", 42, "emulator-5554"),
            target("com.example.other", 7, "emulator-5556"),
        ];
        assert_eq!(
            summary(&targets),
            "2 profiling target(s): com.example.app (pid 42 on emulator-5554), \
             com.example.other (pid 7 on emulator-5556)"
        );
    }
}
