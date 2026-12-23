//! Module unload/reload model for the project index.
//!
//! A Gradle project is a set of modules, each either loaded into the project
//! index or not. Unloading a module only changes the in-memory index: the
//! module's files stay on disk, so the IDE can still show them in the file
//! tree and reload the module later without losing anything. This module keeps
//! that distinction explicit with separate index and disk views, and is plain
//! data manipulation so it can be tested without a project.

/// Modules known to the project index, with their loaded state.
///
/// Entries are kept sorted by module name so listings are stable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleIndex {
    /// `(module name, loaded)` pairs.
    pub modules: Vec<(String, bool)>,
}

/// Mark `name` unloaded in a copy of the index.
///
/// Unknown names are ignored: unloading only changes a module the index
/// already knows about. The result is sorted by module name.
pub fn unload(index: &ModuleIndex, name: &str) -> ModuleIndex {
    set_loaded(index, name, false)
}

/// Mark `name` loaded in a copy of the index.
///
/// The inverse of [`unload`]; unknown names are ignored and the result is
/// sorted by module name.
pub fn reload(index: &ModuleIndex, name: &str) -> ModuleIndex {
    set_loaded(index, name, true)
}

/// Files whose module is currently loaded.
///
/// A file belongs to the module named by its first path segment, so
/// `app/src/Main.kt` belongs to `app`. Input order is preserved.
pub fn indexed_files<'a>(files: &'a [String], index: &ModuleIndex) -> Vec<&'a String> {
    files
        .iter()
        .filter(|file| is_loaded(index, first_segment(file.as_str())))
        .collect()
}

/// Every file of `module`, whether the module is loaded or not.
///
/// This is the on-disk view: unloading a module removes its files from
/// [`indexed_files`] but never from here.
pub fn disk_files<'a>(files: &'a [String], module: &str) -> Vec<&'a String> {
    files
        .iter()
        .filter(|file| first_segment(file.as_str()) == module)
        .collect()
}

/// Gradle build files under `module`.
///
/// These stay on disk (and are still listed here) after the module is
/// unloaded, which is why a project can be re-synced from them later.
pub fn gradle_files<'a>(files: &'a [String], module: &str) -> Vec<&'a String> {
    disk_files(files, module)
        .into_iter()
        .filter(|file| is_gradle_file(file.as_str()))
        .collect()
}

/// One-line status for the modules panel, e.g.
/// `3 module(s), 2 loaded, 40 indexed file(s)`.
pub fn summary(files: &[String], index: &ModuleIndex) -> String {
    let loaded = index.modules.iter().filter(|(_, loaded)| *loaded).count();
    format!(
        "{} module(s), {} loaded, {} indexed file(s)",
        index.modules.len(),
        loaded,
        indexed_files(files, index).len()
    )
}

/// Shared unload/reload implementation: flip one module's state, then sort.
fn set_loaded(index: &ModuleIndex, name: &str, loaded: bool) -> ModuleIndex {
    let mut modules = index.modules.clone();
    for (module, state) in &mut modules {
        // Duplicate entries (if any) all follow the requested state.
        if module == name {
            *state = loaded;
        }
    }
    // Sort even when nothing matched so the output contract is uniform.
    modules.sort_by(|a, b| a.0.cmp(&b.0));
    ModuleIndex { modules }
}

/// First path segment, accepting both `/` and `\` separators.
fn first_segment(path: &str) -> &str {
    path.split(['/', '\\']).next().unwrap_or("")
}

/// Final path component, accepting both `/` and `\` separators.
fn file_name(path: &str) -> &str {
    match path.rfind(['/', '\\']) {
        Some(pos) => &path[pos + 1..],
        None => path,
    }
}

/// True for the Gradle files that describe a build.
fn is_gradle_file(path: &str) -> bool {
    matches!(
        file_name(path),
        "build.gradle"
            | "build.gradle.kts"
            | "settings.gradle"
            | "settings.gradle.kts"
            | "gradle.properties"
    )
}

/// True when the index has a loaded entry for `module`.
fn is_loaded(index: &ModuleIndex, module: &str) -> bool {
    index
        .modules
        .iter()
        .any(|(name, loaded)| name == module && *loaded)
}

/// Module a path belongs to: its first segment (`app/src/Main.kt` -> `app`).
pub fn module_of(path: &str) -> &str {
    first_segment(path)
}

/// True when `path` may stay in the index.
///
/// A module the index does not know about stays indexed: an empty index must
/// not hide the whole project. Only a module that is known and unloaded
/// removes its files.
pub fn is_indexed(index: &ModuleIndex, path: &str) -> bool {
    let module = module_of(path);
    !index
        .modules
        .iter()
        .any(|(name, loaded)| name == module && !*loaded)
}

