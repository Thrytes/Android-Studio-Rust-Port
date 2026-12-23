//! Convention plugin authoring (RS-504).
//!
//! An app module applies a plugin by id, while the class that implements it
//! lives in build logic as `register("id") { Class() }` or a plain
//! `class Name`. This module pairs the two so the editor can jump from the
//! `id("...")` application to its implementation, and lists every apply site
//! for an id. Parsing is deliberately line-oriented text matching: Gradle
//! scripts are never evaluated and no external crates are used.

/// One convention plugin: an applied id and the class implementing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugin {
    pub id: String,
    pub class: String,
    pub path: String,
}

/// Pair every applied id with its implementation.
///
/// `register("id") { Class() }` is collected from all files because build
/// logic usually sits in a different module than the app applying the id.
/// A plain `class Name` declaration pairs with ids in its own file, or with
/// the only class in the input when nothing else identifies it. Ids without
/// an implementation are dropped and the result is sorted by id.
pub fn parse(files: &[(String, &str)]) -> Vec<Plugin> {
    let registered = registrations(files);
    let declared = declared_classes(files);
    let only_class = single_class(&declared);

    let mut plugins: Vec<Plugin> = Vec::new();
    for (path, text) in files {
        for id in ids(text) {
            let (class, implementation_path) = if let Some((_, class, register_path)) =
                registered.iter().find(|(known, _, _)| known == &id)
            {
                (class.clone(), register_path.clone())
            } else if let Some((class_path, class)) = declared
                .iter()
                .find(|(file, _)| file == path)
                .or(only_class.as_ref())
            {
                (class.clone(), class_path.clone())
            } else {
                continue;
            };

            let plugin = Plugin {
                id,
                class,
                path: implementation_path,
            };
            // The same id can be applied by several modules while the
            // implementation is a single file, so keep one entry per id+path.
            if !plugins
                .iter()
                .any(|known| known.id == plugin.id && known.path == plugin.path)
            {
                plugins.push(plugin);
            }
        }
    }

    plugins.sort_by(|left, right| left.id.cmp(&right.id));
    plugins
}

/// Every application of `id` as `(path, 1-based line)`, sorted.
///
/// Both the plugins-block form `id("x")` and the script form
/// `apply(plugin = "x")` count.
pub fn apply_sites(files: &[(String, &str)], id: &str) -> Vec<(String, usize)> {
    let needles = [format!("id(\"{id}\")"), format!("apply(plugin = \"{id}\")")];
    let mut sites = Vec::new();
    for (path, text) in files {
        for (index, line) in text.lines().enumerate() {
            // A commented-out application is not an application.
            if line.trim_start().starts_with("//") {
                continue;
            }
            if needles.iter().any(|needle| line.contains(needle)) {
                sites.push((path.clone(), index + 1));
            }
        }
    }
    sites.sort();
    sites
}

/// Where a plugin is implemented: a file and a 1-based line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub line: usize,
}

/// Implementation location for `id`, matching what [`parse`] paired.
///
/// A `register("id") { Class() }` line wins because it names the id itself;
/// otherwise the `class Name` declaration of the paired class is located.
pub fn implementation_location(files: &[(String, &str)], id: &str) -> Option<Location> {
    let registered = format!("register(\"{id}\")");
    for (path, text) in files {
        for (index, line) in text.lines().enumerate() {
            if line.contains(&registered) {
                return Some(Location {
                    path: path.clone(),
                    line: index + 1,
                });
            }
        }
    }
    let plugins = parse(files);
    let plugin = implementation(&plugins, id)?;
    let text = files
        .iter()
        .find(|(path, _)| path == &plugin.path)
        .map(|(_, text)| *text)?;
    let line = text
        .lines()
        .position(|line| declared_class(line).as_deref() == Some(plugin.class.as_str()))?
        + 1;
    Some(Location {
        path: plugin.path.clone(),
        line,
    })
}

