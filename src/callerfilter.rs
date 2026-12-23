//! Caller-filtered breakpoints.
//!
//! A common helper is called from many places, so a plain breakpoint in it
//! stops far too often. A caller filter narrows the stop to entries from
//! selected caller classes: the helper still breaks, but only when one of the
//! frames that called it starts with a listed class.
//!
//! Stacks are ordered innermost first, like a JVM stack trace: `stack[0]` is
//! the frame where execution currently is, and its callers follow.

/// Parse caller class names, one per line.
///
/// Blank lines are skipped, surrounding whitespace is trimmed, and duplicates
/// are removed so the filter list is stable and sorted.
pub fn parse(text: &str) -> Vec<String> {
    let mut names: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Decide whether the debugger should stop in the helper.
///
/// True when any frame after the innermost one starts with a caller class.
/// Why: the innermost frame is the helper itself, and matching it would make
/// every entry stop regardless of who called in.
pub fn should_stop(callers: &[String], stack: &[String]) -> bool {
    stack.iter().skip(1).any(|frame| {
        callers
            .iter()
            .any(|caller| frame.starts_with(caller.as_str()))
    })
}

/// Index of the first frame containing `helper`, or `None` when absent.
///
/// Matching is by substring because frames usually read
/// `com.app.Helper.run(Helper.kt:12)` rather than being a bare class name.
pub fn helper_frame(stack: &[String], helper: &str) -> Option<usize> {
    stack.iter().position(|frame| frame.contains(helper))
}

/// Request text for the debugger, e.g.
/// `breakpoint caller-filter com.app.Helper from com.app.Main, com.app.Service`.
pub fn request(helper: &str, callers: &[String]) -> String {
    format!(
        "breakpoint caller-filter {} from {}",
        helper,
        callers.join(", ")
    )
}

/// One-line count for the breakpoints list, e.g.
/// `2 caller filter(s): com.app.Main, com.app.Service`.
pub fn summary(callers: &[String]) -> String {
    // Why: with no callers there is no list to show, so the dangling colon
    // after the count is omitted.
    if callers.is_empty() {
        return "0 caller filter(s)".to_string();
    }
    format!("{} caller filter(s): {}", callers.len(), callers.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_two_sorted() {
        let text = "com.app.Service\n  com.app.Main  \n\ncom.app.Service\n";
        assert_eq!(parse(text), names(&["com.app.Main", "com.app.Service"]));
    }

    #[test]
    fn stops_when_caller_matches() {
        let callers = names(&["com.app.Main"]);
        let stack = names(&[
            "com.app.Helper.run(Helper.kt:12)",
            "com.app.Main.load(Main.kt:40)",
            "com.app.Service.start(Service.kt:8)",
        ]);
        assert!(should_stop(&callers, &stack));
    }

    #[test]
    fn stops_ignores_innermost() {
        // The helper frame itself starts with the caller class, but it is the
        // innermost frame, not a caller, so it must not trigger a stop.
        let callers = names(&["com.app.Helper"]);
        let stack = names(&[
            "com.app.Helper.run(Helper.kt:12)",
            "com.app.Other.call(Other.kt:3)",
        ]);
        assert!(!should_stop(&callers, &stack));
    }

    #[test]
    fn stops_without_match() {
        let callers = names(&["com.app.Main"]);
        let stack = names(&[
            "com.app.Helper.run(Helper.kt:12)",
            "com.app.Service.start(Service.kt:8)",
        ]);
        assert!(!should_stop(&callers, &stack));
    }

    #[test]
    fn finds_helper_frame() {
        let stack = names(&[
            "com.app.Main.load(Main.kt:40)",
            "com.app.Helper.run(Helper.kt:12)",
            "com.app.Helper.run(Helper.kt:12)",
        ]);
        assert_eq!(helper_frame(&stack, "Helper"), Some(1));
    }

    #[test]
    fn helper_frame_missing() {
        let stack = names(&["com.app.Main.load(Main.kt:40)"]);
        assert_eq!(helper_frame(&stack, "Helper"), None);
    }

    #[test]
    fn requests_caller_filter() {
        let callers = names(&["com.app.Main", "com.app.Service"]);
        assert_eq!(
            request("com.app.Helper", &callers),
            "breakpoint caller-filter com.app.Helper from com.app.Main, com.app.Service"
        );
    }

    #[test]
    fn summarises_callers() {
        let callers = names(&["com.app.Main", "com.app.Service"]);
        assert_eq!(
            summary(&callers),
            "2 caller filter(s): com.app.Main, com.app.Service"
        );
    }

    #[test]
    fn empty_inputs() {
        assert_eq!(parse(""), Vec::<String>::new());
        assert!(!should_stop(&[], &[]));
        assert_eq!(helper_frame(&[], "Helper"), None);
        assert_eq!(
            request("com.app.Helper", &[]),
            "breakpoint caller-filter com.app.Helper from "
        );
        assert_eq!(summary(&[]), "0 caller filter(s)");
    }
}
