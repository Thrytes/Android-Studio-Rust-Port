//! Android project view: regroup a module's files the way Android Studio does.
//!
//! The disk hierarchy shows what is on disk (`src/main/java/...`); the Android
//! view regroups the same files by kind - manifests, Kotlin, Java, resources,
//! Gradle - with the module as the root. A flavor's resources are the subset
//! under `<module>/src/<flavor>/res/`, which is what the flavor selector in the
//! view filters to.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/androidview.rs`).

/// Canonical group order shown in the Android view; also the sort order.
const GROUP_ORDER: [&str; 6] = ["manifests", "kotlin", "java", "res", "gradle", "other"];

/// Files that belong to the `gradle` group, matched by file name.
const GRADLE_FILES: [&str; 5] = [
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "gradle.properties",
];

/// One file row in the Android view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// File path as supplied by the caller, so the row still opens the file.
    pub path: String,
    /// Android view group: manifests, kotlin, java, res, gradle or other.
    pub group: String,
    /// Nesting below the module directory: the module is 0, each segment +1.
    pub depth: usize,
}

/// Group a file for the Android view.
///
/// Name and location beat extension: `build.gradle.kts` is Gradle even though
/// it ends in `.kts`, and a file under `res/` is a resource even when its
/// extension looks like source. Comparisons are case-insensitive because the
/// project paths come from Windows.
pub fn group_of(path: &str) -> &'static str {
    let parts = segments(path);
    let Some(name) = parts.last() else {
        return "other";
    };
    let name = name.to_ascii_lowercase();
    if name == "androidmanifest.xml" {
        return "manifests";
    }
    if GRADLE_FILES.contains(&name.as_str()) {
        return "gradle";
    }
    // Only directory segments count: a file literally named `res` is not a
    // resource directory.
    if parts[..parts.len() - 1]
        .iter()
        .any(|segment| segment.eq_ignore_ascii_case("res"))
    {
        return "res";
    }
    if name.ends_with(".kt") || name.ends_with(".kts") {
        return "kotlin";
    }
    if name.ends_with(".java") {
        return "java";
    }
    "other"
}

/// Files of `module` regrouped for the Android view.
///
/// Files outside the module directory are dropped. Rows are ordered by group
/// (the order the view shows) and then by path so the tree is stable.
pub fn android_view(files: &[String], module: &str) -> Vec<Node> {
    let module = segments(module);
    let mut nodes: Vec<Node> = files
        .iter()
        .filter_map(|file| {
            let parts = segments(file);
            let end = module_end(&parts, &module)?;
            Some(Node {
                path: file.clone(),
                group: group_of(file).to_string(),
                depth: parts.len() - end,
            })
        })
        .collect();
    nodes.sort_by(|a, b| {
        group_rank(&a.group)
            .cmp(&group_rank(&b.group))
            .then_with(|| a.path.cmp(&b.path))
    });
    nodes
}

/// Resource files of one flavor: `<module>/src/<flavor>/res/...`.
///
/// Returns the caller's paths sorted, or an empty list when the flavor has no
/// resources in this module.
pub fn flavor_resources(files: &[String], module: &str, flavor: &str) -> Vec<String> {
    let module = segments(module);
    let mut resources: Vec<String> = files
        .iter()
        .filter(|file| {
            let parts = segments(file);
            let Some(end) = module_end(&parts, &module) else {
                return false;
            };
            // At least four segments after the module: src, flavor, res and
            // then the file itself (or a directory containing it).
            parts.len() > end + 3
                && parts[end].eq_ignore_ascii_case("src")
                && parts[end + 1].eq_ignore_ascii_case(flavor)
                && parts[end + 2].eq_ignore_ascii_case("res")
        })
        .cloned()
        .collect();
    resources.sort();
    resources
}

/// Render rows as indented lines: two spaces per depth, then the file name.
pub fn flatten(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .map(|node| {
            let name = segments(&node.path).last().copied().unwrap_or("");
            format!("{}{name}", "  ".repeat(node.depth))
        })
        .collect()
}

