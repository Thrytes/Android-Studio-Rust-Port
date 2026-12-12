//! Gradle dependency locking: parse `gradle.lockfile`, upgrade one module and
//! show the exact lock diff.
//!
//! A `gradle.lockfile` pins every resolved dependency for reproducible builds.
//! It holds one `group:artifact:version=configuration,...` line per module plus
//! an `empty=...` line for configurations without dependencies. Keeping the
//! lock state as plain values lets the studio show what an upgrade would change
//! before Gradle rewrites the file.

use std::collections::HashMap;

/// One locked dependency: Maven module coordinates and the pinned version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockEntry {
    /// `group:artifact`, e.g. `androidx.core:core`.
    pub module: String,
    /// Locked version, e.g. `1.12.0`.
    pub version: String,
}

/// Parse a `gradle.lockfile` into sorted, deduplicated entries.
///
/// Comments (`#`) and the `empty=` marker are not dependencies, and malformed
/// lines are skipped rather than rejected: an editor must still render a
/// lockfile that Gradle itself would refuse.
pub fn parse(text: &str) -> Vec<LockEntry> {
    let mut entries = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // The right-hand side lists configurations; only the coordinates on
        // the left identify the locked module.
        let Some((coordinates, _configurations)) = line.split_once('=') else {
            continue;
        };
        let coordinates = coordinates.trim();
        // `empty=` records configurations that resolved no dependencies.
        if coordinates.is_empty() || coordinates == "empty" {
            continue;
        }
        // The version is the last colon segment. A Maven group may itself
        // contain colons, so split from the right.
        let Some((module, version)) = coordinates.rsplit_once(':') else {
            continue;
        };
        if module.is_empty() || version.is_empty() {
            continue;
        }
        entries.push(LockEntry {
            module: module.to_string(),
            version: version.to_string(),
        });
    }

    sort_dedupe(&mut entries);
    entries
}

/// Pin `module` to `version`, replacing its old lock or appending a new one.
pub fn upgrade(entries: &[LockEntry], module: &str, version: &str) -> Vec<LockEntry> {
    let mut result = Vec::with_capacity(entries.len() + 1);
    let mut replaced = false;

    for entry in entries {
        if entry.module == module {
            // Collapse duplicate lines for the same module into one new pin.
            if !replaced {
                result.push(LockEntry {
                    module: module.to_string(),
                    version: version.to_string(),
                });
                replaced = true;
            }
        } else {
            result.push(entry.clone());
        }
    }

    if !replaced {
        result.push(LockEntry {
            module: module.to_string(),
            version: version.to_string(),
        });
    }

    sort_dedupe(&mut result);
    result
}

/// Render the lock changes between two states.
///
/// Each line is `+ module:version` for an added module, `- module:version` for
/// a removed one and `~ module: old -> new` for a version change. Sorting puts
/// all additions first, then removals, then changes, so the output reads like a
/// patch and is stable across runs.
pub fn diff(old: &[LockEntry], new: &[LockEntry]) -> Vec<String> {
    let old_map = by_module(old);
    let new_map = by_module(new);
    let mut changes = Vec::new();

    for (module, version) in &new_map {
        match old_map.get(module) {
            None => changes.push(format!("+ {module}:{version}")),
            Some(previous) if previous != version => {
                changes.push(format!("~ {module}: {previous} -> {version}"));
            }
            // Unchanged pins are not part of the diff.
            Some(_) => {}
        }
    }
    for (module, version) in &old_map {
        if !new_map.contains_key(module) {
            changes.push(format!("- {module}:{version}"));
        }
    }

    changes.sort_by(|a, b| {
        kind_rank(a)
            .cmp(&kind_rank(b))
            .then_with(|| a.cmp(b))
    });
    changes
}

/// One-line count of a diff, e.g. `+2 -1 ~3`.
pub fn summary(diff: &[String]) -> String {
    let mut added = 0;
    let mut removed = 0;
    let mut changed = 0;

    for line in diff {
        match line.as_bytes().first() {
            Some(b'+') => added += 1,
            Some(b'-') => removed += 1,
            Some(b'~') => changed += 1,
            _ => {}
        }
    }

    format!("+{added} -{removed} ~{changed}")
}

/// Gradle command that regenerates or updates the lock state.
pub fn lock_command(mode: &str) -> String {
    match mode {
        // Rewrite every lockfile from the current resolution result.
        "all" => "./gradlew dependencies --write-locks".to_string(),
        // Move the requested dependencies to newer versions only.
        "update" => "./gradlew dependencies --update-locks".to_string(),
        // Unknown modes produce nothing so the caller can show a hint instead
        // of running an unexpected Gradle task.
        _ => String::new(),
    }
}

/// Whether the text already contains lock state.
///
/// A non-comment line with `=` is enough: even `empty=` means Gradle generated
/// the file and locking is enabled.
pub fn is_locked(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        !line.is_empty() && !line.starts_with('#') && line.contains('=')
    })
}

/// Sort by module then version and drop exact duplicates.
fn sort_dedupe(entries: &mut Vec<LockEntry>) {
    entries.sort_by(|a, b| {
        a.module
            .cmp(&b.module)
            .then_with(|| a.version.cmp(&b.version))
    });
    entries.dedup();
}

