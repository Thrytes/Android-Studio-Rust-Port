//! Dynamic delivery conditions declared by a feature module.
//!
//! A conditional feature only reaches a device that satisfies every declared
//! condition. The text accepted here is the compact form an IDE or a build log
//! shows (`:feature-a on-demand country=US, minSdk=26`) and the block form
//! (`dist { conditions { country = "US"; minSdk = 26 } }`) that mirrors the
//! manifest structure. Parsing stays line-oriented and tolerant so a partly
//! written file still yields the conditions that are readable.

use std::collections::{BTreeMap, BTreeSet};

/// Parse features and their conditions from delivery configuration text.
///
/// Feature names lose the leading `:`. Conditions are normalized to
/// `key=value`, deduplicated, and sorted; features are sorted and merged by
/// name. A feature with no conditions is still returned, because it is the
/// unconditional case the summary reports.
pub fn parse(text: &str) -> Vec<(String, Vec<String>)> {
    let mut features: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut in_conditions = false;
    let mut depth = 0usize;
    let mut block = String::new();

    for raw in text.lines() {
        let line = raw.trim();

        if !in_conditions {
            if let Some(rest) = line.strip_prefix(':') {
                let Some((name, tail)) = feature_head(rest) else {
                    continue;
                };
                features.entry(name.clone()).or_default();
                for condition in parse_conditions(tail) {
                    features.entry(name.clone()).or_default().insert(condition);
                }
                current = Some(name);

                // The block may start on the feature line itself:
                // `:feature-a dist { conditions { ... } }`.
                if let Some(open) = conditions_open(tail) {
                    in_conditions = true;
                    depth = 1;
                    block.clear();
                    collect_block(&tail[open + 1..], &mut depth, &mut block);
                    if depth == 0 {
                        flush_block(&mut features, current.as_deref(), &mut block);
                        in_conditions = false;
                    }
                }
                continue;
            }

            if current.is_some() {
                if let Some(open) = conditions_open(line) {
                    in_conditions = true;
                    depth = 1;
                    block.clear();
                    collect_block(&line[open + 1..], &mut depth, &mut block);
                    if depth == 0 {
                        flush_block(&mut features, current.as_deref(), &mut block);
                        in_conditions = false;
                    }
                }
            }
            continue;
        }

        // `lines()` drops the newline, so put a separator back before the next
        // fragment; otherwise two adjacent `key=value` pairs would run together.
        block.push('\n');
        collect_block(line, &mut depth, &mut block);
        if depth == 0 {
            flush_block(&mut features, current.as_deref(), &mut block);
            in_conditions = false;
        }
    }

    features
        .into_iter()
        .map(|(name, conditions)| (name, conditions.into_iter().collect()))
        .collect()
}

/// Whether every condition is satisfied by the device attributes.
///
/// `country` is compared case-insensitively, `minSdk` must not exceed the
/// device `sdk`, and `deviceFeature` must occur in the comma-separated device
/// `features` list. Unknown keys place no restriction on the device, which
/// keeps newer condition types from hiding an otherwise installable feature.
pub fn matches(conditions: &[String], device: &[(String, String)]) -> bool {
    conditions.iter().all(|condition| {
        let Some((key, value)) = condition.split_once('=') else {
            return true;
        };
        let key = key.trim();
        let value = value.trim();

        if key.eq_ignore_ascii_case("country") {
            return device_value(device, "country")
                .is_some_and(|country| country.eq_ignore_ascii_case(value));
        }
        if key.eq_ignore_ascii_case("minSdk") {
            let Ok(minimum) = value.parse::<u32>() else {
                return false;
            };
            return device_value(device, "sdk")
                .and_then(|sdk| sdk.trim().parse::<u32>().ok())
                .is_some_and(|sdk| sdk >= minimum);
        }
        if key.eq_ignore_ascii_case("deviceFeature") {
            return device_value(device, "features").is_some_and(|features| {
                features
                    .split(',')
                    .any(|feature| feature.trim() == value)
            });
        }
        true
    })
}

