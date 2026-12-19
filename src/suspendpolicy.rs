//! Thread-only suspension policy for the debugger (catalog RS-607).
//!
//! Android Studio can stop either every thread of the debugged VM or only the
//! thread that hit the event. The choice is the JDWP `SuspendPolicy` byte that
//! every `EventRequest.Set` command carries:
//!
//! | value | name | effect |
//! |:---:|---|---|
//! | 0 | none | report the event without suspending anything |
//! | 1 | event thread | suspend only the thread that hit the event |
//! | 2 | all | suspend every thread in the VM |
//!
//! Choosing "Suspend: Thread" on a breakpoint is what lets a second thread
//! keep incrementing a counter while the first one is stopped; the default is
//! "Suspend: All". This module is the pure model behind that control: the
//! policy value and its wire encoding, per-breakpoint overrides with a small
//! config format, and the bookkeeping of which threads are suspended after an
//! event and which ones resume.
//!
//! A composite JDWP event carries one suspend policy even when it reports
//! several requests at once, so [`SuspendPolicy::merge`] keeps the broadest
//! policy of the involved breakpoints.
//!
//! Nothing here talks to a VM, a file system or egui; the file is std-only and
//! compiles on its own:
//! `rustc --edition 2021 --test src/suspendpolicy.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// JDWP suspend policy `none`: the event is reported without suspending.
pub const SUSPEND_NONE: u8 = 0;
/// JDWP suspend policy `event thread`: only the event's thread stops.
pub const SUSPEND_EVENT_THREAD: u8 = 1;
/// JDWP suspend policy `all`: every thread in the VM stops.
pub const SUSPEND_ALL: u8 = 2;

/// How much of the VM a debugger event suspends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SuspendPolicy {
    /// Report the event but leave every thread running.
    None,
    /// Stop only the thread that hit the event.
    EventThread,
    /// Stop every thread in the VM (the default).
    #[default]
    All,
}

impl SuspendPolicy {
    /// The JDWP `SuspendPolicy` byte for this choice.
    pub fn jdwp_value(self) -> u8 {
        match self {
            Self::None => SUSPEND_NONE,
            Self::EventThread => SUSPEND_EVENT_THREAD,
            Self::All => SUSPEND_ALL,
        }
    }

    /// Decode a JDWP `SuspendPolicy` byte.
    ///
    /// Unknown values return `None` instead of guessing: a newer VM must not
    /// silently turn into "suspend everything".
    pub fn from_jdwp(value: u8) -> Option<Self> {
        match value {
            SUSPEND_NONE => Some(Self::None),
            SUSPEND_EVENT_THREAD => Some(Self::EventThread),
            SUSPEND_ALL => Some(Self::All),
            _ => None,
        }
    }

    /// Parse a human-written policy name.
    ///
    /// The canonical names are `all`, `thread` and `none`; the synonyms match
    /// the wording used in Android Studio menus and documentation. Matching is
    /// ASCII case-insensitive and ignores surrounding whitespace.
    pub fn parse(text: &str) -> Option<Self> {
        let normalized = text.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "all" | "everyone" | "vm" | "suspend all" | "suspend-all" => Some(Self::All),
            "thread" | "event thread" | "event-thread" | "one" | "suspend thread"
            | "suspend-thread" => Some(Self::EventThread),
            "none" | "off" | "never" | "no suspend" | "no-suspend" => Some(Self::None),
            _ => None,
        }
    }

    /// Short stable name used in config files and status text.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::EventThread => "thread",
            Self::All => "all",
        }
    }

    /// Whether this policy suspends at least one thread.
    pub fn suspends(self) -> bool {
        self != Self::None
    }

    /// Whether only the event's thread is suspended.
    pub fn is_thread_only(self) -> bool {
        self == Self::EventThread
    }

    /// Combine the policies of requests reported in one composite event.
    ///
    /// JDWP allows a single suspend policy per event packet, so the broadest
    /// request wins: `all` beats `thread`, which beats `none`.
    pub fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::All, _) | (_, Self::All) => Self::All,
            (Self::EventThread, _) | (_, Self::EventThread) => Self::EventThread,
            _ => Self::None,
        }
    }
}

impl fmt::Display for SuspendPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Per-breakpoint suspend-policy overrides on top of one default.
///
/// The debugger keeps a default (normally [`SuspendPolicy::All`]) and stores an
/// entry only for breakpoints whose "Suspend" dropdown was changed. Keeping
/// sparse overrides means a new default applies to every untouched breakpoint.
///
/// The config format is one `key = value` per line:
///
/// ```text
/// # comment
/// default = all
/// 12 = thread
/// 18 = none
/// ```
///
/// `default` sets the fallback; a decimal number is a breakpoint id. Blank
/// lines and `#` comments are ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyRegistry {
    default: SuspendPolicy,
    overrides: BTreeMap<u32, SuspendPolicy>,
}

