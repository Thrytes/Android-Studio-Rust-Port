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

    changes.sort_by(|a, b| kind_rank(a).cmp(&kind_rank(b)).then_with(|| a.cmp(b)));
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

/// Gradle command that refreshes the lock state of one module.
///
/// `--update-locks` takes the module selector, not the version: the new
/// version comes from the dependency declaration, so the caller edits that
/// first. An empty selector produces nothing rather than an unbounded update.
pub fn update_command(module: &str) -> String {
    let module = module.trim();
    if module.is_empty() {
        return String::new();
    }
    format!("./gradlew dependencies --update-locks {module}")
}

/// Rewrite the pinned version of `module` inside a `gradle.lockfile` text.
///
/// Only the coordinates change: the configuration list after `=`, comments,
/// `empty=` lines, other modules and the original line endings stay
/// byte-identical. A module that is not locked is an error instead of an
/// appended line, because a new line without its configurations would not be
/// a valid lock entry.
pub fn apply_upgrade(text: &str, module: &str, version: &str) -> Result<String, String> {
    let module = module.trim();
    let version = version.trim();
    if module.is_empty() || !module.contains(':') {
        return Err(format!("invalid module: {module:?}"));
    }
    if version.is_empty() {
        return Err("version is empty".to_string());
    }
    let mut found = false;
    let mut out = String::with_capacity(text.len());
    for raw in text.split_inclusive('\n') {
        // Keep CRLF and a missing final newline exactly as they were.
        let (line, ending) = if let Some(line) = raw.strip_suffix("\r\n") {
            (line, "\r\n")
        } else if let Some(line) = raw.strip_suffix('\n') {
            (line, "\n")
        } else {
            (raw, "")
        };
        let trimmed = line.trim();
        let Some((coordinates, configurations)) = trimmed.split_once('=') else {
            out.push_str(raw);
            continue;
        };
        let coordinates = coordinates.trim();
        let Some((line_module, _old)) = coordinates.rsplit_once(':') else {
            out.push_str(raw);
            continue;
        };
        if line_module == module {
            found = true;
            let indent = &line[..line.len() - line.trim_start().len()];
            out.push_str(&format!(
                "{indent}{module}:{version}={configurations}{ending}"
            ));
        } else {
            out.push_str(raw);
        }
    }
    if !found {
        return Err(format!("{module} is not locked; run --write-locks first"));
    }
    Ok(out)
}

/// A proposed upgrade of one locked module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradePlan {
    pub module: String,
    /// Version currently pinned.
    pub from: String,
    pub to: String,
    /// `diff` lines between the old and the upgraded lock state.
    pub diff: Vec<String>,
    /// `summary` of `diff`.
    pub summary: String,
    /// Gradle command that refreshes the lock state for the module.
    pub command: String,
    /// Full lockfile text after the upgrade.
    pub text: String,
    /// Parsed entries after the upgrade.
    pub entries: Vec<LockEntry>,
}

/// Preview upgrading one locked module to `version`.
///
/// Nothing is written: the returned plan carries the new text, the exact diff
/// and the Gradle command the user still has to run so the real resolution
/// agrees with the edited lockfile.
pub fn plan_upgrade(text: &str, module: &str, version: &str) -> Result<UpgradePlan, String> {
    let old = parse(text);
    let text = apply_upgrade(text, module, version)?;
    let entries = parse(&text);
    let module = module.trim();
    let from = old
        .iter()
        .find(|entry| entry.module == module)
        .map(|entry| entry.version.clone())
        .unwrap_or_default();
    let diff = diff(&old, &entries);
    Ok(UpgradePlan {
        module: module.to_string(),
        from,
        to: version.trim().to_string(),
        summary: summary(&diff),
        diff,
        command: update_command(module),
        text,
        entries,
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
        let entries = vec![
            entry("com.example:alpha", "1.0.0"),
            entry("com.example:beta", "1.0.0"),
        ];
        assert_eq!(
            upgrade(&entries, "com.example:alpha", "1.1.0"),
            vec![
                entry("com.example:alpha", "1.1.0"),
                entry("com.example:beta", "1.0.0")
            ]
        );
    }

    #[test]
    fn upgrade_appends_new_module() {
        let entries = vec![entry("com.example:beta", "1.0.0")];
        assert_eq!(
            upgrade(&entries, "com.example:alpha", "2.0.0"),
            vec![
                entry("com.example:alpha", "2.0.0"),
                entry("com.example:beta", "1.0.0")
            ]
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
        assert_eq!(
            lock_command("update"),
            "./gradlew dependencies --update-locks"
        );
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
        assert_eq!(
            upgrade(&[], "com.example:alpha", "1.0.0"),
            vec![entry("com.example:alpha", "1.0.0")]
        );
    }

    const LOCK: &str = "\
# Gradle generated
androidx.core:core:1.12.0=compileClasspath,runtimeClasspath
com.example:alpha:1.0.0=compileClasspath

empty=annotationProcessor
";

    #[test]
    fn apply_upgrade_changes_only_the_target_coordinates() {
        let text = apply_upgrade(LOCK, "com.example:alpha", "2.0.0").unwrap();
        assert!(text.contains("com.example:alpha:2.0.0=compileClasspath"));
        assert!(text.contains("androidx.core:core:1.12.0=compileClasspath,runtimeClasspath"));
        assert!(text.contains("# Gradle generated"));
        assert!(text.contains("empty=annotationProcessor"));
        assert_eq!(text.lines().count(), LOCK.lines().count());
    }

    #[test]
    fn apply_upgrade_keeps_line_endings() {
        let text = "a:b:1.0=compile\r\nc:d:1.0=compile\r\n";
        assert_eq!(
            apply_upgrade(text, "a:b", "2.0").unwrap(),
            "a:b:2.0=compile\r\nc:d:1.0=compile\r\n"
        );
        let no_final_newline = "a:b:1.0=compile";
        assert_eq!(
            apply_upgrade(no_final_newline, "a:b", "2.0").unwrap(),
            "a:b:2.0=compile"
        );
    }

    #[test]
    fn apply_upgrade_rejects_unknown_module_and_bad_input() {
        assert!(apply_upgrade(LOCK, "missing:module", "1.0").is_err());
        assert!(apply_upgrade(LOCK, "nocolon", "1.0").is_err());
        assert!(apply_upgrade(LOCK, "com.example:alpha", " ").is_err());
    }

    #[test]
    fn plan_upgrade_shows_the_exact_diff_and_command() {
        let plan = plan_upgrade(LOCK, "com.example:alpha", "2.0.0").unwrap();
        assert_eq!(plan.from, "1.0.0");
        assert_eq!(plan.to, "2.0.0");
        assert_eq!(
            plan.diff,
            vec!["~ com.example:alpha: 1.0.0 -> 2.0.0".to_string()]
        );
        assert_eq!(plan.summary, "+0 -0 ~1");
        assert_eq!(
            plan.command,
            "./gradlew dependencies --update-locks com.example:alpha"
        );
        assert_eq!(parse(&plan.text), plan.entries);
        assert_eq!(plan.entries.len(), 2);
        assert!(plan_upgrade(LOCK, "missing:module", "1.0").is_err());
    }

    #[test]
    fn update_command_needs_a_selector() {
        assert_eq!(
            update_command(" com.example:alpha "),
            "./gradlew dependencies --update-locks com.example:alpha"
        );
        assert_eq!(update_command("  "), "");
    }
}
