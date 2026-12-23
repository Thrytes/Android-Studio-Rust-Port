//! Debugger step filters.
//!
//! Step filters keep the debugger out of library code: when a step lands in a
//! filtered package the debugger keeps stepping until it reaches a frame the
//! user cares about. Patterns are dotted package names, optionally ending in
//! `.*`, and each one can be enabled or disabled independently.

/// One configured step filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub package: String,
    pub enabled: bool,
}

/// Parse the filter list from text, one `package enabled|disabled` per line.
///
/// Lines that are blank or start with `#` are ignored. Duplicate packages keep
/// the last entry: why: a later line is the most recent intent, so overriding a
/// pattern does not require editing the earlier one. The result is sorted by
/// package so the UI list is stable regardless of input order.
pub fn parse(text: &str) -> Vec<Filter> {
    let mut filters: Vec<Filter> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(package) = words.next() else {
            continue;
        };
        let enabled = match words.next() {
            Some(state) if state.eq_ignore_ascii_case("disabled") => false,
            Some(state) if state.eq_ignore_ascii_case("enabled") => true,
            // Why: a bare pattern is what the user asked to skip, so it starts
            // enabled; anything else after it is malformed and also defaulted
            // to enabled rather than silently ignored.
            _ => true,
        };
        match filters.iter_mut().find(|filter| filter.package == package) {
            Some(existing) => existing.enabled = enabled,
            None => filters.push(Filter {
                package: package.to_string(),
                enabled,
            }),
        }
    }
    filters.sort_by(|left, right| left.package.cmp(&right.package));
    filters
}

/// True when `class` belongs to `package`.
///
/// Matching is on whole dotted segments, so `com.android` matches
/// `com.android.internal.Foo` but not `com.androidx.Foo`. A trailing `*` is
/// allowed and simply means "everything below this package".
fn matches(package: &str, class: &str) -> bool {
    let base = package
        .strip_suffix('*')
        .unwrap_or(package)
        .trim_end_matches('.');
    // Why: an empty base would match every class and hide all frames.
    if base.is_empty() {
        return false;
    }
    match class.strip_prefix(base) {
        Some(rest) => rest.is_empty() || rest.starts_with('.'),
        None => false,
    }
}

/// True when any enabled filter covers `class`.
///
/// Disabled filters are kept in the list but never skip anything.
pub fn should_step_over(filters: &[Filter], class: &str) -> bool {
    filters
        .iter()
        .any(|filter| filter.enabled && matches(&filter.package, class))
}

/// First frame in `stack` that is not filtered, if any.
///
/// The stack is expected top-first, so the result is the next place a step can
/// stop. `None` means every frame is library code and the debugger should keep
/// running.
pub fn next_target<'a>(stack: &'a [String], filters: &[Filter]) -> Option<&'a String> {
    stack.iter().find(|class| !should_step_over(filters, class))
}

/// Check that `pattern` is a dotted package name, optionally ending in `.*`.
///
/// Validation is strict because a bad pattern silently matching too much (or
/// nothing) is worse than refusing it at edit time.
pub fn validate(pattern: &str) -> Result<(), String> {
    if pattern.is_empty() {
        return Err("filter pattern is empty".to_string());
    }
    let package = pattern.strip_suffix(".*").unwrap_or(pattern);
    if package.is_empty() {
        return Err(format!("`{pattern}` has no package name"));
    }
    if package.contains('*') {
        return Err(format!(
            "`{pattern}`: `*` is only allowed as a trailing `.*`"
        ));
    }
    for segment in package.split('.') {
        if segment.is_empty() {
            return Err(format!("`{pattern}` has an empty segment"));
        }
        if !is_identifier(segment) {
            return Err(format!(
                "`{pattern}`: `{segment}` is not a valid package segment"
            ));
        }
    }
    Ok(())
}

/// Java-style identifier: letter or `_` first, then letters, digits or `_`.
fn is_identifier(segment: &str) -> bool {
    let mut chars = segment.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// One-line count for the filter list, e.g. `2 filter(s): 1 enabled`.
pub fn summary(filters: &[Filter]) -> String {
    let enabled = filters.iter().filter(|filter| filter.enabled).count();
    format!("{} filter(s): {} enabled", filters.len(), enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(package: &str, enabled: bool) -> Filter {
        Filter {
            package: package.to_string(),
            enabled,
        }
    }

    #[test]
    fn parse_two_sorted() {
        let filters = parse("com.android.* enabled\nandroidx.* disabled\n");
        assert_eq!(
            filters,
            vec![filter("androidx.*", false), filter("com.android.*", true)]
        );
    }

    #[test]
    fn trailing_star_stripped() {
        // Both spellings mean the same package subtree.
        assert!(should_step_over(
            &[filter("com.android.*", true)],
            "com.android.internal.Foo"
        ));
        assert!(should_step_over(
            &[filter("com.android", true)],
            "com.android.internal.Foo"
        ));
    }

    #[test]
    fn dedupe_last_wins() {
        let filters = parse("com.android.* enabled\ncom.android.* disabled\n");
        assert_eq!(filters, vec![filter("com.android.*", false)]);
    }

    #[test]
    fn step_over_matching() {
        let filters = vec![filter("com.android.*", true)];
        assert!(should_step_over(
            &filters,
            "com.android.internal.os.Handler"
        ));
    }

    #[test]
    fn not_matching() {
        let filters = vec![filter("com.android.*", true)];
        assert!(!should_step_over(&filters, "com.example.fixture.Main"));
        // Whole-segment matching: a sibling package is not inside com.android.
        assert!(!should_step_over(&filters, "com.androidx.Foo"));
        // A disabled filter never skips.
        assert!(!should_step_over(
            &[filter("com.android.*", false)],
            "com.android.internal.Foo"
        ));
    }

    #[test]
    fn next_target_skips_library() {
        let stack = vec![
            "com.android.internal.Foo".to_string(),
            "com.example.fixture.Main".to_string(),
        ];
        assert_eq!(
            next_target(&stack, &[filter("com.android.*", true)]),
            Some(&stack[1])
        );
    }

    #[test]
    fn next_target_own_helper() {
        let stack = vec![
            "com.example.fixture.Main".to_string(),
            "com.example.fixture.Helper".to_string(),
        ];
        assert_eq!(
            next_target(&stack, &[filter("com.android.*", true)]),
            Some(&stack[0])
        );
    }

    #[test]
    fn all_filtered_none() {
        let stack = vec![
            "com.android.internal.Foo".to_string(),
            "com.android.widget.Bar".to_string(),
        ];
        assert_eq!(next_target(&stack, &[filter("com.android.*", true)]), None);
    }

    #[test]
    fn validate_ok() {
        assert_eq!(validate("com.android"), Ok(()));
        assert_eq!(validate("com.android.*"), Ok(()));
        assert_eq!(validate("androidx.core.widget"), Ok(()));
    }

    #[test]
    fn validate_bad_err() {
        assert!(validate("").is_err());
        assert!(validate("com..android").is_err());
        assert!(validate("com.android*").is_err());
        assert!(validate("com.1android").is_err());
        assert!(validate(".").is_err());
    }

    #[test]
    fn summary_counts_enabled() {
        let filters = vec![filter("com.android.*", true), filter("androidx.*", false)];
        assert_eq!(summary(&filters), "2 filter(s): 1 enabled");
    }

    #[test]
    fn empty() {
        assert!(parse("").is_empty());
        assert!(!should_step_over(&[], "com.android.Foo"));
        assert_eq!(next_target(&[], &[]), None);
        assert_eq!(summary(&[]), "0 filter(s): 0 enabled");
    }
}