/// Resolve "go to implementation" at `path:line`.
///
/// Returns the id applied on that line and where it is implemented, or
/// `None` for a commented line, an unknown file, a line without an id or an
/// id without a discoverable implementation.
pub fn jump_target(
    files: &[(String, &str)],
    path: &str,
    line: usize,
) -> Option<(String, Location)> {
    let text = files
        .iter()
        .find(|(known, _)| known == path)
        .map(|(_, text)| *text)?;
    let clicked = text.lines().nth(line.checked_sub(1)?)?;
    if clicked.trim_start().starts_with("//") {
        return None;
    }
    let id = ids(clicked).into_iter().next()?;
    let location = implementation_location(files, &id)?;
    Some((id, location))
}

/// The plugin registered for `id`, if it was discovered.
pub fn implementation<'a>(plugins: &'a [Plugin], id: &str) -> Option<&'a Plugin> {
    plugins.iter().find(|plugin| plugin.id == id)
}

/// Whether an id names a convention plugin.
pub fn is_convention(id: &str) -> bool {
    id.contains("convention")
}

/// One-line count of the convention plugins, e.g. `3 convention plugin(s)`.
pub fn summary(plugins: &[Plugin]) -> String {
    let count = plugins
        .iter()
        .filter(|plugin| is_convention(&plugin.id))
        .count();
    format!("{count} convention plugin(s)")
}

/// `register("id") { Class() }` entries as `(id, class, path)`.
fn registrations(files: &[(String, &str)]) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (path, text) in files {
        for (id, class) in registrations_in(text) {
            // A repeated registration for one id is dead code; keep the first.
            if !out.iter().any(|(known, _, _)| known == &id) {
                out.push((id, class, path.clone()));
            }
        }
    }
    out
}

/// Registration blocks in one file.
fn registrations_in(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("register(\"") {
        let after = &rest[start + "register(\"".len()..];
        let Some(end) = after.find("\")") else {
            break;
        };
        let id = &after[..end];
        let tail = &after[end + 2..];
        if let Some(class) = block_call(tail) {
            out.push((id.to_string(), class));
        }
        rest = tail;
    }
    out
}

/// First `Name(` call inside the next brace block.
fn block_call(text: &str) -> Option<String> {
    let open = text.find('{')?;
    let body = &text[open + 1..];
    let close = body.find('}').unwrap_or(body.len());
    call_name(&body[..close])
}

/// Leading `Name(` of a block body, e.g. `AppConventionPlugin()`.
fn call_name(text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    let name: String = trimmed
        .chars()
        .take_while(|character| {
            character.is_alphanumeric() || *character == '_' || *character == '.'
        })
        .collect();
    if name.is_empty() {
        return None;
    }
    let rest = trimmed[name.len()..].trim_start();
    rest.starts_with('(').then_some(name)
}

/// Every distinct applied id in a file, in source order.
///
/// Both `id("...")` and `apply(plugin = "...")` are applications.
fn ids(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        // A commented-out application is not an application.
        if line.trim_start().starts_with("//") {
            continue;
        }
        for pattern in ["id(\"", "apply(plugin = \""] {
            let mut rest = line;
            while let Some(start) = rest.find(pattern) {
                let after = &rest[start + pattern.len()..];
                let Some(end) = after.find('"') else {
                    break;
                };
                let id = &after[..end];
                if !out.iter().any(|known| known == id) {
                    out.push(id.to_string());
                }
                rest = &after[end + 1..];
            }
        }
    }
    out
}

