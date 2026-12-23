//! R8 mapping (`RS-336`): restore readable names for matching obfuscated code.
//!
//! A release build ships with a ProGuard/R8 mapping file that pairs every
//! original class and member with its short obfuscated name. Keeping that file
//! next to a crash report or test failure lets the IDE turn `a.b.c` back into a
//! name a developer can search for. Parsing is line based and pure: the caller
//! owns reading the mapping and writing the retraced text.

/// One obfuscated class and the members renamed inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mapping {
    /// Original, fully qualified class name, e.g. `com.app.Main`.
    pub original: String,
    /// Obfuscated class name, e.g. `a.b`.
    pub obfuscated: String,
    /// `(original signature, obfuscated name)` pairs.
    pub members: Vec<(String, String)>,
}

/// Parse a ProGuard/R8 mapping file.
///
/// Class lines end with `:` and start a new [`Mapping`]; indented lines after
/// one are its members. Blank lines and `#` comments are ignored, and a member
/// without a preceding class is skipped because it has nothing to attach to.
pub fn parse(text: &str) -> Vec<Mapping> {
    let mut mappings: Vec<Mapping> = Vec::new();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let Some((left, right)) = line.split_once("->") else {
            continue;
        };
        let original = left.trim();
        let obfuscated = right.trim();
        if original.is_empty() || obfuscated.is_empty() {
            continue;
        }
        if let Some(class_name) = obfuscated.strip_suffix(':') {
            let class_name = class_name.trim();
            if class_name.is_empty() {
                continue;
            }
            mappings.push(Mapping {
                original: original.to_string(),
                obfuscated: class_name.to_string(),
                members: Vec::new(),
            });
        } else if let Some(current) = mappings.last_mut() {
            current
                .members
                .push((original.to_string(), obfuscated.to_string()));
        }
    }
    mappings
}

/// Find the mapping for an exact obfuscated class name.
pub fn class_for<'a>(mappings: &'a [Mapping], obfuscated: &str) -> Option<&'a Mapping> {
    mappings
        .iter()
        .find(|mapping| mapping.obfuscated == obfuscated)
}

/// Original class name for an obfuscated one.
pub fn original_class<'a>(mappings: &'a [Mapping], obfuscated: &str) -> Option<&'a str> {
    class_for(mappings, obfuscated).map(|mapping| mapping.original.as_str())
}

/// Obfuscated class name for an original one, the search direction.
pub fn obfuscated_for<'a>(mappings: &'a [Mapping], original: &str) -> Option<&'a str> {
    mappings
        .iter()
        .find(|mapping| mapping.original == original)
        .map(|mapping| mapping.obfuscated.as_str())
}

/// `(original signature, obfuscated name)` members of an obfuscated class.
pub fn members_of(mappings: &[Mapping], obfuscated: &str) -> Vec<(String, String)> {
    class_for(mappings, obfuscated)
        .map(|mapping| mapping.members.clone())
        .unwrap_or_default()
}

/// The original member signature renamed to `obfuscated_member`.
///
/// Returns `None` when the class or member is not in the mapping.
pub fn original_name(
    mappings: &[Mapping],
    obfuscated_class: &str,
    obfuscated_member: &str,
) -> Option<String> {
    let mapping = class_for(mappings, obfuscated_class)?;
    mapping
        .members
        .iter()
        .find(|(_, obfuscated)| obfuscated == obfuscated_member)
        .map(|(original, _)| original.clone())
}

/// Retrace one stack-trace line, keeping its source file and line number.
///
/// `at a.b.c(Main.kt:12)` becomes `at com.app.Main.onClick(Main.kt:12)` when
/// `a.b` maps to `com.app.Main` and `c` maps to `void onClick(...)`. A line
/// whose class or member is not in the mapping is returned unchanged.
pub fn retrace(mappings: &[Mapping], stack_line: &str) -> String {
    let trimmed = stack_line.trim_start();
    let indent_len = stack_line.len() - trimmed.len();
    let indent = &stack_line[..indent_len];
    let Some(rest) = trimmed.strip_prefix("at ") else {
        return stack_line.to_string();
    };

    let open = rest.find('(');
    let (qualified, location) = match open {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    let qualified = qualified.trim();
    let Some((obfuscated_class, obfuscated_member)) = qualified.rsplit_once('.') else {
        return stack_line.to_string();
    };
    let Some(mapping) = class_for(mappings, obfuscated_class) else {
        return stack_line.to_string();
    };
    let Some(original) = original_name(mappings, obfuscated_class, obfuscated_member) else {
        return stack_line.to_string();
    };
    let member = member_name(&original);
    format!("{indent}at {}.{}{}", mapping.original, member, location)
}

/// Count classes and members in a mapping.
pub fn summary(mappings: &[Mapping]) -> String {
    let members: usize = mappings.iter().map(|mapping| mapping.members.len()).sum();
    format!("{} class(es), {} member(s)", mappings.len(), members)
}

/// Drop a `#` comment, including one trailing a hand-edited mapping line.
fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(index) => &line[..index],
        None => line,
    }
}

