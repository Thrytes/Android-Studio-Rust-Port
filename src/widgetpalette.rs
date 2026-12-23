//! Widget palette search for the layout editor.
//!
//! The palette lists the Android widgets a layout can contain and narrows the
//! list while the user types in the search box. Matching is case-insensitive
//! and every field of a [`Widget`] is scored on its own:
//!
//! - name: exact `300`, prefix `200`, word-boundary substring `100`, plain
//!   substring `50`, subsequence `25`;
//! - group: `30`;
//! - description: `10`.
//!
//! Only the best field counts for a widget, so a group or description hit can
//! never overtake a stronger name hit. Everything here is std only so the
//! module can be compiled and tested on its own as a crate root.

/// One entry of the widget palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Widget {
    /// Display name, e.g. `TextView`.
    pub name: String,
    /// XML element name, e.g. `TextView`.
    pub tag: String,
    /// Palette section: `Common`, `Text`, `Layouts`, `Containers` or `Images`.
    pub group: String,
    /// One-line explanation shown under the name.
    pub description: String,
}

/// Score for a name that equals the query.
const NAME_EXACT: i32 = 300;
/// Score for a name that starts with the query.
const NAME_PREFIX: i32 = 200;
/// Score for a query found at the start of a word inside the name.
const NAME_WORD: i32 = 100;
/// Score for a query found anywhere inside the name.
const NAME_SUBSTRING: i32 = 50;
/// Score for a query whose characters appear in order inside the name.
const NAME_SUBSEQUENCE: i32 = 25;
/// Score for a query found in the group.
const GROUP_MATCH: i32 = 30;
/// Score for a query found in the description.
const DESCRIPTION_MATCH: i32 = 10;

/// Palette sections in display order.
const GROUP_ORDER: [&str; 5] = ["Common", "Text", "Layouts", "Containers", "Images"];

/// Build one stock palette entry; the palette shows the XML element name, so
/// `name` and `tag` start out identical.
fn entry(name: &str, group: &str, description: &str) -> Widget {
    Widget {
        name: name.to_string(),
        tag: name.to_string(),
        group: group.to_string(),
        description: description.to_string(),
    }
}

/// The stock palette: real Android widgets across all five groups.
pub fn catalog() -> Vec<Widget> {
    vec![
        entry("TextView", "Common", "Displays text to the user."),
        entry("Button", "Common", "Clickable button with a text label."),
        entry(
            "RecyclerView",
            "Common",
            "Scrollable list of items rendered by an adapter.",
        ),
        entry(
            "FloatingActionButton",
            "Common",
            "Round accent button for the screen's primary action.",
        ),
        entry(
            "ConstraintLayout",
            "Common",
            "Positions children with constraints against each other.",
        ),
        entry("EditText", "Text", "Editable text input field."),
        entry("Switch", "Text", "Two-state toggle switch."),
        entry(
            "CheckBox",
            "Text",
            "Option that can be checked independently.",
        ),
        entry(
            "RadioButton",
            "Text",
            "Option where only one per group can be checked.",
        ),
        entry(
            "ProgressBar",
            "Text",
            "Shows task progress or an indeterminate spinner.",
        ),
        entry(
            "SeekBar",
            "Text",
            "Slider for choosing a value from a range.",
        ),
        entry(
            "Spinner",
            "Text",
            "Drop-down selector for one of several values.",
        ),
        entry(
            "SearchView",
            "Text",
            "Search field with an optional suggestions list.",
        ),
        entry(
            "Chip",
            "Text",
            "Compact element for an input, filter or action.",
        ),
        entry(
            "LinearLayout",
            "Layouts",
            "Arranges children in a single row or column.",
        ),
        entry(
            "FrameLayout",
            "Layouts",
            "Stacks children on top of each other.",
        ),
        entry(
            "TabLayout",
            "Layouts",
            "Row of tabs for switching between pages.",
        ),
        entry(
            "ScrollView",
            "Containers",
            "Scrolls a single child vertically.",
        ),
        entry(
            "ViewPager2",
            "Containers",
            "Swipeable pages backed by an adapter.",
        ),
        entry(
            "CardView",
            "Containers",
            "Frame with rounded corners and a shadow.",
        ),
        entry(
            "Toolbar",
            "Containers",
            "Application bar with title, actions and navigation.",
        ),
        entry(
            "BottomNavigationView",
            "Containers",
            "Navigation bar for top-level destinations.",
        ),
        entry(
            "NestedScrollView",
            "Containers",
            "Scroll view that cooperates with nested scrolling.",
        ),
        entry("ImageView", "Images", "Displays an image resource."),
    ]
}

