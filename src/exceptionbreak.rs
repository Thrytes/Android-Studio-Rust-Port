//! Exception breakpoints for the debugger.
//!
//! A breakpoint is a class pattern plus a suspend policy. The policy decides
//! whether the debugger stops when the exception is caught by user code, when
//! it escapes uncaught, or both. Patterns follow the shape JVM developers
//! already know: an exact class, a package prefix, a simple name, or `*` for
//! everything.

/// One exception breakpoint: what class to match and when to suspend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExceptionRule {
    pub class: String,
    pub policy: String,
}

/// Policies a rule may carry. Order matches the order shown in the UI.
const POLICIES: [&str; 3] = ["caught", "uncaught", "both"];

/// Parse a rules file, one breakpoint per line.
///
/// Blank lines and `#` comments are skipped, as are lines whose policy is not
/// one of [`POLICIES`] or whose class is missing or contains whitespace. One
/// bad line must not discard the rest of the file.
pub fn parse_rules(text: &str) -> Vec<ExceptionRule> {
    text.lines().filter_map(parse_rule_line).collect()
}

fn parse_rule_line(line: &str) -> Option<ExceptionRule> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let mut words = line.split_whitespace();
    let policy = words.next()?;
    let class = words.next()?;
    // A third word means the class itself contains whitespace, which can
    // never match a real class name; drop the line rather than keep garbage.
    if words.next().is_some() || !is_known_policy(policy) {
        return None;
    }
    Some(ExceptionRule {
        class: class.to_string(),
        policy: policy.to_string(),
    })
}

/// Check a rule before it is handed to the debugger.
pub fn validate(rule: &ExceptionRule) -> Result<(), String> {
    if !is_known_policy(&rule.policy) {
        return Err(format!(
            "unknown suspend policy `{}` (expected caught, uncaught or both)",
            rule.policy
        ));
    }
    if rule.class.is_empty() {
        return Err("exception class is empty".to_string());
    }
    if rule.class.chars().any(char::is_whitespace) {
        return Err(format!(
            "exception class `{}` contains whitespace",
            rule.class
        ));
    }
    Ok(())
}

/// Whether `pattern` selects `exception_class`.
///
/// `*` selects everything. Otherwise a pattern matches when it is the class
/// itself or a segment-boundary prefix of it, or when both simple names agree.
pub fn class_matches(pattern: &str, exception_class: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    prefix_matches(pattern, exception_class) || simple_name(pattern) == simple_name(exception_class)
}

/// True when `class` equals `pattern` or continues it at a segment boundary.
///
/// `java.lang.Exception` must match `java.lang.Exception$Inner` but not
/// `java.lang.ExceptionGroup`: the next character has to start a new segment.
fn prefix_matches(pattern: &str, class: &str) -> bool {
    match class.strip_prefix(pattern) {
        Some(rest) => rest.is_empty() || rest.starts_with('.') || rest.starts_with('$'),
        None => false,
    }
}

/// Last component of a binary class name: `a.b.Outer$Inner` -> `Inner`.
fn simple_name(class: &str) -> &str {
    class.rsplit(['.', '$']).next().unwrap_or(class)
}

/// Which suspend events a rule asks for, as `(caught, uncaught)`.
///
/// An unknown policy requests nothing, so a hand-built invalid rule stays
/// inert instead of stopping on every exception.
pub fn caught_flags(rule: &ExceptionRule) -> (bool, bool) {
    match rule.policy.as_str() {
        "caught" => (true, false),
        "uncaught" => (false, true),
        "both" => (true, true),
        _ => (false, false),
    }
}

/// `JDWP.EventKind.EXCEPTION`.
const EVENT_EXCEPTION: u8 = 4;

/// `JDWP.SuspendPolicy.ALL`: suspend every thread when the rule matches.
const SUSPEND_ALL: u8 = 2;

/// `JDWP.ModifierKind.CLASS_MATCH`.
const MODIFIER_CLASS_MATCH: u8 = 5;

/// `EventRequest.Set` payload for one exception breakpoint.
///
/// Layout: event kind (u1), suspend policy (u1), caught (u1), uncaught (u1),
/// modifier count (u4) and one class-match modifier (kind u1, pattern as a
/// JDWP string). The bytes are command data only; packet framing belongs to
/// the transport. An invalid rule is rejected before any byte is produced.
pub fn event_request(rule: &ExceptionRule) -> Result<Vec<u8>, String> {
    validate(rule)?;
    let (caught, uncaught) = caught_flags(rule);
    let mut data = Vec::with_capacity(13 + rule.class.len());
    data.push(EVENT_EXCEPTION);
    data.push(SUSPEND_ALL);
    data.push(u8::from(caught));
    data.push(u8::from(uncaught));
    data.extend_from_slice(&1u32.to_be_bytes()); // one modifier
    data.push(MODIFIER_CLASS_MATCH);
    data.extend_from_slice(&(rule.class.len() as u32).to_be_bytes());
    data.extend_from_slice(rule.class.as_bytes());
    Ok(data)
}

/// First rule that matches `exception_class` and suspends on this event.
///
/// `caught` says whether the exception was caught by user code. Rules are
/// checked in order, so the list order is the priority.
pub fn suspend<'a>(
    rules: &'a [ExceptionRule],
    exception_class: &str,
    caught: bool,
) -> Option<&'a ExceptionRule> {
    rules.iter().find(|rule| {
        if !class_matches(&rule.class, exception_class) {
            return false;
        }
        let (on_caught, on_uncaught) = caught_flags(rule);
        if caught {
            on_caught
        } else {
            on_uncaught
        }
    })
}

