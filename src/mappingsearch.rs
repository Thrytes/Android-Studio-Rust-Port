//! Search a ProGuard/R8 mapping by original class name (Navigate mapping).
//!
//! Release builds keep `mapping.txt` so obfuscated stack frames can be traced
//! back to source. The format is flat text: a header per class
//! (`com.app.Main -> a.b:`) followed by indented member lines
//! (`void onClick(android.view.View) -> b`). This module turns that text into
//! structured entries and answers what the Navigate action asks: which class
//! matches a typed name, what are its members, and what is the obfuscated name
//! of one member.

/// One class entry from a mapping file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMapping {
    /// Fully qualified original name.
    pub original: String,
    /// Obfuscated name, without the header's trailing `:`.
    pub obfuscated: String,
    /// `(original signature, obfuscated name)` pairs in file order.
    pub members: Vec<(String, String)>,
}

/// Parse mapping text into class entries sorted by original name.
///
/// Parsing is forgiving on purpose: comments, blank lines and member lines
/// that appear before any header are skipped instead of failing the whole
/// file, because a truncated mapping is still useful for searching. Members
/// keep file order - ProGuard groups overloads together and that context is
/// lost if they are re-sorted here.
pub fn parse(text: &str) -> Vec<ClassMapping> {
    let mut mappings: Vec<ClassMapping> = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        if line.chars().next().map_or(false, char::is_whitespace) {
            // Indented line: a member of the most recent header. Without a
            // header there is nothing to attach it to, so drop it.
            if let Some(mapping) = mappings.last_mut() {
                if let Some((original, obfuscated)) = split_member(trimmed) {
                    mapping.members.push((original, obfuscated));
                }
            }
        } else if let Some((original, obfuscated)) = trimmed.split_once("->") {
            let original = original.trim();
            // The header colon is punctuation, not part of the name.
            let obfuscated = obfuscated.trim().trim_end_matches(':').trim();
            if !original.is_empty() && !obfuscated.is_empty() {
                mappings.push(ClassMapping {
                    original: original.to_string(),
                    obfuscated: obfuscated.to_string(),
                    members: Vec::new(),
                });
            }
        }
    }

    // The search list is alphabetical; the stable sort keeps duplicate
    // headers (R8 can emit them) in file order.
    mappings.sort_by(|left, right| left.original.cmp(&right.original));
    mappings
}

/// Split a member line into `(signature, obfuscated name)`.
///
/// The split is from the right: Kotlin signatures can themselves contain
/// `->` (`(String) -> Unit`), and only the last arrow separates the mapping.
fn split_member(line: &str) -> Option<(String, String)> {
    let (original, obfuscated) = line.rsplit_once("->")?;
    let original = original.trim();
    let obfuscated = obfuscated.trim();
    if original.is_empty() || obfuscated.is_empty() {
        return None;
    }
    Some((original.to_string(), obfuscated.to_string()))
}

/// Classes matching `query`, ranked exact, then prefix, then substring.
///
/// Matching ignores case because these names are long and typed by hand.
/// Each tier is alphabetical, and an empty query lists every class (all names
/// share the empty prefix), which keeps the view useful before typing.
pub fn search<'a>(mappings: &'a [ClassMapping], query: &str) -> Vec<&'a ClassMapping> {
    let query = query.trim().to_lowercase();

    let mut hits: Vec<(u8, &ClassMapping)> = mappings
        .iter()
        .filter_map(|mapping| {
            let name = mapping.original.to_lowercase();
            match_tier(&name, &query).map(|tier| (tier, mapping))
        })
        .collect();

    hits.sort_by(|(left_tier, left), (right_tier, right)| {
        left_tier
            .cmp(right_tier)
            .then_with(|| left.original.cmp(&right.original))
    });

    hits.into_iter().map(|(_, mapping)| mapping).collect()
}

/// Match tier for an already-lowercased name: 0 exact, 1 prefix, 2 substring.
fn match_tier(name: &str, query: &str) -> Option<u8> {
    if name == query {
        Some(0)
    } else if name.starts_with(query) {
        Some(1)
    } else if name.contains(query) {
        Some(2)
    } else {
        None
    }
}

/// Render a class's members as `signature -> name` lines, sorted.
///
/// Sorting the rendered line groups overloads by member name instead of
/// leaving them in mapping order.
pub fn members_of(mapping: &ClassMapping) -> Vec<String> {
    let mut lines: Vec<String> = mapping
        .members
        .iter()
        .map(|(original, obfuscated)| format!("{original} -> {obfuscated}"))
        .collect();
    lines.sort();
    lines
}

/// Obfuscated name of `member`, by exact signature first, name prefix second.
///
/// The prefix fallback lets `onClick` resolve when only
/// `void onClick(android.view.View)` is in the mapping. Exact matching runs
/// first so asking for one overload by full signature never returns a sibling.
pub fn obfuscated_for<'a>(mapping: &'a ClassMapping, member: &str) -> Option<&'a str> {
    let member = member.trim();
    if member.is_empty() {
        return None;
    }

    if let Some((_, obfuscated)) = mapping
        .members
        .iter()
        .find(|(original, _)| original.as_str() == member)
    {
        return Some(obfuscated.as_str());
    }

    mapping
        .members
        .iter()
        .find(|(original, _)| member_name(original).starts_with(member))
        .map(|(_, obfuscated)| obfuscated.as_str())
}

