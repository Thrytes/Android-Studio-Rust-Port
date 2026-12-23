//! Kotlin multiplatform expect/actual navigation.
//!
//! In KMP `commonMain` declares a contract with `expect` and every platform
//! source set fulfils it with `actual`. The IDE has to answer "which actual
//! belongs to this expect for the selected target?": the Android actual must
//! win over the iOS one even though both are indexed, and `commonMain` is the
//! fallback when a platform does not override the declaration.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/kmpexpect.rs`).

use std::collections::{BTreeSet, HashSet};

/// Declaration keywords that can carry an `expect`/`actual` modifier.
const DECLARATIONS: &[&str] = &["fun", "class", "val"];

/// Modifiers that may legally sit between the marker and the keyword.
const MODIFIERS: &[&str] = &[
    "public",
    "internal",
    "private",
    "protected",
    "open",
    "abstract",
    "sealed",
    "data",
    "annotation",
    "inline",
    "suspend",
    "operator",
    "infix",
    "tailrec",
    "external",
    "final",
];

/// Collect the names declared with `expect`, deduped and sorted.
///
/// Handles the three shapes KMP common code uses: `expect fun name()`,
/// `expect class Name` and `expect val name: Type`.
pub fn parse_expectations(text: &str) -> Vec<String> {
    let mut names = BTreeSet::new();
    for line in text.lines() {
        if is_comment(line) {
            continue;
        }
        let tokens = tokens(line);
        if let Some((keyword, index)) = declaration_at(&tokens, "expect") {
            if let Some(name) = declaration_name(&tokens, keyword, index) {
                names.insert(name);
            }
        }
    }
    names.into_iter().collect()
}

