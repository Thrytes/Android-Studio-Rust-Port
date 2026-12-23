//! Search Everywhere: one ranked list over files, symbols and actions.
//!
//! Android Studio's Search Everywhere popup blends three indexes and shows the
//! best matches first. The UI owns the popup; this module owns the ranking so
//! the behaviour can be tested without a window.
//!
//! Matching is intentionally cheap: lowercase once, then walk a fixed ladder
//! of match qualities. That keeps every keystroke responsive without pulling a
//! fuzzy-matching crate into the shell.

use std::collections::HashSet;

/// What a [`Hit`] points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    File,
    Symbol,
    Action,
}

/// One ranked entry in the Search Everywhere list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub kind: HitKind,
    pub label: String,
    pub detail: String,
    pub score: i32,
}

/// Match-quality rungs, best first.
const EXACT: i32 = 300;
const PREFIX: i32 = 200;
const WORD_SUBSTRING: i32 = 100;
const SUBSEQUENCE: i32 = 50;

/// Kind bonuses keep files above symbols above actions on equal matches.
const FILE_BASE: i32 = 30;
const SYMBOL_BASE: i32 = 20;
const ACTION_BASE: i32 = 10;

/// An empty query previews each index instead of dumping everything.
const EMPTY_FILE_LIMIT: usize = 10;
const EMPTY_SYMBOL_LIMIT: usize = 5;
const EMPTY_ACTION_LIMIT: usize = 5;

/// The popup renders at most one page of hits.
const RESULT_LIMIT: usize = 50;

/// Ranks every file, symbol and action against `query`.
///
/// `symbols` and `actions` carry `(name, detail)` pairs; only the name is
/// matched, the detail is display text. Results are deduplicated by
/// `(kind, label)`, sorted by score then label, and capped.
pub fn search(
    query: &str,
    files: &[String],
    symbols: &[(String, String)],
    actions: &[(String, String)],
) -> Vec<Hit> {
    let query_lower = query.to_lowercase();
    if query_lower.is_empty() {
        return empty_query_hits(files, symbols, actions);
    }

    let mut hits = Vec::new();
    hits.extend(collect_hits(
        HitKind::File,
        files.iter().map(|file| (file.as_str(), "")),
        &query_lower,
    ));
    hits.extend(collect_hits(
        HitKind::Symbol,
        symbols
            .iter()
            .map(|(name, detail)| (name.as_str(), detail.as_str())),
        &query_lower,
    ));
    hits.extend(collect_hits(
        HitKind::Action,
        actions
            .iter()
            .map(|(name, detail)| (name.as_str(), detail.as_str())),
        &query_lower,
    ));
    finish(hits)
}

/// Buckets hits by kind for the popup's section headers.
///
/// Files come first, then symbols, then actions; empty sections are omitted
/// so the popup never shows a dead header. Within a section the best score
/// leads.
pub fn group(hits: &[Hit]) -> Vec<(HitKind, Vec<&Hit>)> {
    let mut groups = Vec::new();
    for kind in [HitKind::File, HitKind::Symbol, HitKind::Action] {
        let mut bucket: Vec<&Hit> = hits.iter().filter(|hit| hit.kind == kind).collect();
        if bucket.is_empty() {
            continue;
        }
        // Stable sort: equal scores keep the order search() already chose.
        bucket.sort_by_key(|a| std::cmp::Reverse(a.score));
        groups.push((kind, bucket));
    }
    groups
}

/// Collects hits for one index, skipping labels that do not match at all.
fn collect_hits<'a>(
    kind: HitKind,
    entries: impl Iterator<Item = (&'a str, &'a str)>,
    query_lower: &str,
) -> Vec<Hit> {
    let base = kind_base(kind);
    let mut hits = Vec::new();
    for (label, detail) in entries {
        if let Some(quality) = match_quality(query_lower, label) {
            hits.push(Hit {
                kind,
                label: label.to_string(),
                detail: detail.to_string(),
                score: quality + base,
            });
        }
    }
    hits
}

/// Builds the preview shown while the query is empty: first files, then
/// symbols, then actions, each capped and deduplicated.
fn empty_query_hits(
    files: &[String],
    symbols: &[(String, String)],
    actions: &[(String, String)],
) -> Vec<Hit> {
    let mut hits = empty_group(
        HitKind::File,
        files.iter().map(|file| (file.as_str(), "")),
        EMPTY_FILE_LIMIT,
    );
    hits.extend(empty_group(
        HitKind::Symbol,
        symbols
            .iter()
            .map(|(name, detail)| (name.as_str(), detail.as_str())),
        EMPTY_SYMBOL_LIMIT,
    ));
    hits.extend(empty_group(
        HitKind::Action,
        actions
            .iter()
            .map(|(name, detail)| (name.as_str(), detail.as_str())),
        EMPTY_ACTION_LIMIT,
    ));
    hits
}

