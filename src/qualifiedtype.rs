//! Toggle fully qualified type spelling.
//!
//! The editor can show `NestedScrollView` or its fully qualified form
//! `androidx.core.widget.NestedScrollView`. Which spelling is readable depends
//! on the file's imports and on whether another package declares the same
//! simple name. This module finds qualified type tokens in text, reports short
//! names that several packages declare, and flips one type between the two
//! spellings. Everything is string based and uses only `std`, so the file can
//! be compiled and tested as its own crate root.

use std::collections::{BTreeMap, BTreeSet};

/// Last dotted segment of `ty`: `a.b.Foo` -> `Foo`.
pub fn simple(ty: &str) -> &str {
    ty.rsplit('.').next().unwrap_or(ty)
}

/// Qualified type tokens in `text`, deduplicated and sorted.
///
/// A token needs at least two dots and every segment must start with a letter,
/// so `a.b` and `1.2.3` are not types. A longer dotted run stays whole:
/// `a.b.C.D` is one token rather than `a.b.C` plus `D`.
pub fn types(text: &str) -> Vec<String> {
    let mut found = BTreeSet::new();
    let mut run = String::new();
    // The sentinel ends the final run without a second loop.
    for ch in text.chars().chain(std::iter::once(' ')) {
        if is_ident_char(ch) || ch == '.' {
            run.push(ch);
        } else {
            collect_types(&run, &mut found);
            run.clear();
        }
    }
    found.into_iter().collect()
}

/// Simple names declared by more than one package, sorted.
pub fn collisions(types: &[String]) -> Vec<String> {
    let mut packages: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for ty in types {
        let (package, name) = split_type(ty);
        packages.entry(name).or_default().insert(package);
    }
    packages
        .into_iter()
        .filter(|(_, packages)| packages.len() > 1)
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Short spelling of `ty` when `known` declares its simple name only once.
///
/// Duplicate entries for the same fully qualified name do not count as a
/// collision; two different packages do, and then the qualified name stays.
pub fn shorten(ty: &str, known: &[String]) -> String {
    let name = simple(ty);
    let matches: BTreeSet<&str> = known
        .iter()
        .map(String::as_str)
        .filter(|known| simple(known) == name)
        .collect();
    if matches.len() == 1 {
        name.to_string()
    } else {
        ty.to_string()
    }
}

/// Flip `ty` between simple and qualified spelling using `imports`.
///
/// A qualified type shortens when an import binds its simple name; a simple
/// name expands to the first import that binds it. Without such an import the
/// given spelling is already the only unambiguous one and is returned as is.
pub fn toggle(ty: &str, imports: &[String]) -> String {
    let name = simple(ty);
    if ty.contains('.') {
        if imports.iter().any(|import| simple(import) == name) {
            name.to_string()
        } else {
            ty.to_string()
        }
    } else {
        imports
            .iter()
            .find(|import| simple(import) == name)
            .cloned()
            .unwrap_or_else(|| ty.to_string())
    }
}

/// One-line count such as `3 type(s), 1 collision`.
pub fn summary(types: &[String]) -> String {
    format!(
        "{} type(s), {} collision",
        types.len(),
        collisions(types).len()
    )
}

/// Add every maximal dotted token in one identifier run to `found`.
fn collect_types(run: &str, found: &mut BTreeSet<String>) {
    let mut streak: Vec<&str> = Vec::new();
    for segment in run.split('.') {
        if is_type_segment(segment) {
            streak.push(segment);
        } else {
            keep_streak(&streak, found);
            streak.clear();
        }
    }
    keep_streak(&streak, found);
}

/// Record a run of valid segments when it has the two dots a type needs.
fn keep_streak(streak: &[&str], found: &mut BTreeSet<String>) {
    if streak.len() >= 3 {
        found.insert(streak.join("."));
    }
}

/// Whether one dot-separated piece can be part of a type name.
fn is_type_segment(segment: &str) -> bool {
    let mut chars = segment.chars();
    match chars.next() {
        Some(first) => first.is_alphabetic() && chars.all(is_ident_char),
        None => false,
    }
}

/// Characters that may continue a Java/Kotlin identifier.
fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// Package and simple name of a type; an unqualified name has no package.
fn split_type(ty: &str) -> (&str, &str) {
    match ty.rsplit_once('.') {
        Some((package, name)) => (package, name),
        None => ("", ty),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn simple_keeps_the_last_segment() {
        assert_eq!(
            simple("androidx.core.widget.NestedScrollView"),
            "NestedScrollView"
        );
        assert_eq!(simple("Foo"), "Foo");
        assert_eq!(simple(""), "");
    }

    #[test]
    fn types_collects_qualified_tokens_sorted_and_deduped() {
        let text = "val view: androidx.core.widget.NestedScrollView = \
                    androidx.core.widget.NestedScrollView()";
        assert_eq!(
            types(text),
            strings(&["androidx.core.widget.NestedScrollView"])
        );
    }

    #[test]
    fn types_ignores_short_names_and_numbers() {
        assert!(types("Foo bar a.b 1.2.3").is_empty());
        assert_eq!(types("a.b.C; x.y.Z"), strings(&["a.b.C", "x.y.Z"]));
    }

    #[test]
    fn collisions_lists_shared_simple_names_in_order() {
        let found = strings(&["a.Foo", "b.Bar", "c.Foo", "d.Baz", "e.Bar"]);
        assert_eq!(collisions(&found), strings(&["Bar", "Foo"]));
        // The same package twice is not a collision.
        assert!(collisions(&strings(&["a.Foo", "a.Foo"])).is_empty());
    }

    #[test]
    fn shorten_unique_drops_the_package() {
        assert_eq!(shorten("a.Foo", &strings(&["a.Foo", "b.Bar"])), "Foo");
    }

    #[test]
    fn shorten_collision_keeps_the_package() {
        assert_eq!(shorten("a.Foo", &strings(&["a.Foo", "b.Foo"])), "a.Foo");
    }

    #[test]
    fn toggle_imported_shortens() {
        let imports = strings(&["androidx.core.widget.NestedScrollView"]);
        assert_eq!(
            toggle("androidx.core.widget.NestedScrollView", &imports),
            "NestedScrollView"
        );
    }

    #[test]
    fn toggle_not_imported_qualifies() {
        let imports = strings(&["androidx.core.widget.NestedScrollView"]);
        assert_eq!(
            toggle("NestedScrollView", &imports),
            "androidx.core.widget.NestedScrollView"
        );
    }

    #[test]
    fn toggle_unknown_stays_unchanged() {
        assert_eq!(toggle("Foo", &strings(&["a.Bar"])), "Foo");
        assert_eq!(toggle("a.Foo", &strings(&["b.Bar"])), "a.Foo");
    }

    #[test]
    fn summary_reports_types_and_collisions() {
        let found = strings(&["a.Foo", "b.Foo", "c.Bar"]);
        assert_eq!(summary(&found), "3 type(s), 1 collision");
    }

    #[test]
    fn empty_input_has_empty_results() {
        assert!(types("").is_empty());
        assert!(collisions(&[]).is_empty());
        assert_eq!(summary(&[]), "0 type(s), 0 collision");
    }
}
