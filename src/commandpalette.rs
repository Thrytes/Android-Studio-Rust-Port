//! Android Studio's "Search Everywhere" action list.
//!
//! Search Everywhere is a command palette: it searches actions, not files.
//! Every entry carries a stable kebab-case id, a title, a category and an
//! optional keymap shortcut. [`matching`] applies the IDE's rule - a
//! case-insensitive subsequence of the query in either the title or the
//! category - and ranks the survivors so the action the user probably meant
//! comes first: title prefix, then a match starting a word, then the shortest
//! title.

/// One command in the Search Everywhere action list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// Stable kebab-case identifier.
    pub id: String,
    /// Label shown in the dialog.
    pub title: String,
    /// Group the action belongs to; searched together with the title.
    pub category: String,
    /// Default keymap chord, when the command has one.
    pub shortcut: Option<String>,
}

/// Build an [`Action`] without repeating the field names at every call site.
fn action(id: &str, title: &str, category: &str, shortcut: Option<&str>) -> Action {
    Action {
        id: id.to_string(),
        title: title.to_string(),
        category: category.to_string(),
        shortcut: shortcut.map(str::to_string),
    }
}

/// The action registry in display order, used when the query is empty.
pub fn actions() -> Vec<Action> {
    vec![
        action("open-file", "Open File", "File", Some("Ctrl+O")),
        action(
            "find-in-files",
            "Find in Files",
            "Edit",
            Some("Ctrl+Shift+F"),
        ),
        action("replace", "Replace", "Edit", Some("Ctrl+R")),
        action("go-to-line", "Go to Line", "Navigate", Some("Ctrl+G")),
        action("go-to-class", "Go to Class", "Navigate", Some("Ctrl+N")),
        action("settings", "Settings", "File", Some("Ctrl+Alt+S")),
        action("terminal", "Terminal", "Tools", Some("Alt+F12")),
        action("device-manager", "Device Manager", "Tools", None),
        action("run", "Run", "Run", Some("Shift+F10")),
        action("rerun-last", "Rerun Last Run", "Run", None),
        action("debug", "Debug", "Run", Some("Shift+F9")),
        action("reformat-code", "Reformat Code", "Edit", Some("Ctrl+Alt+L")),
        action(
            "optimize-imports",
            "Optimize Imports",
            "Edit",
            Some("Ctrl+Alt+O"),
        ),
        action("toggle-case", "Toggle Case", "Edit", Some("Ctrl+Shift+U")),
        action("surround-with", "Surround With", "Edit", Some("Ctrl+Alt+T")),
        action("local-history", "Local History", "VCS", None),
        action("markdown-preview", "Markdown Preview", "View", None),
        action("apk-analyzer", "APK Analyzer", "Build", None),
        action("delete-file", "Delete File", "File", None),
        action("restore-deleted-file", "Restore Deleted File", "File", None),
        action(
            "restore-recovered-files",
            "Restore Recovered Files",
            "File",
            None,
        ),
        action("new-file", "New File", "File", Some("Alt+Insert")),
        action(
            "change-signature",
            "Change Signature",
            "Refactor",
            Some("Ctrl+F6"),
        ),
        action("move-class", "Move Class", "Refactor", Some("F6")),
        action(
            "extract-method",
            "Extract Method",
            "Refactor",
            Some("Ctrl+Alt+M"),
        ),
        action(
            "inline-variable",
            "Inline Variable",
            "Refactor",
            Some("Ctrl+Alt+N"),
        ),
        action(
            "introduce-variable",
            "Introduce Variable",
            "Refactor",
            Some("Ctrl+Alt+V"),
        ),
        action("safe-delete", "Safe Delete", "Refactor", Some("Alt+Delete")),
        action(
            "generate-overrides",
            "Override Members",
            "Generate",
            Some("Ctrl+Alt+Shift+G"),
        ),
        action(
            "implement-methods",
            "Implement Methods",
            "Generate",
            Some("Ctrl+I"),
        ),
        action(
            "generate-getters-setters",
            "Generate Getters and Setters",
            "Generate",
            None,
        ),
        action("auto-import", "Auto Import", "Edit", None),
        action(
            "toggle-offline",
            "Toggle Gradle Offline Mode",
            "Build",
            None,
        ),
        action("gradle-jdk", "Gradle JDK", "Build", None),
        action("build-analyzer", "Build Analyzer", "Build", None),
        action("source-roots", "Source Roots", "View", None),
        action("toggle-theme", "Switch Editor Theme", "View", None),
        action("composite-builds", "Composite Builds", "View", None),
        action("agp-upgrade", "AGP Upgrade Assistant", "Build", None),
        action("add-dependency", "Add Library Dependency", "Build", None),
        action("rebuild", "Rebuild Project", "Build", Some("Ctrl+Shift+F9")),
        action("stop-build", "Stop Build", "Build", Some("Ctrl+F2")),
        action("task-output", "Task Output", "Build", None),
        action("render-failures", "Render Failures", "Build", None),
        action("compose-preview", "Compose Preview", "View", None),
        action("compose-animations", "Compose Animations", "View", None),
        action("live-edit", "Live Edit", "Run", None),
        action("ui-check", "Compose UI Check", "View", None),
        action("recomposition", "Recomposition", "View", None),
        action("cpu-profile", "CPU Profile", "View", None),
        action("method-trace", "Method Trace", "View", None),
        action("heap-dump", "Heap Dump", "View", None),
        action("native-alloc", "Native Allocations", "View", None),
        action("device-tools", "Device Tools", "Tools", None),
        action("locate-artifact", "Locate Built Artifact", "Build", None),
        action("resource-browser", "Resource Browser", "View", None),
        action("rename-resource", "Rename Resource", "Refactor", None),
        action("merged-manifest", "Merged Manifest", "View", None),
        action("vector-asset", "Vector Asset Studio", "View", None),
        action("translations", "Translations Editor", "View", None),
        action("launcher-icon", "Launcher Icon", "Generate", None),
        action("new-resource-file", "New Resource File", "Generate", None),
        action(
            "new-values-resource",
            "New Values Resource",
            "Generate",
            None,
        ),
        action(
            "new-qualified-resource",
            "New Qualified Resource",
            "Generate",
            None,
        ),
        action(
            "extract-string",
            "Extract String Resource",
            "Refactor",
            None,
        ),
        action(
            "mark-nontranslatable",
            "Mark Non-Translatable",
            "Refactor",
            None,
        ),
        action("guidelines", "Guidelines and Barriers", "Layout", None),
        action("widget-palette", "Widget Palette", "Layout", None),
    ]
}

