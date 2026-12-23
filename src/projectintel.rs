//! Project Intelligence: one grouped, searchable map of a project.
//!
//! Built on [`crate::project_index`] for code declarations, plus a path scan
//! for the things a symbol index does not see: Gradle modules and XML
//! resources. The model is plain data so the popup can render it with viewport
//! culling and the CLI can print it without egui.
//!
//! Groups are ordered from architecture down to detail: modules, activities,
//! Compose screens, types, functions, resources, tests, databases, properties.

use crate::project_index::ProjectIndex;

/// One bucket of the project map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    Module,
    Activity,
    Compose,
    Type,
    Function,
    Resource,
    Test,
    Database,
    Property,
}

impl Group {
    /// Human-readable heading, also used as the stable group key.
    pub fn label(self) -> &'static str {
        match self {
            Group::Module => "Modules",
            Group::Activity => "Activities",
            Group::Compose => "Compose screens",
            Group::Type => "Types",
            Group::Function => "Functions",
            Group::Resource => "Resources",
            Group::Test => "Tests",
            Group::Database => "Databases",
            Group::Property => "Properties",
        }
    }

    fn order(self) -> usize {
        match self {
            Group::Module => 0,
            Group::Activity => 1,
            Group::Compose => 2,
            Group::Type => 3,
            Group::Function => 4,
            Group::Resource => 5,
            Group::Test => 6,
            Group::Database => 7,
            Group::Property => 8,
        }
    }
}

/// One row of the project map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub group: Group,
    pub name: String,
    /// Source path, or empty for synthetic entries such as a module name.
    pub path: String,
    /// 1-based line; 0 when the entry has no source location.
    pub line: usize,
}

impl Item {
    /// Whether the row can jump somewhere.
    pub fn navigable(&self) -> bool {
        !self.path.is_empty() && self.line > 0
    }
}

/// File name without directories.
fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// File stem without the extension.
fn file_stem(path: &str) -> &str {
    let name = file_name(path);
    match name.rsplit_once('.') {
        Some((stem, _)) => stem,
        None => name,
    }
}

/// Whether the lines directly above an entry carry `@Composable`.
///
/// Walks upward only through annotation lines: a blank line or ordinary code
/// ends the search, so a function declared after an earlier composable is not
/// itself treated as one.
fn composable_above(files: &[(String, &str)], path: &str, line: usize) -> bool {
    let Some((_, text)) = files.iter().find(|(p, _)| p == path) else {
        return false;
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut index = line.saturating_sub(1);
    let mut remaining = 3;
    while index > 0 && remaining > 0 {
        index -= 1;
        let above = lines.get(index).copied().unwrap_or_default().trim();
        if above.is_empty() {
            break;
        }
        if above.starts_with('@') {
            if above.starts_with("@Composable") {
                return true;
            }
            remaining -= 1;
            continue;
        }
        break;
    }
    false
}

/// Classify one indexed declaration.
fn classify(entry: &crate::project_index::Entry, files: &[(String, &str)]) -> Group {
    let path = entry.path.to_lowercase().replace('\\', "/");
    let is_test_path = path.contains("/src/test/")
        || path.contains("/src/androidtest/")
        || path.contains("/test/");
    if is_test_path || entry.name.ends_with("Test") {
        return Group::Test;
    }
    match entry.suffix.as_str() {
        "class" | "interface" | "object" | "enum" | "record" => {
            if entry.name.ends_with("Activity") {
                Group::Activity
            } else if entry.name.ends_with("Database") || entry.name.ends_with("Dao") {
                Group::Database
            } else {
                Group::Type
            }
        }
        "fun" => {
            if composable_above(files, &entry.path, entry.line) {
                Group::Compose
            } else {
                Group::Function
            }
        }
        _ => Group::Property,
    }
}

/// Build the project map from source files and already-known module names.
///
/// Modules are de-duplicated; a Gradle file also contributes its directory
/// name so a project without a sync still shows its module structure.
pub fn build(files: &[(String, &str)], modules: &[String]) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut seen_modules: Vec<String> = Vec::new();
    let push_module = |name: &str, items: &mut Vec<Item>, seen: &mut Vec<String>| {
        let name = name.trim();
        if name.is_empty() || seen.iter().any(|s| s == name) {
            return;
        }
        seen.push(name.to_string());
        items.push(Item {
            group: Group::Module,
            name: name.to_string(),
            path: String::new(),
            line: 0,
        });
    };

    for module in modules {
        push_module(module, &mut items, &mut seen_modules);
    }
    for (path, _) in files {
        let name = file_name(path);
        if name == "build.gradle" || name == "build.gradle.kts" {
            let parent = path
                .trim_end_matches(['\\', '/'])
                .rsplit(['\\', '/'])
                .nth(1)
                .unwrap_or("app");
            push_module(parent, &mut items, &mut seen_modules);
        }
    }

    let index = ProjectIndex::build(files);
    for entry in index.query("") {
        items.push(Item {
            group: classify(entry, files),
            name: entry.name.clone(),
            path: entry.path.clone(),
            line: entry.line,
        });
    }

    for (path, _) in files {
        let lower = path.to_lowercase().replace('\\', "/");
        if lower.ends_with(".xml") && lower.contains("/res/") {
            items.push(Item {
                group: Group::Resource,
                name: file_stem(path).to_string(),
                path: path.clone(),
                line: 1,
            });
        }
    }

    items.sort_by(|a, b| {
        (a.group.order(), &a.name, &a.path, a.line).cmp(&(
            b.group.order(),
            &b.name,
            &b.path,
            b.line,
        ))
    });
    items.dedup_by(|a, b| {
        a.group == b.group && a.name == b.name && a.path == b.path && a.line == b.line
    });
    items
}