impl Default for PolicyRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl PolicyRegistry {
    /// An empty registry whose default is [`SuspendPolicy::All`].
    pub fn new() -> Self {
        Self {
            default: SuspendPolicy::default(),
            overrides: std::collections::BTreeMap::new(),
        }
    }

    /// The policy used by breakpoints without an override.
    pub fn default_policy(&self) -> SuspendPolicy {
        self.default
    }

    /// Replace the fallback policy. Existing overrides are kept.
    pub fn set_default(&mut self, policy: SuspendPolicy) {
        self.default = policy;
    }

    /// Set the policy of one breakpoint.
    pub fn set(&mut self, breakpoint: u32, policy: SuspendPolicy) {
        self.overrides.insert(breakpoint, policy);
    }

    /// Remove one override, returning the policy it held.
    pub fn clear(&mut self, breakpoint: u32) -> Option<SuspendPolicy> {
        self.overrides.remove(&breakpoint)
    }

    /// The policy that applies to `breakpoint`: its override or the default.
    pub fn effective(&self, breakpoint: u32) -> SuspendPolicy {
        self.overrides
            .get(&breakpoint)
            .copied()
            .unwrap_or(self.default)
    }

    /// All overrides, ordered by breakpoint id.
    pub fn overrides(&self) -> Vec<(u32, SuspendPolicy)> {
        self.overrides
            .iter()
            .map(|(id, policy)| (*id, *policy))
            .collect()
    }

    /// Parse a registry from the config format described on the type.
    ///
    /// Errors name the 1-based line and the offending token. Parsing is
    /// all-or-nothing: a bad line returns `Err` rather than a half-filled
    /// registry.
    pub fn parse_config(text: &str) -> Result<Self, String> {
        let mut registry = Self::new();
        for (index, raw) in text.lines().enumerate() {
            let line_number = index + 1;
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(format!(
                    "line {line_number}: expected `key = value`, got `{line}`"
                ));
            };
            let key = key.trim();
            let value = value.trim();
            let policy = SuspendPolicy::parse(value).ok_or_else(|| {
                format!("line {line_number}: unknown suspend policy `{value}`")
            })?;
            if key.eq_ignore_ascii_case("default") {
                registry.set_default(policy);
            } else {
                let breakpoint: u32 = key.parse().map_err(|_| {
                    format!("line {line_number}: `{key}` is not a breakpoint id")
                })?;
                registry.set(breakpoint, policy);
            }
        }
        Ok(registry)
    }

    /// Render the registry back in the config format, ordered and with a
    /// trailing newline. Round-trips through [`Self::parse_config`].
    pub fn config_text(&self) -> String {
        let mut out = format!("default = {}\n", self.default);
        for (id, policy) in self.overrides() {
            out.push_str(&format!("{id} = {policy}\n"));
        }
        out
    }
}

/// What one debugger event did to the thread set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopOutcome {
    /// Thread whose event caused the stop, when anything was suspended.
    pub stopped: Option<u64>,
    /// Every thread suspended after the event, sorted.
    pub suspended: Vec<u64>,
    /// Live threads left running after the event, sorted.
    pub running: Vec<u64>,
}

/// Which threads are suspended, and why.
///
/// The VM reports events with a policy; this state applies it to the known
/// threads and remembers the stop point. Resuming a thread removes only that
/// thread, so a "suspend all" stop can be unwound one thread at a time and a
/// "suspend thread" stop leaves everything else untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuspensionState {
    policy: SuspendPolicy,
    stopped: Option<u64>,
    suspended: BTreeSet<u64>,
}

impl Default for SuspensionState {
    fn default() -> Self {
        Self::new(SuspendPolicy::default())
    }
}

impl SuspensionState {
    /// A state with no suspended threads and the given policy.
    pub fn new(policy: SuspendPolicy) -> Self {
        Self {
            policy,
            stopped: None,
            suspended: BTreeSet::new(),
        }
    }

    /// The policy applied to the next event.
    pub fn policy(&self) -> SuspendPolicy {
        self.policy
    }

    /// Replace the policy, returning the previous one.
    ///
    /// Threads suspended by an earlier event stay suspended until resumed;
    /// the policy only affects future events.
    pub fn set_policy(&mut self, policy: SuspendPolicy) -> SuspendPolicy {
        std::mem::replace(&mut self.policy, policy)
    }

