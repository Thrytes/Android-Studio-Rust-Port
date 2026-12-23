//! Repository integration audit.
//!
//! Feature batches add many small pieces at once - modules, actions, handlers,
//! catalog entries, shortcuts - and each piece can compile while the wiring
//! between them is missing. These checks turn that wiring into plain data so a
//! batch can be reviewed before it is merged instead of rediscovering the same
//! gaps by hand every time.
//!
//! The module is standalone: std only, no crate modules, so it can be compiled
//! and tested on its own with `rustc --test src/repoaudit.rs`.

use std::collections::{BTreeMap, BTreeSet};

/// Module files under `src/` that `lib.rs` never declares.
///
/// `lib/main/build` are crate entry points, not feature modules, and anything
/// under `bin/` is a separate binary target, so those files are ignored.
pub fn unregistered_modules(lib_rs: &str, files: &[String]) -> Vec<String> {
    let declared = declared_modules(lib_rs);
    let mut missing = BTreeSet::new();
    for file in files {
        let Some(stem) = source_stem(file) else {
            continue;
        };
        if !declared.contains(&stem) {
            missing.insert(stem);
        }
    }
    missing.into_iter().collect()
}

/// Declared modules that no other source file references.
///
/// `sources` are `(path, text)` pairs. A module counts as referenced when any
/// file other than its own mentions `crate::<name>` or `<name>::`. This is a
/// static review signal, not proof: macro-generated references, re-exports and
/// test-only usage all count as a hit, so an entry here means "look at this
/// module", and an empty list only means no textual reference is missing.
pub fn unreferenced_modules(lib_rs: &str, sources: &[(String, String)]) -> Vec<String> {
    let declared = declared_modules(lib_rs);
    let mut unreferenced = BTreeSet::new();
    for module in &declared {
        let mut used = false;
        for (path, text) in sources {
            let Some(stem) = source_stem(path) else {
                continue;
            };
            if &stem == module {
                continue;
            }
            if mentions_module(text, module) {
                used = true;
                break;
            }
        }
        if !used {
            unreferenced.insert(module.clone());
        }
    }
    unreferenced.into_iter().collect()
}

/// Whether source text names `module` as a path segment.
fn mentions_module(text: &str, module: &str) -> bool {
    text.contains(&format!("crate::{module}")) || text.contains(&format!("{module}::"))
}

/// Collect module names from `pub mod <name>;` declarations.
fn declared_modules(lib_rs: &str) -> BTreeSet<String> {
    let mut declared = BTreeSet::new();
    for line in lib_rs.lines() {
        // A trailing comment may mention "pub mod"; only code counts.
        let code = line.split("//").next().unwrap_or("");
        let Some(rest) = code.split("pub mod ").nth(1) else {
            continue;
        };
        let rest = rest.trim_start();
        let name: String = rest
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .collect();
        // Only a file-module declaration ends in `;`. An inline `pub mod x {`
        // is not backed by `x.rs` and must not hide a missing declaration.
        if !name.is_empty() && rest[name.len()..].trim_start().starts_with(';') {
            declared.insert(name);
        }
    }
    declared
}

/// Feature-module stem for a source path, or `None` for crate/bin helpers.
fn source_stem(file: &str) -> Option<String> {
    // Accept either separator so the audit works on Windows and Unix checkouts
    // without depending on platform-specific path handling.
    let normalized = file.replace('\\', "/");
    let parts: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let name = *parts.last()?;
    // Binary helpers live in their own targets and are not declared in lib.rs.
    if parts[..parts.len() - 1].contains(&"bin") {
        return None;
    }
    let stem = name.strip_suffix(".rs")?;
    if matches!(stem, "lib" | "main" | "build") {
        return None;
    }
    Some(stem.to_string())
}

/// Action ids that no handler implements.
pub fn actions_without_handlers(actions: &[String], handlers: &[String]) -> Vec<String> {
    let implemented: BTreeSet<&str> = handlers.iter().map(String::as_str).collect();
    let mut missing = BTreeSet::new();
    for action in actions {
        if !implemented.contains(action.as_str()) {
            missing.insert(action.clone());
        }
    }
    missing.into_iter().collect()
}