/// Human-readable condition text such as `US, API 26+`.
///
/// Country and SDK get their familiar wording; every other condition keeps
/// its `key=value` form so a new condition type stays visible instead of being
/// silently dropped from the UI.
pub fn display(conditions: &[String]) -> String {
    let mut country: Option<&str> = None;
    let mut minimum: Option<&str> = None;
    let mut other = Vec::new();

    for condition in conditions {
        let Some((key, value)) = condition.split_once('=') else {
            other.push(condition.clone());
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key.eq_ignore_ascii_case("country") {
            country = Some(value);
        } else if key.eq_ignore_ascii_case("minSdk") {
            minimum = Some(value);
        } else {
            other.push(format!("{key}={value}"));
        }
    }

    let mut parts = Vec::new();
    if let Some(country) = country {
        parts.push(country.to_string());
    }
    if let Some(minimum) = minimum {
        parts.push(format!("API {minimum}+"));
    }
    parts.extend(other);
    parts.join(", ")
}

/// One-line count of conditional and unconditional features.
pub fn summary(entries: &[(String, Vec<String>)]) -> String {
    let conditional = entries
        .iter()
        .filter(|(_, conditions)| !conditions.is_empty())
        .count();
    let unconditional = entries.len() - conditional;
    format!(
        "{} feature(s): {} conditional, {} unconditional",
        entries.len(),
        conditional,
        unconditional
    )
}

/// Split `feature-a ...` into its name and the remainder of the line.
fn feature_head(rest: &str) -> Option<(String, &str)> {
    let rest = rest.trim_start();
    let end = rest
        .find(|ch: char| ch.is_whitespace() || ch == '{')
        .unwrap_or(rest.len());
    let name = rest[..end].trim_matches('"');
    if name.is_empty() {
        return None;
    }
    Some((name.to_string(), &rest[end..]))
}

/// Find the opening brace of a `conditions { ... }` block.
fn conditions_open(line: &str) -> Option<usize> {
    let lower = line.to_ascii_lowercase();
    let word = "conditions";
    let mut search = 0;

    while let Some(offset) = lower[search..].find(word) {
        let start = search + offset;
        let end = start + word.len();
        let before_ok = start == 0
            || !lower.as_bytes()[start - 1].is_ascii_alphanumeric()
                && lower.as_bytes()[start - 1] != b'_';
        let after_ok = end == lower.len()
            || !lower.as_bytes()[end].is_ascii_alphanumeric() && lower.as_bytes()[end] != b'_';

        if before_ok && after_ok {
            let mut open = end;
            while open < lower.len() && lower.as_bytes()[open].is_ascii_whitespace() {
                open += 1;
            }
            if lower.as_bytes().get(open) == Some(&b'{') {
                return Some(open);
            }
        }
        search = end;
    }
    None
}

/// Copy text inside a braced block until the matching closing brace.
fn collect_block(text: &str, depth: &mut usize, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '{' => *depth += 1,
            '}' => {
                if *depth == 0 {
                    return;
                }
                *depth -= 1;
                if *depth == 0 {
                    return;
                }
            }
            _ if *depth > 0 => out.push(ch),
            _ => {}
        }
    }
}

/// Merge a completed conditions block into its feature.
fn flush_block(
    features: &mut BTreeMap<String, BTreeSet<String>>,
    current: Option<&str>,
    block: &mut String,
) {
    if let Some(name) = current {
        let entry = features.entry(name.to_string()).or_default();
        for condition in parse_conditions(block) {
            entry.insert(condition);
        }
    }
    block.clear();
}

/// Extract normalized `key=value` pairs from inline or block condition text.
///
/// Separators may be commas, semicolons, or line breaks, and whitespace around
/// `=` is accepted. Quoted values are read as a whole, so a comma inside
/// `country = "US,CA"` does not split the pair.
fn parse_conditions(text: &str) -> Vec<String> {
    let mut conditions = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0;

    while index < bytes.len() {
        while index < bytes.len()
            && (bytes[index].is_ascii_whitespace()
                || matches!(bytes[index], b',' | b';' | b'{' | b'}'))
        {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }

        let key_start = index;
        while index < bytes.len()
            && !matches!(
                bytes[index],
                b'=' | b',' | b';' | b'{' | b'}'
            )
            && !bytes[index].is_ascii_whitespace()
        {
            index += 1;
        }
        let key = text[key_start..index].trim();

        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'=' {
            // Not a pair (for example the `on-demand` delivery mode); leave the
            // next token for the outer loop instead of swallowing the line.
            continue;
        }

        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }

        let value = if index < bytes.len() && matches!(bytes[index], b'"' | b'\'') {
            let quote = bytes[index];
            index += 1;
            let value_start = index;
            let mut value_end = index;
            while index < bytes.len() {
                if bytes[index] == b'\\' && index + 1 < bytes.len() {
                    index += 2;
                    continue;
                }
                if bytes[index] == quote {
                    value_end = index;
                    index += 1;
                    break;
                }
                index += 1;
                value_end = index;
            }
            text[value_start..value_end].trim().to_string()
        } else {
            let value_start = index;
            while index < bytes.len()
                && !matches!(bytes[index], b',' | b';' | b'\n' | b'\r' | b' ' | b'\t')
            {
                index += 1;
            }
            text[value_start..index].trim().to_string()
        };

        if !key.is_empty() {
            conditions.push(format!("{key}={value}"));
        }
    }

    conditions
}

