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
/// Receiver tier: the member is declared on the wanted receiver itself.
const EXACT_RECEIVER: i32 = 400;
/// Receiver tier: the member is declared on a subtype of the wanted receiver.
const SUBTYPE_RECEIVER: i32 = 300;
/// Receiver tier: the member has no receiver (free function, keyword).
const FALLBACK_RECEIVER: i32 = 100;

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

/// Resolve the static type of the receiver in a member-access expression.
///
/// `expression` is the source text left of the caret (`"user."`,
/// `"user.na"`, `"user.address."`); the identifier closest to the last dot is
/// looked up in `variables`, a list of `(name, declared type)` pairs. An
/// expression without a dot has no receiver and resolves to `None`.
pub fn receiver_type(expression: &str, variables: &[(String, String)]) -> Option<String> {
    let dot = expression.rfind('.')?;
    let name = trailing_identifier(&expression[..dot])?;
    variables
        .iter()
        .find(|(variable, _)| variable == name)
        .map(|(_, declared)| declared.trim().to_string())
}

/// Whether `candidate_receiver` is `wanted` or declares it as a supertype.
///
/// `hierarchy` maps a type to its declared supertypes (the `is`/`:` chain).
/// Traversal keeps a visited set, so cyclic declarations terminate.
pub fn is_subtype(
    candidate_receiver: &str,
    wanted: &str,
    hierarchy: &[(String, Vec<String>)],
) -> bool {
    let candidate_receiver = candidate_receiver.trim();
    let wanted = wanted.trim();
    if same_receiver(candidate_receiver, wanted) {
        return true;
    }
    let mut visited: HashSet<String> = HashSet::new();
    let mut pending: Vec<String> = vec![candidate_receiver.to_string()];
    while let Some(current) = pending.pop() {
        if !visited.insert(current.to_lowercase()) {
            continue;
        }
        for (ty, supertypes) in hierarchy {
            if !same_receiver(ty.trim(), &current) {
                continue;
            }
            for supertype in supertypes {
                let supertype = supertype.trim();
                if same_receiver(supertype, wanted) {
                    return true;
                }
                if !visited.contains(&supertype.to_lowercase()) {
                    pending.push(supertype.to_string());
                }
            }
        }
    }
    false
}

/// Rank `candidates` for a member access on `receiver`, filtered by `prefix`.
///
/// Receiver closeness dominates the order:
///
/// | receiver relation                    | tier |
/// |--------------------------------------|------|
/// | declared on the receiver exactly     | 400  |
/// | declared on a subtype of it          | 300  |
/// | no declared receiver                 | 100  |
/// | anything else                        | dropped |
///
/// Subtype relations are read from the `is`/`:` chains declared on the
/// candidates' own receivers. Within a tier the usual prefix relevance
/// (exact, folded, camel humps, contains) refines the order, then the name.
pub fn rank_for_receiver<'a>(
    candidates: &'a [Candidate],
    receiver: Option<&str>,
    prefix: &str,
) -> Vec<&'a Candidate> {
    let hierarchy = hierarchy_of(candidates);
    let mut scored: Vec<(&Candidate, i32)> = candidates
        .iter()
        .filter_map(|candidate| {
            let tier = receiver_tier(candidate.receiver.as_deref(), receiver, &hierarchy)?;
            let base = prefix_base(prefix, &candidate.name)?;
            Some((candidate, tier + base / 10))
        })
        .collect();

    scored.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| left.0.name.cmp(&right.0.name))
    });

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