/// `class Name` declarations as `(path, class)`.
fn declared_classes(files: &[(String, &str)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (path, text) in files {
        if let Some(class) = declared_class(text) {
            out.push((path.clone(), class));
        }
    }
    out
}

/// First `class Name` declaration in one file.
fn declared_class(text: &str) -> Option<String> {
    let mut words =
        text.split(|character: char| !(character.is_alphanumeric() || character == '_'));
    while let Some(word) = words.next() {
        if word == "class" {
            if let Some(name) = words.find(|word| !word.is_empty()) {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// The sole class declaration in the input, if there is exactly one.
fn single_class(declared: &[(String, String)]) -> Option<(String, String)> {
    match declared {
        [only] => Some(only.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file<'a>(path: &str, text: &'a str) -> (String, &'a str) {
        (path.to_string(), text)
    }

    fn plugin(id: &str, class: &str) -> Plugin {
        Plugin {
            id: id.to_string(),
            class: class.to_string(),
            path: "build.gradle.kts".to_string(),
        }
    }

    #[test]
    fn parse_pairs_an_id_with_its_registration() {
        let files = [file(
            "app/build.gradle.kts",
            "plugins {\n    id(\"com.app.convention\")\n}\n\nregister(\"com.app.convention\") { AppConventionPlugin() }\n",
        )];
        assert_eq!(
            parse(&files),
            vec![Plugin {
                id: "com.app.convention".to_string(),
                class: "AppConventionPlugin".to_string(),
                path: "app/build.gradle.kts".to_string(),
            }]
        );
    }

    #[test]
    fn parse_pairs_an_id_with_a_class_declaration() {
        let files = [file(
            "build-logic/src/main/kotlin/AppConventionPlugin.kt",
            "class AppConventionPlugin : Plugin<Gradle>\n\nplugins {\n    id(\"com.app.convention\")\n}\n",
        )];
        let plugins = parse(&files);
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].class, "AppConventionPlugin");
        assert_eq!(
            plugins[0].path,
            "build-logic/src/main/kotlin/AppConventionPlugin.kt"
        );
    }

    #[test]
    fn parse_finds_a_registration_in_build_logic() {
        let files = [
            file(
                "app/build.gradle.kts",
                "plugins {\n    id(\"com.app.convention\")\n}\n",
            ),
            file(
                "build-logic/src/main/kotlin/convention.gradle.kts",
                "register(\"com.app.convention\") { AppConventionPlugin() }\n",
            ),
        ];
        let plugins = parse(&files);
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].id, "com.app.convention");
        assert_eq!(
            plugins[0].path,
            "build-logic/src/main/kotlin/convention.gradle.kts"
        );
    }

    #[test]
    fn parse_drops_an_id_without_an_implementation() {
        let files = [file(
            "app/build.gradle.kts",
            "plugins {\n    id(\"com.app.convention\")\n}\n",
        )];
        assert!(parse(&files).is_empty());
    }

    #[test]
    fn apply_sites_reports_every_use() {
        let files = [
            file(
                "app/build.gradle.kts",
                "plugins {\n    id(\"com.app.convention\")\n    id(\"com.app.other\")\n}\n",
            ),
            file(
                "feature/build.gradle.kts",
                "\nplugins { id(\"com.app.convention\") }\n",
            ),
        ];
        assert_eq!(
            apply_sites(&files, "com.app.convention"),
            vec![
                ("app/build.gradle.kts".to_string(), 2),
                ("feature/build.gradle.kts".to_string(), 2),
            ]
        );
    }

    #[test]
    fn implementation_finds_the_plugin_by_id() {
        let plugins = vec![
            plugin("com.app.convention", "AppConventionPlugin"),
            plugin("com.app.other", "OtherPlugin"),
        ];
        let found = implementation(&plugins, "com.app.convention").unwrap();
        assert_eq!(found.class, "AppConventionPlugin");
    }

    #[test]
    fn implementation_is_none_for_an_unknown_id() {
        let plugins = vec![plugin("com.app.convention", "AppConventionPlugin")];
        assert!(implementation(&plugins, "com.app.missing").is_none());
    }

    #[test]
    fn is_convention_matches_convention_ids() {
        assert!(is_convention("com.app.convention"));
        assert!(!is_convention("com.app.android.application"));
    }

    #[test]
    fn summary_counts_only_convention_plugins() {
        let plugins = vec![
            plugin("com.app.convention", "AppConventionPlugin"),
            plugin("com.app.android.application", "ApplicationPlugin"),
            plugin("com.other.convention", "OtherConventionPlugin"),
        ];
        assert_eq!(summary(&plugins), "2 convention plugin(s)");
    }

    #[test]
    fn empty_input_has_no_plugins() {
        let files: Vec<(String, &str)> = Vec::new();
        assert!(parse(&files).is_empty());
        assert!(apply_sites(&files, "com.app.convention").is_empty());
        assert!(implementation(&[], "com.app.convention").is_none());
        assert_eq!(summary(&[]), "0 convention plugin(s)");
        assert!(implementation_location(&files, "com.app.convention").is_none());
        assert!(jump_target(&files, "app/build.gradle.kts", 1).is_none());
    }

    #[test]
    fn apply_plugin_form_is_an_application() {
        let files = [
            file(
                "app/build.gradle.kts",
                "plugins {\n    id(\"com.app.convention\")\n}\napply(plugin = \"com.app.convention\")\n",
            ),
            file(
                "build-logic/src/main/kotlin/convention.gradle.kts",
                "register(\"com.app.convention\") { AppConventionPlugin() }\n",
            ),
        ];
        assert_eq!(
            apply_sites(&files, "com.app.convention"),
            vec![
                ("app/build.gradle.kts".to_string(), 2),
                ("app/build.gradle.kts".to_string(), 4),
            ]
        );
        assert_eq!(parse(&files).len(), 1);
    }

    #[test]
    fn implementation_location_finds_the_registration_line() {
        let files = [
            file(
                "app/build.gradle.kts",
                "plugins {\n    id(\"com.app.convention\")\n}\n",
            ),
            file(
                "build-logic/src/main/kotlin/convention.gradle.kts",
                "// registrations\nregister(\"com.app.convention\") { AppConventionPlugin() }\n",
            ),
        ];
        assert_eq!(
            implementation_location(&files, "com.app.convention"),
            Some(Location {
                path: "build-logic/src/main/kotlin/convention.gradle.kts".to_string(),
                line: 2,
            })
        );
    }

    #[test]
    fn implementation_location_falls_back_to_the_class_declaration() {
        let files = [file(
            "build-logic/src/main/kotlin/AppConventionPlugin.kt",
            "// header\n\nclass AppConventionPlugin : Plugin<Gradle>\n\nplugins {\n    id(\"com.app.convention\")\n}\n",
        )];
        assert_eq!(
            implementation_location(&files, "com.app.convention"),
            Some(Location {
                path: "build-logic/src/main/kotlin/AppConventionPlugin.kt".to_string(),
                line: 3,
            })
        );
    }

    #[test]
    fn jump_target_goes_from_the_application_line_to_the_implementation() {
        let files = [
            file(
                "app/build.gradle.kts",
                "plugins {\n    id(\"com.app.convention\")\n}\n",
            ),
            file(
                "build-logic/src/main/kotlin/convention.gradle.kts",
                "register(\"com.app.convention\") { AppConventionPlugin() }\n",
            ),
        ];
        assert_eq!(
            jump_target(&files, "app/build.gradle.kts", 2),
            Some((
                "com.app.convention".to_string(),
                Location {
                    path: "build-logic/src/main/kotlin/convention.gradle.kts".to_string(),
                    line: 1,
                }
            ))
        );
        // A comment, an id-less line and an unknown file have no target.
        assert!(jump_target(&files, "app/build.gradle.kts", 1).is_none());
        assert!(jump_target(&files, "app/build.gradle.kts", 999).is_none());
        assert!(jump_target(&files, "missing.gradle.kts", 1).is_none());
        let unpaired = [file("app/build.gradle.kts", "id(\"com.app.orphan\")\n")];
        assert!(jump_target(&unpaired, "app/build.gradle.kts", 1).is_none());
        let commented = [file(
            "app/build.gradle.kts",
            "// id(\"com.app.convention\")\n",
        )];
        assert!(jump_target(&commented, "app/build.gradle.kts", 1).is_none());
    }
}