/// The bare member name from an original signature.
///
/// Signatures may carry a return type and, for methods, an argument list:
/// `int count` names `count`, and `void onClick(android.view.View)` names
/// `onClick`. R8 line-number prefixes (`1:1:void onClick():42:42`) are ignored
/// because the last whitespace-separated token before `(` is still the name.
fn member_name(signature: &str) -> &str {
    let signature = signature.trim();
    let head = match signature.split_once('(') {
        Some((head, _)) => head,
        None => signature,
    };
    head.split_whitespace().last().unwrap_or(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE_CLASS: &str = "\
# R8 mapping
com.app.Main -> a.b:
    int count -> a
    void onClick(android.view.View) -> b
";

    fn one_class() -> Vec<Mapping> {
        parse(ONE_CLASS)
    }

    #[test]
    fn parses_one_class_with_two_members() {
        let mappings = one_class();
        assert_eq!(mappings.len(), 1);
        assert_eq!(mappings[0].original, "com.app.Main");
        assert_eq!(mappings[0].obfuscated, "a.b");
        assert_eq!(
            mappings[0].members,
            vec![
                ("int count".to_string(), "a".to_string()),
                (
                    "void onClick(android.view.View)".to_string(),
                    "b".to_string()
                ),
            ]
        );
    }

    #[test]
    fn parses_two_classes() {
        let mappings = parse(
            "\
com.app.Main -> a.b:
    int count -> a
com.app.Helper -> c:
    void run() -> d
",
        );
        assert_eq!(mappings.len(), 2);
        assert_eq!(mappings[1].original, "com.app.Helper");
        assert_eq!(mappings[1].obfuscated, "c");
        assert_eq!(
            mappings[1].members,
            vec![("void run()".to_string(), "d".to_string())]
        );
    }

    #[test]
    fn class_for_finds_exact_obfuscated_class() {
        let mappings = one_class();
        assert_eq!(
            class_for(&mappings, "a.b").map(|mapping| mapping.original.as_str()),
            Some("com.app.Main")
        );
    }

    #[test]
    fn class_for_misses_unknown_class() {
        let mappings = one_class();
        assert!(class_for(&mappings, "a.c").is_none());
    }

    #[test]
    fn original_name_finds_member_signature() {
        let mappings = one_class();
        assert_eq!(
            original_name(&mappings, "a.b", "b").as_deref(),
            Some("void onClick(android.view.View)")
        );
    }

    #[test]
    fn original_name_misses_unknown_member() {
        let mappings = one_class();
        assert_eq!(original_name(&mappings, "a.b", "z"), None);
        assert_eq!(original_name(&mappings, "x.y", "b"), None);
    }

    #[test]
    fn retrace_restores_class_and_member() {
        let mappings = one_class();
        assert_eq!(
            retrace(&mappings, "at a.b.b(Main.kt:12)"),
            "at com.app.Main.onClick(Main.kt:12)"
        );
    }

    #[test]
    fn retrace_leaves_unmatched_line_unchanged() {
        let mappings = one_class();
        let line = "at x.y.z(Main.kt:12)";
        assert_eq!(retrace(&mappings, line), line);
    }

    #[test]
    fn summary_counts_classes_and_members() {
        let mappings = parse(
            "\
com.app.Main -> a.b:
    int count -> a
    void onClick(android.view.View) -> b
com.app.Helper -> c:
    void run() -> d
",
        );
        assert_eq!(summary(&mappings), "2 class(es), 3 member(s)");
    }

    #[test]
    fn class_names_resolve_in_both_directions() {
        let mappings = one_class();
        assert_eq!(original_class(&mappings, "a.b"), Some("com.app.Main"));
        assert_eq!(original_class(&mappings, "a.c"), None);
        assert_eq!(obfuscated_for(&mappings, "com.app.Main"), Some("a.b"));
        assert_eq!(obfuscated_for(&mappings, "com.app.Missing"), None);
    }

    #[test]
    fn members_of_lists_the_class_members() {
        let mappings = one_class();
        let members = members_of(&mappings, "a.b");
        assert_eq!(members.len(), 2);
        assert_eq!(members[0], ("int count".to_string(), "a".to_string()));
        assert_eq!(
            members[1],
            (
                "void onClick(android.view.View)".to_string(),
                "b".to_string()
            )
        );
        assert!(members_of(&mappings, "missing").is_empty());
    }

    #[test]
    fn empty_mapping_has_nothing_to_retrace() {
        let mappings = parse("");
        assert!(mappings.is_empty());
        assert_eq!(summary(&mappings), "0 class(es), 0 member(s)");
        assert_eq!(
            retrace(&mappings, "at a.b.c(Main.kt:1)"),
            "at a.b.c(Main.kt:1)"
        );
    }
}