/// Case-insensitive subsequence test: every query char must appear in
/// `haystack` in order, but not necessarily adjacently.
fn is_subsequence(haystack: &str, query: &str) -> bool {
    let mut haystack_chars = haystack.chars();
    query
        .chars()
        .all(|wanted| haystack_chars.any(|candidate| candidate == wanted))
}

/// True when `query` matches from a word start of `text`.
///
/// Every word start is tried, not just the greedy first match: for
/// "Go to Device" the query "gd" greedily takes the `d` of "to", but the
/// intended alignment starts both words. `text` is expected to be lowercase.
fn boundary_match(text: &str, query: &str) -> bool {
    let Some(first) = query.chars().next() else {
        return false;
    };
    let mut word_start = true;
    for (index, ch) in text.char_indices() {
        if word_start && ch == first && is_subsequence(&text[index..], query) {
            return true;
        }
        word_start = !ch.is_alphanumeric();
    }
    false
}

/// Ranking key of one survivor: higher is better for the two flags, lower is
/// better for the title length.
fn rank_key(action: &Action, query: &str) -> (bool, bool, usize) {
    let title = action.title.to_lowercase();
    let category = action.category.to_lowercase();
    (
        title.starts_with(query),
        boundary_match(&title, query) || boundary_match(&category, query),
        action.title.chars().count(),
    )
}