/// Handlers that no entry point references.
pub fn handlers_without_entry(handlers: &[String], entry_points: &[String]) -> Vec<String> {
    let mut missing = BTreeSet::new();
    for handler in handlers {
        if !entry_points.iter().any(|entry| references(entry, handler)) {
            missing.insert(handler.clone());
        }
    }
    missing.into_iter().collect()
}

/// Whether an entry point mentions `handler` as a whole name.
///
/// Entry points are often composite labels such as `menu:file/save`, so exact
/// equality would miss real wiring. Requiring name boundaries keeps a short
/// handler from matching inside an unrelated longer identifier.
fn references(entry: &str, handler: &str) -> bool {
    if handler.is_empty() {
        return false;
    }
    let mut rest = entry;
    while let Some(index) = rest.find(handler) {
        let before = rest[..index].chars().next_back();
        let after = rest[index + handler.len()..].chars().next();
        let bounded = |ch: Option<char>| ch.is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_'));
        if bounded(before) && bounded(after) {
            return true;
        }
        rest = &rest[index + handler.len()..];
    }
    false
}

/// Catalog ids that have no row in the ledger.
pub fn missing_catalog_ids(catalog: &[String], ledger: &[String]) -> Vec<String> {
    let recorded: BTreeSet<&str> = ledger.iter().map(String::as_str).collect();
    let mut missing = BTreeSet::new();
    for id in catalog {
        if !recorded.contains(id.as_str()) {
            missing.insert(id.clone());
        }
    }
    missing.into_iter().collect()
}

/// Chords bound to more than one action, keyed as `(chord, action)` bindings.
///
/// Actions are deduplicated per chord and sorted, and an empty chord is
/// ignored because it is the absence of a shortcut, not a shared one.
pub fn duplicate_shortcuts(bindings: &[(String, String)]) -> Vec<(String, Vec<String>)> {
    let mut by_chord: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (chord, action) in bindings {
        if chord.is_empty() {
            continue;
        }
        by_chord
            .entry(chord.as_str())
            .or_default()
            .insert(action.as_str());
    }
    by_chord
        .into_iter()
        .filter(|(_, actions)| actions.len() > 1)
        .map(|(chord, actions)| {
            (
                chord.to_string(),
                actions.into_iter().map(str::to_string).collect(),
            )
        })
        .collect()
}

/// Placeholder markers with 1-based line numbers, sorted by path then line.
///
/// One entry is reported per matching line, even when a line carries several
/// markers. `(path, contents)` pairs keep the function independent of the
/// filesystem so callers decide what to read.
pub fn placeholders(files: &[(String, String)]) -> Vec<(String, usize)> {
    let mut hits = Vec::new();
    for (path, contents) in files {
        for (index, line) in contents.lines().enumerate() {
            if is_placeholder(line) {
                hits.push((path.clone(), index + 1));
            }
        }
    }
    hits.sort();
    hits
}

/// Whether a line contains a known placeholder marker.
fn is_placeholder(line: &str) -> bool {
    line.contains("TODO")
        || line.contains("todo!")
        || line.contains("unimplemented!")
        || (line.contains("panic!") && line.contains("not implemented"))
}

/// Features whose evidence is entirely mock/fake/stub entries, sorted.
///
/// This is a triage signal, not proof: keyword matching alone cannot show a
/// feature is unimplemented, so the result is the set that needs a human look.
/// Features with no evidence at all are not flagged here - that is what
/// [`missing_evidence`] is for.
pub fn mock_only(features: &[(String, Vec<String>)]) -> Vec<String> {
    let mut flagged = BTreeSet::new();
    for (feature, evidence) in features {
        if !evidence.is_empty() && evidence.iter().all(|row| is_mock(row)) {
            flagged.insert(feature.clone());
        }
    }
    flagged.into_iter().collect()
}

/// Whether an evidence row only mentions a mock, fake or stub.
fn is_mock(evidence: &str) -> bool {
    let lower = evidence.to_lowercase();
    lower.contains("mock") || lower.contains("fake") || lower.contains("stub")
}

/// Ids that have no evidence row at all.
pub fn missing_evidence(ids: &[String], evidence: &[(String, String)]) -> Vec<String> {
    let covered: BTreeSet<&str> = evidence.iter().map(|(id, _)| id.as_str()).collect();
    let mut missing = BTreeSet::new();
    for id in ids {
        if !covered.contains(id.as_str()) {
            missing.insert(id.clone());
        }
    }
    missing.into_iter().collect()
}