/// One-line description for the breakpoints list.
pub fn summary(rules: &[ExceptionRule]) -> String {
    if rules.is_empty() {
        return "0 exception breakpoint(s)".to_string();
    }
    let listed = rules
        .iter()
        .map(|rule| format!("{} [{}]", rule.class, rule.policy))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} exception breakpoint(s): {}", rules.len(), listed)
}

fn is_known_policy(policy: &str) -> bool {
    POLICIES.contains(&policy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(class: &str, policy: &str) -> ExceptionRule {
        ExceptionRule {
            class: class.to_string(),
            policy: policy.to_string(),
        }
    }

    #[test]
    fn parses_two_rules() {
        let rules =
            parse_rules("uncaught java.lang.IllegalStateException\ncaught RuntimeException\n");
        assert_eq!(
            rules,
            vec![
                rule("java.lang.IllegalStateException", "uncaught"),
                rule("RuntimeException", "caught"),
            ]
        );
    }

    #[test]
    fn skips_invalid_policy() {
        let rules = parse_rules("sometimes java.lang.Error\nboth *\n");
        assert_eq!(rules, vec![rule("*", "both")]);
    }

    #[test]
    fn skips_comments() {
        let rules = parse_rules("# suspend on everything\n\nboth *\n");
        assert_eq!(rules, vec![rule("*", "both")]);
    }

    #[test]
    fn validates_good_rule() {
        assert_eq!(validate(&rule("java.lang.Exception", "both")), Ok(()));
    }

    #[test]
    fn rejects_bad_rules() {
        assert!(validate(&rule("java.lang.Exception", "always")).is_err());
        assert!(validate(&rule("", "caught")).is_err());
        assert!(validate(&rule("java.lang. Exception", "caught")).is_err());
    }

    #[test]
    fn matches_exact_class() {
        assert!(class_matches("java.lang.Exception", "java.lang.Exception"));
    }

    #[test]
    fn matches_inner_class() {
        assert!(class_matches(
            "java.lang.Exception",
            "java.lang.Exception$Inner"
        ));
    }

    #[test]
    fn rejects_longer_class_name() {
        assert!(!class_matches(
            "java.lang.Exception",
            "java.lang.ExceptionGroup"
        ));
    }

    #[test]
    fn matches_simple_name() {
        assert!(class_matches(
            "RuntimeException",
            "java.lang.RuntimeException"
        ));
        assert!(class_matches(
            "java.lang.RuntimeException",
            "com.example.RuntimeException"
        ));
    }

    #[test]
    fn wildcard_matches_everything() {
        assert!(class_matches("*", "java.lang.Exception"));
        assert!(class_matches("*", "com.example.Custom$Nested"));
    }

    #[test]
    fn flags_for_each_policy() {
        assert_eq!(caught_flags(&rule("*", "caught")), (true, false));
        assert_eq!(caught_flags(&rule("*", "uncaught")), (false, true));
        assert_eq!(caught_flags(&rule("*", "both")), (true, true));
    }

    #[test]
    fn suspends_on_caught() {
        let rules = vec![
            rule("java.lang.Exception", "uncaught"),
            rule("java.lang.Exception", "caught"),
        ];
        let hit = suspend(&rules, "java.lang.Exception", true).unwrap();
        assert_eq!(hit.policy, "caught");
    }

    #[test]
    fn suspends_on_uncaught() {
        let rules = vec![rule("java.lang.Exception", "uncaught")];
        let hit = suspend(&rules, "java.lang.Exception", false).unwrap();
        assert_eq!(hit.policy, "uncaught");
    }

    #[test]
    fn suspends_on_none() {
        let rules = vec![rule("java.lang.Exception", "caught")];
        assert!(suspend(&rules, "java.lang.Exception", false).is_none());
        assert!(suspend(&rules, "java.io.IOException", true).is_none());
    }

    #[test]
    fn event_request_encodes_caught_policy() {
        let data = event_request(&rule("java.lang.Exception", "caught")).unwrap();
        let mut expected = vec![4, 2, 1, 0];
        expected.extend_from_slice(&1u32.to_be_bytes());
        expected.push(5);
        expected.extend_from_slice(&19u32.to_be_bytes());
        expected.extend_from_slice(b"java.lang.Exception");
        assert_eq!(data, expected);
    }

    #[test]
    fn event_request_flags_follow_the_policy() {
        assert_eq!(&event_request(&rule("E", "caught")).unwrap()[2..4], &[1, 0]);
        assert_eq!(
            &event_request(&rule("E", "uncaught")).unwrap()[2..4],
            &[0, 1]
        );
        assert_eq!(&event_request(&rule("E", "both")).unwrap()[2..4], &[1, 1]);
    }

    #[test]
    fn event_request_encodes_the_class_pattern() {
        let data = event_request(&rule("*", "both")).unwrap();
        assert_eq!(data, vec![4, 2, 1, 1, 0, 0, 0, 1, 5, 0, 0, 0, 1, b'*']);
    }

    #[test]
    fn event_request_rejects_an_invalid_rule() {
        assert!(event_request(&rule("", "caught")).is_err());
        assert!(event_request(&rule("A B", "caught")).is_err());
        assert!(event_request(&rule("E", "sometimes")).is_err());
    }

    #[test]
    fn summary_lists_rules() {
        let rules = vec![
            rule("java.lang.Exception", "both"),
            rule("RuntimeException", "uncaught"),
        ];
        assert_eq!(
            summary(&rules),
            "2 exception breakpoint(s): java.lang.Exception [both], RuntimeException [uncaught]"
        );
        assert_eq!(summary(&[]), "0 exception breakpoint(s)");
    }
}