/// Find every `actual` declaration in `files` as `(target, name, path)`.
///
/// The target comes from the source-set folder in the path (`androidMain` ->
/// `android`, ...). The result is sorted by target, then name, then path, and
/// exact duplicates are dropped so one declaration is one navigation entry.
pub fn actuals(files: &[(String, &str)]) -> Vec<(String, String, String)> {
    let mut found = Vec::new();
    for (path, text) in files {
        let target = target_of(path);
        for line in text.lines() {
            if is_comment(line) {
                continue;
            }
            let tokens = tokens(line);
            let Some((keyword, index)) = declaration_at(&tokens, "actual") else {
                continue;
            };
            let Some(name) = declaration_name(&tokens, keyword, index) else {
                continue;
            };
            found.push((target.clone(), name, path.clone()));
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Pick the actual for `name` when navigating from `target`.
///
/// Exact target first, then `common` (compiled into every target), then the
/// first actual with the name so navigation still works for an unbuilt target.
pub fn choose<'a>(
    actuals_list: &'a [(String, String, String)],
    name: &str,
    target: &str,
) -> Option<&'a (String, String, String)> {
    if let Some(found) = actuals_list
        .iter()
        .find(|entry| entry.1 == name && entry.0 == target)
    {
        return Some(found);
    }
    if target != "common" {
        if let Some(found) = actuals_list
            .iter()
            .find(|entry| entry.1 == name && entry.0 == "common")
        {
            return Some(found);
        }
    }
    actuals_list.iter().find(|entry| entry.1 == name)
}

/// Unique target names present in `actuals_list`, sorted.
pub fn targets(actuals_list: &[(String, String, String)]) -> Vec<String> {
    actuals_list
        .iter()
        .map(|entry| entry.0.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Expected names that have no actual for `target` or `common`, in input order.
pub fn missing(
    expectations: &[String],
    actuals_list: &[(String, String, String)],
    target: &str,
) -> Vec<String> {
    // A `commonMain` actual satisfies every target, so both count as present.
    let available: HashSet<&str> = actuals_list
        .iter()
        .filter(|entry| entry.0 == target || entry.0 == "common")
        .map(|entry| entry.1.as_str())
        .collect();
    expectations
        .iter()
        .filter(|name| !available.contains(name.as_str()))
        .cloned()
        .collect()
}

/// One-line counts, e.g. `3 expect(s), 5 actual(s) on 3 target(s)`.
pub fn summary(expectations: &[String], actuals_list: &[(String, String, String)]) -> String {
    format!(
        "{} expect(s), {} actual(s) on {} target(s)",
        expectations.len(),
        actuals_list.len(),
        targets(actuals_list).len()
    )
}

/// Infer the KMP target from a source path.
///
/// The source-set folder is the target name with `Main` appended, so
/// `src/androidMain/kotlin/...` belongs to Android. Known folders get stable
/// short names; any other `<target>Main` folder keeps its own lowercase name.
/// A path without a source-set folder is labelled `unknown` rather than
/// dropped, so a declaration is never lost silently.
fn target_of(path: &str) -> String {
    // Windows callers mix separators; splitting on both keeps inference
    // independent of which one the path happens to use.
    for segment in path.split(['/', '\\']) {
        let lower = segment.to_ascii_lowercase();
        let target = match lower.as_str() {
            "androidmain" => Some("android".to_string()),
            "iosmain" => Some("ios".to_string()),
            "jvmmain" => Some("jvm".to_string()),
            "commonmain" => Some("common".to_string()),
            // The suffix is matched with its capital M so a package called
            // `domain` is not mistaken for target `do`.
            _ => segment
                .strip_suffix("Main")
                .filter(|prefix| !prefix.is_empty())
                .map(|prefix| prefix.to_ascii_lowercase()),
        };
        if let Some(target) = target {
            return target;
        }
    }
    "unknown".to_string()
}

/// Is `line` a comment (line or KDoc continuation)?
fn is_comment(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("//") || line.starts_with("/*") || line.starts_with('*')
}

/// Split a source line into coarse tokens; punctuation stays attached.
fn tokens(line: &str) -> Vec<&str> {
    line.split(|c: char| c.is_whitespace() || c == '{' || c == '}' || c == ';')
        .filter(|token| !token.is_empty())
        .collect()
}

/// Locate the declaration keyword following `marker` (`expect` or `actual`).
fn declaration_at<'a>(tokens: &[&'a str], marker: &str) -> Option<(&'a str, usize)> {
    let start = tokens.iter().position(|token| *token == marker)?;
    for (index, token) in tokens.iter().enumerate().skip(start + 1) {
        if DECLARATIONS.contains(token) {
            return Some((*token, index));
        }
        // Annotations and modifiers may sit in between; anything else means
        // this is not a declaration line.
        if !MODIFIERS.contains(token) && !token.starts_with('@') {
            return None;
        }
    }
    None
}

/// Extract the declared name of the declaration at `index`.
fn declaration_name(tokens: &[&str], keyword: &str, index: usize) -> Option<String> {
    let rest = &tokens[index + 1..];
    match keyword {
        "fun" => fun_name(rest),
        "class" | "val" => identifier(rest.first()?),
        _ => None,
    }
}

/// Name of a function declaration, handling generics and extension receivers.
fn fun_name(rest: &[&str]) -> Option<String> {
    let signature = rest.join(" ");
    let head = signature.split('(').next()?.trim();
    // Drop a leading generic parameter list: `fun <T> foo` declares `foo`.
    let head = match head.rfind('>') {
        Some(end) if head.starts_with('<') => head[end + 1..].trim(),
        _ => head,
    };
    // For `List<T>.firstOrNull` the declared name is the last dotted segment.
    let name = head.rsplit('.').next()?.trim().trim_matches('`');
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Leading identifier of a token, ignoring generic arguments and types.
fn identifier(token: &str) -> Option<String> {
    let name: String = token
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '`')
        .collect();
    let name = name.trim_matches('`');
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(target: &str, name: &str, path: &str) -> (String, String, String) {
        (target.to_string(), name.to_string(), path.to_string())
    }

    #[test]
    fn parses_all_expect_shapes() {
        let text = "\
expect fun platformName(): String
expect class Engine
expect val version: Int
fun ordinary() {}
";
        assert_eq!(
            parse_expectations(text),
            vec!["Engine", "platformName", "version"]
        );
    }

    #[test]
    fn dedupes_and_sorts_expectations() {
        let text = "\
expect val z: Int
expect fun a()
expect val z: Int
// expect fun commented()
";
        assert_eq!(parse_expectations(text), vec!["a", "z"]);
    }

    #[test]
    fn infers_target_from_source_set_path() {
        let files = vec![
            (
                "src/androidMain/kotlin/Platform.kt".to_string(),
                "actual fun platformName(): String = \"Android\"",
            ),
            (
                "src/iosMain/kotlin/Platform.kt".to_string(),
                "actual fun platformName(): String = \"iOS\"",
            ),
            (
                "src/jvmMain/kotlin/Platform.kt".to_string(),
                "actual fun platformName(): String = \"JVM\"",
            ),
            (
                "src/commonMain/kotlin/Platform.kt".to_string(),
                "actual fun shared(): Int = 1",
            ),
        ];
        let found = actuals(&files);
        assert_eq!(found.len(), 4);
        assert_eq!(
            found[0],
            entry(
                "android",
                "platformName",
                "src/androidMain/kotlin/Platform.kt"
            )
        );
        assert_eq!(
            found[1],
            entry("common", "shared", "src/commonMain/kotlin/Platform.kt")
        );
        assert_eq!(
            found[2],
            entry("ios", "platformName", "src/iosMain/kotlin/Platform.kt")
        );
        assert_eq!(
            found[3],
            entry("jvm", "platformName", "src/jvmMain/kotlin/Platform.kt")
        );
    }

    #[test]
    fn infers_target_from_windows_path() {
        let files = vec![(
            r"app\src\androidMain\kotlin\Platform.kt".to_string(),
            "actual fun platformName() = 1",
        )];
        assert_eq!(
            actuals(&files),
            vec![entry(
                "android",
                "platformName",
                r"app\src\androidMain\kotlin\Platform.kt"
            )]
        );
    }

    fn sample() -> Vec<(String, String, String)> {
        vec![
            entry("android", "platformName", "a.kt"),
            entry("common", "platformName", "c.kt"),
            entry("ios", "platformName", "i.kt"),
        ]
    }

    #[test]
    fn choose_prefers_exact_target() {
        let list = sample();
        assert_eq!(choose(&list, "platformName", "ios").unwrap().0, "ios");
        assert_eq!(
            choose(&list, "platformName", "android").unwrap().0,
            "android"
        );
    }

    #[test]
    fn choose_falls_back_to_common() {
        let list = vec![
            entry("android", "other", "a.kt"),
            entry("common", "platformName", "c.kt"),
        ];
        assert_eq!(choose(&list, "platformName", "jvm").unwrap().0, "common");
    }

    #[test]
    fn choose_falls_back_to_any_actual() {
        let list = vec![
            entry("ios", "platformName", "i.kt"),
            entry("android", "other", "a.kt"),
        ];
        assert_eq!(choose(&list, "platformName", "android").unwrap().0, "ios");
        assert!(choose(&list, "absent", "android").is_none());
    }

    #[test]
    fn lists_unique_targets_sorted() {
        let list = vec![
            entry("ios", "a", "1.kt"),
            entry("android", "b", "2.kt"),
            entry("ios", "c", "3.kt"),
        ];
        assert_eq!(targets(&list), vec!["android", "ios"]);
    }

    #[test]
    fn reports_missing_for_target_or_common() {
        let expectations = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let list = vec![
            entry("android", "a", "1.kt"),
            entry("common", "b", "2.kt"),
            entry("ios", "c", "3.kt"),
        ];
        assert_eq!(missing(&expectations, &list, "android"), vec!["c"]);
        assert_eq!(missing(&expectations, &list, "ios"), vec!["a"]);
        assert_eq!(missing(&expectations, &list, "jvm"), vec!["a", "c"]);
    }

    #[test]
    fn summarizes_counts() {
        let expectations = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let list = vec![
            entry("android", "a", "1.kt"),
            entry("android", "b", "2.kt"),
            entry("common", "c", "3.kt"),
            entry("ios", "a", "4.kt"),
            entry("ios", "c", "5.kt"),
        ];
        assert_eq!(
            summary(&expectations, &list),
            "3 expect(s), 5 actual(s) on 3 target(s)"
        );
    }

    #[test]
    fn handles_empty_input() {
        assert!(parse_expectations("").is_empty());
        assert!(actuals(&[]).is_empty());
        assert!(targets(&[]).is_empty());
        assert!(missing(&[], &[], "android").is_empty());
        assert!(choose(&[], "anything", "android").is_none());
        assert_eq!(summary(&[], &[]), "0 expect(s), 0 actual(s) on 0 target(s)");
    }
}