/// One-line count for the view header: `12 file(s): 1 manifests, 5 kotlin`.
///
/// Groups appear in view order and zero counts are omitted; an empty view
/// prints just `0 file(s)`.
pub fn summary(nodes: &[Node]) -> String {
    let header = format!("{} file(s)", nodes.len());
    let mut parts: Vec<String> = Vec::new();
    for group in GROUP_ORDER {
        let count = nodes.iter().filter(|node| node.group == group).count();
        if count > 0 {
            parts.push(format!("{count} {group}"));
        }
    }
    // A caller-made group outside the canonical list is still reported, in
    // first-seen order, instead of being silently dropped from the total.
    let mut extras: Vec<&str> = Vec::new();
    for node in nodes {
        let group = node.group.as_str();
        if !GROUP_ORDER.contains(&group) && !extras.contains(&group) {
            extras.push(group);
        }
    }
    for group in extras {
        let count = nodes.iter().filter(|node| node.group == group).count();
        parts.push(format!("{count} {group}"));
    }
    if parts.is_empty() {
        header
    } else {
        format!("{header}: {}", parts.join(", "))
    }
}

/// Split a path on both separators, dropping empty and `.` segments.
fn segments(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect()
}

/// Index just past `module` in `parts`, or `None` when nothing is under it.
///
/// The module directory is the match that owns `src`; an ancestor directory or
/// a Kotlin package can share the module's name, so that match wins over the
/// first one. Comparison is case-insensitive, like the Windows filesystem.
fn module_end(parts: &[&str], module: &[&str]) -> Option<usize> {
    if module.is_empty() {
        return None;
    }
    let mut first = None;
    for start in 0..parts.len() {
        let end = start + module.len();
        // Nothing after the match means the path is the module itself.
        if end >= parts.len() {
            break;
        }
        let matches = module
            .iter()
            .zip(&parts[start..end])
            .all(|(want, got)| want.eq_ignore_ascii_case(got));
        if !matches {
            continue;
        }
        if parts[end].eq_ignore_ascii_case("src") {
            return Some(end);
        }
        if first.is_none() {
            first = Some(end);
        }
    }
    first
}

