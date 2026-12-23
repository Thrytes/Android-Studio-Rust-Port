//! Display labels for Compose preview cards (catalog item RS-152).
//!
//! Android Studio titles a preview card with the `name = "..."` argument of
//! `@Preview` when it is declared, and with the function name otherwise. This
//! module turns the raw annotation pieces into that label, plus the small
//! helpers a preview grid needs to keep labels unique and ordered.
//!
//! Everything is std-only and self-contained: the module is also compiled on
//! its own as a crate root, so it never reaches into the rest of the crate.

use std::collections::HashMap;

/// The display name for one preview.
///
/// A declared `name` parameter wins, then the annotation itself without its
/// `@` (`@Preview` -> `Preview`), and the function name is the last fallback.
pub fn display_name(annotation: &str, params: &[(String, String)], function: &str) -> String {
    if let Some(name) = param_value(params, "name") {
        return name;
    }
    let annotation = annotation_name(annotation);
    if !annotation.is_empty() {
        return annotation.to_string();
    }
    function.to_string()
}

/// The label of a preview card: `Dark card (MainScreen)` when `name` is
/// declared, else just the function name.
pub fn card_label(function: &str, annotation: &str, params: &[(String, String)]) -> String {
    // Only `name = ...` is a declared card label. The annotation type
    // (`Preview`) is not a display name, so it is used only when there is no
    // function name to anchor the card to.
    let name = param_value(params, "name");
    let fallback = if function.is_empty() {
        annotation_name(annotation)
    } else {
        function
    };
    match name {
        Some(name) if !fallback.is_empty() => format!("{name} ({fallback})"),
        Some(name) => name,
        None => fallback.to_string(),
    }
}

/// Make labels unique by numbering repeats: `Card`, `Card #2`, `Card #3`.
pub fn unique(labels: &[String]) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    labels
        .iter()
        .map(|label| {
            let count = counts.entry(label.as_str()).or_insert(0);
            *count += 1;
            if *count == 1 {
                label.clone()
            } else {
                format!("{label} #{count}")
            }
        })
        .collect()
}

/// Clean a label for display: trim, collapse whitespace and drop characters
/// that are not alphanumeric, space, dash, underscore or parentheses.
pub fn sanitize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_whitespace() {
            // Collapse runs of whitespace into one space; trim handles the ends.
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else if ch.is_alphanumeric() || matches!(ch, '-' | '_' | '(' | ')') {
            out.push(ch);
        }
    }
    out.trim().to_string()
}

/// Stable ordering key for labels: case-folded so `Card` and `card` sort together.
pub fn sort_key(label: &str) -> String {
    label.to_lowercase()
}

/// The annotation without its leading `@`, e.g. `@Preview` -> `Preview`.
fn annotation_name(annotation: &str) -> &str {
    let annotation = annotation.trim();
    annotation.strip_prefix('@').unwrap_or(annotation).trim()
}

/// The first non-empty value for `key`, with surrounding quotes removed.
///
/// Values arrive raw from the annotation parser (quotes included), so the Kotlin
/// string literal has to be unquoted here rather than at every call site.
fn param_value(params: &[(String, String)], key: &str) -> Option<String> {
    params
        .iter()
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| unquote(value))
        .filter(|value| !value.is_empty())
}

/// Strip one matching pair of surrounding quotes, keeping the inner text.
fn unquote(value: &str) -> String {
    let value = value.trim();
    let first = value.chars().next();
    let last = value.chars().last();
    match (first, last) {
        // Quotes are ASCII, so slicing after the first and before the last
        // byte is always on a char boundary.
        (Some(first), Some(last))
            if first == last && (first == '"' || first == '\'') && value.len() >= 2 =>
        {
            value[1..value.len() - 1].trim().to_string()
        }
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn name_param_wins_over_annotation_and_function() {
        assert_eq!(
            display_name(
                "@Preview",
                &params(&[("name", "\"Dark card\"")]),
                "MainScreen"
            ),
            "Dark card"
        );
    }

    #[test]
    fn quotes_are_stripped_from_the_name() {
        assert_eq!(
            display_name("", &params(&[("name", "\"Dark card\"")]), "MainScreen"),
            "Dark card"
        );
        assert_eq!(
            display_name("", &params(&[("name", "'Dark card'")]), "MainScreen"),
            "Dark card"
        );
        assert_eq!(
            display_name("", &params(&[("name", "  \"Dark card\"  ")]), "MainScreen"),
            "Dark card"
        );
    }

    #[test]
    fn annotation_is_the_fallback_without_its_at_sign() {
        assert_eq!(display_name("@Preview", &[], "MainScreen"), "Preview");
        assert_eq!(
            display_name("@PreviewLightDark", &[], "MainScreen"),
            "PreviewLightDark"
        );
    }

    #[test]
    fn function_name_is_the_last_fallback() {
        assert_eq!(display_name("", &[], "MainScreen"), "MainScreen");
        assert_eq!(display_name("@", &[], "MainScreen"), "MainScreen");
        assert_eq!(display_name("", &[], ""), "");
    }

    #[test]
    fn card_label_uses_the_declared_name() {
        assert_eq!(
            card_label(
                "MainScreen",
                "@Preview",
                &params(&[("name", "\"Dark card\"")])
            ),
            "Dark card (MainScreen)"
        );
    }

    #[test]
    fn card_label_without_a_name_is_the_function() {
        assert_eq!(card_label("MainScreen", "@Preview", &[]), "MainScreen");
        assert_eq!(
            card_label("MainScreen", "", &params(&[("name", "\"\"")])),
            "MainScreen"
        );
    }

    #[test]
    fn duplicates_get_numbered_suffixes() {
        let labels = vec![
            "Card".to_string(),
            "Card".to_string(),
            "Other".to_string(),
            "Card".to_string(),
        ];
        assert_eq!(unique(&labels), vec!["Card", "Card #2", "Other", "Card #3"]);
    }

    #[test]
    fn sanitize_keeps_only_label_characters() {
        assert_eq!(sanitize("  Dark   card! (main)  "), "Dark card (main)");
        assert_eq!(sanitize("a\tb\nc"), "a b c");
        assert_eq!(sanitize("Card#1: \"x\""), "Card1 x");
    }

    #[test]
    fn sort_key_is_lowercase() {
        assert_eq!(sort_key("Dark Card"), "dark card");
        assert_eq!(sort_key("ÄBC"), "äbc");
    }
}
