//! Watchpoints for the debugger.
//!
//! A watchpoint suspends execution when a chosen field is read or written.
//! The field is a dotted name such as `com.app.Model.count`, kept exactly as
//! the user typed it: the debugger evaluates that string against the running
//! VM, so normalising it here would break the match.

/// One watchpoint: which field to watch and which events suspend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watchpoint {
    pub field: String,
    pub access: bool,
    pub modification: bool,
}

/// Parse a `watch` command.
///
/// `watch com.app.Model.count` watches both events; an `access`, `modify` or
/// `modification` word between `watch` and the field narrows it to one.
/// Returns `None` for anything else, including a missing field or extra
/// trailing words, so a typo cannot silently watch the wrong thing.
pub fn parse(text: &str) -> Option<Watchpoint> {
    let text = text.trim();
    let rest = text.strip_prefix("watch")?;
    // `watchfoo` is not a watch command.
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let mut words = rest.split_whitespace();
    let first = words.next()?;
    let (access, modification, field) = match first {
        "access" => (true, false, words.next()?),
        "modify" | "modification" => (false, true, words.next()?),
        _ => (true, true, first),
    };
    // A second field word means the name contains whitespace, which no real
    // field does; reject instead of keeping half of it.
    if words.next().is_some() {
        return None;
    }
    Some(Watchpoint {
        field: field.to_string(),
        access,
        modification,
    })
}

/// Check a watchpoint before it is handed to the debugger.
pub fn validate(watchpoint: &Watchpoint) -> Result<(), String> {
    if !watchpoint.field.contains('.') {
        return Err(format!(
            "field `{}` is not a dotted name",
            watchpoint.field
        ));
    }
    if watchpoint.field.chars().any(char::is_whitespace) {
        return Err(format!(
            "field `{}` contains whitespace",
            watchpoint.field
        ));
    }
    // A watchpoint with no mode would never suspend; that is always a bug.
    if !watchpoint.access && !watchpoint.modification {
        return Err("watchpoint needs access or modification".to_string());
    }
    Ok(())
}

/// Request arguments for the debugger protocol.
pub fn request_args(watchpoint: &Watchpoint) -> Vec<String> {
    vec![
        "field".to_string(),
        watchpoint.field.clone(),
        "access".to_string(),
        watchpoint.access.to_string(),
        "modification".to_string(),
        watchpoint.modification.to_string(),
    ]
}

/// Whether an event on `field` should suspend.
///
/// `modified` is true for a write and false for a read; the watchpoint's mode
/// for that event decides. Field names must match exactly.
pub fn matches(watchpoint: &Watchpoint, field: &str, modified: bool) -> bool {
    watchpoint.field == field
        && if modified {
            watchpoint.modification
        } else {
            watchpoint.access
        }
}

/// One-line description for the watchpoints list.
pub fn summary(watchpoint: &Watchpoint) -> String {
    let mode = match (watchpoint.access, watchpoint.modification) {
        (true, true) => "access+modify",
        (true, false) => "access",
        (false, true) => "modify",
        (false, false) => "none",
    };
    format!("{} [{}]", watchpoint.field, mode)
}

/// Flip the access mode, keeping at least one mode enabled.
pub fn toggle_access(watchpoint: &Watchpoint) -> Watchpoint {
    let mut toggled = watchpoint.clone();
    toggled.access = !toggled.access;
    // Turning off the last mode would make the watchpoint inert; fall back to
    // the other mode instead.
    if !toggled.access && !toggled.modification {
        toggled.modification = true;
    }
    toggled
}

