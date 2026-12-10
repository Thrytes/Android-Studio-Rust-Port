//! Parses the Gradle tool window's dependency tree (`gradlew dependencies`).
//!
//! Gradle prints one tree per configuration: a `name - description` header,
//! then lines such as `+--- group:artifact:version` where nesting is encoded in
//! a five-character prefix (`|    ` or `     `) per level. A trailing `(*)`
//! marks a dependency already shown elsewhere in the same configuration, so the
//! marker is dropped but the node is kept: the user still wants to see where it
//! reappears.

/// One dependency node in the Gradle tool window tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    pub name: String,
    pub children: Vec<TreeNode>,
}

/// Parse `gradlew dependencies` output into one tree per configuration.
///
/// Configuration headers become childless roots. Separator rules, the
/// `Project :app` banner and any other non-tree line are skipped.
pub fn parse(output: &str) -> Vec<TreeNode> {
    let mut roots = Vec::new();
    let mut open: Vec<TreeNode> = Vec::new();

    for raw in output.lines() {
        let line = raw.trim_end();

        if let Some((depth, name)) = tree_line(line) {
            // Close deeper nodes first so the new node lands at its own level.
            close(&mut open, &mut roots, depth);
            open.push(TreeNode {
                name,
                children: Vec::new(),
            });
            continue;
        }

        if let Some(header) = configuration_header(line) {
            // A header starts a new section; its tree follows as sibling roots,
            // so the header itself never becomes a parent.
            close(&mut open, &mut roots, 0);
            roots.push(TreeNode {
                name: header.to_string(),
                children: Vec::new(),
            });
        }
    }

    close(&mut open, &mut roots, 0);
    roots
}

/// Depth-first walk returning `(depth, name)` in display order.
pub fn flatten(nodes: &[TreeNode]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    // Explicit stack: dependency trees can nest deeply, and this must not
    // overflow the call stack on hostile input.
    let mut stack: Vec<(usize, &TreeNode)> = nodes.iter().rev().map(|node| (0, node)).collect();

    while let Some((depth, node)) = stack.pop() {
        out.push((depth, node.name.clone()));
        for child in node.children.iter().rev() {
            stack.push((depth + 1, child));
        }
    }

    out
}

/// First node whose name contains `name` (case-insensitive), depth-first.
pub fn find<'a>(nodes: &'a [TreeNode], name: &str) -> Option<&'a TreeNode> {
    let needle = name.to_lowercase();
    let mut stack: Vec<&TreeNode> = nodes.iter().rev().collect();

    while let Some(node) = stack.pop() {
        if node.name.to_lowercase().contains(&needle) {
            return Some(node);
        }
        stack.extend(node.children.iter().rev());
    }

    None
}

/// Pop open nodes down to `depth`, attaching each finished node to its parent
/// (or to the root list when it has none).
fn close(open: &mut Vec<TreeNode>, roots: &mut Vec<TreeNode>, depth: usize) {
    while open.len() > depth {
        let Some(done) = open.pop() else { break };
        match open.last_mut() {
            Some(parent) => parent.children.push(done),
            None => roots.push(done),
        }
    }
}

/// Split one tree line into its depth and cleaned name.
fn tree_line(line: &str) -> Option<(usize, String)> {
    let mut rest = line;
    let mut depth = 0;

    // Each level is exactly five characters: `|    ` or `     `.
    loop {
        let stripped = match rest.strip_prefix("|    ") {
            Some(stripped) => Some(stripped),
            None => rest.strip_prefix("     "),
        };
        match stripped {
            Some(stripped) => {
                rest = stripped;
                depth += 1;
            }
            None => break,
        }
    }

    let name = rest
        .strip_prefix("+--- ")
        .or_else(|| rest.strip_prefix("\\--- "))?;
    let name = clean_name(name);
    if name.is_empty() {
        return None;
    }
    Some((depth, name))
}

/// Drop Gradle's `(*)` already-shown marker and surrounding trailing spaces.
fn clean_name(name: &str) -> String {
    let name = name.trim_end();
    match name.strip_suffix("(*)") {
        Some(without) => without.trim_end().to_string(),
        None => name.to_string(),
    }
}