    /// The thread at the current stop point, if the VM is stopped.
    pub fn stopped_thread(&self) -> Option<u64> {
        self.stopped
    }

    /// Whether any thread is suspended.
    pub fn is_stopped(&self) -> bool {
        self.stopped.is_some()
    }

    /// Every suspended thread, sorted.
    pub fn suspended(&self) -> Vec<u64> {
        self.suspended.iter().copied().collect()
    }

    /// How many threads are suspended.
    pub fn suspended_count(&self) -> usize {
        self.suspended.len()
    }

    /// Whether one thread is currently suspended.
    pub fn is_suspended(&self, thread: u64) -> bool {
        self.suspended.contains(&thread)
    }

    /// Apply one event.
    ///
    /// `live_threads` is the VM's thread list; duplicates are harmless and the
    /// event thread is always treated as alive even when the caller's list is
    /// stale. Under [`SuspendPolicy::All`] every live thread stops, under
    /// [`SuspendPolicy::EventThread`] only the event thread does, and under
    /// [`SuspendPolicy::None`] nothing changes.
    pub fn on_event(&mut self, event_thread: u64, live_threads: &[u64]) -> StopOutcome {
        let mut candidates: BTreeSet<u64> = live_threads.iter().copied().collect();
        candidates.insert(event_thread);
        match self.policy {
            SuspendPolicy::None => {}
            SuspendPolicy::EventThread => {
                self.suspended.insert(event_thread);
            }
            SuspendPolicy::All => {
                self.suspended.extend(candidates.iter().copied());
            }
        }
        if self.policy.suspends() {
            self.stopped = Some(event_thread);
        }
        StopOutcome {
            stopped: self.stopped,
            suspended: self.suspended(),
            running: candidates.difference(&self.suspended).copied().collect(),
        }
    }

    /// Resume one thread. Returns whether it had been suspended.
    ///
    /// The stop point is cleared when its own thread resumes, even if other
    /// threads from a "suspend all" event are still stopped.
    pub fn resume_thread(&mut self, thread: u64) -> bool {
        let removed = self.suspended.remove(&thread);
        if removed && self.stopped == Some(thread) {
            self.stopped = None;
        }
        removed
    }

    /// Resume every suspended thread, returning them sorted.
    pub fn resume_all(&mut self) -> Vec<u64> {
        self.stopped = None;
        std::mem::take(&mut self.suspended).into_iter().collect()
    }

