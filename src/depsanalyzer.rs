//! Parses `gradlew :app:dependencies` output into a tree and finds version
//! conflicts.
//!
//! The report prints one ASCII tree per configuration:
//!
//! ```text
//! debugCompileClasspath - Compile classpath for compilation 'debug'.
//! +--- androidx.core:core:1.12.0
//! |    \--- androidx.annotation:annotation:1.6.0
//! \--- com.squareup.okhttp3:okhttp:4.9.0 -> 4.12.0
//! ```
//!
//! Every ancestor level contributes one indent segment: `|` followed by
//! spaces, or spaces only. Gradle's own renderer uses 5-character segments,
//! while some fixtures use 4-character ones, so the width is detected from
//! the block instead of assumed. Labels are kept verbatim after the connector
//! (minus the trailing `(*)` marker); anything the parser does not recognize
//! is skipped rather than treated as a dependency.

use std::collections::{BTreeMap, BTreeSet};

/// One entry of a configuration's dependency tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepNode {
    pub label: String,
    pub children: Vec<DepNode>,
}

/// A `group:artifact` that appears with more than one version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub coordinate: String,
    pub versions: Vec<String>,
}

/// Parse the `configuration` block of a dependency report into a tree.
///
/// The block starts at a line beginning with the configuration name and ends
/// at a blank line, a `---` separator or the next configuration header. The
/// returned root is virtual: its label is the configuration and its children
/// are the top-level dependencies. Returns `None` when the configuration is
/// not in `text`.
pub fn parse(text: &str, configuration: &str) -> Option<DepNode> {
    if configuration.is_empty() {
        return None;
    }
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|line| is_configuration_header(line, configuration))?;

    let mut entries: Vec<(&str, String)> = Vec::new();
    for line in &lines[start + 1..] {
        if line.trim().is_empty() || line.trim_start().starts_with("---") {
            break;
        }
        match split_tree_line(line) {
            Some((prefix, rest)) => {
                let label = clean_label(rest);
                if !label.is_empty() {
                    entries.push((prefix, label));
                }
            }
            None => {
                let trimmed = line.trim_start();
                if trimmed.starts_with("(*)") {
                    // Gradle's "dependencies omitted" footer.
                    continue;
                }
                if trimmed.contains(" - ") {
                    // The header of the next configuration.
                    break;
                }
                // Stray text: not part of the tree, ignore it.
            }
        }
    }

    let unit = detect_indent_unit(entries.iter().map(|(prefix, _)| *prefix));
    let mut root = DepNode {
        label: configuration.to_string(),
        children: Vec::new(),
    };
    // `open[d]` is the node at depth `d` still waiting for children.
    let mut open: Vec<DepNode> = Vec::new();
    for (prefix, label) in entries {
        let depth = prefix.len().checked_div(unit).unwrap_or(0);
        // A malformed jump can only mean "child of the last open node".
        let depth = depth.min(open.len());
        while open.len() > depth {
            let finished = open.pop().expect("depth is bounded by open.len()");
            attach(&mut root, &mut open, finished);
        }
        open.push(DepNode {
            label,
            children: Vec::new(),
        });
    }
    while let Some(finished) = open.pop() {
        attach(&mut root, &mut open, finished);
    }
    Some(root)
}

/// Collect every `group:artifact` that appears with more than one distinct
/// version, sorted by coordinate with sorted, deduped versions.
///
/// Entries without at least a `group:artifact:version` shape are ignored
/// (project dependencies, file dependencies, bare constraints). An arrow such
/// as `1.0 -> 2.0` records the winner, `2.0`, because that is the version
/// Gradle resolved to.
pub fn find_conflicts(root: &DepNode) -> Vec<Conflict> {
    let mut by_coordinate: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    collect_versions(root, &mut by_coordinate);
    by_coordinate
        .into_iter()
        .filter(|(_, versions)| versions.len() > 1)
        .map(|(coordinate, versions)| Conflict {
            coordinate,
            versions: versions.into_iter().collect(),
        })
        .collect()
}

fn collect_versions(node: &DepNode, by_coordinate: &mut BTreeMap<String, BTreeSet<String>>) {
    if let Some((coordinate, version)) = coordinate_and_version(&node.label) {
        by_coordinate.entry(coordinate).or_default().insert(version);
    }
    for child in &node.children {
        collect_versions(child, by_coordinate);
    }
}

/// `group:artifact` plus one version for a dependency label, or `None` when
/// the label is not a resolved external dependency.
fn coordinate_and_version(label: &str) -> Option<(String, String)> {
    let label = label.trim();
    if label.to_ascii_lowercase().starts_with("project ") {
        return None;
    }
    let label = match label.strip_suffix("(*)") {
        Some(stripped) => stripped.trim_end(),
        None => label,
    };
    let parts: Vec<&str> = label.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    let group = parts[0].trim();
    let artifact = parts[1].trim();
    if group.is_empty() || artifact.is_empty() {
        return None;
    }
    let raw = parts[2].trim();
    let version = match raw.rsplit_once("->") {
        Some((_, winner)) => winner.trim(),
        None => raw.split_whitespace().next().unwrap_or(""),
    };
    // The winner may itself be written as `group:artifact:version`.
    let version = version.rsplit(':').next().unwrap_or(version).trim();
    if version.is_empty() {
        return None;
    }
    Some((format!("{group}:{artifact}"), version.to_string()))
}