/// Takes the first `limit` unique labels for one kind.
fn empty_group<'a>(
    kind: HitKind,
    entries: impl Iterator<Item = (&'a str, &'a str)>,
    limit: usize,
) -> Vec<Hit> {
    let base = kind_base(kind);
    let mut seen = HashSet::new();
    let mut hits = Vec::new();
    for (label, detail) in entries {
        if hits.len() == limit {
            break;
        }
        if !seen.insert(label) {
            continue;
        }
        hits.push(Hit {
            kind,
            label: label.to_string(),
            detail: detail.to_string(),
            score: base,
        });
    }
    hits
}

/// Sorts best-first, drops duplicate `(kind, label)` rows and caps the page.
fn finish(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.label.cmp(&b.label))
            .then_with(|| kind_rank(a.kind).cmp(&kind_rank(b.kind)))
    });

    // Sorting first means the retained copy is the best-scoring one.
    let mut seen = HashSet::new();
    hits.retain(|hit| seen.insert((kind_rank(hit.kind), hit.label.clone())));
    hits.truncate(RESULT_LIMIT);
    hits
}

/// Scores how well `query_lower` matches `label`, or `None` for no match.
///
/// The ladder mirrors Search Everywhere's feel: exact wins, then prefix, then
/// a substring that starts a word, then any scattered subsequence. A plain
/// mid-word substring still matches through the subsequence rung.
fn match_quality(query_lower: &str, label: &str) -> Option<i32> {
    let label_lower = label.to_lowercase();
    if label_lower == query_lower {
        return Some(EXACT);
    }
    if label_lower.starts_with(query_lower) {
        return Some(PREFIX);
    }
    if let Some(position) = label_lower.find(query_lower) {
        if is_word_start(&label_lower, position) {
            return Some(WORD_SUBSTRING);
        }
    }
    if is_subsequence(query_lower, &label_lower) {
        return Some(SUBSEQUENCE);
    }
    None
}

/// True when `index` begins a word: the start of the text or right after a
/// separator such as `/`, `.`, `_`, `:` or a space.
fn is_word_start(text: &str, index: usize) -> bool {
    match text[..index].chars().next_back() {
        Some(previous) => !previous.is_alphanumeric(),
        None => true,
    }
}

/// True when every char of `needle` appears in `haystack` in order.
fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut remaining = haystack.chars();
    needle
        .chars()
        .all(|wanted| remaining.any(|candidate| candidate == wanted))
}

/// Bonus that keeps the three indexes in a predictable order.
fn kind_base(kind: HitKind) -> i32 {
    match kind {
        HitKind::File => FILE_BASE,
        HitKind::Symbol => SYMBOL_BASE,
        HitKind::Action => ACTION_BASE,
    }
}

