//! Persistent debugger session model.
//!
//! A [`Session`] tracks one attached debug target across suspend/resume
//! cycles and reconnects. The target's VM identity is kept for the life of the
//! session so [`identity_check`] can prove a later debugger request still
//! talks to the same VM instead of a restarted process that reused the name.

/// Maximum number of events a session keeps.
const MAX_EVENTS: usize = 100;

/// Lifecycle state of a debugger session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Attaching,
    Suspended,
    Running,
    Disconnected,
}

/// One attached debug target and the events seen so far.
pub struct Session {
    state: State,
    process: String,
    vm_identity: Option<String>,
    events: Vec<String>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    /// A fresh session with no target.
    pub fn new() -> Session {
        Session {
            state: State::Idle,
            process: String::new(),
            vm_identity: None,
            events: Vec::new(),
        }
    }

    /// Attach to `process` on the VM identified by `vm_identity`.
    ///
    /// Only an idle session may attach: reusing an attached session would
    /// silently drop the identity that [`identity_check`] relies on.
    pub fn attach(&mut self, process: &str, vm_identity: &str) -> Result<(), String> {
        if self.state != State::Idle {
            return Err(format!("cannot attach from {}", label(self.state)));
        }
        if process.is_empty() {
            return Err("process name is empty".to_string());
        }

        self.process = process.to_string();
        self.vm_identity = Some(vm_identity.to_string());
        // The handshake is synchronous here, so the session is running by the
        // time attach returns; State::Attaching stays available for an
        // asynchronous attach driver.
        self.state = State::Running;
        self.record(format!("attached {process} ({vm_identity})"));
        Ok(())
    }

    /// Current lifecycle state.
    pub fn state(&self) -> State {
        self.state
    }

    /// VM identity of the attached target, if any.
    pub fn vm_identity(&self) -> Option<&str> {
        self.vm_identity.as_deref()
    }

    /// Pause the running target.
    pub fn suspend(&mut self) -> Result<(), String> {
        if self.state != State::Running {
            return Err(format!("cannot suspend from {}", label(self.state)));
        }
        self.state = State::Suspended;
        self.record("suspended".to_string());
        Ok(())
    }

    /// Continue a suspended target.
    pub fn resume(&mut self) -> Result<(), String> {
        if self.state != State::Suspended {
            return Err(format!("cannot resume from {}", label(self.state)));
        }
        self.state = State::Running;
        self.record("resumed".to_string());
        Ok(())
    }

    /// Drop the connection but keep the identity for a later reconnect.
    pub fn disconnect(&mut self) {
        if self.state == State::Disconnected {
            // Already disconnected: do not add duplicate events to the log.
            return;
        }
        self.state = State::Disconnected;
        self.record("disconnected".to_string());
    }

    /// Re-open the connection to the same VM identity.
    ///
    /// Reconnect never takes a new identity: a different target must go
    /// through a fresh attach so the old session state is not reused.
    pub fn reconnect(&mut self) -> Result<(), String> {
        if self.state != State::Disconnected {
            return Err(format!("cannot reconnect from {}", label(self.state)));
        }
        let identity = match &self.vm_identity {
            Some(identity) => identity.clone(),
            None => return Err("no vm identity to reconnect to".to_string()),
        };
        self.state = State::Running;
        self.record(format!("reconnected {identity}"));
        Ok(())
    }

    /// Events seen so far, oldest first, capped at [`MAX_EVENTS`].
    pub fn events(&self) -> &[String] {
        &self.events
    }

    /// Append an event, dropping the oldest once the ring is full.
    fn record(&mut self, event: String) {
        self.events.push(event);
        // A Vec is used instead of VecDeque because events() returns one
        // contiguous slice; shifting at most 100 entries is cheap.
        if self.events.len() > MAX_EVENTS {
            self.events.remove(0);
        }
    }
}

/// Short lowercase name of a state, used in errors and summaries.
fn label(state: State) -> &'static str {
    match state {
        State::Idle => "idle",
        State::Attaching => "attaching",
        State::Suspended => "suspended",
        State::Running => "running",
        State::Disconnected => "disconnected",
    }
}

/// Verify that the live VM still reports the identity this session attached.
///
/// The reported identity comes from the VM handshake, not from the process
/// name: a restarted app can reuse its name while its breakpoints, variables
/// and watchers all belong to the old VM.
pub fn identity_check(session: &Session, reported: &str) -> Result<(), String> {
    if session.vm_identity() == Some(reported) {
        Ok(())
    } else {
        Err("debug target changed".to_string())
    }
}