/// Look up a device attribute, ignoring key case.
fn device_value<'a>(device: &'a [(String, String)], key: &str) -> Option<&'a str> {
    device
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    #[test]
    fn parses_one_inline_feature() {
        let parsed = parse(":feature-a on-demand country=US, minSdk=26");
        assert_eq!(
            parsed,
            vec![(
                "feature-a".to_string(),
                vec!["country=US".to_string(), "minSdk=26".to_string()]
            )]
        );
    }

    #[test]
    fn parses_block_form() {
        let text = "\
:feature-a
dist {
    conditions {
        country = \"US\";
        minSdk = 26
    }
}
";
        assert_eq!(
            parse(text),
            vec![(
                "feature-a".to_string(),
                vec!["country=US".to_string(), "minSdk=26".to_string()]
            )]
        );
    }

    #[test]
    fn sorts_features_and_conditions() {
        let parsed = parse(":feature-b minSdk=26, country=US\n:feature-a\n");
        assert_eq!(
            parsed,
            vec![
                ("feature-a".to_string(), vec![]),
                (
                    "feature-b".to_string(),
                    vec!["country=US".to_string(), "minSdk=26".to_string()]
                ),
            ]
        );
    }

    #[test]
    fn deduplicates_features_and_conditions() {
        let parsed = parse(
            ":feature-a country=US\n:feature-a country=US, minSdk=26\n:feature-a minSdk=26\n",
        );
        assert_eq!(
            parsed,
            vec![(
                "feature-a".to_string(),
                vec!["country=US".to_string(), "minSdk=26".to_string()]
            )]
        );
    }

    #[test]
    fn matches_country_case_insensitively() {
        let device = vec![pair("country", "US")];
        assert!(matches(&["country=us".to_string()], &device));
        assert!(!matches(&["country=CA".to_string()], &device));
        assert!(!matches(&["country=US".to_string()], &[]));
    }

    #[test]
    fn matches_min_sdk() {
        let device = vec![pair("sdk", "33")];
        assert!(matches(&["minSdk=26".to_string()], &device));
        assert!(matches(&["minSdk=33".to_string()], &device));
        assert!(!matches(&["minSdk=34".to_string()], &device));
        assert!(!matches(&["minSdk=26".to_string()], &[]));
    }

    #[test]
    fn matches_device_feature() {
        let device = vec![pair("features", "camera, nfc")];
        assert!(matches(&["deviceFeature=nfc".to_string()], &device));
        assert!(!matches(&["deviceFeature=bluetooth".to_string()], &device));
    }

    #[test]
    fn unknown_conditions_are_ignored() {
        let device = vec![pair("country", "US")];
        assert!(matches(
            &["country=US".to_string(), "futureCondition=x".to_string()],
            &device
        ));
    }

    #[test]
    fn displays_country_and_sdk() {
        let conditions = vec![
            "country=US".to_string(),
            "minSdk=26".to_string(),
            "deviceFeature=camera".to_string(),
        ];
        assert_eq!(display(&conditions), "US, API 26+, deviceFeature=camera");
    }

    #[test]
    fn summarizes_conditional_and_unconditional_features() {
        let entries = vec![
            ("feature-a".to_string(), vec![]),
            ("feature-b".to_string(), vec!["country=US".to_string()]),
        ];
        assert_eq!(
            summary(&entries),
            "2 feature(s): 1 conditional, 1 unconditional"
        );
    }

    #[test]
    fn handles_empty_input() {
        assert_eq!(parse(""), Vec::<(String, Vec<String>)>::new());
        assert!(matches(&[], &[]));
        assert_eq!(display(&[]), "");
        assert_eq!(summary(&[]), "0 feature(s): 0 conditional, 0 unconditional");
    }
}
