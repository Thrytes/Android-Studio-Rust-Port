//! Robolectric host test support: read `@Config` annotations and expand one
//! Android behavior test across several SDK levels.
//!
//! Robolectric runs the Android framework on the JVM, so the same test class
//! can be executed once per configured SDK level without a device. These
//! helpers parse the annotation text, build the test/level matrix and render
//! the Gradle invocation.

/// SDK levels listed by an `sdk = [...]` (or `sdk = 28`) entry.
///
/// The surrounding `@Config(...)` wrapper is optional because annotations are
/// often read out of a larger source snippet. The result is sorted and
/// deduplicated so callers get a stable order.
pub fn sdk_levels(text: &str) -> Vec<u32> {
    let mut levels = sdk_values(text).unwrap_or_default();
    levels.sort_unstable();
    levels.dedup();
    levels
}

/// Key/value pairs inside the first `Config(...)`, sorted by key then value.
///
/// Values are kept verbatim (arrays, quoted strings, class literals) because
/// different callers care about different keys.
pub fn parse_config(text: &str) -> Vec<(String, String)> {
    let Some(body) = config_body(text) else {
        return Vec::new();
    };
    let mut pairs: Vec<(String, String)> = split_top_level(body)
        .into_iter()
        .filter_map(|entry| {
            let (key, value) = entry.split_once('=')?;
            let key = key.trim();
            // A trailing comma or a bare flag leaves an empty entry behind.
            if key.is_empty() {
                return None;
            }
            Some((key.to_string(), value.trim().to_string()))
        })
        .collect();
    pairs.sort();
    pairs
}

/// Every (test, level) pair, test-major so one test's levels stay together.
pub fn matrix(tests: &[String], levels: &[u32]) -> Vec<(String, u32)> {
    let mut pairs = Vec::with_capacity(tests.len() * levels.len());
    for test in tests {
        for &level in levels {
            pairs.push((test.clone(), level));
        }
    }
    pairs
}

/// Gradle command that runs one host test at one SDK level.
pub fn command(test: &str, level: u32) -> String {
    format!(":app:testDebugUnitTest --tests {test} -Drobolectric.enabledSdks={level}")
}

/// Whether `path` belongs to a host (unit) test source set.
///
/// Instrumented tests live under an `androidTest` directory and need a device
/// or emulator, so anything below that source set is not a host test. Both
/// slash styles are accepted because paths arrive from Windows and Gradle.
pub fn is_host_test(path: &str) -> bool {
    !path
        .split(['/', '\\'])
        .any(|segment| segment.eq_ignore_ascii_case("androidTest"))
}

/// Human-readable line describing the configured SDK levels.
pub fn summary(levels: &[u32]) -> String {
    if levels.is_empty() {
        return "0 SDK level(s):".to_string();
    }
    let list = levels
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} SDK level(s): {list}", levels.len())
}

/// Numeric values assigned to `sdk` anywhere in `text`, in source order.
///
/// Scanning instead of requiring a full `Config(...)` keeps the parser usable
/// on partial snippets such as `sdk=[28, 34]`.
fn sdk_values(text: &str) -> Option<Vec<u32>> {
    let mut rest = text;
    while let Some(index) = rest.find("sdk") {
        let (before, after_key) = rest.split_at(index);
        let after_key = &after_key["sdk".len()..];
        // Reject identifiers that merely contain "sdk", e.g. enabledSdks.
        let starts_word = before.chars().next_back().is_none_or(|c| !is_ident(c));
        let ends_word = after_key.chars().next().is_none_or(|c| !is_ident(c));
        if starts_word && ends_word {
            if let Some(value) = assignment_value(after_key) {
                return Some(numbers(value));
            }
        }
        rest = after_key;
    }
    None
}

/// Value right of the next `=`, stopping at the end of a `[...]` array or at
/// the next separator for scalar values.
fn assignment_value(text: &str) -> Option<&str> {
    let text = text.trim_start().strip_prefix('=')?.trim_start();
    // Array values contain commas, so only the closing bracket ends them.
    if let Some(inner) = text.strip_prefix('[') {
        let end = inner.find(']')?;
        return Some(&inner[..end]);
    }
    let end = text.find([',', ')', '\n']).unwrap_or(text.len());
    Some(text[..end].trim())
}

/// Every unsigned integer in `text`, ignoring all non-digit separators.
fn numbers(text: &str) -> Vec<u32> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

/// Text inside the first `Config(...)` call, or `None` when absent.
fn config_body(text: &str) -> Option<&str> {
    let start = text.find("Config(")? + "Config(".len();
    let rest = &text[start..];
    // Parentheses inside values (e.g. nested annotations) must not close the
    // outer call early, so track depth instead of taking the first `)`.
    let mut depth = 1usize;
    for (offset, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&rest[..offset]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split on commas that are not nested in brackets, braces, parentheses or
/// string literals.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    for (index, ch) in text.char_indices() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '[' | '{' | '(' => depth += 1,
            ']' | '}' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Java identifier characters, used to keep `sdk` from matching inside a
/// longer name such as `enabledSdks`.
fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sdk_levels_from_config() {
        assert_eq!(sdk_levels("@Config(sdk = [28, 34])"), vec![28, 34]);
        assert_eq!(sdk_levels("sdk=[34, 28, 28]"), vec![28, 34]);
        assert_eq!(sdk_levels("@Config(sdk = 34)"), vec![34]);
        assert_eq!(
            sdk_levels("@Config(manifest = \"AndroidManifest.xml\")"),
            Vec::<u32>::new()
        );
    }

    #[test]
    fn parses_config_pairs_sorted() {
        let pairs = parse_config("@Config(sdk = [28, 34], manifest = \"AndroidManifest.xml\")");
        assert_eq!(
            pairs,
            vec![
                (
                    "manifest".to_string(),
                    "\"AndroidManifest.xml\"".to_string()
                ),
                ("sdk".to_string(), "[28, 34]".to_string()),
            ]
        );
    }

    #[test]
    fn builds_matrix_test_major() {
        let tests = vec!["com.example.A".to_string(), "com.example.B".to_string()];
        assert_eq!(
            matrix(&tests, &[28, 34]),
            vec![
                ("com.example.A".to_string(), 28),
                ("com.example.A".to_string(), 34),
                ("com.example.B".to_string(), 28),
                ("com.example.B".to_string(), 34),
            ]
        );
    }

    #[test]
    fn renders_gradle_command() {
        assert_eq!(
            command("com.example.FooTest", 34),
            ":app:testDebugUnitTest --tests com.example.FooTest -Drobolectric.enabledSdks=34"
        );
    }

    #[test]
    fn distinguishes_host_and_instrumented_tests() {
        assert!(is_host_test("app/src/test/java/com/example/FooTest.kt"));
        assert!(is_host_test(
            "app\\src\\test\\java\\com\\example\\FooTest.kt"
        ));
        assert!(!is_host_test(
            "app/src/androidTest/java/com/example/FooTest.kt"
        ));
        assert!(!is_host_test(
            "app\\src\\androidTest\\java\\com\\example\\FooTest.kt"
        ));
    }

    #[test]
    fn summarizes_levels() {
        assert_eq!(summary(&[28, 34]), "2 SDK level(s): 28, 34");
        assert_eq!(summary(&[]), "0 SDK level(s):");
    }

    #[test]
    fn handles_empty_config() {
        assert_eq!(parse_config(""), Vec::new());
        assert_eq!(parse_config("@Config()"), Vec::new());
    }
}
