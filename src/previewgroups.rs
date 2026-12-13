//! Preview groups: filter the visible previews by their declared group.
//!
//! Catalog item RS-153. A Compose preview can declare a group in its
//! annotation (`@Preview(group = "Buttons")`) and the preview panel shows one
//! group at a time. This module only organizes preview labels: nothing is
//! inflated or rendered, and the labels are treated as opaque text.

/// One group and the preview labels that belong to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewGroup {
    /// Group name as declared, or `"Ungrouped"` for previews without one.
    pub name: String,
    /// Preview labels in this group, sorted.
    pub previews: Vec<String>,
}

/// Bucket name for previews without a group.
const UNGROUPED: &str = "Ungrouped";

/// Read the `group = "..."` parameter out of a preview annotation.
///
/// Annotation values are kept raw by the parser (quotes included), so the
/// surrounding quotes are stripped here. An absent parameter, an empty value
/// and `group = ""` all mean the preview is ungrouped.
pub fn group_of(params: &[(String, String)]) -> Option<String> {
    let (_, value) = params.iter().find(|(key, _)| key.trim() == "group")?;
    let value = strip_quotes(value.trim()).trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// Bucket `(preview label, group)` pairs into groups.
///
/// Previews without a group (or with an empty group name) land in
/// `"Ungrouped"`. Groups are sorted by name and previews are sorted inside
/// each group so the panel order is stable across runs.
pub fn groups(previews: &[(String, Option<String>)]) -> Vec<PreviewGroup> {
    let mut buckets: Vec<PreviewGroup> = Vec::new();
    for (label, group) in previews {
        let name = group_name(group.as_deref());
        match buckets.iter_mut().find(|bucket| bucket.name == name) {
            Some(bucket) => bucket.previews.push(label.clone()),
            None => buckets.push(PreviewGroup {
                name: name.to_string(),
                previews: vec![label.clone()],
            }),
        }
    }

    for bucket in &mut buckets {
        bucket.previews.sort();
    }
    buckets.sort_by(|a, b| a.name.cmp(&b.name));
    buckets
}

/// Preview labels that belong to the `selected` group.
///
/// `"Ungrouped"` matches previews without a group. An empty selection means
/// "show everything" and returns every label in input order. The returned
/// references point into `previews`, so callers can filter without cloning.
pub fn filter<'a>(previews: &'a [(String, Option<String>)], selected: &str) -> Vec<&'a String> {
    if selected.is_empty() {
        return previews.iter().map(|(label, _)| label).collect();
    }

    previews
        .iter()
        .filter(|(_, group)| group_name(group.as_deref()) == selected)
        .map(|(label, _)| label)
        .collect()
}

/// Number of previews visible for the `selected` group.
pub fn visible_count(previews: &[(String, Option<String>)], selected: &str) -> usize {
    filter(previews, selected).len()
}

/// The group after `current` in `all`, wrapping at the end.
///
/// An unknown `current` (for example right after a group disappears) gives
/// the first group, so the selection always lands on something visible. With
/// no groups to switch to, `current` is returned unchanged.
pub fn next_group(current: &str, all: &[String]) -> String {
    let Some(first) = all.first() else {
        return current.to_string();
    };

    match all.iter().position(|group| group == current) {
        Some(index) => all[(index + 1) % all.len()].clone(),
        None => first.clone(),
    }
}

/// Normalize a declared group to its bucket name.
///
/// Empty and whitespace-only names are not real groups; treating them as
/// ungrouped keeps `groups`, `filter` and the panel tabs consistent.
fn group_name(group: Option<&str>) -> &str {
    match group {
        Some(name) if !name.trim().is_empty() => name.trim(),
        _ => UNGROUPED,
    }
}

/// Entries of the preview panel's group selector.
///
/// The first entry is the empty selection ("show everything"), followed by
/// every bucket in display order. Binding the selector to this list keeps the
/// control and the filter in sync: a group that disappears from the sources
/// also disappears from the selector.
pub fn selector(previews: &[(String, Option<String>)]) -> Vec<String> {
    let mut names = vec![String::new()];
    names.extend(groups(previews).into_iter().map(|group| group.name));
    names
}