/// Filter the palette by `query`, best match first.
///
/// The query is trimmed and compared case-insensitively. Results are sorted by
/// score (descending) and then by name, and only the first widget per tag is
/// kept. An empty query returns the whole palette sorted by name, which is what
/// the palette shows before the user types anything.
pub fn filter<'a>(widgets: &'a [Widget], query: &str) -> Vec<&'a Widget> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        let mut all: Vec<&Widget> = widgets.iter().collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        return dedupe_by_tag(all);
    }

    let mut scored: Vec<(i32, &Widget)> = widgets
        .iter()
        .filter_map(|widget| {
            let score = widget_score(widget, &query);
            (score > 0).then_some((score, widget))
        })
        .collect();
    // Ties fall back to the name so the order is fully determined even when
    // two widgets share a score.
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    dedupe_by_tag(scored.into_iter().map(|(_, widget)| widget).collect())
}

/// Keep the first widget per tag, preserving order.
///
/// The stock catalog has unique tags, but a caller can merge it with
/// project-specific widgets; duplicates would otherwise show up twice.
fn dedupe_by_tag<'a>(widgets: Vec<&'a Widget>) -> Vec<&'a Widget> {
    let mut seen: Vec<&'a str> = Vec::new();
    let mut unique = Vec::with_capacity(widgets.len());
    for widget in widgets {
        if seen.contains(&widget.tag.as_str()) {
            continue;
        }
        seen.push(widget.tag.as_str());
        unique.push(widget);
    }
    unique
}

/// Best score across the widget's fields.
///
/// The fields are not summed: adding them would let a weak name match plus a
/// group match outrank a stronger name match, which is not what the palette
/// should do.
fn widget_score(widget: &Widget, query_lower: &str) -> i32 {
    let name = name_score(&widget.name, query_lower);
    let group = if widget.group.to_lowercase().contains(query_lower) {
        GROUP_MATCH
    } else {
        0
    };
    let description = if widget.description.to_lowercase().contains(query_lower) {
        DESCRIPTION_MATCH
    } else {
        0
    };
    name.max(group).max(description)
}

/// Score a widget name against the lowercased query.
fn name_score(name: &str, query_lower: &str) -> i32 {
    let name_lower = name.to_lowercase();
    if name_lower == query_lower {
        NAME_EXACT
    } else if name_lower.starts_with(query_lower) {
        NAME_PREFIX
    } else if contains_at_word_boundary(name, query_lower) {
        NAME_WORD
    } else if name_lower.contains(query_lower) {
        NAME_SUBSTRING
    } else if is_subsequence(&name_lower, query_lower) {
        NAME_SUBSEQUENCE
    } else {
        0
    }
}

/// Whether `needle` occurs in `haystack` starting at a word boundary.
///
/// Matching is case-insensitive; the boundary test looks at the original
/// spelling so camelCase counts: `view` starts a word inside `TextView`.
fn contains_at_word_boundary(haystack: &str, needle: &str) -> bool {
    let haystack_chars: Vec<char> = haystack.chars().collect();
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() || needle_chars.len() > haystack_chars.len() {
        return false;
    }
    (0..=haystack_chars.len() - needle_chars.len()).any(|start| {
        haystack_chars[start..start + needle_chars.len()]
            .iter()
            .zip(&needle_chars)
            .all(|(&candidate, &wanted)| chars_equal_fold(candidate, wanted))
            && starts_word(&haystack_chars, start)
    })
}

/// Whether index `index` begins a word in `chars`.
fn starts_word(chars: &[char], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let previous = chars[index - 1];
    let current = chars[index];
    // Separators end a word, and camelCase starts one without a separator.
    !previous.is_alphanumeric() || (current.is_uppercase() && previous.is_lowercase())
}

/// Whether `needle`'s characters appear in order inside `haystack`.
fn is_subsequence(haystack: &str, needle: &str) -> bool {
    let mut wanted = needle.chars();
    let mut next = wanted.next();
    for candidate in haystack.chars() {
        match next {
            Some(target) => {
                if chars_equal_fold(candidate, target) {
                    next = wanted.next();
                }
            }
            None => return true,
        }
    }
    next.is_none()
}

/// Case-insensitive character equality.
fn chars_equal_fold(a: char, b: char) -> bool {
    a.to_lowercase().eq(b.to_lowercase())
}