/// One-line description of a session, for status bars and logs.
pub fn summary(session: &Session) -> String {
    let process = if session.process.is_empty() {
        "no process"
    } else {
        &session.process
    };
    format!(
        "{}: {}, {} event(s)",
        process,
        label(session.state),
        session.events.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session already attached to a known target.
    fn attached() -> Session {
        let mut session = Session::new();
        session
            .attach("com.app (1234)", "vm-1")
            .expect("attach should succeed");
        session
    }

    #[test]
    fn new_session_is_idle() {
        let session = Session::new();
        assert_eq!(session.state(), State::Idle);
        assert_eq!(session.vm_identity(), None);
        assert!(session.events().is_empty());
    }

    #[test]
    fn attach_starts_running() {
        let session = attached();
        assert_eq!(session.state(), State::Running);
        assert_eq!(session.vm_identity(), Some("vm-1"));
        assert_eq!(session.events().len(), 1);
    }

    #[test]
    fn attach_twice_is_rejected() {
        let mut session = attached();
        assert!(session.attach("other (1)", "vm-2").is_err());
        // The rejected attach leaves the first attachment untouched.
        assert_eq!(session.state(), State::Running);
        assert_eq!(session.vm_identity(), Some("vm-1"));
    }

    #[test]
    fn attach_empty_process_is_rejected() {
        let mut session = Session::new();
        assert!(session.attach("", "vm-1").is_err());
        assert_eq!(session.state(), State::Idle);
        // A rejected attach does not poison the session.
        assert!(session.attach("com.app (1234)", "vm-1").is_ok());
    }

    #[test]
    fn suspend_from_running() {
        let mut session = attached();
        assert!(session.suspend().is_ok());
        assert_eq!(session.state(), State::Suspended);
    }

    #[test]
    fn suspend_when_idle_is_rejected() {
        let mut session = Session::new();
        assert!(session.suspend().is_err());
        assert_eq!(session.state(), State::Idle);
    }

    #[test]
    fn resume_from_suspended() {
        let mut session = attached();
        session.suspend().expect("suspend should succeed");
        assert!(session.resume().is_ok());
        assert_eq!(session.state(), State::Running);
        // There is nothing to resume while already running.
        assert!(session.resume().is_err());
    }

    #[test]
    fn disconnect_keeps_identity() {
        let mut session = attached();
        session.disconnect();
        assert_eq!(session.state(), State::Disconnected);
        assert_eq!(session.vm_identity(), Some("vm-1"));
    }

    #[test]
    fn reconnect_same_identity() {
        let mut session = attached();
        session.disconnect();
        assert!(session.reconnect().is_ok());
        assert_eq!(session.state(), State::Running);
        assert_eq!(session.vm_identity(), Some("vm-1"));
        assert!(identity_check(&session, "vm-1").is_ok());
    }

    #[test]
    fn reconnect_different_identity_is_rejected() {
        let mut session = attached();
        session.disconnect();
        session.reconnect().expect("reconnect should succeed");
        // Reconnecting keeps the stored identity; a different VM is refused.
        assert!(identity_check(&session, "vm-2").is_err());
        // Reconnect is only valid from the disconnected state.
        assert!(session.reconnect().is_err());
    }

    #[test]
    fn identity_check_detects_changed_target() {
        let session = attached();
        assert!(identity_check(&session, "vm-1").is_ok());
        assert_eq!(
            identity_check(&session, "vm-2"),
            Err("debug target changed".to_string())
        );
    }

    #[test]
    fn event_ring_keeps_only_last_hundred() {
        let mut session = attached();
        for _ in 0..150 {
            session.suspend().expect("suspend should succeed");
            session.resume().expect("resume should succeed");
        }
        assert_eq!(session.events().len(), MAX_EVENTS);
        // The oldest events were dropped, the newest one is kept.
        assert!(!session
            .events()
            .iter()
            .any(|event| event.starts_with("attached")));
        assert_eq!(session.events().last().map(String::as_str), Some("resumed"));
    }

    #[test]
    fn summary_reports_process_state_and_events() {
        let mut session = attached();
        session.suspend().expect("suspend should succeed");
        assert_eq!(summary(&session), "com.app (1234): suspended, 2 event(s)");
    }
}
