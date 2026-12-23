//! Compose recomposition inspection: attribute recompositions and skips to
//! composables from the live tree's log lines.
//!
//! Compose's `Recomposer` reports what each composable did during a frame:
//! how many times it recomposed and how many times it was skipped (its inputs
//! were unchanged). The counts arrive as free-form log text, so parsing is a
//! line walk: find the `recomposed` / `skipped` keywords, take everything
//! before them as the composable name, and default a missing count to one.
//! Names may carry nested parentheses (`Item(1)`), and the same composable is
//! reported over many frames, so repeats accumulate under one entry.

use std::collections::BTreeMap;

/// Recomposition counters for one composable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recomposition {
    /// Composable name as it appears in the log (`MainScreen`, `Item(1)`).
    pub name: String,
    /// Times the composable actually recomposed.
    pub recompositions: u32,
    /// Times the composable was skipped because nothing changed.
    pub skips: u32,
}

/// Parse recomposition log lines, accumulating repeated names.
///
/// Accepted lines (a `Recomposer:` log tag is stripped from the name):
///
/// ```text
/// MainScreen recomposed 3 times, skipped 2
/// Recomposer: Header recomposed
/// Row skipped 5
/// Item(1) recomposed 2 times
/// ```
///
/// A missing count means one. Lines without a `recomposed` or `skipped`
/// keyword are ignored. The result is sorted by name.
pub fn parse(text: &str) -> Vec<Recomposition> {
    let mut by_name: BTreeMap<String, Recomposition> = BTreeMap::new();
    for line in text.lines() {
        let Some((name, recompositions, skips)) = parse_line(line) else {
            continue;
        };
        // One composable is reported once per frame: sum the frames.
        let entry = by_name
            .entry(name.clone())
            .or_insert_with(|| Recomposition {
                name,
                recompositions: 0,
                skips: 0,
            });
        entry.recompositions = entry.recompositions.saturating_add(recompositions);
        entry.skips = entry.skips.saturating_add(skips);
    }
    by_name.into_values().collect()
}

/// Share of observations that were skips, in `0.0..=1.0`.
///
/// Returns `0.0` for a composable with no observations at all, so callers
/// never divide by zero.
pub fn ratio(item: &Recomposition) -> f32 {
    let total = item.recompositions + item.skips;
    if total == 0 {
        0.0
    } else {
        item.skips as f32 / total as f32
    }
}

/// The `limit` busiest composables, most recompositions first.
///
/// Ties break by name so the order is stable between runs.
pub fn hottest(items: &[Recomposition], limit: usize) -> Vec<&Recomposition> {
    let mut sorted: Vec<&Recomposition> = items.iter().collect();
    sorted.sort_by(|a, b| {
        b.recompositions
            .cmp(&a.recompositions)
            .then_with(|| a.name.cmp(&b.name))
    });
    sorted.truncate(limit);
    sorted
}

/// One-line overview: `3 composables: 9 recompositions, 4 skips`.
pub fn summary(items: &[Recomposition]) -> String {
    let recompositions: u32 = items.iter().map(|item| item.recompositions).sum();
    let skips: u32 = items.iter().map(|item| item.skips).sum();
    format!(
        "{} composables: {} recompositions, {} skips",
        items.len(),
        recompositions,
        skips
    )
}

/// True when the composable ever skipped, i.e. its inputs were stable at
/// least once and Compose could reuse it.
pub fn is_skippable(item: &Recomposition) -> bool {
    item.skips > 0
}

/// Composables that never skipped despite recomposing, sorted by name.
///
/// These are the optimisation targets: each one is work Compose could not
/// avoid because something it reads changed (or it is not stable).
pub fn unskippable(items: &[Recomposition]) -> Vec<&Recomposition> {
    let mut found: Vec<&Recomposition> = items
        .iter()
        .filter(|item| item.skips == 0 && item.recompositions > 0)
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// One node of the live composable tree, in pre-order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    /// Composable name as written at the call site (`Column`, `MainScreen`).
    pub name: String,
    /// Brace nesting of the call: top-level composables are 0.
    pub depth: usize,
}