/// Attach a completed node to the nearest open ancestor, or to the root.
fn attach(root: &mut DepNode, open: &mut [DepNode], node: DepNode) {
    match open.last_mut() {
        Some(parent) => parent.children.push(node),
        None => root.children.push(node),
    }
}

/// Does `line` open the block for `configuration`? The name must match as a
/// whole, so `debugCompileClasspath` does not match `debugCompileClasspathCopy`.
fn is_configuration_header(line: &str, configuration: &str) -> bool {
    match line.trim_end().strip_prefix(configuration) {
        Some(rest) => rest.chars().next().is_none_or(|ch| ch.is_whitespace()),
        None => false,
    }
}

/// Split `|    +--- group:artifact:version` into the indent prefix and the
/// text after the connector. Returns `None` for lines without a connector.
fn split_tree_line(line: &str) -> Option<(&str, &str)> {
    let mut offset = 0;
    for ch in line.chars() {
        if ch == '+' || ch == '\\' {
            let rest = &line[offset..];
            let label = ["+--- ", "\\--- ", "+---", "\\---", "+-- ", "\\-- "]
                .iter()
                .find_map(|connector| rest.strip_prefix(connector))?;
            return Some((&line[..offset], label));
        }
        if ch != '|' && ch != ' ' {
            return None;
        }
        offset += ch.len_utf8();
    }
    None
}

/// Drop surrounding whitespace and Gradle's trailing `(*)` marker.
fn clean_label(rest: &str) -> String {
    let mut label = rest.trim();
    if let Some(stripped) = label.strip_suffix("(*)") {
        label = stripped.trim_end();
    }
    label.to_string()
}

/// Detect the indent width (4 or 5) used by a block from its prefixes.
fn detect_indent_unit<'a>(prefixes: impl Iterator<Item = &'a str>) -> usize {
    let prefixes: Vec<&str> = prefixes.collect();
    let fits_4 = prefixes.iter().all(|prefix| indent_fits(prefix, 4));
    let fits_5 = prefixes.iter().all(|prefix| indent_fits(prefix, 5));
    match (fits_4, fits_5) {
        (true, false) => 4,
        (false, true) => 5,
        // No indented line, or only depths divisible by both widths: Gradle
        // itself renders 5-character segments.
        (true, true) => 5,
        // Contradictory indentation: fall back to the documented 4.
        (false, false) => 4,
    }
}

