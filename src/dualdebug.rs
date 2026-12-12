//! Java/native dual debugging for one app process.
//!
//! An Android app runs managed Java code and native code in the same process,
//! so the IDE can attach two debugger sessions at once: a Java (JDWP) session
//! and a native (lldb/gdb) session. When execution crosses a JNI boundary a
//! stop belongs to one side, and the other side must be resumed, switched to
//! or left attached. These helpers parse the configured ports, decide what a
//! stop means, and summarise the attached sessions.

/// Which debugger session a frame belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    Java,
    Native,
}

/// One attached debugger session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionState {
    pub kind: SessionKind,
    pub port: u16,
    pub suspended: bool,
}

/// Parse session lines such as `java 5005 suspended` and `native 5039 running`.
///
/// A repeated kind replaces the earlier entry: re-attaching a debugger moves it
/// to a new port and only the latest attachment is live. The first position is
/// kept so the listing stays in the order the user configured it.
pub fn parse_ports(text: &str) -> Vec<SessionState> {
    let mut sessions: Vec<SessionState> = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(kind) = fields.next().and_then(parse_kind) else {
            continue;
        };
        let Some(port) = fields.next().and_then(|port| port.parse::<u16>().ok()) else {
            continue;
        };
        // Only the two states the debugger reports are meaningful; anything
        // else is a malformed line and is skipped rather than guessed at.
        let suspended = match fields.next() {
            Some("suspended") => true,
            Some("running") => false,
            _ => continue,
        };
        let state = SessionState {
            kind,
            port,
            suspended,
        };
        match sessions.iter_mut().find(|session| session.kind == kind) {
            Some(existing) => *existing = state,
            None => sessions.push(state),
        }
    }
    sessions
}

/// What to do with the sessions when `frame_kind` stops in `current`.
///
/// A stop on the same debugger is resumed; a stop on the other side switches
/// debuggers. A JNI frame is the transition itself, so it always switches: the
/// stop may belong to either side and only the other debugger can continue it.
pub fn handle_break(current: SessionKind, frame_kind: &str) -> &'static str {
    match frame_kind {
        "jni" => "switch",
        "java" if current == SessionKind::Java => "resume",
        "native" if current == SessionKind::Native => "resume",
        "java" | "native" => "switch",
        // An unknown frame cannot be trusted to belong to the current session.
        _ => "switch",
    }
}

/// Commands for the debugger console, sorted by session kind.
///
/// Suspended sessions are resumed; running ones are kept attached so that a
/// JNI switch does not accidentally detach the debugger on the other side.
pub fn resume_plan(sessions: &[SessionState]) -> Vec<String> {
    let mut plan: Vec<(SessionKind, String)> = sessions
        .iter()
        .map(|session| {
            let name = kind_name(session.kind);
            let command = if session.suspended {
                format!("resume {name}")
            } else {
                format!("keep {name} attached")
            };
            (session.kind, command)
        })
        .collect();
    plan.sort_by_key(|(kind, _)| kind_name(*kind));
    plan.into_iter().map(|(_, command)| command).collect()
}

/// True when the attachment set is sane.
///
/// Ports must be distinct (two debuggers cannot share one socket) and each
/// kind may appear at most once (a second entry would be a stale attachment).
pub fn consistent(sessions: &[SessionState]) -> bool {
    for (index, session) in sessions.iter().enumerate() {
        let earlier = &sessions[..index];
        if earlier.iter().any(|other| other.port == session.port) {
            return false;
        }
        if earlier.iter().any(|other| other.kind == session.kind) {
            return false;
        }
    }
    true
}