/// Counters attributed to the live tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attribution {
    /// Counters per tree index, in tree order.
    pub attributed: Vec<(usize, Recomposition)>,
    /// Counters whose composable is not a tree node, sorted by name.
    pub unattributed: Vec<Recomposition>,
    /// Tree nodes that never reported a counter, in tree order.
    pub missing: Vec<String>,
}

/// Scan Kotlin source for composable call sites, in source order.
///
/// A call site is an identifier starting with an uppercase letter followed by
/// `(`: `Column(`, `Text(`, `MainScreen(`. The depth is the brace nesting at
/// the call, so a call inside a `Column { }` body is one level deeper than the
/// `Column` itself. This is a source-level approximation of the tree the
/// runtime would report: it does not resolve imports, extensions or calls
/// hidden behind lower-case helpers, and a capitalized call inside a string or
/// comment is still counted.
pub fn source_tree(source: &str) -> Vec<TreeNode> {
    let bytes = source.as_bytes();
    let mut nodes = Vec::new();
    let mut depth = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            byte if byte.is_ascii_uppercase() => {
                let start = index;
                let mut end = index;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                {
                    end += 1;
                }
                // `mutableStateOf(` contains `StateOf(`: only a run that
                // starts an identifier is a call.
                let inside_identifier = start > 0
                    && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
                let mut after = end;
                while after < bytes.len() && (bytes[after] as char).is_whitespace() {
                    after += 1;
                }
                // `@Preview(` is an annotation, not a composable call.
                let annotation = start > 0 && bytes[start - 1] == b'@';
                // `Column(` passes arguments; `Column {` takes a content
                // lambda. Both are composable call sites.
                let call = after < bytes.len() && (bytes[after] == b'(' || bytes[after] == b'{');
                if !inside_identifier && !annotation && call {
                    nodes.push(TreeNode {
                        name: source[start..end].to_string(),
                        depth,
                    });
                }
                index = end;
            }
            _ => index += 1,
        }
    }
    nodes
}

/// Attribute counters to tree nodes.
///
/// A counter matches a node by exact name, or by the node name followed by a
/// parenthesized instance suffix (`Item(1)` matches `Item`). Each node is used
/// once, in tree order. Counters that match nothing are kept in
/// [`Attribution::unattributed`]; nodes without counters are listed in
/// [`Attribution::missing`] so a stale or partial log is visible.
pub fn attribute(items: &[Recomposition], tree: &[TreeNode]) -> Attribution {
    let mut used = vec![false; tree.len()];
    let mut attribution = Attribution::default();
    for item in items {
        let found = tree
            .iter()
            .enumerate()
            .position(|(index, node)| !used[index] && matches_node(&item.name, &node.name));
        match found {
            Some(index) => {
                used[index] = true;
                attribution.attributed.push((index, item.clone()));
            }
            None => attribution.unattributed.push(item.clone()),
        }
    }
    attribution.attributed.sort_by_key(|(index, _)| *index);
    attribution.unattributed.sort_by(|a, b| a.name.cmp(&b.name));
    attribution.missing = tree
        .iter()
        .enumerate()
        .filter(|(index, _)| !used[*index])
        .map(|(_, node)| node.name.clone())
        .collect();
    attribution
}

/// Whether a log name belongs to a tree node.
fn matches_node(item: &str, node: &str) -> bool {
    item == node
        || item
            .strip_prefix(node)
            .map(|rest| rest.starts_with('('))
            .unwrap_or(false)
}

/// Counters in tree order, followed by the unattributed ones.
///
/// This is the order the live tree shows: parents before children, and any
/// counter the tree does not know about at the end instead of hidden.
pub fn ordered(attribution: &Attribution) -> Vec<&Recomposition> {
    attribution
        .attributed
        .iter()
        .map(|(_, item)| item)
        .chain(attribution.unattributed.iter())
        .collect()
}

/// One live-tree node with the counters attributed to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    /// Tree node, in pre-order.
    pub node: TreeNode,
    /// Counters for this node, or `None` when the log never mentioned it.
    pub counters: Option<Recomposition>,
}

impl TreeRow {
    /// Times this node actually recomposed.
    pub fn recompositions(&self) -> u32 {
        self.counters
            .as_ref()
            .map_or(0, |counters| counters.recompositions)
    }