/// Test names present before a merge but lost after it, sorted.
pub fn removed_tests(before: &[String], after: &[String]) -> Vec<String> {
    let kept: BTreeSet<&str> = after.iter().map(String::as_str).collect();
    let mut removed = BTreeSet::new();
    for test in before {
        if !kept.contains(test.as_str()) {
            removed.insert(test.clone());
        }
    }
    removed.into_iter().collect()
}

/// Render findings as one line per category plus its first three items.
///
/// Categories are sorted and repeated categories are merged in input order, so
/// callers can feed batches separately and still get one readable block.
pub fn report(findings: &[(String, Vec<String>)]) -> String {
    let mut by_category: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (category, items) in findings {
        by_category
            .entry(category.as_str())
            .or_default()
            .extend(items.iter().map(String::as_str));
    }

    let mut lines = Vec::new();
    for (category, items) in by_category {
        let noun = if items.len() == 1 {
            "finding"
        } else {
            "findings"
        };
        lines.push(format!("{}: {} {}", category, items.len(), noun));
        for item in items.iter().take(3) {
            lines.push(format!("  - {}", item));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn binding(chord: &str, action: &str) -> (String, String) {
        (chord.to_string(), action.to_string())
    }

    #[test]
    fn unregistered_modules_reports_missing_stem() {
        let lib = "pub mod declared;\n// pub mod commented_out;\npub mod other;\n";
        let files = strings(&[
            "src/declared.rs",
            "src/other.rs",
            "src/missing.rs",
            "src/commented_out.rs",
            "src/lib.rs",
            "src/main.rs",
            "src/build.rs",
            "src/bin/fake_adb.rs",
        ]);
        assert_eq!(
            unregistered_modules(lib, &files),
            strings(&["commented_out", "missing"])
        );
    }

    #[test]
    fn unregistered_modules_none_when_all_declared() {
        let lib = "pub mod declared;\n";
        let files = strings(&["src/declared.rs", "src/lib.rs", "src/bin/fake_lsp.rs"]);
        assert!(unregistered_modules(lib, &files).is_empty());
    }

    #[test]
    fn unreferenced_modules_reports_no_caller() {
        let lib = "pub mod used;\npub mod orphan;\n";
        let sources = vec![
            (
                "src/lib.rs".to_string(),
                "pub mod used;\npub mod orphan;\n".to_string(),
            ),
            ("src/used.rs".to_string(), "pub fn f() {}\n".to_string()),
            ("src/orphan.rs".to_string(), "pub fn g() {}\n".to_string()),
            (
                "src/studio.rs".to_string(),
                "use crate::used::f;\n".to_string(),
            ),
        ];
        assert_eq!(unreferenced_modules(lib, &sources), strings(&["orphan"]));
    }

    #[test]
    fn unreferenced_modules_counts_path_segments_in_any_file() {
        let lib = "pub mod helper;\n";
        let sources = vec![
            ("src/helper.rs".to_string(), String::new()),
            ("src/gui.rs".to_string(), "helper::draw();".to_string()),
        ];
        assert!(unreferenced_modules(lib, &sources).is_empty());
    }

    #[test]
    fn unreferenced_modules_ignores_self_reference() {
        let lib = "pub mod lonely;\n";
        let sources = vec![(
            "src/lonely.rs".to_string(),
            "pub fn f() -> lonely::T { lonely::T }".to_string(),
        )];
        assert_eq!(unreferenced_modules(lib, &sources), strings(&["lonely"]));
    }

    #[test]
    fn actions_without_handlers_lists_unwired_actions() {
        let actions = strings(&["save", "open", "close"]);
        let handlers = strings(&["save", "close"]);
        assert_eq!(
            actions_without_handlers(&actions, &handlers),
            strings(&["open"])
        );
    }

    #[test]
    fn handlers_without_entry_lists_unreferenced_handlers() {
        let handlers = strings(&["save", "open"]);
        let entries = strings(&["menu:file/save"]);
        assert_eq!(
            handlers_without_entry(&handlers, &entries),
            strings(&["open"])
        );
        // A longer identifier is not the same handler.
        assert_eq!(
            handlers_without_entry(&strings(&["save"]), &strings(&["save_all"])),
            strings(&["save"])
        );
    }

    #[test]
    fn missing_catalog_ids_lists_ids_absent_from_ledger() {
        let catalog = strings(&["a", "b", "c"]);
        let ledger = strings(&["b"]);
        assert_eq!(missing_catalog_ids(&catalog, &ledger), strings(&["a", "c"]));
    }

    #[test]
    fn duplicate_shortcuts_none_when_chords_unique() {
        let bindings = vec![binding("Ctrl+S", "save"), binding("Ctrl+O", "open")];
        assert!(duplicate_shortcuts(&bindings).is_empty());
    }

    #[test]
    fn duplicate_shortcuts_groups_repeated_chord() {
        let bindings = vec![
            binding("Ctrl+S", "save"),
            binding("Ctrl+O", "open"),
            binding("Ctrl+S", "save-all"),
            binding("Ctrl+S", "save"),
        ];
        assert_eq!(
            duplicate_shortcuts(&bindings),
            vec![("Ctrl+S".to_string(), strings(&["save", "save-all"]))]
        );
    }

    #[test]
    fn placeholders_reports_two_hits_with_line_numbers() {
        let files = vec![(
            "src/a.rs".to_string(),
            "fn one() {}\n// TODO: finish\nfn two() { todo!() }\n".to_string(),
        )];
        assert_eq!(
            placeholders(&files),
            vec![("src/a.rs".to_string(), 2), ("src/a.rs".to_string(), 3)]
        );
    }

    #[test]
    fn placeholders_finds_unimplemented_and_panic_markers() {
        let files = vec![(
            "src/b.rs".to_string(),
            "fn three() { unimplemented!() }\nfn four() { panic!(\"not implemented\") }\n"
                .to_string(),
        )];
        assert_eq!(
            placeholders(&files),
            vec![("src/b.rs".to_string(), 1), ("src/b.rs".to_string(), 2)]
        );
    }

    #[test]
    fn mock_only_true_when_every_evidence_row_is_mock() {
        let features = vec![(
            "wifi".to_string(),
            strings(&["Mock transport", "fake device", "stub server"]),
        )];
        assert_eq!(mock_only(&features), strings(&["wifi"]));
    }

    #[test]
    fn mock_only_false_when_any_evidence_is_real() {
        let features = vec![
            (
                "adb".to_string(),
                strings(&["mock server", "real device test"]),
            ),
            ("empty".to_string(), Vec::new()),
        ];
        assert!(mock_only(&features).is_empty());
    }

    #[test]
    fn missing_evidence_lists_ids_without_rows() {
        let ids = strings(&["a", "b", "c"]);
        let evidence = vec![("b".to_string(), "test".to_string())];
        assert_eq!(missing_evidence(&ids, &evidence), strings(&["a", "c"]));
    }

    #[test]
    fn removed_tests_lists_tests_lost_in_merge() {
        let before = strings(&["a", "b", "c"]);
        let after = strings(&["b", "d"]);
        assert_eq!(removed_tests(&before, &after), strings(&["a", "c"]));
    }

    #[test]
    fn report_formats_counts_and_first_three_items() {
        let findings = vec![
            ("zeta".to_string(), strings(&["z1", "z2"])),
            ("alpha".to_string(), strings(&["a1", "a2", "a3", "a4"])),
        ];
        assert_eq!(
            report(&findings),
            "alpha: 4 findings\n  - a1\n  - a2\n  - a3\nzeta: 2 findings\n  - z1\n  - z2"
        );
    }

    #[test]
    fn report_uses_singular_for_one_finding() {
        let findings = vec![("one".to_string(), strings(&["only"]))];
        assert_eq!(report(&findings), "one: 1 finding\n  - only");
    }

    #[test]
    fn empty_inputs_produce_empty_results() {
        assert!(unregistered_modules("", &[]).is_empty());
        assert!(actions_without_handlers(&[], &[]).is_empty());
        assert!(handlers_without_entry(&[], &[]).is_empty());
        assert!(missing_catalog_ids(&[], &[]).is_empty());
        assert!(duplicate_shortcuts(&[]).is_empty());
        assert!(placeholders(&[]).is_empty());
        assert!(mock_only(&[]).is_empty());
        assert!(missing_evidence(&[], &[]).is_empty());
        assert!(removed_tests(&[], &[]).is_empty());
        assert_eq!(report(&[]), "");
    }
}