/// One-line listing, e.g.
/// `2 session(s): java@5005 (suspended), native@5039 (running)`.
pub fn summary(sessions: &[SessionState]) -> String {
    if sessions.is_empty() {
        return "0 session(s)".to_string();
    }
    let listed = sessions
        .iter()
        .map(|session| {
            let state = if session.suspended {
                "suspended"
            } else {
                "running"
            };
            format!("{}@{} ({})", kind_name(session.kind), session.port, state)
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} session(s): {listed}", sessions.len())
}

fn kind_name(kind: SessionKind) -> &'static str {
    match kind {
        SessionKind::Java => "java",
        SessionKind::Native => "native",
    }
}

fn parse_kind(text: &str) -> Option<SessionKind> {
    match text {
        "java" => Some(SessionKind::Java),
        "native" => Some(SessionKind::Native),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(kind: SessionKind, port: u16, suspended: bool) -> SessionState {
        SessionState {
            kind,
            port,
            suspended,
        }
    }

    #[test]
    fn parses_two_lines() {
        let sessions = parse_ports("java 5005 suspended\nnative 5039 running\n");
        assert_eq!(
            sessions,
            vec![
                session(SessionKind::Java, 5005, true),
                session(SessionKind::Native, 5039, false),
            ]
        );
    }

    #[test]
    fn parse_dedupes_by_kind_keeping_the_last() {
        let sessions =
            parse_ports("java 5005 suspended\nnative 5039 running\njava 5006 running\n");
        assert_eq!(sessions.len(), 2);
        // First position is kept, but the later line wins.
        assert_eq!(sessions[0], session(SessionKind::Java, 5006, false));
        assert_eq!(sessions[1], session(SessionKind::Native, 5039, false));
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let sessions = parse_ports("java 5005 suspended\nnonsense\nnative not-a-port running\n");
        assert_eq!(sessions, vec![session(SessionKind::Java, 5005, true)]);
    }

    #[test]
    fn break_on_same_kind_resumes() {
        assert_eq!(handle_break(SessionKind::Java, "java"), "resume");
        assert_eq!(handle_break(SessionKind::Native, "native"), "resume");
    }

    #[test]
    fn break_on_other_kind_switches() {
        assert_eq!(handle_break(SessionKind::Java, "native"), "switch");
        assert_eq!(handle_break(SessionKind::Native, "java"), "switch");
    }

    #[test]
    fn break_on_jni_switches() {
        assert_eq!(handle_break(SessionKind::Java, "jni"), "switch");
        assert_eq!(handle_break(SessionKind::Native, "jni"), "switch");
    }

    #[test]
    fn resume_plan_mixed_is_sorted_by_kind() {
        let sessions = vec![
            session(SessionKind::Native, 5039, false),
            session(SessionKind::Java, 5005, true),
        ];
        assert_eq!(
            resume_plan(&sessions),
            vec!["resume java".to_string(), "keep native attached".to_string()]
        );
    }

    #[test]
    fn consistent_accepts_one_session_per_kind() {
        assert!(consistent(&[
            session(SessionKind::Java, 5005, true),
            session(SessionKind::Native, 5039, false),
        ]));
    }

    #[test]
    fn consistent_rejects_duplicate_ports() {
        assert!(!consistent(&[
            session(SessionKind::Java, 5005, true),
            session(SessionKind::Native, 5005, false),
        ]));
    }

    #[test]
    fn consistent_rejects_duplicate_kinds() {
        assert!(!consistent(&[
            session(SessionKind::Java, 5005, true),
            session(SessionKind::Java, 5006, false),
        ]));
    }

    #[test]
    fn summary_lists_sessions_in_order() {
        let sessions = vec![
            session(SessionKind::Java, 5005, true),
            session(SessionKind::Native, 5039, false),
        ];
        assert_eq!(
            summary(&sessions),
            "2 session(s): java@5005 (suspended), native@5039 (running)"
        );
    }

    #[test]
    fn empty_input() {
        assert!(parse_ports("").is_empty());
        assert!(consistent(&[]));
        assert!(resume_plan(&[]).is_empty());
        assert_eq!(summary(&[]), "0 session(s)");
    }
}
