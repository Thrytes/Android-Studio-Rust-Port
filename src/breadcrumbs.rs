//! Breadcrumb navigation: the "you are here" trail above an editor.
//!
//! Each crumb is a label plus an optional jump target `(path, line)`. Keeping
//! this pure (no UI, no editor state) lets the frontend decide how a crumb is
//! rendered and what a click should do, while the trail logic stays testable.

/// One breadcrumb entry.
///
/// `target` is `None` for labels that cannot be navigated to (for example a
/// synthetic root), and `Some((path, line))` when clicking should open `path`
/// at `line`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub target: Option<(String, usize)>,
}

/// Split a path into `(label, end_index)` pairs, where `end_index` is the byte
/// offset just past the segment in the original string.
///
/// Both separators are accepted because the app runs on Windows and may see
/// either style from user input, the filesystem or pasted paths. Keeping the
/// end index lets callers rebuild the prefix with the original separators, so
/// a target path stays openable instead of being normalized behind the user's
/// back.
fn segments(path: &str) -> Vec<(&str, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, ch) in path.char_indices() {
        if ch == '/' || ch == '\\' {
            // Skip empty segments so "a//b" and trailing separators do not
            // produce blank crumbs.
            if i > start {
                out.push((&path[start..i], i));
            }
            start = i + ch.len_utf8();
        }
    }
    if start < path.len() {
        out.push((&path[start..], path.len()));
    }
    out
}

/// Build a crumb per path segment.
///
/// Every crumb targets its own prefix: directories open at line 1, and the
/// final segment (the file) also opens at line 1 because a `(path, line)`
/// target always needs a line and the first line is the top of the file.
pub fn from_path(path: &str) -> Vec<Crumb> {
    segments(path)
        .into_iter()
        .map(|(label, end)| Crumb {
            label: label.to_string(),
            target: Some((path[..end].to_string(), 1)),
        })
        .collect()
}

/// Build the trail for an open file: the file crumb followed by one crumb per
/// enclosing symbol.
///
/// Symbols arrive as `(name, line)` from the outline parser; each targets its
/// own line in the same file so clicking a symbol jumps straight to it.
pub fn from_structure(path: &str, symbols: &[(String, usize)]) -> Vec<Crumb> {
    // Use the last non-empty segment as the file label; fall back to the raw
    // path for inputs that are nothing but separators.
    let label = path
        .split(['/', '\\'])
        .rfind(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string();

    let mut crumbs = Vec::with_capacity(symbols.len() + 1);
    crumbs.push(Crumb {
        label,
        target: Some((path.to_string(), 1)),
    });
    for (name, line) in symbols {
        crumbs.push(Crumb {
            label: name.clone(),
            target: Some((path.to_string(), *line)),
        });
    }
    crumbs
}

/// The jump target of the crumb at `index`, if it is clickable.
pub fn click(crumbs: &[Crumb], index: usize) -> Option<(String, usize)> {
    crumbs.get(index).and_then(|crumb| crumb.target.clone())
}

/// The crumb one level above `index`.
///
/// Index 0 is the root, and an out-of-range index has no parent either, so
/// both return `None` rather than panicking.
pub fn parent(crumbs: &[Crumb], index: usize) -> Option<&Crumb> {
    if index == 0 || index >= crumbs.len() {
        return None;
    }
    crumbs.get(index - 1)
}

/// One-line description of the trail, e.g. `3 crumb(s): app > Main.kt > onClick`.
pub fn summary(crumbs: &[Crumb]) -> String {
    if crumbs.is_empty() {
        // Avoid a dangling ": " when there is nothing to join.
        return "0 crumb(s)".to_string();
    }
    let labels: Vec<&str> = crumbs.iter().map(|crumb| crumb.label.as_str()).collect();
    format!("{} crumb(s): {}", crumbs.len(), labels.join(" > "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_path_builds_one_crumb_per_segment() {
        let crumbs = from_path("app/src/Main.kt");
        let labels: Vec<&str> = crumbs.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["app", "src", "Main.kt"]);
    }

    #[test]
    fn directories_target_line_one() {
        let crumbs = from_path("app/src/Main.kt");
        assert_eq!(crumbs[0].target, Some(("app".to_string(), 1)));
        assert_eq!(crumbs[1].target, Some(("app/src".to_string(), 1)));
        // File crumb keeps the full path and opens at the top of the file.
        assert_eq!(crumbs[2].target, Some(("app/src/Main.kt".to_string(), 1)));
    }

    #[test]
    fn from_structure_targets_symbol_lines() {
        let symbols = [("Main".to_string(), 10), ("onClick".to_string(), 25)];
        let crumbs = from_structure("app/Main.kt", &symbols);
        let labels: Vec<&str> = crumbs.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["Main.kt", "Main", "onClick"]);
        assert_eq!(crumbs[0].target, Some(("app/Main.kt".to_string(), 1)));
        assert_eq!(crumbs[1].target, Some(("app/Main.kt".to_string(), 10)));
        assert_eq!(crumbs[2].target, Some(("app/Main.kt".to_string(), 25)));
    }

    #[test]
    fn click_returns_target_when_present() {
        let crumbs = from_path("app/Main.kt");
        assert_eq!(click(&crumbs, 0), Some(("app".to_string(), 1)));
    }

    #[test]
    fn click_returns_none_for_missing_or_unclickable() {
        let crumbs = from_path("app/Main.kt");
        assert_eq!(click(&crumbs, 9), None);
        let unclickable = [Crumb {
            label: "root".to_string(),
            target: None,
        }];
        assert_eq!(click(&unclickable, 0), None);
    }

    #[test]
    fn parent_from_index_two_is_index_one() {
        let crumbs = from_path("app/src/Main.kt");
        let parent_crumb = parent(&crumbs, 2).expect("index 2 has a parent");
        assert_eq!(parent_crumb.label, "src");
    }

    #[test]
    fn parent_at_zero_is_none() {
        let crumbs = from_path("app/src/Main.kt");
        assert!(parent(&crumbs, 0).is_none());
        assert!(parent(&crumbs, 99).is_none());
    }

    #[test]
    fn summary_joins_labels_with_arrows() {
        let crumbs = from_structure(
            "Main.kt",
            &[("Main".to_string(), 1), ("onClick".to_string(), 2)],
        );
        assert_eq!(summary(&crumbs), "3 crumb(s): Main.kt > Main > onClick");
    }

    #[test]
    fn empty_input_has_no_crumbs() {
        let crumbs = from_path("");
        assert!(crumbs.is_empty());
        assert!(from_path("///").is_empty());
        assert_eq!(click(&crumbs, 0), None);
        assert!(parent(&crumbs, 0).is_none());
        assert_eq!(summary(&crumbs), "0 crumb(s)");
    }
}
