//! Packaged ABI inspection for the APK Analyzer.
//!
//! An APK stores native libraries under `lib/<abi>/...`, so the set of
//! packaged ABIs is exactly the set of directory names below `lib/`. Gradle
//! `abiFilters` declares which ABIs the build intends to package; comparing
//! the two flags a fixture whose APK is missing an ABI it promised.

/// ABI directory names from `lib/<abi>/...` entries, unique and sorted.
///
/// `text` is an APK entry listing, one path per line. Entries outside `lib/`
/// are ignored, and repeats collapse because a directory is either present
/// or not.
pub fn parse(text: &str) -> Vec<String> {
    let mut abis = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("lib/") else {
            continue;
        };
        let mut parts = rest.split('/');
        let Some(abi) = parts.next() else {
            continue;
        };
        // Require a segment after the ABI so a stray `lib/arm64-v8a` file is
        // not mistaken for a library directory.
        if abi.is_empty() || parts.next().is_none() {
            continue;
        }
        abis.push(abi.to_string());
    }

    abis.sort();
    abis.dedup();
    abis
}

/// ABI names declared by Gradle `abiFilters`, unique and sorted.
///
/// Handles both `abiFilters "arm64-v8a", "x86_64"` and
/// `abiFilters += listOf(...)`, including a `listOf` spanning several lines.
pub fn expected(text: &str) -> Vec<String> {
    let mut filters = Vec::new();
    let mut lines = text.lines();

    while let Some(line) = lines.next() {
        // Comments often mention abiFilters without configuring it.
        let line = line.split("//").next().unwrap_or(line);
        let Some(index) = line.find("abiFilters") else {
            continue;
        };
        let mut rest = line[index + "abiFilters".len()..].to_string();

        // A multi-line `listOf(` block is only complete once its parentheses
        // balance, otherwise later filter names would be dropped.
        while paren_depth(&rest) > 0 {
            let Some(next) = lines.next() else {
                break;
            };
            let next = next.split("//").next().unwrap_or(next);
            rest.push('\n');
            rest.push_str(next);
        }

        // Stop at the end of the block/argument list so unrelated quoted
        // strings later on the line stay out of the result.
        let rest = rest.split(['}', ')']).next().unwrap_or(rest.as_str());
        filters.extend(quoted_strings(rest));
    }

    filters.sort();
    filters.dedup();
    filters
}

/// ABIs that were expected but are not packaged, sorted.
pub fn missing(packaged: &[String], expected: &[String]) -> Vec<String> {
    let mut missing: Vec<String> = expected
        .iter()
        .filter(|abi| !packaged.iter().any(|entry| entry == *abi))
        .cloned()
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

/// Warning for the first missing ABI, or `None` when the APK is complete.
pub fn flag(packaged: &[String], expected: &[String]) -> Option<String> {
    missing(packaged, expected)
        .first()
        .map(|abi| format!("missing {abi}"))
}

/// One-line label, e.g. `2 ABI(s): arm64-v8a, x86_64`.
pub fn summary(packaged: &[String]) -> String {
    if packaged.is_empty() {
        // No trailing colon when there is nothing to list.
        return "0 ABI(s)".to_string();
    }
    format!("{} ABI(s): {}", packaged.len(), packaged.join(", "))
}

/// Net count of unclosed `(` in `text`, used to detect a continued block.
fn paren_depth(text: &str) -> i32 {
    text.chars().fold(0, |depth, ch| match ch {
        '(' => depth + 1,
        ')' => depth - 1,
        _ => depth,
    })
}

/// All quoted strings in `text`, in order.
fn quoted_strings(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut chars = text.chars();

    while let Some(ch) = chars.next() {
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let value: String = chars.by_ref().take_while(|next| *next != quote).collect();
            if !value.is_empty() {
                values.push(value);
            }
        }
    }

    values
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abis(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parse_reads_two_abis_unique_sorted() {
        let text = "lib/x86_64/libb.so\nlib/arm64-v8a/liba.so\nlib/x86_64/libc.so\n";
        assert_eq!(parse(text), abis(&["arm64-v8a", "x86_64"]));
    }

    #[test]
    fn parse_ignores_other_entries() {
        let text = "META-INF/MANIFEST.MF\nres/drawable/icon.png\nclasses.dex\n\
                    lib/arm64-v8a/\nlib/arm64-v8a/libnative.so\nlibs/x86_64/libother.so\n";
        assert_eq!(parse(text), abis(&["arm64-v8a"]));
    }

    #[test]
    fn expected_reads_filters() {
        let text = "android {\n    defaultConfig {\n        ndk {\n            \
                    abiFilters \"x86_64\", \"arm64-v8a\"\n        }\n    }\n}\n";
        assert_eq!(expected(text), abis(&["arm64-v8a", "x86_64"]));
    }

    #[test]
    fn expected_merges_multiple_filter_lists() {
        let text = "abiFilters += listOf(\"armeabi-v7a\")\n\
                    abiFilters += listOf(\n    \"x86_64\",\n    \"arm64-v8a\"\n)\n";
        assert_eq!(
            expected(text),
            abis(&["arm64-v8a", "armeabi-v7a", "x86_64"])
        );
    }

    #[test]
    fn missing_lists_expected_but_not_packaged() {
        let packaged = abis(&["arm64-v8a"]);
        let wanted = abis(&["x86_64", "arm64-v8a", "armeabi-v7a"]);
        assert_eq!(
            missing(&packaged, &wanted),
            abis(&["armeabi-v7a", "x86_64"])
        );
    }

    #[test]
    fn flag_reports_first_missing_or_none() {
        let complete = abis(&["arm64-v8a", "x86_64"]);
        assert_eq!(
            flag(&abis(&["arm64-v8a"]), &complete),
            Some("missing x86_64".to_string())
        );
        assert_eq!(flag(&complete, &complete), None);
    }

    #[test]
    fn summary_counts_and_lists() {
        assert_eq!(
            summary(&abis(&["arm64-v8a", "x86_64"])),
            "2 ABI(s): arm64-v8a, x86_64"
        );
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(parse("").is_empty());
        assert!(expected("").is_empty());
        assert!(missing(&[], &[]).is_empty());
        assert_eq!(flag(&[], &[]), None);
        assert_eq!(summary(&[]), "0 ABI(s)");
    }
}
