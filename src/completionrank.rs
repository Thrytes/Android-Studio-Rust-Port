//! Ranking for typed code completion (catalog item RS-063).
//!
//! The language server supplies the candidate members; this module decides
//! which ones are plausible for the receiver under the cursor and in what
//! order they should be shown. A candidate first has to be accessible for the
//! receiver, then earns a score:
//!
//! | name match                                   | base |
//! |----------------------------------------------|------|
//! | starts with the prefix, exact case           | 300  |
//! | starts with the prefix, ignoring case        | 200  |
//! | camel-hump subsequence (`nPE` -> `newProjectEntry`) | 100 |
//! | contains the prefix                          | 50   |
//!
//! On top of that: `+40` when the member is declared on the wanted receiver
//! (not the `None` fallback), `+20` for fields and properties, `+10` for
//! methods. Results are sorted by score descending then name ascending,
//! deduplicated by `(name, kind)` and capped at [`MAX_RANKED`].

use std::collections::HashSet;

/// One completion item, reduced to what ranking needs.
pub struct Candidate {
    /// Identifier shown in the list, e.g. `newProjectEntry`.
    pub name: String,
    /// Member kind: `"method"`, `"field"`, `"property"`, `"class"`, `"keyword"`, ...
    pub kind: String,
    /// Declared type the member belongs to; `None` for free functions and keywords.
    pub receiver: Option<String>,
}

/// Base score when the name literally starts with the typed prefix.
const PREFIX_EXACT: i32 = 300;
/// Base score when the name starts with the prefix ignoring case.
const PREFIX_FOLDED: i32 = 200;
/// Base score when the prefix matches the camel humps of the name.
const HUMP_SUBSEQUENCE: i32 = 100;
/// Base score when the prefix merely appears somewhere in the name.
const CONTAINS: i32 = 50;
/// Bonus for a member declared on the actual receiver.
const RECEIVER_BONUS: i32 = 40;
/// Bonus for fields and properties: members usually beat free symbols.
const MEMBER_BONUS: i32 = 20;
/// Bonus for methods, one tier below fields and properties.
const METHOD_BONUS: i32 = 10;
/// More entries than this are noise in a completion popup.
const MAX_RANKED: usize = 100;

/// Rank `candidates` for `receiver` and the typed `prefix`.
///
/// Candidates that belong to a different receiver are dropped; a candidate
/// with no receiver is always kept because free functions and keywords are a
/// useful fallback. The returned references borrow from `candidates` and are
/// already deduplicated and capped.
pub fn rank<'a>(
    receiver: Option<&str>,
    prefix: &str,
    candidates: &'a [Candidate],
) -> Vec<&'a Candidate> {
    let mut scored: Vec<(&Candidate, i32)> = candidates
        .iter()
        .filter(|candidate| accessible(candidate.receiver.as_deref(), receiver))
        .filter_map(|candidate| match_score(receiver, prefix, candidate).map(|score| (candidate, score)))
        .collect();

    // Highest score first; the name breaks ties so the popup order is stable.
    scored.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| left.0.name.cmp(&right.0.name))
    });

    // The same member can arrive twice (declared receiver and the `None`
    // fallback); after sorting the first copy is the best-scoring one.
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    let mut ranked: Vec<&Candidate> = Vec::new();
    for (candidate, _) in scored {
        if !seen.insert((candidate.name.as_str(), candidate.kind.as_str())) {
            continue;
        }
        ranked.push(candidate);
        if ranked.len() == MAX_RANKED {
            break;
        }
    }
    ranked
}

/// The single best candidate, if any.
pub fn best<'a>(
    receiver: Option<&str>,
    prefix: &str,
    candidates: &'a [Candidate],
) -> Option<&'a Candidate> {
    rank(receiver, prefix, candidates).into_iter().next()
}

/// Candidates a member access on `receiver` may legally offer: those declared
/// exactly on it (case-insensitively) plus the receiver-less fallback.
pub fn filter_accessible<'a>(
    candidates: &'a [Candidate],
    receiver: Option<&str>,
) -> Vec<&'a Candidate> {
    candidates
        .iter()
        .filter(|candidate| accessible(candidate.receiver.as_deref(), receiver))
        .collect()
}