/// Index entries by module; the last line wins if a file repeats a module.
fn by_module(entries: &[LockEntry]) -> HashMap<&str, &str> {
    let mut map = HashMap::new();
    for entry in entries {
        map.insert(entry.module.as_str(), entry.version.as_str());
    }
    map
}

/// Sort key matching the diff prefix order: `+`, `-`, `~`.
fn kind_rank(line: &str) -> u8 {
    match line.as_bytes().first() {
        Some(b'+') => 0,
        Some(b'-') => 1,
        Some(b'~') => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(module: &str, version: &str) -> LockEntry {
        LockEntry {
            module: module.to_string(),
            version: version.to_string(),
        }
    }

    #[test]
    fn parse_two_entries() {
        let text = "\
androidx.core:core:1.12.0=compileClasspath,runtimeClasspath
androidx.appcompat:appcompat:1.6.1=compileClasspath
";
        assert_eq!(
            parse(text),
            vec![
                entry("androidx.appcompat:appcompat", "1.6.1"),
                entry("androidx.core:core", "1.12.0"),
            ]
        );
    }

    #[test]
    fn parse_skips_comments_and_empty() {
        let text = "\
# This is a Gradle generated file for dependency locking.
   # indented comment
empty=annotationProcessor,debugCompileClasspath
";
        assert_eq!(parse(text), Vec::new());
    }

    #[test]
    fn parse_dedupes_and_sorts() {
        let text = "\
com.example:zeta:2.0.0=compileClasspath
com.example:alpha:1.0.0=compileClasspath
com.example:zeta:2.0.0=runtimeClasspath
com.example:alpha:1.0.0=runtimeClasspath
";
        assert_eq!(
            parse(text),
            vec![
                entry("com.example:alpha", "1.0.0"),
                entry("com.example:zeta", "2.0.0"),
            ]
        );
    }

    #[test]
    fn parse_ignores_malformed_lines() {
        let text = "\
not a lock line
com.example=compileClasspath
:1.0.0=compileClasspath
com.example:lib:1.0.0=compileClasspath
";
        assert_eq!(parse(text), vec![entry("com.example:lib", "1.0.0")]);
    }

    #[test]
    fn upgrade_replaces_existing_module() {
        let entries = vec![entry("com.example:alpha", "1.0.0"), entry("com.example:beta", "1.0.0")];
        assert_eq!(
            upgrade(&entries, "com.example:alpha", "1.1.0"),
            vec![entry("com.example:alpha", "1.1.0"), entry("com.example:beta", "1.0.0")]
        );
    }

    #[test]
    fn upgrade_appends_new_module() {
        let entries = vec![entry("com.example:beta", "1.0.0")];
        assert_eq!(
            upgrade(&entries, "com.example:alpha", "2.0.0"),
            vec![entry("com.example:alpha", "2.0.0"), entry("com.example:beta", "1.0.0")]
        );
    }

    #[test]
    fn diff_reports_all_three_kinds() {
        let old = vec![
            entry("com.example:alpha", "1.0.0"),
            entry("com.example:beta", "1.0.0"),
            entry("com.example:gamma", "1.0.0"),
        ];
        let new = vec![
            entry("com.example:alpha", "1.0.0"),
            entry("com.example:beta", "2.0.0"),
            entry("com.example:delta", "1.0.0"),
        ];
        assert_eq!(
            diff(&old, &new),
            vec![
                "+ com.example:delta:1.0.0".to_string(),
                "- com.example:gamma:1.0.0".to_string(),
                "~ com.example:beta: 1.0.0 -> 2.0.0".to_string(),
            ]
        );
    }

    #[test]
    fn diff_of_identical_states_is_empty() {
        let entries = vec![entry("com.example:alpha", "1.0.0")];
        assert!(diff(&entries, &entries).is_empty());
    }

    #[test]
    fn summary_counts_each_kind() {
        let diff = vec![
            "+ com.example:a:1".to_string(),
            "+ com.example:b:1".to_string(),
            "- com.example:c:1".to_string(),
            "~ com.example:d: 1 -> 2".to_string(),
            "~ com.example:e: 1 -> 2".to_string(),
            "~ com.example:f: 1 -> 2".to_string(),
        ];
        assert_eq!(summary(&diff), "+2 -1 ~3");
    }

    #[test]
    fn lock_commands() {
        assert_eq!(lock_command("all"), "./gradlew dependencies --write-locks");
        assert_eq!(lock_command("update"), "./gradlew dependencies --update-locks");
        assert_eq!(lock_command("unknown"), "");
    }

    #[test]
    fn is_locked_detects_lock_lines() {
        assert!(is_locked("androidx.core:core:1.12.0=compileClasspath"));
        assert!(!is_locked("# only a comment\n\n"));
        assert!(!is_locked(""));
    }

    #[test]
    fn empty_input_is_handled() {
        assert_eq!(parse(""), Vec::new());
        assert_eq!(diff(&[], &[]), Vec::<String>::new());
        assert_eq!(summary(&[]), "+0 -0 ~0");
        assert_eq!(upgrade(&[], "com.example:alpha", "1.0.0"), vec![entry("com.example:alpha", "1.0.0")]);
    }
}