    /// One-line status for the debugger tool window.
    pub fn summary(&self) -> String {
        let stop = match self.stopped {
            Some(thread) => format!("stopped at thread {thread}"),
            None => "running".to_string(),
        };
        format!(
            "suspend {} | {} | {} thread(s) suspended",
            self.policy,
            stop,
            self.suspended.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jdwp_values_match_the_specification() {
        assert_eq!(SuspendPolicy::None.jdwp_value(), 0);
        assert_eq!(SuspendPolicy::EventThread.jdwp_value(), 1);
        assert_eq!(SuspendPolicy::All.jdwp_value(), 2);
    }

    #[test]
    fn jdwp_decoding_round_trips() {
        for policy in [
            SuspendPolicy::None,
            SuspendPolicy::EventThread,
            SuspendPolicy::All,
        ] {
            assert_eq!(SuspendPolicy::from_jdwp(policy.jdwp_value()), Some(policy));
        }
    }

    #[test]
    fn jdwp_decoding_rejects_unknown_bytes() {
        assert_eq!(SuspendPolicy::from_jdwp(3), None);
        assert_eq!(SuspendPolicy::from_jdwp(255), None);
    }

    #[test]
    fn default_is_suspend_all() {
        assert_eq!(SuspendPolicy::default(), SuspendPolicy::All);
        assert_eq!(SuspensionState::default().policy(), SuspendPolicy::All);
    }

    #[test]
    fn parsing_accepts_names_and_synonyms() {
        assert_eq!(SuspendPolicy::parse(" ALL "), Some(SuspendPolicy::All));
        assert_eq!(SuspendPolicy::parse("event thread"), Some(SuspendPolicy::EventThread));
        assert_eq!(SuspendPolicy::parse("Thread"), Some(SuspendPolicy::EventThread));
        assert_eq!(SuspendPolicy::parse("off"), Some(SuspendPolicy::None));
    }

    #[test]
    fn parsing_rejects_garbage_without_panicking() {
        for text in ["", "sometimes", "all the things", "\u{1F600}"] {
            assert_eq!(SuspendPolicy::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn labels_and_display_agree() {
        assert_eq!(SuspendPolicy::None.to_string(), "none");
        assert_eq!(SuspendPolicy::EventThread.to_string(), "thread");
        assert_eq!(SuspendPolicy::All.to_string(), "all");
    }

    #[test]
    fn predicates_describe_each_policy() {
        assert!(!SuspendPolicy::None.suspends());
        assert!(SuspendPolicy::EventThread.suspends());
        assert!(SuspendPolicy::EventThread.is_thread_only());
        assert!(!SuspendPolicy::All.is_thread_only());
    }

    #[test]
    fn merging_keeps_the_broadest_policy() {
        use SuspendPolicy::{All, EventThread, None};
        assert_eq!(None.merge(EventThread), EventThread);
        assert_eq!(EventThread.merge(None), EventThread);
        assert_eq!(EventThread.merge(All), All);
        assert_eq!(All.merge(None), All);
        assert_eq!(None.merge(None), None);
    }

    #[test]
    fn registry_falls_back_to_the_default() {
        let mut registry = PolicyRegistry::new();
        assert_eq!(registry.default_policy(), SuspendPolicy::All);
        assert_eq!(registry.effective(7), SuspendPolicy::All);
        registry.set_default(SuspendPolicy::EventThread);
        assert_eq!(registry.effective(7), SuspendPolicy::EventThread);
        assert!(registry.overrides().is_empty());
    }

    #[test]
    fn registry_override_wins_and_can_be_cleared() {
        let mut registry = PolicyRegistry::new();
        registry.set(12, SuspendPolicy::None);
        assert_eq!(registry.effective(12), SuspendPolicy::None);
        assert_eq!(registry.effective(13), SuspendPolicy::All);
        assert_eq!(registry.clear(12), Some(SuspendPolicy::None));
        assert_eq!(registry.clear(12), None);
        assert_eq!(registry.effective(12), SuspendPolicy::All);
    }

    #[test]
    fn registry_overrides_are_sorted() {
        let mut registry = PolicyRegistry::new();
        registry.set(30, SuspendPolicy::EventThread);
        registry.set(4, SuspendPolicy::None);
        registry.set(18, SuspendPolicy::All);
        let ids: Vec<u32> = registry.overrides().iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, vec![4, 18, 30]);
    }

    #[test]
    fn config_parses_default_and_overrides() {
        let registry = PolicyRegistry::parse_config(
            "# debugger suspend policies\n\
             default = thread\n\
             12 = all\n\
             18 = none\n",
        )
        .expect("config");
        assert_eq!(registry.default_policy(), SuspendPolicy::EventThread);
        assert_eq!(registry.effective(12), SuspendPolicy::All);
        assert_eq!(registry.effective(18), SuspendPolicy::None);
        assert_eq!(registry.effective(99), SuspendPolicy::EventThread);
    }

    #[test]
    fn config_ignores_blank_lines_and_comments() {
        let registry = PolicyRegistry::parse_config("\n   \n# only a comment\n7 = thread\n")
            .expect("config");
        assert_eq!(registry.effective(7), SuspendPolicy::EventThread);
    }

    #[test]
    fn config_reports_the_offending_line() {
        let error = PolicyRegistry::parse_config("default = all\n\n12 = sometimes")
            .expect_err("bad policy");
        assert!(error.starts_with("line 3:"), "{error}");

        let error =
            PolicyRegistry::parse_config("oops\n").expect_err("missing separator");
        assert!(error.starts_with("line 1:"), "{error}");

        let error =
            PolicyRegistry::parse_config("robot = all\n").expect_err("bad key");
        assert!(error.starts_with("line 1:"), "{error}");
    }

    #[test]
    fn config_text_round_trips() {
        let mut registry = PolicyRegistry::new();
        registry.set_default(SuspendPolicy::EventThread);
        registry.set(5, SuspendPolicy::None);
        registry.set(2, SuspendPolicy::All);
        let text = registry.config_text();
        assert_eq!(
            text,
            "default = thread\n2 = all\n5 = none\n"
        );
        assert_eq!(PolicyRegistry::parse_config(&text), Ok(registry));
    }

    #[test]
    fn thread_policy_suspends_only_the_event_thread() {
        let mut state = SuspensionState::new(SuspendPolicy::EventThread);
        let outcome = state.on_event(7, &[7, 8, 9]);
        assert_eq!(outcome.stopped, Some(7));
        assert_eq!(outcome.suspended, vec![7]);
        assert_eq!(outcome.running, vec![8, 9]);
        assert!(state.is_suspended(7));
        assert!(!state.is_suspended(8));
    }

    #[test]
    fn all_policy_suspends_every_live_thread() {
        let mut state = SuspensionState::new(SuspendPolicy::All);
        let outcome = state.on_event(3, &[1, 2, 3]);
        assert_eq!(outcome.stopped, Some(3));
        assert_eq!(outcome.suspended, vec![1, 2, 3]);
        assert!(outcome.running.is_empty());
        assert_eq!(state.suspended_count(), 3);
    }

    #[test]
    fn none_policy_suspends_nothing() {
        let mut state = SuspensionState::new(SuspendPolicy::None);
        let outcome = state.on_event(4, &[4, 5]);
        assert_eq!(outcome.stopped, None);
        assert!(outcome.suspended.is_empty());
        assert_eq!(outcome.running, vec![4, 5]);
        assert!(!state.is_stopped());
    }

    #[test]
    fn event_thread_is_included_even_when_the_list_is_stale() {
        let mut state = SuspensionState::new(SuspendPolicy::EventThread);
        let outcome = state.on_event(42, &[]);
        assert_eq!(outcome.suspended, vec![42]);
        assert!(outcome.running.is_empty());
    }

    #[test]
    fn duplicate_thread_ids_are_deduplicated() {
        let mut state = SuspensionState::new(SuspendPolicy::All);
        let outcome = state.on_event(1, &[1, 1, 2, 2, 1]);
        assert_eq!(outcome.suspended, vec![1, 2]);
    }

    #[test]
    fn repeated_events_do_not_duplicate_threads() {
        let mut state = SuspensionState::new(SuspendPolicy::All);
        state.on_event(1, &[1, 2]);
        let outcome = state.on_event(2, &[1, 2]);
        assert_eq!(outcome.suspended, vec![1, 2]);
        assert_eq!(outcome.stopped, Some(2));
        assert_eq!(state.suspended_count(), 2);
    }

    #[test]
    fn resume_thread_removes_only_that_thread() {
        let mut state = SuspensionState::new(SuspendPolicy::All);
        state.on_event(1, &[1, 2, 3]);
        assert!(state.resume_thread(1));
        assert_eq!(state.suspended(), vec![2, 3]);
        assert_eq!(state.stopped_thread(), None);
        assert!(!state.resume_thread(1));
        assert!(!state.resume_thread(99));
    }

    #[test]
    fn resuming_a_non_stopped_thread_keeps_the_stop_point() {
        let mut state = SuspensionState::new(SuspendPolicy::All);
        state.on_event(1, &[1, 2]);
        assert!(state.resume_thread(2));
        assert_eq!(state.stopped_thread(), Some(1));
    }

    #[test]
    fn resume_all_returns_sorted_threads_and_clears_state() {
        let mut state = SuspensionState::new(SuspendPolicy::All);
        state.on_event(5, &[9, 5, 6]);
        assert_eq!(state.resume_all(), vec![5, 6, 9]);
        assert!(!state.is_stopped());
        assert!(state.suspended().is_empty());
        assert_eq!(state.resume_all(), Vec::<u64>::new());
    }

    #[test]
    fn changing_policy_keeps_existing_suspensions() {
        let mut state = SuspensionState::new(SuspendPolicy::All);
        state.on_event(1, &[1, 2]);
        assert_eq!(state.set_policy(SuspendPolicy::EventThread), SuspendPolicy::All);
        assert_eq!(state.suspended_count(), 2);
        let outcome = state.on_event(3, &[3, 4]);
        assert_eq!(outcome.suspended, vec![1, 2, 3]);
        assert_eq!(outcome.running, vec![4]);
    }

    #[test]
    fn extreme_thread_ids_are_handled() {
        let mut state = SuspensionState::new(SuspendPolicy::All);
        let outcome = state.on_event(u64::MAX, &[0, u64::MAX]);
        assert_eq!(outcome.suspended, vec![0, u64::MAX]);
        assert!(state.resume_thread(u64::MAX));
    }

    #[test]
    fn summary_reports_policy_and_stop_point() {
        let mut state = SuspensionState::new(SuspendPolicy::EventThread);
        assert!(state.summary().contains("suspend thread"));
        assert!(state.summary().contains("running"));
        state.on_event(8, &[8, 9]);
        let summary = state.summary();
        assert!(summary.contains("stopped at thread 8"), "{summary}");
        assert!(summary.contains("1 thread(s) suspended"), "{summary}");
    }
}