/// Display label for one selector entry.
///
/// The empty entry means "no filter", which reads better as "All groups" than
/// as a blank control.
pub fn selector_label(name: &str) -> &str {
    if name.is_empty() {
        "All groups"
    } else {
        name
    }
}

/// Remove one pair of surrounding double quotes, if present.
fn strip_quotes(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(label: &str, group: Option<&str>) -> (String, Option<String>) {
        (label.to_string(), group.map(str::to_string))
    }

    #[test]
    fn group_of_reads_quoted_group() {
        let params = vec![
            ("name".to_string(), "\"Button\"".to_string()),
            ("group".to_string(), "\"Buttons\"".to_string()),
        ];
        assert_eq!(group_of(&params), Some("Buttons".to_string()));
    }

    #[test]
    fn group_of_absent_is_none() {
        let params = vec![("name".to_string(), "\"Button\"".to_string())];
        assert_eq!(group_of(&params), None);
    }

    #[test]
    fn group_of_empty_is_none() {
        let params = vec![("group".to_string(), "\"\"".to_string())];
        assert_eq!(group_of(&params), None);
    }

    #[test]
    fn groups_bucket_ungrouped() {
        let previews = vec![
            pair("button", Some("Buttons")),
            pair("loose", None),
            pair("card", Some("Cards")),
            pair("chip", Some("Buttons")),
        ];
        let grouped = groups(&previews);

        assert_eq!(grouped.len(), 3);
        assert_eq!(grouped[0].name, "Buttons");
        assert_eq!(grouped[0].previews, vec!["button", "chip"]);
        assert_eq!(grouped[1].name, "Cards");
        assert_eq!(grouped[1].previews, vec!["card"]);
        assert_eq!(grouped[2].name, "Ungrouped");
        assert_eq!(grouped[2].previews, vec!["loose"]);
    }

    #[test]
    fn filter_by_group() {
        let previews = vec![
            pair("button", Some("Buttons")),
            pair("loose", None),
            pair("chip", Some("Buttons")),
        ];
        assert_eq!(filter(&previews, "Buttons"), vec!["button", "chip"]);
    }

    #[test]
    fn filter_ungrouped() {
        let previews = vec![
            pair("button", Some("Buttons")),
            pair("loose", None),
            pair("chip", Some("Buttons")),
        ];
        assert_eq!(filter(&previews, "Ungrouped"), vec!["loose"]);
    }

    #[test]
    fn filter_empty_selection_returns_all() {
        let previews = vec![
            pair("button", Some("Buttons")),
            pair("loose", None),
            pair("chip", Some("Buttons")),
        ];
        assert_eq!(filter(&previews, ""), vec!["button", "loose", "chip"]);
    }

    #[test]
    fn visible_count_counts_selected_group() {
        let previews = vec![
            pair("button", Some("Buttons")),
            pair("loose", None),
            pair("chip", Some("Buttons")),
        ];
        assert_eq!(visible_count(&previews, "Buttons"), 2);
        assert_eq!(visible_count(&previews, "Ungrouped"), 1);
        assert_eq!(visible_count(&previews, ""), 3);
        assert_eq!(visible_count(&previews, "Cards"), 0);
    }

    #[test]
    fn next_group_wraps() {
        let all = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        assert_eq!(next_group("A", &all), "B");
        assert_eq!(next_group("C", &all), "A");
    }

    #[test]
    fn next_group_from_unknown_is_first() {
        let all = vec!["A".to_string(), "B".to_string()];
        assert_eq!(next_group("Gone", &all), "A");
    }

    #[test]
    fn selector_starts_with_all_then_groups() {
        let previews = vec![
            pair("button", Some("Buttons")),
            pair("loose", None),
            pair("card", Some("Cards")),
        ];
        assert_eq!(
            selector(&previews),
            vec![
                String::new(),
                "Buttons".to_string(),
                "Cards".to_string(),
                "Ungrouped".to_string()
            ]
        );
    }

    #[test]
    fn selector_labels_the_empty_entry() {
        assert_eq!(selector_label(""), "All groups");
        assert_eq!(selector_label("Buttons"), "Buttons");
        assert_eq!(selector_label("Ungrouped"), "Ungrouped");
    }
}
