//! Watch shape compatibility for Wear resources.
//!
//! A Wear app can ship one drawable per screen shape and let the resource
//! system pick the matching folder: `drawable-round` on a round watch and
//! `drawable-notround` on a rectangular one. The unqualified folder is the
//! fallback when a shape-specific drawable is missing.
//!
//! Device fixtures describe the same choice as `isRound="true"` /
//! `isRound="false"`. This module keeps all three views - folder qualifiers,
//! device XML and an already-listed set of variants - in one `round` /
//! `notround` vocabulary so a preview can say exactly which resource wins.
//!
//! Std only and free of crate references: it compiles on its own with
//! `rustc --edition 2021 --test src/watchshape.rs`.

/// Shape qualifier for round Wear screens.
const ROUND: &str = "round";

/// Shape qualifier for rectangular Wear screens.
const NOTROUND: &str = "notround";

/// Suffix a round variant carries in its resource name.
const ROUND_SUFFIX: &str = "-round";

/// Suffix a rectangular variant carries in its resource name.
const NOTROUND_SUFFIX: &str = "-notround";

/// Shape token from a resource folder, if it has one.
///
/// Android resource folders are `type[-qualifier...]`, so the shape can sit
/// anywhere after the type: `drawable-round`, `drawable-watch-notround-v21`.
/// Only exact `round` / `notround` tokens count - `values-watch` has a device
/// qualifier but no shape, and `drawable` has no qualifiers at all.
pub fn qualifier(folder: &str) -> Option<String> {
    // Accept a full path as well as a bare folder name.
    let name = folder.rsplit(['/', '\\']).next().unwrap_or(folder);
    name.split('-')
        .skip(1) // the first token is the resource type
        .find_map(|token| {
            if token.eq_ignore_ascii_case(ROUND) {
                Some(ROUND.to_string())
            } else if token.eq_ignore_ascii_case(NOTROUND) {
                Some(NOTROUND.to_string())
            } else {
                None
            }
        })
}

/// Screen shape reported by a Wear device fixture.
///
/// `isRound="true"` is a round screen; `isRound="false"` is rectangular.
/// A missing or unreadable value falls back to `square`, the platform default.
pub fn parse_device(text: &str) -> &'static str {
    match attribute(text, "isRound") {
        Some(value) if value.eq_ignore_ascii_case("true") => "round",
        // `false`, a malformed value, or no attribute at all.
        _ => "square",
    }
}

/// Variant selected for `shape`, preferring the shape-specific resource.
///
/// A round screen looks for a `-round` variant and a rectangular one for
/// `-notround`; either falls back to the unqualified base variant. `None` only
/// when the list has neither a matching nor a base entry.
pub fn selected<'a>(shape: &str, variants: &'a [String]) -> Option<&'a String> {
    suffix_for(shape)
        .and_then(|suffix| variants.iter().find(|variant| variant.ends_with(suffix)))
        .or_else(|| variants.iter().find(|variant| is_base(variant)))
}

/// All variants in the order a Wear device would try them.
///
/// Exact shape first, then the base variant, then the other shape: a round
/// screen prefers `-round`, still renders a base drawable, and only uses
/// `-notround` as a last resort (and vice versa). Within a group the input
/// order is preserved.
pub fn fallback<'a>(variants: &'a [String], shape: &str) -> Vec<&'a String> {
    let wanted = suffix_for(shape);
    let other = match wanted {
        Some(ROUND_SUFFIX) => Some(NOTROUND_SUFFIX),
        Some(NOTROUND_SUFFIX) => Some(ROUND_SUFFIX),
        _ => None,
    };

    let mut ordered = Vec::with_capacity(variants.len());
    push_matching(&mut ordered, variants, wanted);
    ordered.extend(variants.iter().filter(|variant| is_base(variant)));
    push_matching(&mut ordered, variants, other);
    ordered
}

/// One-line count of a variant list.
///
/// Example: `3 variant(s): 1 round, 1 notround, 1 base`. Empty categories are
/// omitted, so an empty list is just `0 variant(s)`.
pub fn summary(variants: &[String]) -> String {
    let round = variants.iter().filter(|variant| is_round(variant)).count();
    let notround = variants
        .iter()
        .filter(|variant| is_notround(variant))
        .count();
    let base = variants.len() - round - notround;

    let mut parts = Vec::new();
    if round > 0 {
        parts.push(format!("{round} round"));
    }
    if notround > 0 {
        parts.push(format!("{notround} notround"));
    }
    if base > 0 {
        parts.push(format!("{base} base"));
    }

    if parts.is_empty() {
        format!("{} variant(s)", variants.len())
    } else {
        format!("{} variant(s): {}", variants.len(), parts.join(", "))
    }
}

/// Resource-name suffix for a known shape.
///
/// `square` is the device-facing name while `notround` is the resource-facing
/// one; both select the rectangular variant.
fn suffix_for(shape: &str) -> Option<&'static str> {
    if shape.eq_ignore_ascii_case(ROUND) {
        Some(ROUND_SUFFIX)
    } else if shape.eq_ignore_ascii_case("square") || shape.eq_ignore_ascii_case(NOTROUND) {
        Some(NOTROUND_SUFFIX)
    } else {
        None
    }
}