/// Whether `item` matches a case-insensitive query over name and path.
pub fn matches(item: &Item, query: &str) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    item.name.to_lowercase().contains(&needle) || item.path.to_lowercase().contains(&needle)
}

/// Matching items grouped in display order, as indices into `items`.
///
/// Indices keep the popup from cloning rows every frame; groups appear in
/// [`Group`] order because `items` is sorted.
pub fn grouped_indices(items: &[Item], query: &str) -> Vec<(Group, Vec<usize>)> {
    let mut out: Vec<(Group, Vec<usize>)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if !matches(item, query) {
            continue;
        }
        match out.last_mut() {
            Some((group, rows)) if *group == item.group => rows.push(index),
            _ => out.push((item.group, vec![index])),
        }
    }
    out
}

/// One-line counts per group, e.g. `12 items: Modules 2, Types 8, Tests 2`.
pub fn summary(items: &[Item]) -> String {
    if items.is_empty() {
        return "0 items".to_string();
    }
    let mut counts: Vec<(Group, usize)> = Vec::new();
    for item in items {
        match counts.iter_mut().find(|(group, _)| *group == item.group) {
            Some((_, count)) => *count += 1,
            None => counts.push((item.group, 1)),
        }
    }
    counts.sort_by_key(|(group, _)| group.order());
    let parts: Vec<String> = counts
        .iter()
        .map(|(group, count)| format!("{} {}", group.label(), count))
        .collect();
    format!("{} items: {}", items.len(), parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Vec<(String, &'static str)> {
        vec![
            ("app/build.gradle.kts".to_string(), "android { }\n"),
            (
                "app/src/main/java/dev/rstudio/MainActivity.kt".to_string(),
                "class MainActivity : AppCompatActivity() {\n    fun onCreate() {}\n}\n",
            ),
            (
                "app/src/main/java/dev/rstudio/ui/Home.kt".to_string(),
                "@Composable\nfun HomeScreen() {}\n\nfun helper() {}\n",
            ),
            (
                "app/src/main/res/layout/activity_main.xml".to_string(),
                "<LinearLayout />\n",
            ),
            (
                "app/src/test/java/dev/rstudio/HomeTest.kt".to_string(),
                "class HomeTest {\n    fun renders() {}\n}\n",
            ),
            (
                "app/src/main/java/dev/rstudio/data/AppDatabase.kt".to_string(),
                "class AppDatabase\n",
            ),
            (
                "app/src/main/java/dev/rstudio/HomeViewModel.kt".to_string(),
                "class HomeViewModel\n",
            ),
        ]
    }

    #[test]
    fn build_groups_declarations_resources_and_modules() {
        let files = project();
        let items = build(&files, &[]);
        let groups: Vec<Group> = items.iter().map(|item| item.group).collect();
        for expected in [
            Group::Module,
            Group::Activity,
            Group::Compose,
            Group::Type,
            Group::Function,
            Group::Resource,
            Group::Test,
            Group::Database,
        ] {
            assert!(
                groups.contains(&expected),
                "missing {expected:?} in {groups:?}"
            );
        }
        // The Gradle file names its directory; the module appears once.
        assert_eq!(
            items
                .iter()
                .filter(|item| item.group == Group::Module)
                .count(),
            1
        );
    }

    #[test]
    fn composable_is_only_the_annotated_function() {
        let files = project();
        let items = build(&files, &[]);
        let compose: Vec<&str> = items
            .iter()
            .filter(|item| item.group == Group::Compose)
            .map(|item| item.name.as_str())
            .collect();
        assert_eq!(compose, ["HomeScreen"]);
        assert!(items
            .iter()
            .any(|item| item.group == Group::Function && item.name == "helper"));
    }

    #[test]
    fn query_filters_by_name_and_path() {
        let items = build(&project(), &[]);
        let by_name = grouped_indices(&items, "homescreen");
        assert_eq!(by_name.len(), 1);
        assert_eq!(items[by_name[0].1[0]].name, "HomeScreen");

        let by_path = grouped_indices(&items, "res/layout");
        assert_eq!(by_path.len(), 1);
        assert_eq!(by_path[0].0, Group::Resource);

        assert!(grouped_indices(&items, "nothing-here").is_empty());
        // An empty query keeps everything.
        let all: usize = grouped_indices(&items, "")
            .iter()
            .map(|(_, rows)| rows.len())
            .sum();
        assert_eq!(all, items.len());
    }

    #[test]
    fn summary_counts_each_group() {
        let items = build(&project(), &["app".to_string()]);
        let text = summary(&items);
        assert!(
            text.starts_with(&format!("{} items:", items.len())),
            "{text}"
        );
        assert!(text.contains("Modules 1"), "{text}");
        assert!(text.contains("Compose screens 1"), "{text}");
        assert_eq!(summary(&[]), "0 items");
    }

    #[test]
    fn modules_are_deduplicated() {
        let files = project();
        let items = build(&files, &["app".to_string(), "app".to_string()]);
        assert_eq!(
            items
                .iter()
                .filter(|item| item.group == Group::Module)
                .count(),
            1
        );
    }
}