/// Whether a candidate with `declared` receiver is reachable from `wanted`.
fn accessible(declared: Option<&str>, wanted: Option<&str>) -> bool {
    match declared {
        // Free functions and keywords have no receiver: always keep them so
        // completion never goes empty just because the type is unknown.
        None => true,
        Some(declared) => wanted.map_or(false, |wanted| same_receiver(declared, wanted)),
    }
}

/// Case-insensitive receiver comparison; type names are identifiers, but do
/// not assume ASCII.
fn same_receiver(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

/// Score one accessible candidate, or `None` when the prefix does not relate
/// to its name at all.
fn match_score(receiver: Option<&str>, prefix: &str, candidate: &Candidate) -> Option<i32> {
    let base = if candidate.name.starts_with(prefix) {
        PREFIX_EXACT
    } else if starts_with_folded(&candidate.name, prefix) {
        PREFIX_FOLDED
    } else if is_hump_subsequence(prefix, &candidate.name) {
        HUMP_SUBSEQUENCE
    } else if candidate.name.contains(prefix) {
        CONTAINS
    } else {
        // No relation between what was typed and the name: not a completion.
        return None;
    };

    let mut score = base;
    // A member declared on the actual receiver is far more likely than a
    // member that only survived through the receiver-less fallback.
    if let (Some(wanted), Some(declared)) = (receiver, candidate.receiver.as_deref()) {
        if same_receiver(declared, wanted) {
            score += RECEIVER_BONUS;
        }
    }
    match candidate.kind.as_str() {
        "field" | "property" => score += MEMBER_BONUS,
        "method" => score += METHOD_BONUS,
        _ => {}
    }
    Some(score)
}

/// Whether `name` starts with `prefix` ignoring case.
fn starts_with_folded(name: &str, prefix: &str) -> bool {
    name.to_lowercase().starts_with(&prefix.to_lowercase())
}

/// Whether every prefix character can be matched, in order, to a camel hump of
/// the name: `nPE` matches `newProjectEntry` (n, P, E).
fn is_hump_subsequence(prefix: &str, name: &str) -> bool {
    let query: Vec<char> = prefix.chars().collect();
    if query.is_empty() {
        // The empty prefix already matched through `starts_with`.
        return false;
    }
    let name_chars: Vec<char> = name.chars().collect();
    let mut next = 0;
    for (index, &name_char) in name_chars.iter().enumerate() {
        if !is_hump_start(&name_chars, index) {
            continue;
        }
        if next < query.len() && chars_equal_fold(name_char, query[next]) {
            next += 1;
        }
    }
    next == query.len()
}

/// Whether position `index` starts a word inside an identifier.
fn is_hump_start(chars: &[char], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let current = chars[index];
    let previous = chars[index - 1];
    // A new hump starts after a separator, at every capital, and where a digit
    // run meets letters (or a letter meets digits).
    !previous.is_alphanumeric()
        || current.is_uppercase()
        || previous.is_numeric() != current.is_numeric()
}

/// Case-insensitive equality for one character pair.
fn chars_equal_fold(left: char, right: char) -> bool {
    if left == right {
        return true;
    }
    if left.is_ascii() && right.is_ascii() {
        return left.eq_ignore_ascii_case(&right);
    }
    left.to_lowercase().eq(right.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(name: &str, kind: &str, receiver: Option<&str>) -> Candidate {
        Candidate {
            name: name.to_string(),
            kind: kind.to_string(),
            receiver: receiver.map(str::to_string),
        }
    }

    fn names<'a>(ranked: &[&'a Candidate]) -> Vec<&'a str> {
        ranked.iter().map(|candidate| candidate.name.as_str()).collect()
    }

    #[test]
    fn exact_prefix_outranks_case_insensitive_prefix() {
        let candidates = vec![
            candidate("Abacus", "method", None),
            candidate("about", "method", None),
        ];
        // "about" wins on score even though "Abacus" sorts first by name.
        assert_eq!(names(&rank(None, "ab", &candidates)), vec!["about", "Abacus"]);
    }

    #[test]
    fn camel_hump_subsequence_matches() {
        let candidates = vec![
            candidate("newProjectEntry", "method", None),
            candidate("newEntry", "method", None),
        ];
        let ranked = rank(None, "nPE", &candidates);
        assert_eq!(names(&ranked), vec!["newProjectEntry"]);
        // Humps compare case-insensitively.
        assert_eq!(names(&rank(None, "npE", &candidates)), vec!["newProjectEntry"]);
    }

    #[test]
    fn receiver_match_adds_bonus() {
        let candidates = vec![
            candidate("left", "method", None),
            candidate("length", "method", Some("String")),
        ];
        // The declared receiver pushes "length" above the alphabetically
        // earlier fallback.
        assert_eq!(names(&rank(Some("String"), "le", &candidates)), vec!["length", "left"]);

        let plain = vec![
            candidate("left", "method", None),
            candidate("length", "method", None),
        ];
        assert_eq!(names(&rank(None, "le", &plain)), vec!["left", "length"]);
    }

    #[test]
    fn foreign_receiver_is_dropped() {
        let candidates = vec![candidate("level", "method", Some("Int"))];
        assert!(rank(Some("String"), "le", &candidates).is_empty());
    }

    #[test]
    fn field_and_property_outrank_method() {
        let candidates = vec![
            candidate("clone", "method", None),
            candidate("count", "field", None),
            candidate("capacity", "property", None),
        ];
        // Fields/properties share the +20 tier; its members sort by name,
        // methods follow one tier below.
        assert_eq!(
            names(&rank(None, "c", &candidates)),
            vec!["capacity", "count", "clone"]
        );
    }

    #[test]
    fn duplicates_are_collapsed_keeping_best_copy() {
        let candidates = vec![
            candidate("size", "method", None),
            candidate("size", "method", Some("List")),
        ];
        let ranked = rank(Some("List"), "si", &candidates);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].receiver.as_deref(), Some("List"));
    }

    #[test]
    fn ranked_list_is_capped() {
        let candidates: Vec<Candidate> = (0..150)
            .map(|index| candidate(&format!("member{index:03}"), "method", None))
            .collect();
        let ranked = rank(None, "member", &candidates);
        assert_eq!(ranked.len(), 100);
        assert_eq!(ranked[0].name, "member000");
        assert_eq!(ranked[99].name, "member099");
    }

    #[test]
    fn empty_prefix_ranks_all_accessible() {
        let candidates = vec![
            candidate("alpha", "method", None),
            candidate("beta", "field", Some("Thing")),
            candidate("gamma", "method", Some("Other")),
        ];
        let ranked = rank(Some("Thing"), "", &candidates);
        // "gamma" belongs to another receiver; "beta" leads on the receiver
        // bonus even though "alpha" sorts first by name.
        assert_eq!(names(&ranked), vec!["beta", "alpha"]);
    }

    #[test]
    fn contains_prefix_is_the_last_resort() {
        let candidates = vec![candidate("recompute", "method", None)];
        assert_eq!(rank(None, "comp", &candidates).len(), 1);
        assert!(rank(None, "xyz", &candidates).is_empty());
    }

    #[test]
    fn filter_accessible_keeps_exact_receiver_and_fallbacks() {
        let candidates = vec![
            candidate("onCreate", "method", Some("Activity")),
            candidate("onCreate", "method", Some("activity")),
            candidate("onResume", "method", Some("Fragment")),
            candidate("println", "method", None),
        ];
        assert_eq!(
            names(&filter_accessible(&candidates, Some("Activity"))),
            vec!["onCreate", "onCreate", "println"]
        );
        assert_eq!(
            names(&filter_accessible(&candidates, None)),
            vec!["println"]
        );
    }

    #[test]
    fn best_returns_the_top_ranked_candidate() {
        let candidates = vec![
            candidate("apply", "method", None),
            candidate("appendix", "field", None),
        ];
        assert_eq!(best(None, "app", &candidates).map(|c| c.name.as_str()), Some("appendix"));
        assert!(best(None, "zzz", &candidates).is_none());
    }
}