/// One-line diagnostic of how `candidates` relate to `receiver`.
pub fn summary(candidates: &[Candidate], receiver: Option<&str>) -> String {
    let hierarchy = hierarchy_of(candidates);
    let mut exact = 0;
    let mut subtype = 0;
    let mut fallback = 0;
    let mut foreign = 0;
    for candidate in candidates {
        match receiver_tier(candidate.receiver.as_deref(), receiver, &hierarchy) {
            Some(EXACT_RECEIVER) => exact += 1,
            Some(SUBTYPE_RECEIVER) => subtype += 1,
            Some(_) => fallback += 1,
            None => foreign += 1,
        }
    }
    format!(
        "{}: {} candidates (exact {exact}, subtype {subtype}, fallback {fallback}, foreign {foreign})",
        receiver.unwrap_or("no receiver"),
        candidates.len()
    )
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

/// Split a declared receiver into its type and declared supertypes.
///
/// Both editor spellings are accepted: `"Button is View"` and
/// `"Button: View: Object"` yield `("Button", ["View", "Object"])`.
fn receiver_chain(declared: &str) -> (String, Vec<String>) {
    let mut segments: Vec<String> = Vec::new();
    for colon_part in declared.split(':') {
        let mut current = String::new();
        for token in colon_part.split_whitespace() {
            if token.eq_ignore_ascii_case("is") {
                push_segment(&mut segments, &mut current);
            } else {
                if !current.is_empty() {
                    current.push(' ');
                }
                current.push_str(token);
            }
        }
        push_segment(&mut segments, &mut current);
    }
    let first = segments.first().cloned().unwrap_or_default();
    (first, segments.into_iter().skip(1).collect())
}

/// Push the accumulated chain segment when it is not empty.
fn push_segment(segments: &mut Vec<String>, current: &mut String) {
    let segment = current.trim();
    if !segment.is_empty() {
        segments.push(segment.to_string());
    }
    current.clear();
}

/// Collect the subtype relations declared on the candidates' receivers.
fn hierarchy_of(candidates: &[Candidate]) -> Vec<(String, Vec<String>)> {
    let mut hierarchy: Vec<(String, Vec<String>)> = Vec::new();
    for candidate in candidates {
        let Some(declared) = candidate.receiver.as_deref() else {
            continue;
        };
        let (ty, supertypes) = receiver_chain(declared);
        if ty.is_empty() || supertypes.is_empty() {
            continue;
        }
        match hierarchy
            .iter_mut()
            .find(|(known, _)| same_receiver(known, &ty))
        {
            Some((_, known)) => {
                for supertype in supertypes {
                    if !known.iter().any(|existing| same_receiver(existing, &supertype)) {
                        known.push(supertype);
                    }
                }
            }
            None => hierarchy.push((ty, supertypes)),
        }
    }
    hierarchy
}

/// Receiver tier for one candidate, or `None` when it is foreign.
fn receiver_tier(
    declared: Option<&str>,
    wanted: Option<&str>,
    hierarchy: &[(String, Vec<String>)],
) -> Option<i32> {
    let Some(declared) = declared else {
        return Some(FALLBACK_RECEIVER);
    };
    let Some(wanted) = wanted else {
        return None;
    };
    let (ty, _) = receiver_chain(declared);
    if same_receiver(&ty, wanted) {
        Some(EXACT_RECEIVER)
    } else if is_subtype(&ty, wanted, hierarchy) {
        Some(SUBTYPE_RECEIVER)
    } else {
        None
    }
}

/// Last identifier at the end of `text`, if any.
fn trailing_identifier(text: &str) -> Option<&str> {
    let trimmed = text.trim_end();
    let start = trimmed
        .char_indices()
        .rev()
        .take_while(|&(_, ch)| is_identifier_char(ch))
        .last()
        .map(|(index, _)| index)?;
    Some(&trimmed[start..])
}

/// Whether `ch` can appear in an identifier.
fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// Base score for how well `prefix` matches `name`, or `None` when the two
/// are unrelated.
fn prefix_base(prefix: &str, name: &str) -> Option<i32> {
    if name.starts_with(prefix) {
        Some(PREFIX_EXACT)
    } else if starts_with_folded(name, prefix) {
        Some(PREFIX_FOLDED)
    } else if is_hump_subsequence(prefix, name) {
        Some(HUMP_SUBSEQUENCE)
    } else if name.contains(prefix) {
        Some(CONTAINS)
    } else {
        None
    }
}

/// Score one accessible candidate, or `None` when the prefix does not relate
/// to its name at all.
fn match_score(receiver: Option<&str>, prefix: &str, candidate: &Candidate) -> Option<i32> {
    let mut score = prefix_base(prefix, &candidate.name)?;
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

    fn variable(name: &str, ty: &str) -> (String, String) {
        (name.to_string(), ty.to_string())
    }

    fn hierarchy(entries: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        entries
            .iter()
            .map(|(ty, supertypes)| {
                (
                    ty.to_string(),
                    supertypes.iter().map(|supertype| supertype.to_string()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn receiver_type_resolves_the_declared_variable() {
        let variables = vec![variable("user", "User"), variable("items", "List<Item>")];
        assert_eq!(receiver_type("user.", &variables).as_deref(), Some("User"));
        assert_eq!(receiver_type("user.na", &variables).as_deref(), Some("User"));
        assert_eq!(receiver_type("items.", &variables).as_deref(), Some("List<Item>"));
        // The identifier nearest the last dot wins.
        assert_eq!(receiver_type("user.address.", &variables), None);
        assert_eq!(receiver_type("missing.", &variables), None);
        assert_eq!(receiver_type("", &variables), None);
        // No dot: not a member access, so there is no receiver.
        assert_eq!(receiver_type("user", &variables), None);
    }

    #[test]
    fn subtype_walks_declared_supertypes() {
        let hierarchy = hierarchy(&[("Button", &["View"]), ("View", &["Object"])]);
        assert!(is_subtype("Button", "View", &hierarchy));
        assert!(is_subtype("Button", "Object", &hierarchy));
        assert!(is_subtype("button", "view", &hierarchy));
        assert!(is_subtype("View", "View", &hierarchy));
        assert!(!is_subtype("Button", "Text", &hierarchy));
        assert!(!is_subtype("Text", "View", &hierarchy));
    }

    #[test]
    fn subtype_survives_cycles() {
        let hierarchy = hierarchy(&[("A", &["B"]), ("B", &["A", "C"])]);
        assert!(is_subtype("A", "C", &hierarchy));
        assert!(!is_subtype("A", "D", &hierarchy));
    }

    #[test]
    fn receiver_rank_prefers_exact_then_subtype_then_fallback() {
        let candidates = vec![
            candidate("onStart", "method", None),
            candidate("onDraw", "method", Some("View")),
            candidate("onClick", "method", Some("Button is View")),
            candidate("onStop", "method", Some("Text")),
        ];
        let ranked = rank_for_receiver(&candidates, Some("View"), "on");
        assert_eq!(names(&ranked), vec!["onDraw", "onClick", "onStart"]);
    }

    #[test]
    fn colon_chain_declares_subtypes_too() {
        let candidates = vec![
            candidate("exact", "method", Some("Button: View: Object")),
            candidate("ancestor", "method", Some("Widget")),
        ];
        let ranked = rank_for_receiver(&candidates, Some("Button"), "e");
        assert_eq!(names(&ranked), vec!["exact"]);
    }

    #[test]
    fn receiver_tier_dominates_prefix_quality() {
        let candidates = vec![
            candidate("onClick", "method", Some("Button is View")),
            candidate("button", "method", Some("View")),
        ];
        // "button" only contains the prefix, but its exact receiver wins over
        // the better prefix match on a subtype.
        assert_eq!(
            names(&rank_for_receiver(&candidates, Some("View"), "on")),
            vec!["button", "onClick"]
        );
    }

    #[test]
    fn receiver_rank_respects_prefix_and_drops_unrelated_receivers() {
        let candidates = vec![
            candidate("onDraw", "method", Some("View")),
            candidate("invalidate", "method", Some("View")),
            candidate("onLayout", "method", Some("Text")),
        ];
        assert_eq!(
            names(&rank_for_receiver(&candidates, Some("View"), "on")),
            vec!["onDraw"]
        );
    }

    #[test]
    fn no_receiver_keeps_only_fallbacks() {
        let candidates = vec![
            candidate("println", "method", None),
            candidate("onDraw", "method", Some("View")),
        ];
        assert_eq!(names(&rank_for_receiver(&candidates, None, "")), vec!["println"]);
    }

    #[test]
    fn summary_counts_receiver_relations() {
        let candidates = vec![
            candidate("a", "method", Some("View")),
            candidate("b", "method", Some("Button is View")),
            candidate("c", "method", None),
            candidate("d", "method", Some("Text")),
        ];
        let text = summary(&candidates, Some("View"));
        assert!(text.contains("View"));
        assert!(text.contains("4 candidates"));
        assert!(text.contains("exact 1"));
        assert!(text.contains("subtype 1"));
        assert!(text.contains("fallback 1"));
        assert!(text.contains("foreign 1"));
    }
}