    /// Times this node was skipped.
    pub fn skips(&self) -> u32 {
        self.counters.as_ref().map_or(0, |counters| counters.skips)
    }

    /// True when the node was skipped at least once.
    pub fn skipped(&self) -> bool {
        self.skips() > 0
    }

    /// Indented `name (n recomposed, m skipped)` line, or `no counters`.
    pub fn label(&self) -> String {
        let indent = "  ".repeat(self.node.depth);
        match &self.counters {
            Some(counters) => format!(
                "{indent}{} ({} recomposed, {} skipped)",
                self.node.name, counters.recompositions, counters.skips
            ),
            None => format!("{indent}{} (no counters)", self.node.name),
        }
    }
}

/// Attach counters to every node of `tree`, preserving tree order.
///
/// Matching is the same as [`attribute`]: exact name or an instance suffix,
/// each node once. Nodes without a counter stay in the result with `None`, and
/// counters outside the tree are dropped here (they remain available through
/// [`attribute`]).
pub fn annotate(tree: &[TreeNode], counters: &[Recomposition]) -> Vec<TreeRow> {
    let attribution = attribute(counters, tree);
    let mut by_index: Vec<Option<Recomposition>> = vec![None; tree.len()];
    for (index, counter) in attribution.attributed {
        if let Some(slot) = by_index.get_mut(index) {
            *slot = Some(counter);
        }
    }
    tree.iter()
        .cloned()
        .zip(by_index)
        .map(|(node, counters)| TreeRow { node, counters })
        .collect()
}

/// [`annotate`] over the source-derived tree from [`source_tree`].
pub fn source_rows(source: &str, counters: &[Recomposition]) -> Vec<TreeRow> {
    annotate(&source_tree(source), counters)
}

/// One-line tree coverage: `3/5 tree nodes attributed, 1 counter outside`.
pub fn coverage(attribution: &Attribution) -> String {
    let total = attribution.attributed.len() + attribution.missing.len();
    let matched = attribution.attributed.len();
    format!(
        "{matched}/{total} tree nodes attributed, {} counter{} outside",
        attribution.unattributed.len(),
        if attribution.unattributed.len() == 1 {
            ""
        } else {
            "s"
        }
    )
}

/// Parse one line into a name and its counters, or `None` when it is not a
/// recomposition report.
fn parse_line(line: &str) -> Option<(String, u32, u32)> {
    let line = line.trim();
    // The name is whatever precedes the first counter keyword.
    let keyword = [" recomposed", " skipped"]
        .iter()
        .filter_map(|keyword| line.find(keyword))
        .min()?;
    let name = clean_name(&line[..keyword]);
    if name.is_empty() {
        return None;
    }

    let mut recompositions = 0u32;
    let mut skips = 0u32;
    let mut tokens = line[keyword..].split_whitespace().peekable();
    while let Some(token) = tokens.next() {
        match token {
            "recomposed" => recompositions += next_count(&mut tokens),
            "skipped" => skips += next_count(&mut tokens),
            // `times`, commas and any trailing text carry no count.
            _ => {}
        }
    }

    if recompositions == 0 && skips == 0 {
        return None;
    }
    Some((name, recompositions, skips))
}

/// Drop a logcat-style `.../Recomposer:` tag from the name prefix.
fn clean_name(prefix: &str) -> String {
    let prefix = prefix.trim();
    // A tag can follow a timestamp and a level (`I/Recomposer: Header`), so
    // take everything after the last tag occurrence.
    match prefix.rfind("Recomposer:") {
        Some(tag) => prefix[tag + "Recomposer:".len()..].trim().to_string(),
        None => prefix.to_string(),
    }
}