/// Group widgets for display, in palette order.
///
/// Empty groups are dropped and members are sorted by name. A widget whose
/// group is outside the palette order is kept at the end instead of being
/// silently dropped.
pub fn groups<'a>(widgets: &[&'a Widget]) -> Vec<(String, Vec<&'a Widget>)> {
    let mut result: Vec<(String, Vec<&'a Widget>)> = Vec::new();
    for &group in GROUP_ORDER.iter() {
        let mut members: Vec<&Widget> = widgets
            .iter()
            .copied()
            .filter(|widget| widget.group == group)
            .collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by(|a, b| a.name.cmp(&b.name));
        result.push((group.to_string(), members));
    }

    for widget in widgets {
        if GROUP_ORDER.contains(&widget.group.as_str())
            || result.iter().any(|(group, _)| group == &widget.group)
        {
            continue;
        }
        let mut members: Vec<&Widget> = widgets
            .iter()
            .copied()
            .filter(|member| member.group == widget.group)
            .collect();
        members.sort_by(|a, b| a.name.cmp(&b.name));
        result.push((widget.group.clone(), members));
    }
    result
}

/// XML snippet inserted when the widget is dropped into a layout.
///
/// The id is the tag lowercased, prefixed with `@+id/`.
pub fn default_insert(widget: &Widget) -> String {
    let id = widget.tag.to_lowercase();
    let (width, height) = insert_size(widget);
    format!(
        "<{tag}\n    android:id=\"@+id/{id}\"\n    android:layout_width=\"{width}\"\n    android:layout_height=\"{height}\" />",
        tag = widget.tag,
        id = id,
        width = width,
        height = height,
    )
}

/// Default width and height for an inserted widget.
fn insert_size(widget: &Widget) -> (&'static str, &'static str) {
    match widget.tag.as_str() {
        // Bars span the width but size themselves vertically.
        "Toolbar" | "TabLayout" | "BottomNavigationView" => ("match_parent", "wrap_content"),
        _ => match widget.group.as_str() {
            // Layouts and containers usually take the whole available space.
            "Layouts" | "Containers" => ("match_parent", "match_parent"),
            _ => ("wrap_content", "wrap_content"),
        },
    }
}

/// Suggest a unique view id for `tag`, avoiding ids in `taken`.
///
/// `TextView` becomes `text_view`; when that is taken the suffix counts up
/// (`text_view_2`, `text_view_3`, ...).
pub fn suggest_id(tag: &str, taken: &[String]) -> String {
    let base = snake_case(tag);
    // Android resource names must start with a letter, so a tag made only of
    // separators would otherwise produce an unusable id.
    let base = if base.is_empty() {
        "view".to_string()
    } else {
        base
    };
    if !taken.iter().any(|id| id == &base) {
        return base;
    }
    // `_1` would read like a deliberate sequence, so the first alternative is
    // `_2`.
    let mut suffix = 2;
    loop {
        let candidate = format!("{base}_{suffix}");
        if !taken.iter().any(|id| id == &candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

/// Convert a tag to snake_case: `TextView` -> `text_view`.
fn snake_case(tag: &str) -> String {
    let chars: Vec<char> = tag.chars().collect();
    let mut out = String::new();
    for (index, &current) in chars.iter().enumerate() {
        if current.is_uppercase() {
            if index > 0 && needs_underscore(&chars, index) {
                out.push('_');
            }
            out.extend(current.to_lowercase());
        } else if current.is_alphanumeric() {
            out.push(current);
        } else if !out.is_empty() && !out.ends_with('_') {
            // Dots, spaces and dashes all collapse into one underscore.
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// Whether an uppercase character at `index` starts a new word.
fn needs_underscore(chars: &[char], index: usize) -> bool {
    let previous = chars[index - 1];
    let next_is_lower = chars.get(index + 1).is_some_and(|next| next.is_lowercase());
    previous.is_lowercase() || previous.is_numeric() || (previous.is_uppercase() && next_is_lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_covers_every_group() {
        let catalog = catalog();
        assert!(catalog.len() >= 24);
        for group in GROUP_ORDER {
            assert!(
                catalog.iter().any(|widget| widget.group == group),
                "missing group {group}"
            );
        }
        let mut tags: Vec<&str> = catalog.iter().map(|widget| widget.tag.as_str()).collect();
        tags.sort_unstable();
        let total = tags.len();
        tags.dedup();
        assert_eq!(tags.len(), total, "catalog tags must be unique");
    }

    #[test]
    fn exact_name_beats_prefix() {
        let widgets = vec![entry("TextView", "Text", ""), entry("Text", "Text", "")];
        let hits = filter(&widgets, "Text");
        assert_eq!(hits[0].name, "Text");
        assert_eq!(hits[1].name, "TextView");
    }

    #[test]
    fn prefix_beats_substring() {
        let widgets = vec![entry("Context", "Text", ""), entry("TextView", "Text", "")];
        let hits = filter(&widgets, "Text");
        assert_eq!(hits[0].name, "TextView");
        // "Context" only contains "text" mid-word, so it scores lower.
        assert_eq!(hits[1].name, "Context");
    }

    #[test]
    fn matches_subsequence() {
        let widgets = vec![entry("RecyclerView", "Common", "")];
        assert_eq!(filter(&widgets, "rv").len(), 1);
        assert_eq!(filter(&widgets, "rv")[0].name, "RecyclerView");
        // Characters out of order do not match.
        assert!(filter(&widgets, "vr").is_empty());
    }

    #[test]
    fn matches_group() {
        let widgets = vec![entry("ImageView", "Images", "Shows a picture.")];
        // "images" is not part of the name, only of the group.
        assert_eq!(filter(&widgets, "images").len(), 1);
    }

    #[test]
    fn matches_description() {
        let widgets = vec![entry("ProgressBar", "Text", "Shows a long running task.")];
        assert_eq!(filter(&widgets, "long").len(), 1);
        assert!(filter(&widgets, "missing").is_empty());
    }

    #[test]
    fn matching_ignores_case() {
        let widgets = vec![entry("TextView", "Text", "")];
        assert_eq!(filter(&widgets, "textview")[0].name, "TextView");
        assert_eq!(filter(&widgets, "TEXTVIEW")[0].name, "TextView");
        assert_eq!(filter(&widgets, "TeXt").len(), 1);
    }

    #[test]
    fn filter_dedupes_by_tag() {
        let widgets = [
            entry("TextView", "Text", ""),
            entry("TextView", "Common", ""),
        ];
        let hits = filter(&widgets, "text");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn groups_keep_order_and_drop_empty() {
        let catalog = catalog();
        let all: Vec<&Widget> = catalog.iter().collect();
        let grouped = groups(&all);
        let order: Vec<&str> = grouped.iter().map(|(group, _)| group.as_str()).collect();
        assert_eq!(order, GROUP_ORDER);

        for (_, members) in &grouped {
            assert!(!members.is_empty());
            let names: Vec<&str> = members.iter().map(|widget| widget.name.as_str()).collect();
            let mut sorted = names.clone();
            sorted.sort_unstable();
            assert_eq!(names, sorted);
        }

        // A single group yields one bucket; an empty input yields none.
        let text: Vec<&Widget> = catalog
            .iter()
            .filter(|widget| widget.group == "Text")
            .collect();
        assert_eq!(groups(&text).len(), 1);
        assert!(groups(&[]).is_empty());
    }

    #[test]
    fn insert_uses_tag_id_and_layout_size() {
        let text_view = entry("TextView", "Text", "");
        let snippet = default_insert(&text_view);
        assert!(snippet.contains("<TextView"));
        assert!(snippet.contains("@+id/textview"));
        assert!(snippet.contains("android:layout_width=\"wrap_content\""));
        assert!(snippet.contains("android:layout_height=\"wrap_content\""));

        let layout = entry("ConstraintLayout", "Layouts", "");
        let snippet = default_insert(&layout);
        assert!(snippet.contains("<ConstraintLayout"));
        assert!(snippet.contains("@+id/constraintlayout"));
        assert!(snippet.contains("android:layout_width=\"match_parent\""));
        assert!(snippet.contains("android:layout_height=\"match_parent\""));
    }

    #[test]
    fn suggest_id_adds_suffixes_for_taken_ids() {
        assert_eq!(suggest_id("TextView", &[]), "text_view");
        assert_eq!(
            suggest_id("TextView", &["text_view".to_string()]),
            "text_view_2"
        );
        assert_eq!(
            suggest_id(
                "TextView",
                &["text_view".to_string(), "text_view_2".to_string()]
            ),
            "text_view_3"
        );
        assert_eq!(suggest_id("RecyclerView", &[]), "recycler_view");
        assert_eq!(suggest_id("ViewPager2", &[]), "view_pager2");
    }
}