/// A configuration header looks like `debugRuntimeClasspath - Runtime ...`.
///
/// The name before the dash is a single token, which keeps banners such as
/// `Project :app` from being mistaken for configurations.
fn configuration_header(line: &str) -> Option<&str> {
    let line = line.trim();
    let (name, _) = line.split_once(" - ")?;
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Realistic excerpt: a configuration header, two roots (one indented with
    // pipes, one with spaces), nested children and already-shown markers.
    const SAMPLE: &str = "\
------------------------------------------------------------
Project :app
------------------------------------------------------------

debugRuntimeClasspath - Runtime classpath of compilation 'debug' (target  (androidJvm)).
+--- androidx.core:core-ktx:1.12.0
|    +--- androidx.annotation:annotation:1.7.0
|    |    \\--- androidx.collection:collection:1.2.0
|    \\--- androidx.lifecycle:lifecycle-runtime:2.6.2
|         \\--- androidx.arch.core:core-common:2.2.0 (*)
\\--- com.google.guava:guava:31.1-jre
     +--- com.google.code.findbugs:jsr305:3.0.2
     \\--- org.jetbrains.kotlin:kotlin-stdlib:1.9.0 (*)

releaseRuntimeClasspath - Runtime classpath of compilation 'release' (target  (androidJvm)).
+--- androidx.core:core-ktx:1.12.0 (*)
\\--- androidx.lifecycle:lifecycle-runtime:2.6.2 (*)
";

    #[test]
    fn parses_headers_roots_and_nested_children() {
        let roots = parse(SAMPLE);

        assert_eq!(roots.len(), 6);
        assert_eq!(roots[0].name, "debugRuntimeClasspath");
        assert!(roots[0].children.is_empty());

        assert_eq!(roots[1].name, "androidx.core:core-ktx:1.12.0");
        assert_eq!(roots[1].children.len(), 2);
        assert_eq!(
            roots[1].children[0].name,
            "androidx.annotation:annotation:1.7.0"
        );
        assert_eq!(
            roots[1].children[0].children[0].name,
            "androidx.collection:collection:1.2.0"
        );
        assert_eq!(
            roots[1].children[1].name,
            "androidx.lifecycle:lifecycle-runtime:2.6.2"
        );
        assert_eq!(
            roots[1].children[1].children[0].name,
            "androidx.arch.core:core-common:2.2.0"
        );

        assert_eq!(roots[2].name, "com.google.guava:guava:31.1-jre");
        assert_eq!(roots[2].children.len(), 2);

        assert_eq!(roots[3].name, "releaseRuntimeClasspath");
        assert!(roots[3].children.is_empty());
    }

    #[test]
    fn already_shown_marker_is_removed() {
        let roots = parse(SAMPLE);

        assert_eq!(
            roots[2].children[1].name,
            "org.jetbrains.kotlin:kotlin-stdlib:1.9.0"
        );
        assert_eq!(roots[4].name, "androidx.core:core-ktx:1.12.0");
        assert_eq!(
            roots[5].name,
            "androidx.lifecycle:lifecycle-runtime:2.6.2"
        );
    }

    #[test]
    fn flatten_walks_depth_first_with_depths() {
        let flat = flatten(&parse(SAMPLE));

        assert_eq!(flat.len(), 12);
        assert_eq!(flat[0], (0, "debugRuntimeClasspath".to_string()));
        assert_eq!(flat[1], (0, "androidx.core:core-ktx:1.12.0".to_string()));
        assert_eq!(flat[2].0, 1);
        assert_eq!(flat[3].0, 2);
        assert_eq!(
            flat[4],
            (1, "androidx.lifecycle:lifecycle-runtime:2.6.2".to_string())
        );
        assert_eq!(flat[5].0, 2);
        assert_eq!(flat[6], (0, "com.google.guava:guava:31.1-jre".to_string()));
        // Guava's children use spaces instead of pipes, still depth one.
        assert_eq!(flat[7].0, 1);
        assert_eq!(flat[8].0, 1);
    }

    #[test]
    fn find_returns_first_depth_first_match_case_insensitively() {
        let roots = parse(SAMPLE);

        let hit = find(&roots, "GUAVA").expect("guava is in the sample");
        assert_eq!(hit.name, "com.google.guava:guava:31.1-jre");

        // Both configurations list lifecycle-runtime; the debug one comes
        // first and still has its nested child.
        let hit = find(&roots, "lifecycle-runtime").expect("lifecycle is in the sample");
        assert_eq!(hit.children.len(), 1);

        assert!(find(&roots, "does.not.exist").is_none());
    }

    #[test]
    fn ignores_banners_rules_and_empty_output() {
        assert!(parse("").is_empty());
        assert!(parse("------------------------------------------------\nProject :app\nNo dependencies\n").is_empty());
        assert!(flatten(&[]).is_empty());
        assert!(find(&[], "anything").is_none());
    }
}