/// Stable numeric order for deduplication and tie-breaking.
fn kind_rank(kind: HitKind) -> u8 {
    match kind {
        HitKind::File => 0,
        HitKind::Symbol => 1,
        HitKind::Action => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> String {
        name.to_string()
    }

    fn pair(name: &str, detail: &str) -> (String, String) {
        (name.to_string(), detail.to_string())
    }

    fn labels(hits: &[Hit]) -> Vec<&str> {
        hits.iter().map(|hit| hit.label.as_str()).collect()
    }

    fn scores(hits: &[Hit]) -> Vec<i32> {
        hits.iter().map(|hit| hit.score).collect()
    }

    fn group_labels<'a>(hits: &[&'a Hit]) -> Vec<&'a str> {
        hits.iter().map(|hit| hit.label.as_str()).collect()
    }

    #[test]
    fn exact_beats_prefix_beats_word_boundary_substring() {
        let files = vec![
            file("save"),
            file("save_all"),
            file("auto_save"),
            file("xsave"),
        ];
        let hits = search("save", &files, &[], &[]);

        assert_eq!(
            labels(&hits),
            vec!["save", "save_all", "auto_save", "xsave"]
        );
        assert_eq!(
            scores(&hits),
            vec![
                EXACT + FILE_BASE,
                PREFIX + FILE_BASE,
                WORD_SUBSTRING + FILE_BASE,
                SUBSEQUENCE + FILE_BASE,
            ]
        );
    }

    #[test]
    fn matching_ignores_case() {
        let files = vec![file("MainActivity.kt")];
        let hits = search("mainactivity", &files, &[], &[]);

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].score, PREFIX + FILE_BASE);
    }

    #[test]
    fn scattered_letters_match_as_subsequence() {
        let files = vec![file("settings_view.xml")];
        let hits = search("stgv", &files, &[], &[]);

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].score, SUBSEQUENCE + FILE_BASE);

        assert!(search("zzz", &files, &[], &[]).is_empty());
    }

    #[test]
    fn kind_base_breaks_equal_match_quality() {
        let hits = search(
            "open",
            &[file("open")],
            &[pair("open", "function")],
            &[pair("open", "command")],
        );

        assert_eq!(
            hits.iter().map(|hit| hit.kind).collect::<Vec<_>>(),
            vec![HitKind::File, HitKind::Symbol, HitKind::Action]
        );
        assert_eq!(
            scores(&hits),
            vec![EXACT + FILE_BASE, EXACT + SYMBOL_BASE, EXACT + ACTION_BASE,]
        );
    }

    #[test]
    fn duplicate_kind_and_label_collapse() {
        let files = vec![file("main.rs"), file("main.rs")];
        let symbols = vec![pair("main", "fn main"), pair("main", "mod main")];
        let hits = search("main", &files, &symbols, &[]);

        assert_eq!(
            hits.iter().filter(|hit| hit.kind == HitKind::File).count(),
            1
        );
        assert_eq!(
            hits.iter()
                .filter(|hit| hit.kind == HitKind::Symbol)
                .count(),
            1
        );
        // Same label in a different kind is a different hit.
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn grouping_orders_kinds_and_drops_empty_groups() {
        let hits = vec![
            Hit {
                kind: HitKind::Action,
                label: "run".into(),
                detail: String::new(),
                score: ACTION_BASE,
            },
            Hit {
                kind: HitKind::Symbol,
                label: "low".into(),
                detail: String::new(),
                score: SYMBOL_BASE,
            },
            Hit {
                kind: HitKind::Symbol,
                label: "high".into(),
                detail: String::new(),
                score: SYMBOL_BASE + EXACT,
            },
        ];
        let groups = group(&hits);

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, HitKind::Symbol);
        assert_eq!(group_labels(&groups[0].1), vec!["high", "low"]);
        assert_eq!(groups[1].0, HitKind::Action);
        assert_eq!(group_labels(&groups[1].1), vec!["run"]);
        assert!(groups.iter().all(|(kind, _)| *kind != HitKind::File));
    }

    #[test]
    fn empty_query_returns_preview_per_kind() {
        let files: Vec<String> = (0..12).map(|i| file(&format!("f{i}.rs"))).collect();
        let symbols: Vec<(String, String)> = (0..7).map(|i| pair(&format!("s{i}"), "")).collect();
        let actions: Vec<(String, String)> = (0..6).map(|i| pair(&format!("a{i}"), "")).collect();

        let hits = search("", &files, &symbols, &actions);

        assert_eq!(
            hits.len(),
            EMPTY_FILE_LIMIT + EMPTY_SYMBOL_LIMIT + EMPTY_ACTION_LIMIT
        );
        assert_eq!(
            hits.iter().filter(|hit| hit.kind == HitKind::File).count(),
            EMPTY_FILE_LIMIT
        );
        assert_eq!(
            hits.iter()
                .filter(|hit| hit.kind == HitKind::Symbol)
                .count(),
            EMPTY_SYMBOL_LIMIT
        );
        assert_eq!(
            hits.iter()
                .filter(|hit| hit.kind == HitKind::Action)
                .count(),
            EMPTY_ACTION_LIMIT
        );
        // Preview order is files, symbols, actions.
        assert_eq!(hits[0].label, "f0.rs");
        assert_eq!(hits[EMPTY_FILE_LIMIT].label, "s0");
        assert_eq!(hits[EMPTY_FILE_LIMIT + EMPTY_SYMBOL_LIMIT].label, "a0");
    }

    #[test]
    fn results_are_capped() {
        let files: Vec<String> = (0..60).map(|i| file(&format!("file{i:02}"))).collect();
        let hits = search("file", &files, &[], &[]);

        assert_eq!(hits.len(), RESULT_LIMIT);
    }

    #[test]
    fn equal_scores_sort_by_label() {
        let files = vec![file("ya"), file("xa")];
        let hits = search("a", &files, &[], &[]);

        assert_eq!(labels(&hits), vec!["xa", "ya"]);
    }
}
