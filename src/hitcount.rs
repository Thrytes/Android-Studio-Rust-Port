//! Breakpoint hit-count filters.
//!
//! A hit-count filter decides when a breakpoint suspends based on how many
//! times it has been hit, so a user can stop on the third loop iteration
//! without writing an expression that the debugger has to evaluate.
//!
//! Filters are written as `count=<n>` and an optional `mode=<mode>`, for
//! example `count=5 mode=multiple`. The default is `count=1 mode=equal`.

/// One hit-count filter: how many hits to compare against and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitFilter {
    /// Hit count the mode compares against; zero never suspends.
    pub count: u32,
    /// Comparison mode: `equal`, `multiple`, `at-least` or `greater`.
    pub mode: String,
}

/// Parse `count=<n> [mode=<mode>]`.
///
/// Unknown or malformed tokens are ignored so a partially typed filter still
/// yields a usable default instead of an error. `validate` is the gate for
/// values that reached the debugger.
pub fn parse(text: &str) -> HitFilter {
    let mut filter = HitFilter {
        count: 1,
        mode: "equal".to_string(),
    };
    for token in text.split_whitespace() {
        if let Some(value) = token.strip_prefix("count=") {
            if let Ok(count) = value.parse() {
                filter.count = count;
            }
        } else if let Some(value) = token.strip_prefix("mode=") {
            filter.mode = value.to_string();
        }
    }
    filter
}

/// Whether a breakpoint hit `hits` times should suspend.
///
/// A zero count is rejected by `validate`, but this stays panic-free anyway:
/// the early return also protects the remainder in `multiple` mode.
pub fn should_suspend(filter: &HitFilter, hits: u32) -> bool {
    if filter.count == 0 {
        return false;
    }
    match filter.mode.as_str() {
        "equal" => hits == filter.count,
        "multiple" => hits > 0 && hits.is_multiple_of(filter.count),
        "at-least" => hits >= filter.count,
        "greater" => hits > filter.count,
        // An unknown mode cannot be trusted to suspend the debugger.
        _ => false,
    }
}

/// Human-readable rule, e.g. `suspend every 5 hits`.
pub fn describe(filter: &HitFilter) -> String {
    match filter.mode.as_str() {
        "multiple" => format!("suspend every {} hits", filter.count),
        "at-least" => format!("suspend from hit {}", filter.count),
        "greater" => format!("suspend after hit {}", filter.count),
        _ => format!("suspend on hit {}", filter.count),
    }
}

/// Check a filter before it is handed to the debugger.
pub fn validate(filter: &HitFilter) -> Result<(), String> {
    if filter.count == 0 {
        return Err("hit count must be greater than zero".to_string());
    }
    match filter.mode.as_str() {
        "equal" | "multiple" | "at-least" | "greater" => Ok(()),
        other => Err(format!("unknown hit count mode `{other}`")),
    }
}

/// Compact label for a breakpoint list, e.g. `hit filter: every 5 (multiple)`.
pub fn summary(filter: &HitFilter) -> String {
    let action = match filter.mode.as_str() {
        "multiple" => format!("every {}", filter.count),
        "at-least" => format!("from hit {}", filter.count),
        "greater" => format!("after hit {}", filter.count),
        _ => format!("on hit {}", filter.count),
    };
    format!("hit filter: {action} ({})", filter.mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(count: u32, mode: &str) -> HitFilter {
        HitFilter {
            count,
            mode: mode.to_string(),
        }
    }

    #[test]
    fn parses_defaults() {
        assert_eq!(parse("count=3"), filter(3, "equal"));
    }

    #[test]
    fn parses_mode() {
        assert_eq!(parse("count=5 mode=multiple"), filter(5, "multiple"));
        assert_eq!(parse("mode=at-least count=2"), filter(2, "at-least"));
    }

    #[test]
    fn parses_empty_text_as_default() {
        assert_eq!(parse(""), filter(1, "equal"));
        assert_eq!(parse("   "), filter(1, "equal"));
    }

    #[test]
    fn equal_suspends_on_exact_hit() {
        let parsed = filter(3, "equal");
        assert!(!should_suspend(&parsed, 2));
        assert!(should_suspend(&parsed, 3));
        assert!(!should_suspend(&parsed, 4));
    }

    #[test]
    fn multiple_suspends_every_n() {
        let parsed = filter(5, "multiple");
        assert!(!should_suspend(&parsed, 0));
        assert!(!should_suspend(&parsed, 4));
        assert!(should_suspend(&parsed, 5));
        assert!(!should_suspend(&parsed, 6));
        assert!(should_suspend(&parsed, 10));
    }

    #[test]
    fn at_least_suspends_from_n() {
        let parsed = filter(3, "at-least");
        assert!(!should_suspend(&parsed, 2));
        assert!(should_suspend(&parsed, 3));
        assert!(should_suspend(&parsed, 9));
    }

    #[test]
    fn greater_suspends_after_n() {
        let parsed = filter(3, "greater");
        assert!(!should_suspend(&parsed, 3));
        assert!(should_suspend(&parsed, 4));
    }

    #[test]
    fn zero_count_never_suspends() {
        for mode in ["equal", "multiple", "at-least", "greater"] {
            let parsed = filter(0, mode);
            for hits in 0..4 {
                assert!(!should_suspend(&parsed, hits));
            }
        }
    }

    #[test]
    fn describes_each_mode() {
        assert_eq!(describe(&filter(3, "equal")), "suspend on hit 3");
        assert_eq!(describe(&filter(5, "multiple")), "suspend every 5 hits");
        assert_eq!(describe(&filter(3, "at-least")), "suspend from hit 3");
        assert_eq!(describe(&filter(3, "greater")), "suspend after hit 3");
    }

    #[test]
    fn validates_known_modes() {
        for mode in ["equal", "multiple", "at-least", "greater"] {
            assert_eq!(validate(&filter(1, mode)), Ok(()));
        }
    }

    #[test]
    fn rejects_zero_count() {
        assert!(validate(&filter(0, "equal")).is_err());
    }

    #[test]
    fn rejects_unknown_mode() {
        assert!(validate(&filter(1, "sometimes")).is_err());
    }

    #[test]
    fn summarises_filter() {
        assert_eq!(
            summary(&filter(5, "multiple")),
            "hit filter: every 5 (multiple)"
        );
        assert_eq!(summary(&filter(3, "equal")), "hit filter: on hit 3 (equal)");
        assert_eq!(
            summary(&filter(3, "at-least")),
            "hit filter: from hit 3 (at-least)"
        );
        assert_eq!(
            summary(&filter(3, "greater")),
            "hit filter: after hit 3 (greater)"
        );
    }
}
