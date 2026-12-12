//! Watch list for the debugger.
//!
//! A watch is a name paired with an expression that is re-evaluated every time
//! execution pauses. The list is kept as a plain slice of watches: operations
//! return new vectors instead of mutating in place, so the caller can keep the
//! previous snapshot on screen while a refresh is in flight.
//!
//! Names are the identity of a watch, so every operation dedupes by name: the
//! first entry wins and later duplicates are ignored. Parsing accepts a small
//! text format (`name = expression`, one per line) so lists can be pasted from
//! or copied to a plain text file.

/// One named expression in the watch list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub name: String,
    pub expression: String,
}

/// Parse watches from `name = expression` lines.
///
/// Blank lines and `#` comments are skipped, and a repeated name keeps only the
/// first occurrence so a pasted list cannot shadow an existing watch.
pub fn parse(text: &str) -> Vec<Watch> {
    let mut watches = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // A line without `=` is not a watch; ignore it rather than guessing
        // that the whole line is an expression.
        let Some((name, expression)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        push_unique(
            &mut watches,
            Watch {
                name: name.to_string(),
                expression: expression.trim().to_string(),
            },
        );
    }
    watches
}

/// Append `watch` unless a watch with the same name already exists.
///
/// The existing watch wins: re-adding a name must not silently replace the
/// expression the user is currently debugging.
pub fn add(watches: &[Watch], watch: Watch) -> Vec<Watch> {
    let mut result = watches.to_vec();
    push_unique(&mut result, watch);
    result
}

/// Copy of `watches` without the watch named `name`.
pub fn remove(watches: &[Watch], name: &str) -> Vec<Watch> {
    watches
        .iter()
        .filter(|watch| watch.name != name)
        .cloned()
        .collect()
}

/// Evaluate every watch, in list order.
///
/// `evaluate` returns `None` when an expression cannot be evaluated (for
/// example while the debugger has no frame). Failures are kept as `None`
/// entries instead of being dropped, so the UI can show them next to the name.
pub fn refresh(
    watches: &[Watch],
    evaluate: impl Fn(&str) -> Option<String>,
) -> Vec<(String, Option<String>)> {
    watches
        .iter()
        .map(|watch| (watch.name.clone(), evaluate(&watch.expression)))
        .collect()
}

/// Names of the watches whose last refresh failed, sorted for stable output.
pub fn failed(results: &[(String, Option<String>)]) -> Vec<&str> {
    let mut names: Vec<&str> = results
        .iter()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name.as_str())
        .collect();
    names.sort_unstable();
    names
}

/// One-line status for the watch panel.
pub fn summary(results: &[(String, Option<String>)]) -> String {
    let total = results.len();
    let failed = results.iter().filter(|(_, value)| value.is_none()).count();
    format!(
        "{total} watch(es): {} evaluated, {failed} failed",
        total - failed
    )
}

/// Push `watch` only if its name is not taken yet.
fn push_unique(watches: &mut Vec<Watch>, watch: Watch) {
    if watches.iter().any(|existing| existing.name == watch.name) {
        return;
    }
    watches.push(watch);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch(name: &str, expression: &str) -> Watch {
        Watch {
            name: name.to_string(),
            expression: expression.to_string(),
        }
    }

    fn result(name: &str, value: Option<&str>) -> (String, Option<String>) {
        (name.to_string(), value.map(str::to_string))
    }

    #[test]
    fn parse_two_watches() {
        let watches = parse("count = items.len()\nname = user.name");
        assert_eq!(
            watches,
            vec![watch("count", "items.len()"), watch("name", "user.name")]
        );
    }

    #[test]
    fn parse_trims_and_dedupes_by_name() {
        let watches = parse("  count  =  1 + 2  \ncount = 3\n");
        assert_eq!(watches, vec![watch("count", "1 + 2")]);
    }

    #[test]
    fn parse_skips_blank_and_comment_lines() {
        let watches = parse("\n# a comment\n   \nvalue = 42\n#tail = ignored\n");
        assert_eq!(watches, vec![watch("value", "42")]);
    }

    #[test]
    fn add_keeps_existing_watch() {
        let watches = add(&[watch("a", "1")], watch("a", "2"));
        assert_eq!(watches, vec![watch("a", "1")]);
    }

    #[test]
    fn add_appends_new_name() {
        let watches = add(&[watch("a", "1")], watch("b", "2"));
        assert_eq!(watches, vec![watch("a", "1"), watch("b", "2")]);
    }

    #[test]
    fn remove_drops_by_name() {
        let watches = remove(&[watch("a", "1"), watch("b", "2")], "a");
        assert_eq!(watches, vec![watch("b", "2")]);
    }

    #[test]
    fn refresh_reports_success_and_failure() {
        let watches = vec![
            watch("ok", "1 + 1"),
            watch("bad", "boom"),
            watch("also ok", "2 * 2"),
        ];
        let results = refresh(&watches, |expression| {
            if expression == "boom" {
                None
            } else {
                Some(expression.to_string())
            }
        });
        assert_eq!(
            results,
            vec![
                result("ok", Some("1 + 1")),
                result("bad", None),
                result("also ok", Some("2 * 2")),
            ]
        );
    }

    #[test]
    fn failed_names_are_sorted() {
        let results = vec![
            result("zeta", None),
            result("ok", Some("1")),
            result("alpha", None),
        ];
        assert_eq!(failed(&results), vec!["alpha", "zeta"]);
    }

    #[test]
    fn summary_counts_evaluated_and_failed() {
        let results = vec![
            result("a", Some("1")),
            result("b", None),
            result("c", Some("3")),
        ];
        assert_eq!(summary(&results), "3 watch(es): 2 evaluated, 1 failed");
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(failed(&[]).is_empty());
        assert_eq!(summary(&[]), "0 watch(es): 0 evaluated, 0 failed");
    }
}