/// Whether a variant is the round-screen resource.
fn is_round(variant: &str) -> bool {
    variant.ends_with(ROUND_SUFFIX)
}

/// Whether a variant is the rectangular-screen resource.
fn is_notround(variant: &str) -> bool {
    variant.ends_with(NOTROUND_SUFFIX)
}

/// Whether a variant has no shape qualifier.
fn is_base(variant: &str) -> bool {
    !is_round(variant) && !is_notround(variant)
}

/// Append variants ending in `suffix`, when a suffix is given.
fn push_matching<'a>(out: &mut Vec<&'a String>, variants: &'a [String], suffix: Option<&str>) {
    let Some(suffix) = suffix else {
        return;
    };
    out.extend(variants.iter().filter(|variant| variant.ends_with(suffix)));
}

/// Value of attribute `name` in tag-like text, quoted or bare.
///
/// This scans rather than parsing XML so a fixture with comments, namespaces
/// (`wear:isRound`) or unrelated attributes still works.
fn attribute<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut search = 0;
    while let Some(relative) = text[search..].find(name) {
        let start = search + relative;
        let after = start + name.len();
        search = after;

        // Whole local name only: `isRoundish` and `xisRound` are not `isRound`.
        // A colon is a namespace separator, not part of the local name.
        if text[..start]
            .chars()
            .next_back()
            .is_some_and(is_name_continue)
            || text[after..].chars().next().is_some_and(is_name_continue)
        {
            continue;
        }

        let Some(rest) = text[after..].trim_start().strip_prefix('=') else {
            continue;
        };
        return Some(attribute_value(rest.trim_start()));
    }
    None
}

/// Quoted or bare value at the start of `text`.
fn attribute_value(text: &str) -> &str {
    match text.chars().next() {
        Some(quote @ ('"' | '\'')) => {
            let rest = &text[quote.len_utf8()..];
            rest.find(quote).map_or(rest, |end| &rest[..end])
        }
        _ => text
            .split(|ch: char| ch.is_whitespace() || matches!(ch, '>' | '/' | ',' | ';'))
            .next()
            .unwrap_or(""),
    }
}

/// Characters that continue an attribute name.
fn is_name_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variants(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    #[test]
    fn qualifier_reads_shape_tokens() {
        assert_eq!(qualifier("drawable-round"), Some("round".to_string()));
        assert_eq!(qualifier("drawable-notround"), Some("notround".to_string()));
        // Shape can follow other qualifiers and a path prefix.
        assert_eq!(
            qualifier("res/drawable-watch-round-v21"),
            Some("round".to_string())
        );
    }

    #[test]
    fn qualifier_ignores_non_shape_folders() {
        assert_eq!(qualifier("values-watch"), None);
        assert_eq!(qualifier("drawable"), None);
        assert_eq!(qualifier("drawable-hdpi"), None);
    }

    #[test]
    fn parse_device_reads_is_round() {
        assert_eq!(parse_device(r#"<device isRound="true" />"#), "round");
        assert_eq!(parse_device(r#"<device isRound="false" />"#), "square");
        // Single quotes and a namespace prefix are still the same attribute.
        assert_eq!(parse_device(r#"<device wear:isRound='true' />"#), "round");
    }

    #[test]
    fn parse_device_defaults_to_square() {
        assert_eq!(parse_device("<device />"), "square");
        assert_eq!(parse_device(""), "square");
        assert_eq!(parse_device(r#"<device isRound="maybe" />"#), "square");
    }

    #[test]
    fn selected_round_picks_round_variant() {
        let list = variants(&["hero", "hero-round", "hero-notround"]);
        assert_eq!(selected("round", &list), Some(&list[1]));
    }

    #[test]
    fn selected_round_falls_back_to_base() {
        let list = variants(&["hero", "hero-notround"]);
        assert_eq!(selected("round", &list), Some(&list[0]));
    }

    #[test]
    fn selected_square_picks_notround_variant() {
        let list = variants(&["hero", "hero-round", "hero-notround"]);
        assert_eq!(selected("square", &list), Some(&list[2]));
        assert_eq!(selected("notround", &list), Some(&list[2]));
    }

    #[test]
    fn fallback_orders_exact_then_base_then_other() {
        let list = variants(&["hero", "hero-notround", "hero-round"]);
        assert_eq!(fallback(&list, "round"), vec![&list[2], &list[0], &list[1]]);
        assert_eq!(
            fallback(&list, "square"),
            vec![&list[1], &list[0], &list[2]]
        );
    }

    #[test]
    fn summary_counts_each_shape() {
        let list = variants(&["hero", "hero-round", "hero-notround"]);
        assert_eq!(summary(&list), "3 variant(s): 1 round, 1 notround, 1 base");
    }

    #[test]
    fn empty_variants_have_no_selection() {
        let list: Vec<String> = Vec::new();
        assert_eq!(selected("round", &list), None);
        assert!(fallback(&list, "round").is_empty());
        assert_eq!(summary(&list), "0 variant(s)");
    }
}