/// Count after a keyword, defaulting to one when the log omitted it.
fn next_count<'a>(tokens: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>) -> u32 {
    let Some(token) = tokens.peek() else {
        return 1;
    };
    // Take the leading digits so a trailing comma (`3,`) still parses.
    let digits: String = token.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return 1;
    }
    tokens.next();
    digits.parse().unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, recompositions: u32, skips: u32) -> Recomposition {
        Recomposition {
            name: name.to_string(),
            recompositions,
            skips,
        }
    }

    #[test]
    fn parses_full_form() {
        assert_eq!(
            parse("MainScreen recomposed 3 times, skipped 2"),
            vec![item("MainScreen", 3, 2)]
        );
    }

    #[test]
    fn parses_short_form_and_strips_log_tag() {
        assert_eq!(
            parse("Recomposer: Header recomposed"),
            vec![item("Header", 1, 0)]
        );
    }

    #[test]
    fn parses_skipped_only() {
        assert_eq!(parse("Row skipped 5"), vec![item("Row", 0, 5)]);
    }

    #[test]
    fn keeps_nested_parens_in_name() {
        assert_eq!(
            parse("Item(1) recomposed 2 times"),
            vec![item("Item(1)", 2, 0)]
        );
        assert_eq!(
            parse("List(Item(1)) recomposed"),
            vec![item("List(Item(1))", 1, 0)]
        );
    }

    #[test]
    fn accumulates_repeated_names() {
        let text = "Card recomposed 1 times\nCard recomposed 2 times, skipped 1\nOther skipped 1";
        assert_eq!(parse(text), vec![item("Card", 3, 1), item("Other", 0, 1)]);
    }

    #[test]
    fn ratio_is_skip_share() {
        assert_eq!(ratio(&item("A", 2, 2)), 0.5);
        assert_eq!(ratio(&item("B", 3, 1)), 0.25);
    }

    #[test]
    fn ratio_is_zero_without_observations() {
        assert_eq!(ratio(&item("A", 0, 0)), 0.0);
        // No skips at all is also zero, not NaN.
        assert_eq!(ratio(&item("B", 4, 0)), 0.0);
    }

    #[test]
    fn hottest_orders_by_count_then_name_and_caps() {
        let items = vec![item("Beta", 2, 0), item("Alpha", 2, 0), item("Gamma", 5, 0)];
        let names: Vec<&str> = hottest(&items, 2).iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Gamma", "Alpha"]);
        assert_eq!(hottest(&items, 10).len(), 3);
    }

    #[test]
    fn summary_totals_everything() {
        let items = vec![item("A", 3, 2), item("B", 1, 0), item("C", 5, 2)];
        assert_eq!(summary(&items), "3 composables: 9 recompositions, 4 skips");
        assert_eq!(summary(&[]), "0 composables: 0 recompositions, 0 skips");
    }

    #[test]
    fn is_skippable_requires_a_skip() {
        assert!(is_skippable(&item("A", 1, 1)));
        assert!(!is_skippable(&item("B", 3, 0)));
    }

    #[test]
    fn unskippable_is_zero_skips_with_work_sorted_by_name() {
        let items = vec![
            item("Zed", 1, 0),
            item("Alpha", 2, 0),
            item("Skipped", 1, 1),
            item("Idle", 0, 0),
        ];
        let names: Vec<&str> = unskippable(&items)
            .iter()
            .map(|i| i.name.as_str())
            .collect();
        assert_eq!(names, vec!["Alpha", "Zed"]);
    }

    #[test]
    fn unrelated_lines_are_ignored() {
        let text = "I/ActivityManager: Start proc\n\nRecomposer started\nplain text";
        assert!(parse(text).is_empty());
    }

    #[test]
    fn source_tree_reads_depth_first_calls() {
        let source = "@Preview\n@Composable\nfun Screen() {\n    Column {\n        Text(\"hi\")\n        Row {\n            Icon(1)\n        }\n    }\n}";
        let tree = source_tree(source);
        let names: Vec<(&str, usize)> = tree
            .iter()
            .map(|node| (node.name.as_str(), node.depth))
            .collect();
        // `Preview` is an annotation and is skipped; `Screen` sits before any brace.
        assert_eq!(
            names,
            vec![
                ("Screen", 0),
                ("Column", 1),
                ("Text", 2),
                ("Row", 2),
                ("Icon", 3)
            ]
        );
    }

    #[test]
    fn source_tree_ignores_lowercase_calls_and_annotations() {
        let tree = source_tree("val x = remember { mutableStateOf(0) }\n@Composable fun A() {}");
        assert_eq!(
            tree,
            vec![TreeNode {
                name: "A".to_string(),
                depth: 0
            }]
        );
    }

    #[test]
    fn attribute_matches_nodes_and_instance_suffixes() {
        let tree = source_tree("fun App() {\n  Column {\n    Item(1)\n  }\n}");
        let items = vec![
            item("Column", 2, 0),
            item("Item(1)", 1, 1),
            item("Ghost", 1, 0),
        ];
        let attribution = attribute(&items, &tree);
        let names: Vec<&str> = attribution
            .attributed
            .iter()
            .map(|(_, entry)| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["Column", "Item(1)"]);
        assert_eq!(attribution.unattributed, vec![item("Ghost", 1, 0)]);
        assert_eq!(attribution.missing, vec!["App"]);
    }

    #[test]
    fn attribute_uses_each_node_once() {
        let tree = vec![
            TreeNode {
                name: "Row".to_string(),
                depth: 0,
            },
            TreeNode {
                name: "Row".to_string(),
                depth: 1,
            },
        ];
        let attribution = attribute(&[item("Row", 2, 0)], &tree);
        assert_eq!(attribution.attributed.len(), 1);
        assert_eq!(attribution.attributed[0].0, 0);
        assert_eq!(attribution.missing, vec!["Row"]);
    }

    #[test]
    fn ordered_puts_tree_entries_first() {
        let tree = source_tree("fun A() {\n  B()\n}");
        let attribution = attribute(
            &[item("Zed", 1, 0), item("B", 1, 0), item("A", 1, 0)],
            &tree,
        );
        let names: Vec<&str> = ordered(&attribution)
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["A", "B", "Zed"]);
    }

    #[test]
    fn coverage_counts_tree_and_outside() {
        let tree = source_tree("fun A() {\n  B()\n}");
        let attribution = attribute(&[item("A", 1, 0), item("X", 1, 0), item("Y", 1, 0)], &tree);
        assert_eq!(
            coverage(&attribution),
            "1/2 tree nodes attributed, 2 counters outside"
        );
        let empty = attribute(&[], &tree);
        assert_eq!(
            coverage(&empty),
            "0/2 tree nodes attributed, 0 counters outside"
        );
    }

    #[test]
    fn annotate_attaches_counters_to_tree_rows() {
        let tree = source_tree("fun App() {\n  Column {\n    Text()\n  }\n}");
        let counters = vec![item("Text", 2, 1), item("App", 1, 0)];
        let rows = annotate(&tree, &counters);

        let names: Vec<&str> = rows.iter().map(|row| row.node.name.as_str()).collect();
        assert_eq!(names, vec!["App", "Column", "Text"]);
        assert_eq!(rows[0].recompositions(), 1);
        assert_eq!(rows[1].counters, None);
        assert_eq!(rows[2].skips(), 1);
        assert!(rows[2].skipped());
        assert!(!rows[0].skipped());
        assert!(rows[1].label().contains("no counters"));
    }

    #[test]
    fn source_rows_follow_the_tree_order_and_labels() {
        let rows = source_rows("fun A() {\n  B()\n}", &[item("B", 1, 0), item("A", 1, 0)]);
        let labels: Vec<String> = rows.iter().map(|row| row.label()).collect();
        assert_eq!(
            labels,
            vec![
                "A (1 recomposed, 0 skipped)",
                "  B (1 recomposed, 0 skipped)"
            ]
        );
    }

    #[test]
    fn annotate_uses_each_node_once_for_repeated_names() {
        let tree = vec![
            TreeNode {
                name: "Row".to_string(),
                depth: 0,
            },
            TreeNode {
                name: "Row".to_string(),
                depth: 1,
            },
        ];
        let rows = annotate(&tree, &[item("Row", 2, 0)]);
        assert_eq!(rows[0].recompositions(), 2);
        assert_eq!(rows[1].counters, None);
    }

    #[test]
    fn annotate_keeps_nodes_without_counters() {
        let tree = source_tree("fun A() {}");
        let rows = annotate(&tree, &[item("Ghost", 1, 0)]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].counters, None);
        assert_eq!(rows[0].recompositions(), 0);
        assert_eq!(rows[0].skips(), 0);
    }
}
