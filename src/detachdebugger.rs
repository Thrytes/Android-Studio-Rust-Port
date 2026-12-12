//! Detach debugger: release the debugging session and resume a suspended app.
//!
//! Detaching must never leave the app frozen. A thread suspended by the
//! debugger is resumed before the session is disposed, and the steps are sent
//! in that order: disposing first would drop the channel needed to resume.

/// Debug session state as shown by the debugger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub attached: bool,
    pub suspended: bool,
    pub thread: Option<u64>,
}

/// Parse a session line such as `attached, suspended at thread 12`,
/// `attached, running` or `detached`.
///
/// Anything unrecognised falls back to the detached/running default, which is
/// the safe state: no resume step is planned for an app that is not suspended.
pub fn parse_state(text: &str) -> Session {
    let lower = text.to_ascii_lowercase();
    let mut session = Session {
        attached: false,
        suspended: false,
        thread: None,
    };
    // "detached" wins over the "attached" substring it could otherwise match.
    if lower.contains("detached") || !lower.contains("attached") {
        return session;
    }
    session.attached = true;
    if lower.contains("suspended") {
        session.suspended = true;
        session.thread = thread_after(&lower);
    }
    session
}

/// Thread id that follows the word `thread`, e.g. `thread 12` -> `Some(12)`.
fn thread_after(text: &str) -> Option<u64> {
    let mut words = text.split_whitespace();
    while let Some(word) = words.next() {
        if word.trim_matches(|c: char| !c.is_ascii_alphabetic()) == "thread" {
            let value = words.next()?;
            return value
                .trim_matches(|c: char| !c.is_ascii_digit())
                .parse()
                .ok();
        }
    }
    None
}

/// True when there is no session left to release.
pub fn already_detached(session: &Session) -> bool {
    !session.attached
}

/// Ordered JDWP-style steps for detaching.
///
/// A suspended thread must be resumed first; Dispose alone can leave the VM
/// suspended. An already detached session needs no steps at all.
pub fn plan(session: &Session) -> Vec<String> {
    if already_detached(session) {
        return Vec::new();
    }
    let mut steps = Vec::new();
    if session.suspended {
        steps.push("VirtualMachine Resume".to_string());
    }
    steps.push("VirtualMachine Dispose".to_string());
    steps
}

/// One-line outcome of detaching, for the debug console.
pub fn detach_summary(session: &Session) -> String {
    if already_detached(session) {
        return "not attached".to_string();
    }
    if session.suspended {
        "detached (app resumed)".to_string()
    } else {
        "detached (app was running)".to_string()
    }
}

/// Guard for the detach action: there is nothing to detach when not attached.
pub fn can_detach(session: &Session) -> Result<(), String> {
    if session.attached {
        Ok(())
    } else {
        Err("the debugger is not attached".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_suspended() {
        let session = parse_state("attached, suspended at thread 12");
        assert_eq!(
            session,
            Session {
                attached: true,
                suspended: true,
                thread: Some(12),
            }
        );
    }

    #[test]
    fn parses_running() {
        let session = parse_state("attached, running");
        assert_eq!(
            session,
            Session {
                attached: true,
                suspended: false,
                thread: None,
            }
        );
    }

    #[test]
    fn parses_detached() {
        let session = parse_state("detached");
        assert_eq!(
            session,
            Session {
                attached: false,
                suspended: false,
                thread: None,
            }
        );
    }

    fn suspended() -> Session {
        Session {
            attached: true,
            suspended: true,
            thread: Some(12),
        }
    }

    fn running() -> Session {
        Session {
            attached: true,
            suspended: false,
            thread: None,
        }
    }

    fn detached() -> Session {
        Session {
            attached: false,
            suspended: false,
            thread: None,
        }
    }

    #[test]
    fn plan_resumes_then_disposes() {
        assert_eq!(
            plan(&suspended()),
            vec![
                "VirtualMachine Resume".to_string(),
                "VirtualMachine Dispose".to_string(),
            ]
        );
    }

    #[test]
    fn plan_running_disposes_only() {
        assert_eq!(plan(&running()), vec!["VirtualMachine Dispose".to_string()]);
    }

    #[test]
    fn plan_detached_is_empty() {
        assert!(plan(&detached()).is_empty());
    }

    #[test]
    fn already_detached_matches_attachment() {
        assert!(already_detached(&detached()));
        assert!(!already_detached(&running()));
        assert!(!already_detached(&suspended()));
    }

    #[test]
    fn summary_variants() {
        assert_eq!(detach_summary(&suspended()), "detached (app resumed)");
        assert_eq!(detach_summary(&running()), "detached (app was running)");
        assert_eq!(detach_summary(&detached()), "not attached");
    }

    #[test]
    fn can_detach_when_attached() {
        assert_eq!(can_detach(&running()), Ok(()));
        assert_eq!(can_detach(&suspended()), Ok(()));
    }

    #[test]
    fn cannot_detach_when_detached() {
        assert_eq!(
            can_detach(&detached()),
            Err("the debugger is not attached".to_string())
        );
    }
}