/// Rebuild the module list from a sync, keeping each module's loaded state.
///
/// Modules that disappeared are dropped, new ones start loaded, and a module
/// that was unloaded stays unloaded across a resync.
pub fn reindexed(index: &ModuleIndex, names: &[String]) -> ModuleIndex {
    let mut modules: Vec<(String, bool)> = names
        .iter()
        .map(|name| {
            let loaded = index
                .modules
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, loaded)| *loaded)
                .unwrap_or(true);
            (name.clone(), loaded)
        })
        .collect();
    modules.sort_by(|a, b| a.0.cmp(&b.0));
    modules.dedup_by(|a, b| a.0 == b.0);
    ModuleIndex { modules }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    fn sample_index(entries: &[(&str, bool)]) -> ModuleIndex {
        ModuleIndex {
            modules: entries
                .iter()
                .map(|(name, loaded)| (name.to_string(), *loaded))
                .collect(),
        }
    }

    #[test]
    fn unload_marks_module_unloaded() {
        let index = sample_index(&[("app", true), ("lib", true)]);
        let result = unload(&index, "app");
        assert_eq!(
            result.modules,
            vec![("app".to_string(), false), ("lib".to_string(), true)]
        );
        // The input is a snapshot and must not be mutated.
        assert_eq!(index.modules[0], ("app".to_string(), true));
    }

    #[test]
    fn reload_restores_module() {
        let index = sample_index(&[("app", false), ("lib", true)]);
        let result = reload(&index, "app");
        assert_eq!(
            result.modules,
            vec![("app".to_string(), true), ("lib".to_string(), true)]
        );
    }

    #[test]
    fn indexed_files_exclude_unloaded_module() {
        let files = files(&["app/src/Main.kt", "app/build.gradle", "lib/src/Lib.kt"]);
        let index = unload(&sample_index(&[("app", true), ("lib", true)]), "app");
        let indexed = indexed_files(&files, &index);
        assert_eq!(
            indexed,
            vec![&"lib/src/Lib.kt".to_string()],
            "only the loaded module's files stay indexed"
        );
    }

    #[test]
    fn disk_files_still_list_unloaded_module() {
        let files = files(&["app/src/Main.kt", "app/build.gradle", "lib/src/Lib.kt"]);
        // Unload first: the disk view must not care about the index state.
        let _ = unload(&sample_index(&[("app", true), ("lib", true)]), "app");
        assert_eq!(
            disk_files(&files, "app"),
            vec![
                &"app/src/Main.kt".to_string(),
                &"app/build.gradle".to_string()
            ],
            "unloading only affects the index, not the disk view"
        );
        // A prefix that is not a whole segment must not match.
        assert!(disk_files(&files, "ap").is_empty());
    }

    #[test]
    fn gradle_files_remain_after_unload() {
        let files = files(&[
            "app/build.gradle",
            "app/build.gradle.kts",
            "app/settings.gradle",
            "app/settings.gradle.kts",
            "app/gradle.properties",
            "app/src/Main.kt",
            "app/sub/build.gradle",
            "lib/build.gradle",
        ]);
        let index = unload(&sample_index(&[("app", true)]), "app");
        assert!(indexed_files(&files, &index).is_empty());
        assert_eq!(
            gradle_files(&files, "app"),
            vec![
                &"app/build.gradle".to_string(),
                &"app/build.gradle.kts".to_string(),
                &"app/settings.gradle".to_string(),
                &"app/settings.gradle.kts".to_string(),
                &"app/gradle.properties".to_string(),
                &"app/sub/build.gradle".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_modules_loaded_and_indexed() {
        let files = files(&[
            "app/src/Main.kt",
            "app/build.gradle",
            "lib/src/Lib.kt",
            "feature/src/Feature.kt",
        ]);
        let index = sample_index(&[("app", true), ("lib", true), ("feature", false)]);
        assert_eq!(
            summary(&files, &index),
            "3 module(s), 2 loaded, 3 indexed file(s)"
        );
    }

    #[test]
    fn names_are_sorted_after_unload_and_reload() {
        let index = sample_index(&[("zeta", true), ("alpha", true), ("mid", true)]);
        let unloaded = unload(&index, "zeta");
        assert_eq!(
            unloaded
                .modules
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "mid", "zeta"]
        );
        let reloaded = reload(&unloaded, "zeta");
        assert_eq!(
            reloaded
                .modules
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "mid", "zeta"]
        );
    }

    #[test]
    fn unknown_module_is_ignored() {
        let index = sample_index(&[("app", true)]);
        assert_eq!(unload(&index, "missing"), sample_index(&[("app", true)]));
        assert_eq!(reload(&index, "missing"), sample_index(&[("app", true)]));
    }

    #[test]
    fn empty_inputs() {
        let index = ModuleIndex {
            modules: Vec::new(),
        };
        let files: Vec<String> = Vec::new();
        assert!(indexed_files(&files, &index).is_empty());
        assert!(disk_files(&files, "app").is_empty());
        assert!(gradle_files(&files, "app").is_empty());
        assert_eq!(unload(&index, "app"), index);
        assert_eq!(
            summary(&files, &index),
            "0 module(s), 0 loaded, 0 indexed file(s)"
        );
    }

    #[test]
    fn windows_separators_are_understood() {
        let files = files(&[r"app\src\Main.kt", r"app\build.gradle"]);
        let index = sample_index(&[("app", true)]);
        assert_eq!(indexed_files(&files, &index).len(), 2);
        assert_eq!(
            gradle_files(&files, "app"),
            vec![&r"app\build.gradle".to_string()]
        );
    }

    #[test]
    fn is_indexed_only_hides_known_unloaded_modules() {
        let index = sample_index(&[("app", true), ("lib", false)]);
        assert!(is_indexed(&index, "app/src/Main.kt"));
        assert!(!is_indexed(&index, "lib/src/Lib.kt"));
        assert!(!is_indexed(&index, r"lib\src\Lib.kt"));
        // Unknown modules and an empty index must not hide the project.
        assert!(is_indexed(&index, "feature/src/Feature.kt"));
        assert!(is_indexed(
            &ModuleIndex {
                modules: Vec::new()
            },
            "app/src/Main.kt"
        ));
        assert_eq!(module_of(r"lib\src\Lib.kt"), "lib");
    }

    #[test]
    fn reindexed_keeps_unloaded_state_and_updates_the_module_list() {
        let index = sample_index(&[("app", true), ("lib", false), ("gone", true)]);
        let names = ["app", "lib", "new"].map(str::to_string);
        assert_eq!(
            reindexed(&index, &names),
            sample_index(&[("app", true), ("lib", false), ("new", true)])
        );
    }
}