/// Filter and rank actions for a Search Everywhere query.
///
/// An empty query returns every action in registry order. Otherwise an action
/// survives when the query is a case-insensitive subsequence of its title or
/// category, and survivors are sorted by title prefix, word-boundary match and
/// finally shorter title.
pub fn matching<'a>(actions: &'a [Action], query: &str) -> Vec<&'a Action> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return actions.iter().collect();
    }

    let mut found: Vec<&Action> = actions
        .iter()
        .filter(|action| {
            is_subsequence(&action.title.to_lowercase(), &query)
                || is_subsequence(&action.category.to_lowercase(), &query)
        })
        .collect();

    // Stable sort: equal ranks keep registry order, so the palette does not
    // reshuffle between keystrokes.
    found.sort_by(|left, right| {
        let left_key = rank_key(left, &query);
        let right_key = rank_key(right, &query);
        right_key
            .0
            .cmp(&left_key.0)
            .then_with(|| right_key.1.cmp(&left_key.1))
            .then_with(|| left_key.2.cmp(&right_key.2))
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_documented_actions_and_unique_ids() {
        let actions = actions();
        assert!(actions.len() >= 15);

        let mut ids: Vec<&str> = actions.iter().map(|action| action.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), actions.len(), "action ids must be unique");

        for title in [
            "Open File",
            "Find in Files",
            "Replace",
            "Go to Line",
            "Go to Class",
            "Settings",
            "Terminal",
            "Device Manager",
            "Run",
            "Debug",
            "Reformat Code",
            "Optimize Imports",
            "Toggle Case",
            "Surround With",
            "Local History",
            "Markdown Preview",
            "APK Analyzer",
            "Delete File",
            "New File",
        ] {
            assert!(
                actions.iter().any(|action| action.title == title),
                "missing action: {}",
                title
            );
        }
    }

    #[test]
    fn title_prefix_ranks_first() {
        let actions = actions();
        let found = matching(&actions, "go to");
        assert!(!found.is_empty());
        assert!(found[0].title.to_lowercase().starts_with("go to"));
        assert!(found.iter().any(|action| action.title == "Go to Class"));
        assert!(found.iter().any(|action| action.title == "Go to Line"));
    }

    #[test]
    fn fuzzy_subsequence_matches_inside_title() {
        // r-f-m-t is a subsequence of "Reformat Code", not a prefix.
        let actions = actions();
        let found = matching(&actions, "rfmt");
        assert_eq!(
            found.first().map(|action| action.id.as_str()),
            Some("reformat-code")
        );
        // Matching is case-insensitive.
        let upper = matching(&actions, "RFMT");
        assert_eq!(
            upper.first().map(|action| action.id.as_str()),
            Some("reformat-code")
        );
    }

    #[test]
    fn query_matches_category() {
        let actions = actions();
        let found = matching(&actions, "navigate");
        let ids: Vec<&str> = found.iter().map(|action| action.id.as_str()).collect();
        assert!(ids.contains(&"go-to-line"));
        assert!(ids.contains(&"go-to-class"));
    }

    #[test]
    fn ranking_prefers_prefix_then_boundary_then_shorter_title() {
        let actions = vec![
            action("long", "Run Something Long", "Run", None),
            action("short", "Run", "Run", None),
            action("boundary", "Re-run", "Edit", None),
            action("scattered", "Around", "Edit", None),
        ];
        let found = matching(&actions, "run");
        let ids: Vec<&str> = found.iter().map(|action| action.id.as_str()).collect();
        assert_eq!(ids, vec!["short", "long", "boundary", "scattered"]);
    }

    #[test]
    fn empty_query_returns_all_in_order() {
        let actions = actions();
        let found = matching(&actions, "");
        let ids: Vec<&str> = found.iter().map(|action| action.id.as_str()).collect();
        let expected: Vec<&str> = actions.iter().map(|action| action.id.as_str()).collect();
        assert_eq!(ids, expected);
    }

    #[test]
    fn no_match_returns_empty() {
        assert!(matching(&actions(), "zzzz").is_empty());
    }
}