/// Bare member name from a signature: `void onClick(View)` -> `onClick`.
fn member_name(signature: &str) -> &str {
    // Drop the parameter list first so types cannot contribute a token.
    let head = signature.split('(').next().unwrap_or(signature);
    head.split_whitespace().last().unwrap_or(head)
}

/// Header line such as `3 class(es), 12 member(s)`.
pub fn summary(mappings: &[ClassMapping]) -> String {
    let members: usize = mappings.iter().map(|mapping| mapping.members.len()).sum();
    format!("{} class(es), {} member(s)", mappings.len(), members)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Classes deliberately out of order and the first class's members out of
    /// alphabetical order, so sorting is visible in the assertions.
    const SAMPLE: &str = "\
# compiler: R8
com.example.beta.Second -> a.b:
    java.lang.String name -> c
    1:1:void run() -> d

com.example.alpha.First -> a.a:
    void onClick(android.view.View) -> b
    int count -> a
";

    fn parsed() -> Vec<ClassMapping> {
        parse(SAMPLE)
    }

    fn mapping(original: &str, obfuscated: &str, members: &[(&str, &str)]) -> ClassMapping {
        ClassMapping {
            original: original.to_string(),
            obfuscated: obfuscated.to_string(),
            members: members
                .iter()
                .map(|(original, obfuscated)| (original.to_string(), obfuscated.to_string()))
                .collect(),
        }
    }

    fn search_names<'a>(mappings: &'a [ClassMapping], query: &str) -> Vec<&'a str> {
        search(mappings, query)
            .iter()
            .map(|mapping| mapping.original.as_str())
            .collect()
    }

    /// Three classes where `Main` is exact, `MainHelper` is a prefix and
    /// `SubMain` is only a substring, in non-ranking input order.
    fn tiered() -> Vec<ClassMapping> {
        vec![
            mapping("SubMain", "c", &[]),
            mapping("MainHelper", "b", &[]),
            mapping("Main", "a", &[]),
        ]
    }

    #[test]
    fn parse_two_classes_sorted_by_original_name() {
        let mappings = parsed();

        assert_eq!(mappings.len(), 2);
        assert_eq!(mappings[0].original, "com.example.alpha.First");
        assert_eq!(mappings[0].obfuscated, "a.a");
        assert_eq!(mappings[0].members.len(), 2);
        assert_eq!(
            mappings[0].members[0].0,
            "void onClick(android.view.View)"
        );
        assert_eq!(mappings[0].members[0].1, "b");
        assert_eq!(mappings[1].original, "com.example.beta.Second");
        assert_eq!(mappings[1].members.len(), 2);
    }

    #[test]
    fn members_of_is_sorted() {
        let mappings = parsed();
        let first = &mappings[0];

        assert_eq!(
            members_of(first),
            vec![
                "int count -> a".to_string(),
                "void onClick(android.view.View) -> b".to_string(),
            ]
        );
    }

    #[test]
    fn search_exact_match_ranks_first() {
        assert_eq!(
            search_names(&tiered(), "Main"),
            ["Main", "MainHelper", "SubMain"]
        );
    }

    #[test]
    fn search_prefix_matches_start_of_name() {
        assert_eq!(search_names(&tiered(), "MainH"), ["MainHelper"]);
    }

    #[test]
    fn search_substring_matches_middle_of_name() {
        assert_eq!(
            search_names(&tiered(), "ain"),
            ["Main", "MainHelper", "SubMain"]
        );
    }

    #[test]
    fn search_without_matches_is_empty() {
        assert!(search(&tiered(), "Missing").is_empty());
    }

    #[test]
    fn obfuscated_for_exact_signature() {
        let mappings = parsed();
        let first = &mappings[0];

        assert_eq!(
            obfuscated_for(first, "void onClick(android.view.View)"),
            Some("b")
        );
    }

    #[test]
    fn obfuscated_for_name_prefix() {
        let mappings = parsed();
        let first = &mappings[0];

        assert_eq!(obfuscated_for(first, "onClick"), Some("b"));
        assert_eq!(obfuscated_for(first, "count"), Some("a"));
    }

    #[test]
    fn obfuscated_for_missing_member_is_none() {
        let mappings = parsed();

        assert_eq!(obfuscated_for(&mappings[0], "onLongClick"), None);
        assert_eq!(obfuscated_for(&mappings[0], ""), None);
    }

    #[test]
    fn summary_counts_classes_and_members() {
        assert_eq!(summary(&parsed()), "2 class(es), 4 member(s)");
        assert_eq!(summary(&[]), "0 class(es), 0 member(s)");
    }

    #[test]
    fn empty_mapping_is_safe() {
        let mappings = parse("");
        assert!(mappings.is_empty());
        assert!(search(&mappings, "anything").is_empty());

        let empty = ClassMapping {
            original: String::new(),
            obfuscated: String::new(),
            members: Vec::new(),
        };
        assert!(members_of(&empty).is_empty());
        assert_eq!(obfuscated_for(&empty, "anything"), None);
    }
}