/// Position of a group in the view order; unknown groups sort last.
fn group_rank(group: &str) -> usize {
    GROUP_ORDER
        .iter()
        .position(|known| *known == group)
        .unwrap_or(GROUP_ORDER.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    #[test]
    fn groups_manifest_and_gradle() {
        assert_eq!(group_of("app/src/main/AndroidManifest.xml"), "manifests");
        assert_eq!(group_of(r"app\src\main\AndroidManifest.xml"), "manifests");
        assert_eq!(group_of("app/build.gradle"), "gradle");
        assert_eq!(group_of("app/build.gradle.kts"), "gradle");
        assert_eq!(group_of("settings.gradle"), "gradle");
        assert_eq!(group_of("settings.gradle.kts"), "gradle");
        assert_eq!(group_of("gradle.properties"), "gradle");
    }

    #[test]
    fn groups_sources_resources_and_other() {
        assert_eq!(group_of("app/src/main/java/com/example/Main.kt"), "kotlin");
        assert_eq!(
            group_of("app/src/main/kotlin/com/example/Main.kts"),
            "kotlin"
        );
        assert_eq!(group_of("app/src/main/java/com/example/Main.java"), "java");
        assert_eq!(group_of("app/src/main/res/layout/activity_main.xml"), "res");
        // Location beats extension: a stray source-looking file under res is
        // still a resource.
        assert_eq!(group_of("app/src/main/res/raw/notes.kt"), "res");
        assert_eq!(group_of("README.md"), "other");
        assert_eq!(group_of(""), "other");
    }

    #[test]
    fn android_view_keeps_only_the_module() {
        let view = android_view(
            &files(&[
                "app/src/main/AndroidManifest.xml",
                "lib/src/main/AndroidManifest.xml",
                r"D:\PROJECTS\DEMO\app\src\main\AndroidManifest.xml",
            ]),
            "app",
        );
        assert_eq!(view.len(), 2);
        // Same group, so plain path order: `D:` sorts before `app/`.
        assert_eq!(
            view[0].path,
            r"D:\PROJECTS\DEMO\app\src\main\AndroidManifest.xml"
        );
        assert_eq!(view[1].path, "app/src/main/AndroidManifest.xml");
    }

    #[test]
    fn android_view_sorts_by_group_then_path() {
        let view = android_view(
            &files(&[
                "app/src/main/res/values/strings.xml",
                "app/src/main/java/com/example/Main.java",
                "app/src/main/java/com/example/Main.kt",
                "app/build.gradle.kts",
                "app/src/main/AndroidManifest.xml",
                "app/README.md",
                "app/src/main/res/drawable/icon.png",
            ]),
            "app",
        );
        let paths: Vec<&str> = view.iter().map(|node| node.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "app/src/main/AndroidManifest.xml",
                "app/src/main/java/com/example/Main.kt",
                "app/src/main/java/com/example/Main.java",
                "app/src/main/res/drawable/icon.png",
                "app/src/main/res/values/strings.xml",
                "app/build.gradle.kts",
                "app/README.md",
            ]
        );
        let groups: Vec<&str> = view.iter().map(|node| node.group.as_str()).collect();
        assert_eq!(
            groups,
            vec![
                "manifests",
                "kotlin",
                "java",
                "res",
                "res",
                "gradle",
                "other"
            ]
        );
    }

    #[test]
    fn android_view_depth_counts_from_the_module() {
        let view = android_view(
            &files(&[
                "app/src/main/AndroidManifest.xml",
                "app/build.gradle.kts",
                r"D:\PROJECTS\DEMO\app\src\main\res\values\strings.xml",
            ]),
            "app",
        );
        let depth = |path: &str| {
            view.iter()
                .find(|node| node.path == path)
                .map(|node| node.depth)
                .unwrap()
        };
        assert_eq!(depth("app/src/main/AndroidManifest.xml"), 3);
        assert_eq!(depth("app/build.gradle.kts"), 1);
        assert_eq!(
            depth(r"D:\PROJECTS\DEMO\app\src\main\res\values\strings.xml"),
            5
        );
    }

    #[test]
    fn flavor_resources_filters_flavor_res() {
        let all = files(&[
            "app/src/free/res/values/strings.xml",
            "app/src/free/res/drawable/icon.png",
            "app/src/free/java/com/example/Free.kt",
            "app/src/paid/res/values/strings.xml",
            "lib/src/free/res/values/strings.xml",
        ]);
        assert_eq!(
            flavor_resources(&all, "app", "free"),
            vec![
                "app/src/free/res/drawable/icon.png",
                "app/src/free/res/values/strings.xml",
            ]
        );
    }

    #[test]
    fn flavor_resources_empty_when_flavor_has_none() {
        let all = files(&["app/src/free/res/values/strings.xml"]);
        assert!(flavor_resources(&all, "app", "paid").is_empty());
        assert!(flavor_resources(&[], "app", "free").is_empty());
    }

    #[test]
    fn flatten_indents_by_depth() {
        let nodes = vec![
            Node {
                path: "app/src/main/AndroidManifest.xml".to_string(),
                group: "manifests".to_string(),
                depth: 3,
            },
            Node {
                path: r"app\build.gradle.kts".to_string(),
                group: "gradle".to_string(),
                depth: 1,
            },
            Node {
                path: "app".to_string(),
                group: "other".to_string(),
                depth: 0,
            },
        ];
        assert_eq!(
            flatten(&nodes),
            vec!["      AndroidManifest.xml", "  build.gradle.kts", "app",]
        );
    }

    #[test]
    fn summary_counts_by_group_in_view_order() {
        let nodes = android_view(
            &files(&[
                "app/src/main/java/com/example/Main.kt",
                "app/src/main/java/com/example/Other.kt",
                "app/src/main/AndroidManifest.xml",
            ]),
            "app",
        );
        assert_eq!(summary(&nodes), "3 file(s): 1 manifests, 2 kotlin");
    }

    #[test]
    fn empty_view_has_no_rows() {
        assert!(android_view(&[], "app").is_empty());
        assert!(android_view(&files(&["app"]), "app").is_empty());
        assert!(flatten(&[]).is_empty());
        assert_eq!(summary(&[]), "0 file(s)");
    }
}
