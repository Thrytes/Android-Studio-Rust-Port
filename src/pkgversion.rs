//! Installed package version inspection: code, name and fixture comparison.
//!
//! Version text arrives in several shapes depending on the tool that produced
//! it: Gradle-style `versionCode=42 versionName=1.4.2`, `aapt dump badging`
//! output with quoted values (`versionCode='42'`), or plain space-separated
//! pairs. `parse` accepts all of them and only requires a version code; the
//! name is empty when the text carries none.

/// One package version: numeric code plus display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Monotonic version code, e.g. 42.
    pub code: u64,
    /// Display version name, e.g. "1.4.2".
    pub name: String,
}

/// Parse version code and name from free-form metadata text.
///
/// Accepts `key=value` and `key value` pairs, with or without surrounding
/// quotes on the value. Unknown keys (`minSdk`, `targetSdk`, ...) are skipped.
/// Returns `None` when no usable `versionCode` is present.
pub fn parse(text: &str) -> Option<Version> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut code = None;
    let mut name = String::new();
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        let (key, value) = match token.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => {
                // Bare key: the next token is its value, if any.
                let value = tokens.get(i + 1).copied();
                if value.is_some() {
                    i += 1;
                }
                (token, value)
            }
        };
        match key {
            "versionCode" => {
                if let Some(parsed) = value.and_then(|value| unquote(value).parse::<u64>().ok()) {
                    code = Some(parsed);
                }
            }
            "versionName" => {
                if let Some(value) = value {
                    name = unquote(value).to_string();
                }
            }
            _ => {}
        }
        i += 1;
    }
    // Without a code the version is unusable for comparison.
    code.map(|code| Version { code, name })
}

/// Whether installed and expected agree on both code and name.
pub fn same(installed: &Version, expected: &Version) -> bool {
    installed.code == expected.code && installed.name == expected.name
}

/// Human-readable mismatches between installed and expected, sorted.
///
/// Empty when the versions match.
pub fn compare(installed: &Version, expected: &Version) -> Vec<String> {
    let mut mismatches = Vec::new();
    if installed.code != expected.code {
        mismatches.push(format!("code {} != {}", installed.code, expected.code));
    }
    if installed.name != expected.name {
        mismatches.push(format!("name {} != {}", installed.name, expected.name));
    }
    mismatches.sort();
    mismatches
}

/// One-line verdict: `1.4.2 (42): match` or `1.4.1 (41): 2 mismatch(es)`.
pub fn summary(installed: &Version, expected: &Version) -> String {
    let mismatches = compare(installed, expected);
    let verdict = if mismatches.is_empty() {
        "match".to_string()
    } else {
        format!("{} mismatch(es)", mismatches.len())
    };
    format!("{} ({}): {verdict}", installed.name, installed.code)
}

/// adb command that prints the installed package's version metadata.
pub fn inspect_command(serial: &str, package: &str) -> String {
    format!("adb -s {serial} shell dumpsys package {package}")
}

/// Ordering by version code: `newer`, `same` or `older` than expected.
pub fn upgrade_state(installed: &Version, expected: &Version) -> &'static str {
    match installed.code.cmp(&expected.code) {
        std::cmp::Ordering::Greater => "newer",
        std::cmp::Ordering::Equal => "same",
        std::cmp::Ordering::Less => "older",
    }
}

/// Parse installed metadata and compare it with a fixture in one step.
///
/// Returns the parsed version and its mismatch lines, or `None` when the
/// text carries no version code.
pub fn check(text: &str, expected: &Version) -> Option<(Version, Vec<String>)> {
    let installed = parse(text)?;
    let mismatches = compare(&installed, expected);
    Some((installed, mismatches))
}

/// Strip one matching pair of surrounding quotes, keeping everything else.
fn unquote(value: &str) -> &str {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' || first == b'\'') && first == last {
            // Quotes are ASCII, so trimming them cannot split a UTF-8 char.
            return &value[1..value.len() - 1];
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(code: u64, name: &str) -> Version {
        Version {
            code,
            name: name.to_string(),
        }
    }

    #[test]
    fn parses_gradle_key_value_order() {
        let parsed = parse("versionCode=42 minSdk=24 versionName=1.4.2").expect("code present");
        assert_eq!(parsed, version(42, "1.4.2"));
    }

    #[test]
    fn parses_space_separated_order_with_quotes() {
        let parsed = parse("versionName \"1.4.2\" versionCode 42").expect("code present");
        assert_eq!(parsed, version(42, "1.4.2"));
    }

    #[test]
    fn parse_returns_none_without_code() {
        assert_eq!(parse("versionName=1.4.2 minSdk=24"), None);
    }

    #[test]
    fn parses_empty_text_as_none() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("   "), None);
    }

    #[test]
    fn same_compares_code_and_name() {
        assert!(same(&version(42, "1.4.2"), &version(42, "1.4.2")));
        assert!(!same(&version(41, "1.4.2"), &version(42, "1.4.2")));
        assert!(!same(&version(42, "1.4.1"), &version(42, "1.4.2")));
    }

    #[test]
    fn compare_reports_code_only() {
        assert_eq!(
            compare(&version(41, "1.4.2"), &version(42, "1.4.2")),
            vec!["code 41 != 42".to_string()]
        );
    }

    #[test]
    fn compare_reports_name_only() {
        assert_eq!(
            compare(&version(42, "1.4.1"), &version(42, "1.4.2")),
            vec!["name 1.4.1 != 1.4.2".to_string()]
        );
    }

    #[test]
    fn compare_reports_both_sorted() {
        assert_eq!(
            compare(&version(41, "1.4.1"), &version(42, "1.4.2")),
            vec![
                "code 41 != 42".to_string(),
                "name 1.4.1 != 1.4.2".to_string()
            ]
        );
    }

    #[test]
    fn summary_reports_match() {
        assert_eq!(
            summary(&version(42, "1.4.2"), &version(42, "1.4.2")),
            "1.4.2 (42): match"
        );
    }

    #[test]
    fn inspect_command_names_device_and_package() {
        assert_eq!(
            inspect_command("emulator-5554", "com.app"),
            "adb -s emulator-5554 shell dumpsys package com.app"
        );
    }

    #[test]
    fn upgrade_state_orders_by_code() {
        assert_eq!(upgrade_state(&version(42, "x"), &version(41, "y")), "newer");
        assert_eq!(upgrade_state(&version(41, "x"), &version(41, "y")), "same");
        assert_eq!(upgrade_state(&version(40, "x"), &version(41, "y")), "older");
    }

    #[test]
    fn check_parses_and_compares_a_fixture() {
        let expected = version(42, "1.4.2");
        let (installed, mismatches) = check("versionCode=42 versionName=1.4.2", &expected).unwrap();
        assert_eq!(installed, expected);
        assert!(mismatches.is_empty());

        let (_, mismatches) = check("versionCode=41 versionName=1.4.1", &expected).unwrap();
        assert_eq!(
            mismatches,
            vec![
                "code 41 != 42".to_string(),
                "name 1.4.1 != 1.4.2".to_string()
            ]
        );
        assert_eq!(check("minSdk=24", &expected), None);
    }

    #[test]
    fn summary_reports_mismatch_count() {
        assert_eq!(
            summary(&version(41, "1.4.1"), &version(42, "1.4.2")),
            "1.4.1 (41): 2 mismatch(es)"
        );
        assert_eq!(
            summary(&version(41, "1.4.2"), &version(42, "1.4.2")),
            "1.4.2 (41): 1 mismatch(es)"
        );
    }
}