/// Is `prefix` a run of whole indent segments of `unit` characters, where a
/// segment is `|` or a space at its first position and spaces afterwards?
fn indent_fits(prefix: &str, unit: usize) -> bool {
    if unit == 0 {
        return false;
    }
    let bytes = prefix.as_bytes();
    if !bytes.len().is_multiple_of(unit) {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| {
        if index % unit == 0 {
            *byte == b'|' || *byte == b' '
        } else {
            *byte == b' '
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(node: &DepNode) -> Vec<&str> {
        node.children
            .iter()
            .map(|child| child.label.as_str())
            .collect()
    }

    #[test]
    fn parses_realistic_gradle_tree() {
        let text = r#"------------------------------------------------------------
Project :app
------------------------------------------------------------

debugCompileClasspath - Compile classpath for compilation 'debug' (target  (androidJvm)).
+--- androidx.core:core:1.12.0
|    +--- androidx.annotation:annotation:1.6.0
|    |    \--- androidx.collection:collection:1.2.0
|    \--- androidx.lifecycle:lifecycle-runtime:2.6.1
|         \--- androidx.lifecycle:lifecycle-common:2.6.1
+--- com.squareup.okhttp3:okhttp:4.9.0 -> 4.12.0
|    \--- com.squareup.okio:okio:3.6.0
\--- androidx.appcompat:appcompat:1.6.1 (*)
     \--- androidx.core:core:1.9.0

debugRuntimeClasspath - Runtime classpath for compilation 'debug'.
+--- com.example:runtime-only:1.0
"#;
        let root = parse(text, "debugCompileClasspath").expect("configuration block");
        assert_eq!(root.label, "debugCompileClasspath");
        assert_eq!(
            labels(&root),
            [
                "androidx.core:core:1.12.0",
                "com.squareup.okhttp3:okhttp:4.9.0 -> 4.12.0",
                "androidx.appcompat:appcompat:1.6.1",
            ]
        );
        let core = &root.children[0];
        assert_eq!(
            labels(core),
            [
                "androidx.annotation:annotation:1.6.0",
                "androidx.lifecycle:lifecycle-runtime:2.6.1",
            ]
        );
        assert_eq!(
            labels(&core.children[0]),
            ["androidx.collection:collection:1.2.0"]
        );
        assert_eq!(
            labels(&core.children[1]),
            ["androidx.lifecycle:lifecycle-common:2.6.1"]
        );
        assert_eq!(labels(&root.children[1]), ["com.squareup.okio:okio:3.6.0"]);
        assert_eq!(labels(&root.children[2]), ["androidx.core:core:1.9.0"]);
    }

    #[test]
    fn parses_four_character_indent() {
        let text = r#"debugCompileClasspath - Compile classpath.
+--- com.alpha:one:1.0
|   +--- com.alpha:two:2.0
|   |   \--- com.alpha:three:3.0
|   \--- com.alpha:four:4.0
\--- com.alpha:five:5.0
    \--- com.alpha:six:6.0
"#;
        let root = parse(text, "debugCompileClasspath").unwrap();
        assert_eq!(labels(&root), ["com.alpha:one:1.0", "com.alpha:five:5.0"]);
        assert_eq!(
            labels(&root.children[0]),
            ["com.alpha:two:2.0", "com.alpha:four:4.0"]
        );
        assert_eq!(
            labels(&root.children[0].children[0]),
            ["com.alpha:three:3.0"]
        );
        assert_eq!(labels(&root.children[1]), ["com.alpha:six:6.0"]);
    }

    #[test]
    fn groups_duplicate_coordinates_with_different_versions() {
        let text = r#"debugCompileClasspath - Compile classpath.
+--- com.foo:bar:1.0
|    \--- com.foo:bar:2.0
+--- com.foo:baz:3.0
\--- com.foo:bar:1.0
"#;
        let root = parse(text, "debugCompileClasspath").unwrap();
        assert_eq!(
            find_conflicts(&root),
            vec![Conflict {
                coordinate: "com.foo:bar".to_string(),
                versions: vec!["1.0".to_string(), "2.0".to_string()],
            }]
        );
    }

    #[test]
    fn resolved_arrow_uses_winner_version() {
        let text = r#"debugCompileClasspath - Compile classpath.
+--- com.foo:bar:1.0 -> 2.0
\--- com.foo:bar:2.0
"#;
        let root = parse(text, "debugCompileClasspath").unwrap();
        assert_eq!(root.children[0].label, "com.foo:bar:1.0 -> 2.0");
        assert!(find_conflicts(&root).is_empty());
    }

    #[test]
    fn no_conflicts_for_single_versions() {
        let text = r#"debugCompileClasspath - Compile classpath.
+--- com.foo:bar:1.0
\--- com.foo:baz:1.0
"#;
        let root = parse(text, "debugCompileClasspath").unwrap();
        assert!(find_conflicts(&root).is_empty());
    }

    #[test]
    fn empty_input() {
        assert!(parse("", "debugCompileClasspath").is_none());
        assert!(parse("   \n\n", "debugCompileClasspath").is_none());
        let bare = DepNode {
            label: String::new(),
            children: Vec::new(),
        };
        assert!(find_conflicts(&bare).is_empty());
    }

    #[test]
    fn parses_crlf_output() {
        let lf = r#"debugCompileClasspath - Compile classpath.
+--- com.foo:bar:1.0
|    \--- com.foo:bar:2.0
\--- com.foo:baz:1.0
"#;
        let crlf = lf.replace('\n', "\r\n");
        let root = parse(&crlf, "debugCompileClasspath").unwrap();
        assert_eq!(labels(&root), ["com.foo:bar:1.0", "com.foo:baz:1.0"]);
        assert_eq!(labels(&root.children[0]), ["com.foo:bar:2.0"]);
        assert!(root
            .children
            .iter()
            .all(|child| !child.label.contains('\r')));
        assert_eq!(find_conflicts(&root).len(), 1);
    }

    #[test]
    fn skips_unknown_lines() {
        let text = r#"debugCompileClasspath - Compile classpath.
+--- com.foo:bar:1.0
(*) - dependencies omitted (listed previously)
some stray note without a connector
\--- com.foo:baz:1.0
"#;
        let root = parse(text, "debugCompileClasspath").unwrap();
        assert_eq!(labels(&root), ["com.foo:bar:1.0", "com.foo:baz:1.0"]);
    }

    #[test]
    fn missing_configuration_returns_none() {
        let text = "debugRuntimeClasspath - Runtime classpath.\n+--- com.foo:bar:1.0\n";
        assert!(parse(text, "debugCompileClasspath").is_none());
        assert!(parse(text, "debugRuntimeClasspath").is_some());
    }

    #[test]
    fn configuration_name_matches_as_a_whole() {
        let text = r#"debugCompileClasspathCopy - Copy of the compile classpath.
+--- com.foo:copy:1.0
debugCompileClasspath - Compile classpath.
+--- com.foo:real:1.0
"#;
        let root = parse(text, "debugCompileClasspath").unwrap();
        assert_eq!(labels(&root), ["com.foo:real:1.0"]);
    }

    #[test]
    fn stops_at_next_configuration() {
        let text = r#"debugCompileClasspath - Compile classpath.
+--- com.foo:bar:1.0
debugRuntimeClasspath - Runtime classpath.
+--- com.foo:runtime:1.0
"#;
        let root = parse(text, "debugCompileClasspath").unwrap();
        assert_eq!(labels(&root), ["com.foo:bar:1.0"]);
    }
}