/// Flip the modification mode, keeping at least one mode enabled.
pub fn toggle_modification(watchpoint: &Watchpoint) -> Watchpoint {
    let mut toggled = watchpoint.clone();
    toggled.modification = !toggled.modification;
    if !toggled.modification && !toggled.access {
        toggled.access = true;
    }
    toggled
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watchpoint(field: &str, access: bool, modification: bool) -> Watchpoint {
        Watchpoint {
            field: field.to_string(),
            access,
            modification,
        }
    }

    #[test]
    fn parses_default_as_both_modes() {
        assert_eq!(
            parse("watch com.app.Model.count"),
            Some(watchpoint("com.app.Model.count", true, true))
        );
    }

    #[test]
    fn parses_access_only() {
        assert_eq!(
            parse("watch access com.app.Model.count"),
            Some(watchpoint("com.app.Model.count", true, false))
        );
    }

    #[test]
    fn parses_modify_and_modification() {
        let expected = Some(watchpoint("com.app.Model.count", false, true));
        assert_eq!(parse("watch modify com.app.Model.count"), expected);
        assert_eq!(parse("watch modification com.app.Model.count"), expected);
    }

    #[test]
    fn keeps_field_as_written() {
        let parsed = parse("  watch   access   com.app.Model.count  ").unwrap();
        assert_eq!(parsed.field, "com.app.Model.count");
    }

    #[test]
    fn rejects_malformed_commands() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("watch"), None);
        assert_eq!(parse("watch access"), None);
        assert_eq!(parse("watch foo.bar baz.qux"), None);
        assert_eq!(parse("watchfoo com.app.Model.count"), None);
        assert_eq!(parse("break com.app.Model.count"), None);
    }

    #[test]
    fn validates_good_watchpoint() {
        assert_eq!(
            validate(&watchpoint("com.app.Model.count", true, false)),
            Ok(())
        );
    }

    #[test]
    fn rejects_field_without_dot() {
        assert!(validate(&watchpoint("count", true, true)).is_err());
    }

    #[test]
    fn rejects_watchpoint_without_mode() {
        assert!(validate(&watchpoint("com.app.Model.count", false, false)).is_err());
    }

    #[test]
    fn rejects_field_with_whitespace() {
        assert!(validate(&watchpoint("com.app Model.count", true, true)).is_err());
    }

    #[test]
    fn builds_request_args() {
        assert_eq!(
            request_args(&watchpoint("com.app.Model.count", true, false)),
            vec![
                "field",
                "com.app.Model.count",
                "access",
                "true",
                "modification",
                "false",
            ]
        );
    }

    #[test]
    fn matches_access_event() {
        let access = watchpoint("com.app.Model.count", true, false);
        assert!(matches(&access, "com.app.Model.count", false));
        assert!(!matches(&access, "com.app.Model.count", true));
        assert!(!matches(&access, "com.app.Model.other", false));
    }

    #[test]
    fn matches_modification_event() {
        let modify = watchpoint("com.app.Model.count", false, true);
        assert!(matches(&modify, "com.app.Model.count", true));
        assert!(!matches(&modify, "com.app.Model.count", false));
        assert!(!matches(&modify, "com.app.Model.other", true));
    }

    #[test]
    fn summarises_modes() {
        assert_eq!(
            summary(&watchpoint("com.app.Model.count", true, true)),
            "com.app.Model.count [access+modify]"
        );
        assert_eq!(
            summary(&watchpoint("com.app.Model.count", true, false)),
            "com.app.Model.count [access]"
        );
        assert_eq!(
            summary(&watchpoint("com.app.Model.count", false, true)),
            "com.app.Model.count [modify]"
        );
    }

    #[test]
    fn toggles_keep_one_mode() {
        let both = watchpoint("com.app.Model.count", true, true);
        let access_only = toggle_modification(&both);
        assert_eq!(access_only, watchpoint("com.app.Model.count", true, false));

        let modify_only = toggle_access(&both);
        assert_eq!(modify_only, watchpoint("com.app.Model.count", false, true));

        // Flipping the only remaining mode falls back to the other one.
        let still_modify = toggle_access(&access_only);
        assert_eq!(still_modify, watchpoint("com.app.Model.count", false, true));
        let still_access = toggle_modification(&modify_only);
        assert_eq!(still_access, watchpoint("com.app.Model.count", true, false));
    }
}
