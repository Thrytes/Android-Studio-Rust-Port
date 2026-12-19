//! Accessible announcements for background tasks (catalog RS-766).
//!
//! A screen-reader user should hear what a long-running background job did
//! without the announcement stealing the caret from the editor. This module is
//! the pure policy behind that: it parses task events, keeps one live state per
//! task and decides what is worth speaking, in which order and how urgently.
//!
//! # Event format
//!
//! One event per line:
//!
//! ```text
//! KIND STATE [MESSAGE] [PERCENT%]
//! ```
//!
//! - `KIND` names the task family (`build`, `sync`, `test`, `download`, ...).
//!   It is matched case-insensitively and stored lowercased.
//! - `STATE` is one of `queued`, `running`, `succeeded`, `failed` or
//!   `cancelled`, with the common aliases `pending`, `waiting`, `started`,
//!   `in-progress`, `done`, `success`, `finished`, `completed`, `failure`,
//!   `error`, `canceled` and `aborted`.
//! - `MESSAGE` is the rest of the line, optional. One pair of surrounding
//!   double quotes is removed.
//! - `PERCENT%` is an optional trailing progress token, clamped to 100.
//!
//! ```text
//! BUILD running Assembling debug variant 40%
//! SYNC succeeded "Gradle sync finished in 2.3 s"
//! TEST failed 12 tests, 2 failed
//! ```
//!
//! Blank lines and lines whose first non-blank character is `#` are comments.
//! A malformed line is reported, never panics: parsing is a pure function of
//! the text and every index is guarded.
//!
//! # Speaking policy
//!
//! An [`AnnouncementCenter`] queues announcements and hands them out with
//! [`AnnouncementCenter::next`]:
//!
//! - failures are *assertive* and are never held back;
//! - every other state is *polite* and waits while the user is typing;
//! - while the editor has focus only terminal results (finished, failed,
//!   cancelled) are spoken; progress waits until focus leaves the editor;
//! - repeated progress for a task replaces its pending sentence instead of
//!   stacking, and a terminal state replaces any pending progress;
//! - a progress sentence is only queued when it advances by the configured
//!   progress step, and identical terminal results are spoken once.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

use std::collections::BTreeMap;
use std::fmt;

/// Lifecycle state of one background task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskState {
    /// Parse a state token, accepting the aliases real build tools print.
    ///
    /// Matching is case-insensitive and ignores surrounding whitespace.
    pub fn parse(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "queued" | "pending" | "waiting" => Some(Self::Queued),
            "running" | "started" | "in-progress" | "in_progress" => Some(Self::Running),
            "succeeded" | "success" | "done" | "finished" | "completed" => Some(Self::Succeeded),
            "failed" | "failure" | "error" => Some(Self::Failed),
            "cancelled" | "canceled" | "aborted" => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// Whether the task has reached a final state.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    /// The canonical lowercase name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Ordering used when several announcements compete; lower speaks first.
    pub fn severity(self) -> u8 {
        match self {
            Self::Failed => 0,
            Self::Succeeded => 1,
            Self::Cancelled => 2,
            Self::Running => 3,
            Self::Queued => 4,
        }
    }
}

impl fmt::Display for TaskState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// How urgently an announcement should interrupt.
///
/// Assertive speech interrupts the screen reader; polite speech waits for a
/// pause. The derived order puts `Polite` before `Assertive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Politeness {
    Polite,
    Assertive,
}

/// One parsed background-task event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEvent {
    /// Task family (`build`, `sync`, ...). Parsed events are lowercased;
    /// comparisons elsewhere are case-insensitive too.
    pub kind: String,
    /// Lifecycle state the event reports.
    pub state: TaskState,
    /// Optional human message, without surrounding quotes.
    pub message: Option<String>,
    /// Progress in percent for a running task, clamped to 0..=100.
    pub progress: Option<u8>,
}

impl TaskEvent {
    /// An event for `kind` in `state`, with no message or progress.
    pub fn new(kind: impl Into<String>, state: TaskState) -> Self {
        Self {
            kind: kind.into(),
            state,
            message: None,
            progress: None,
        }
    }

    /// Same event with a message.
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Same event with progress, clamped to 100.
    pub fn with_progress(mut self, percent: u8) -> Self {
        self.progress = Some(percent.min(100));
        self
    }

    /// The key grouping events of the same task (the lowercased kind).
    pub fn task_id(&self) -> String {
        task_key(&self.kind)
    }

    /// How urgently the event should be spoken.
    pub fn politeness(&self) -> Politeness {
        if self.state == TaskState::Failed {
            Politeness::Assertive
        } else {
            Politeness::Polite
        }
    }

    /// One sentence a screen reader can speak.
    pub fn describe(&self) -> String {
        let name = title_case(&self.kind);
        let mut text = match self.state {
            TaskState::Queued => format!("{} queued", name),
            TaskState::Running => match self.progress {
                Some(percent) => format!("{}, {} percent", name, percent),
                None => format!("{} started", name),
            },
            TaskState::Succeeded => format!("{} finished", name),
            TaskState::Failed => format!("{} failed", name),
            TaskState::Cancelled => format!("{} cancelled", name),
        };
        if let Some(message) = self.message.as_deref() {
            let message = message.trim();
            if !message.is_empty() {
                text.push_str(": ");
                text.push_str(message);
            }
        }
        text
    }
}

impl fmt::Display for TaskEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

/// Why one event line could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// The line was blank or a comment.
    Empty,
    /// No state token followed the kind.
    MissingState,
    /// The state token is not a known state or alias.
    UnknownState(String),
    /// The trailing percent token was not a number.
    BadProgress(String),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("blank line or comment"),
            Self::MissingState => f.write_str("missing task state"),
            Self::UnknownState(token) => write!(f, "unknown task state `{}`", token),
            Self::BadProgress(token) => write!(f, "invalid progress `{}`", token),
        }
    }
}

impl std::error::Error for ParseError {}

/// Lowercase and trim a task kind for use as a map key.
fn task_key(kind: &str) -> String {
    kind.trim().to_ascii_lowercase()
}

/// Capitalise the first character and lowercase the rest.
fn title_case(kind: &str) -> String {
    let trimmed = kind.trim();
    let mut chars = trimmed.chars();
    match chars.next() {
        Some(first) => {
            let head: String = first.to_uppercase().collect();
            let tail = chars.as_str().to_lowercase();
            head + &tail
        }
        None => String::from("Task"),
    }
}

/// Remove one pair of surrounding double quotes, if present.
fn unquote(text: &str) -> String {
    let text = text.trim();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text[1..text.len() - 1].trim().to_string()
    } else {
        text.to_string()
    }
}

/// Parse one event line.
///
/// Returns [`ParseError::Empty`] for blank lines and comments so a caller can
/// tell them apart from real mistakes.
pub fn parse_event(line: &str) -> Result<TaskEvent, ParseError> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Err(ParseError::Empty);
    }
    let mut tokens = trimmed.split_whitespace();
    let kind = tokens.next().unwrap_or("");
    let state_token = tokens.next().ok_or(ParseError::MissingState)?;
    let state = TaskState::parse(state_token)
        .ok_or_else(|| ParseError::UnknownState(state_token.to_string()))?;
    let rest: Vec<&str> = tokens.collect();
    let mut progress = None;
    let mut message_end = rest.len();
    if let Some(&last) = rest.last() {
        if last.ends_with('%') {
            let digits = &last[..last.len() - 1];
            match digits.parse::<u16>() {
                Ok(percent) => {
                    progress = Some(percent.min(100) as u8);
                    message_end -= 1;
                }
                Err(_) => return Err(ParseError::BadProgress(last.to_string())),
            }
        }
    }
    let message = unquote(&rest[..message_end].join(" "));
    Ok(TaskEvent {
        kind: task_key(kind),
        state,
        message: if message.is_empty() { None } else { Some(message) },
        progress,
    })
}

/// Parse every well-formed event in `text`, skipping comments and bad lines.
pub fn parse_events(text: &str) -> Vec<TaskEvent> {
    text.lines().filter_map(|line| parse_event(line).ok()).collect()
}

/// Result of parsing a whole task log: the events and the lines that failed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParseReport {
    /// Well-formed events, in file order.
    pub events: Vec<TaskEvent>,
    /// 1-based line numbers that were not blank or comments, with the reason.
    pub skipped: Vec<(usize, ParseError)>,
}

/// Parse `text` and keep the failures instead of silently dropping them.
pub fn parse_events_report(text: &str) -> ParseReport {
    let mut report = ParseReport::default();
    for (index, line) in text.lines().enumerate() {
        match parse_event(line) {
            Ok(event) => report.events.push(event),
            Err(ParseError::Empty) => {}
            Err(error) => report.skipped.push((index + 1, error)),
        }
    }
    report
}

/// One sentence queued for the screen reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    /// The sentence to speak.
    pub text: String,
    /// How urgently to speak it.
    pub politeness: Politeness,
    /// Lowercased task family it belongs to.
    pub task: String,
    /// State the sentence reports.
    pub state: TaskState,
    /// Progress carried by the event, if any.
    pub progress: Option<u8>,
}

impl Announcement {
    /// Build the announcement for one event.
    pub fn from_event(event: &TaskEvent) -> Self {
        Self {
            text: event.describe(),
            politeness: event.politeness(),
            task: event.task_id(),
            state: event.state,
            progress: event.progress,
        }
    }
}

impl fmt::Display for Announcement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// Queue and policy for what a screen reader should hear next.
#[derive(Debug, Clone)]
pub struct AnnouncementCenter {
    queue: Vec<Announcement>,
    history: Vec<Announcement>,
    capacity: usize,
    progress_step: u8,
    typing: bool,
    editor_focused: bool,
    states: BTreeMap<String, TaskState>,
    last_progress: BTreeMap<String, u8>,
    last_terminal: BTreeMap<String, TaskState>,
}

impl AnnouncementCenter {
    /// A center keeping the last `capacity` spoken announcements.
    pub fn new(capacity: usize) -> Self {
        Self {
            queue: Vec::new(),
            history: Vec::new(),
            capacity,
            progress_step: 25,
            typing: false,
            editor_focused: false,
            states: BTreeMap::new(),
            last_progress: BTreeMap::new(),
            last_terminal: BTreeMap::new(),
        }
    }

    /// Minimum percent advance before another progress sentence is queued.
    ///
    /// `0` disables progress announcements entirely; the default is 25.
    pub fn with_progress_step(mut self, step: u8) -> Self {
        self.progress_step = step;
        self
    }

    /// The configured progress step.
    pub fn progress_step(&self) -> u8 {
        self.progress_step
    }

    /// Record whether the user is typing; polite speech waits while they are.
    pub fn set_typing(&mut self, typing: bool) {
        self.typing = typing;
    }

    /// Whether the user is currently typing.
    pub fn is_typing(&self) -> bool {
        self.typing
    }

    /// Record whether the editor owns focus; progress waits while it does.
    pub fn set_editor_focused(&mut self, focused: bool) {
        self.editor_focused = focused;
    }

    /// Whether the editor currently owns focus.
    pub fn is_editor_focused(&self) -> bool {
        self.editor_focused
    }

    /// Feed one event into the queue, returning whether the queue changed.
    pub fn submit(&mut self, event: &TaskEvent) -> bool {
        let key = event.task_id();
        self.states.insert(key, event.state);
        if event.state.is_terminal() {
            self.submit_terminal(event)
        } else {
            self.submit_running(event)
        }
    }

    /// A final state supersedes pending progress and is spoken once.
    fn submit_terminal(&mut self, event: &TaskEvent) -> bool {
        let key = event.task_id();
        if self.last_terminal.get(&key) == Some(&event.state) {
            return false;
        }
        self.last_terminal.insert(key.clone(), event.state);
        self.last_progress.remove(&key);
        self.queue.retain(|announcement| announcement.task != key);
        self.enqueue(event)
    }

    /// Running events coalesce into one pending sentence per task.
    fn submit_running(&mut self, event: &TaskEvent) -> bool {
        let key = event.task_id();
        if let Some(index) = self
            .queue
            .iter()
            .position(|announcement| announcement.task == key && !announcement.state.is_terminal())
        {
            let announcement = Announcement::from_event(event);
            let changed = self.queue[index] != announcement;
            self.queue[index] = announcement;
            if let Some(percent) = event.progress {
                self.last_progress.insert(key, percent);
            }
            return changed;
        }
        match event.progress {
            Some(percent) => {
                if self.progress_step == 0 {
                    return false;
                }
                if let Some(previous) = self.last_progress.get(&key) {
                    if percent < previous.saturating_add(self.progress_step) {
                        return false;
                    }
                }
                self.last_progress.insert(key, percent);
            }
            None => {
                if self.last_progress.contains_key(&key) {
                    return false;
                }
            }
        }
        self.enqueue(event)
    }

    /// Append the event's sentence unless an identical one is already queued.
    fn enqueue(&mut self, event: &TaskEvent) -> bool {
        let announcement = Announcement::from_event(event);
        if self
            .queue
            .iter()
            .any(|queued| queued.task == announcement.task && queued.text == announcement.text)
        {
            return false;
        }
        self.queue.push(announcement);
        true
    }

    /// Whether an announcement may be handed out right now.
    pub fn is_eligible(&self, announcement: &Announcement) -> bool {
        if announcement.politeness == Politeness::Assertive {
            return true;
        }
        if self.typing {
            return false;
        }
        if self.editor_focused && !announcement.state.is_terminal() {
            return false;
        }
        true
    }

    /// Pop the most urgent eligible announcement.
    ///
    /// Assertive speech comes first, then the more severe state, then the
    /// oldest queued sentence. Returns `None` when nothing is eligible.
    pub fn next(&mut self) -> Option<Announcement> {
        let index = self
            .queue
            .iter()
            .enumerate()
            .filter(|(_, announcement)| self.is_eligible(announcement))
            .min_by_key(|(index, announcement)| {
                (
                    std::cmp::Reverse(announcement.politeness),
                    announcement.state.severity(),
                    *index,
                )
            })
            .map(|(index, _)| index)?;
        let announcement = self.queue.remove(index);
        if self.capacity > 0 {
            self.history.push(announcement.clone());
            if self.history.len() > self.capacity {
                self.history.remove(0);
            }
        }
        Some(announcement)
    }

    /// Take every announcement that is eligible now.
    pub fn flush(&mut self) -> Vec<Announcement> {
        let mut spoken = Vec::new();
        while let Some(announcement) = self.next() {
            spoken.push(announcement);
        }
        spoken
    }

    /// Announcements still waiting, in insertion order.
    pub fn pending(&self) -> &[Announcement] {
        &self.queue
    }

    /// Number of announcements still waiting.
    pub fn pending_count(&self) -> usize {
        self.queue.len()
    }

    /// Spoken announcements, oldest first (bounded by the capacity).
    pub fn history(&self) -> &[Announcement] {
        &self.history
    }

    /// Live state of `task`, matched case-insensitively.
    pub fn task_state(&self, task: &str) -> Option<TaskState> {
        self.states.get(&task_key(task)).copied()
    }

    /// Drop everything waiting; spoken history is kept.
    pub fn clear_pending(&mut self) {
        self.queue.clear();
    }

    /// Drop the spoken history.
    pub fn clear_history(&mut self) {
        self.history.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "\
# one build session
BUILD queued
BUILD running Assembling debug variant 10%
BUILD running Assembling debug variant 40%
SYNC succeeded \"Gradle sync finished in 2.3 s\"
TEST failed 12 tests, 2 failed
DOWNLOAD running Downloading platform 35 80%
";

    #[test]
    fn parses_a_realistic_session() {
        let report = parse_events_report(SESSION);
        assert_eq!(report.events.len(), 6);
        assert!(report.skipped.is_empty());
        assert_eq!(report.events[0], TaskEvent::new("build", TaskState::Queued));
        assert_eq!(report.events[1].progress, Some(10));
        assert_eq!(report.events[1].message.as_deref(), Some("Assembling debug variant"));
        assert_eq!(
            report.events[3].message.as_deref(),
            Some("Gradle sync finished in 2.3 s")
        );
        assert_eq!(report.events[5].progress, Some(80));
    }

    #[test]
    fn quoted_message_loses_its_quotes() {
        let event = parse_event("BUILD running \"Assembling debug\" 40%").expect("parses");
        assert_eq!(event.message.as_deref(), Some("Assembling debug"));
        assert_eq!(event.progress, Some(40));
    }

    #[test]
    fn percent_is_clamped_to_one_hundred() {
        assert_eq!(
            parse_event("BUILD running compiling 150%").expect("parses").progress,
            Some(100)
        );
        assert_eq!(
            parse_event("BUILD running compiling 0%").expect("parses").progress,
            Some(0)
        );
    }

    #[test]
    fn percent_inside_the_message_is_not_progress() {
        let event = parse_event("BUILD running compiling 100% of sources").expect("parses");
        assert_eq!(event.progress, None);
        assert_eq!(event.message.as_deref(), Some("compiling 100% of sources"));
    }

    #[test]
    fn state_aliases_are_accepted() {
        for (token, state) in [
            ("pending", TaskState::Queued),
            ("waiting", TaskState::Queued),
            ("started", TaskState::Running),
            ("in-progress", TaskState::Running),
            ("done", TaskState::Succeeded),
            ("success", TaskState::Succeeded),
            ("finished", TaskState::Succeeded),
            ("error", TaskState::Failed),
            ("failure", TaskState::Failed),
            ("canceled", TaskState::Cancelled),
            ("aborted", TaskState::Cancelled),
        ] {
            assert_eq!(TaskState::parse(token), Some(state), "{token}");
        }
    }

    #[test]
    fn state_and_kind_tokens_are_case_insensitive() {
        let event = parse_event("BuIlD RuNnInG").expect("parses");
        assert_eq!(event.kind, "build");
        assert_eq!(event.state, TaskState::Running);
    }

    #[test]
    fn blank_and_comment_lines_are_empty_errors() {
        for line in ["", "   ", "\t", "# a note", "  # indented"] {
            assert_eq!(parse_event(line), Err(ParseError::Empty), "{line:?}");
        }
        let report = parse_events_report("# only a comment\n\n");
        assert!(report.events.is_empty());
        assert!(report.skipped.is_empty());
    }

    #[test]
    fn missing_state_is_reported() {
        assert_eq!(parse_event("BUILD"), Err(ParseError::MissingState));
    }

    #[test]
    fn unknown_state_is_reported() {
        assert_eq!(
            parse_event("BUILD exploding"),
            Err(ParseError::UnknownState("exploding".to_string()))
        );
    }

    #[test]
    fn broken_percent_is_reported() {
        assert_eq!(
            parse_event("BUILD running 40x%"),
            Err(ParseError::BadProgress("40x%".to_string()))
        );
        assert_eq!(
            parse_event("BUILD running %"),
            Err(ParseError::BadProgress("%".to_string()))
        );
    }

    #[test]
    fn unterminated_quote_is_kept_verbatim() {
        let event = parse_event("BUILD running \"open quote").expect("parses");
        assert_eq!(event.message.as_deref(), Some("\"open quote"));
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "   ",
            "# comment",
            "\u{1F600}",
            "BUILD",
            "BUILD ???",
            "BUILD running %",
            "BUILD running 12.5%",
            "BUILD running \"open",
            "BUILD running \u{0}\u{1}",
            "BUILD running 999999999999%",
            "BUILD\rrunning 10%",
            "\u{feff}BUILD running",
            "BUILD running 100%",
            "\"\"",
        ];
        for input in inputs {
            let _ = parse_event(input);
            let _ = parse_events(input);
            let _ = parse_events_report(input);
        }
    }

    #[test]
    fn parse_events_skips_bad_lines() {
        let events = parse_events("BUILD running\nnot an event at all\nSYNC succeeded");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].kind, "build");
        assert_eq!(events[1].kind, "sync");
    }

    #[test]
    fn parse_events_report_keeps_line_numbers() {
        let text = "# header\n\nBUILD running\nBROKEN\nSYNC nope\nSYNC succeeded";
        let report = parse_events_report(text);
        assert_eq!(report.events.len(), 2);
        assert_eq!(
            report.skipped,
            vec![
                (4, ParseError::MissingState),
                (5, ParseError::UnknownState("nope".to_string())),
            ]
        );
    }

    #[test]
    fn describe_running_progress_and_start() {
        let event = TaskEvent::new("build", TaskState::Running)
            .with_progress(40)
            .with_message("Assembling");
        assert_eq!(event.describe(), "Build, 40 percent: Assembling");
        assert_eq!(
            TaskEvent::new("SYNC", TaskState::Running).describe(),
            "Sync started"
        );
    }

    #[test]
    fn describe_terminal_states() {
        assert_eq!(
            TaskEvent::new("build", TaskState::Succeeded).describe(),
            "Build finished"
        );
        assert_eq!(
            TaskEvent::new("build", TaskState::Failed)
                .with_message("3 errors")
                .describe(),
            "Build failed: 3 errors"
        );
        assert_eq!(
            TaskEvent::new("test", TaskState::Cancelled).describe(),
            "Test cancelled"
        );
        assert_eq!(
            TaskEvent::new("download", TaskState::Queued).describe(),
            "Download queued"
        );
    }

    #[test]
    fn blank_message_adds_nothing_to_the_sentence() {
        let event = TaskEvent::new("build", TaskState::Succeeded).with_message("   ");
        assert_eq!(event.describe(), "Build finished");
    }

    #[test]
    fn failure_is_the_only_assertive_state() {
        assert_eq!(
            TaskEvent::new("build", TaskState::Failed).politeness(),
            Politeness::Assertive
        );
        for state in [
            TaskState::Queued,
            TaskState::Running,
            TaskState::Succeeded,
            TaskState::Cancelled,
        ] {
            assert_eq!(
                TaskEvent::new("build", state).politeness(),
                Politeness::Polite,
                "{state}"
            );
        }
    }

    #[test]
    fn severity_orders_failure_before_the_rest() {
        assert!(TaskState::Failed.severity() < TaskState::Succeeded.severity());
        assert!(TaskState::Succeeded.severity() < TaskState::Cancelled.severity());
        assert!(TaskState::Cancelled.severity() < TaskState::Running.severity());
        assert!(TaskState::Running.severity() < TaskState::Queued.severity());
    }

    #[test]
    fn center_speaks_failure_before_a_later_success() {
        let mut center = AnnouncementCenter::new(8);
        center.submit(&TaskEvent::new("sync", TaskState::Succeeded));
        center.submit(&TaskEvent::new("build", TaskState::Failed));
        let first = center.next().expect("failure first");
        assert_eq!(first.state, TaskState::Failed);
        let second = center.next().expect("success after");
        assert_eq!(second.state, TaskState::Succeeded);
    }

    #[test]
    fn center_coalesces_pending_progress() {
        let mut center = AnnouncementCenter::new(8).with_progress_step(10);
        center.submit(&TaskEvent::new("build", TaskState::Running).with_progress(10));
        center.submit(&TaskEvent::new("build", TaskState::Running).with_progress(20));
        assert_eq!(center.pending_count(), 1);
        assert_eq!(center.pending()[0].progress, Some(20));
    }

    #[test]
    fn center_queues_progress_only_after_a_step() {
        let mut center = AnnouncementCenter::new(8).with_progress_step(25);
        center.submit(&TaskEvent::new("build", TaskState::Running).with_progress(10));
        center.submit(&TaskEvent::new("build", TaskState::Running).with_progress(20));
        assert_eq!(center.next().expect("spoken").progress, Some(20));
        center.submit(&TaskEvent::new("build", TaskState::Running).with_progress(30));
        assert_eq!(center.pending_count(), 0);
        center.submit(&TaskEvent::new("build", TaskState::Running).with_progress(45));
        assert_eq!(center.pending_count(), 1);
    }

    #[test]
    fn center_terminal_replaces_pending_progress() {
        let mut center = AnnouncementCenter::new(8);
        center.submit(&TaskEvent::new("build", TaskState::Running).with_progress(40));
        assert_eq!(center.pending_count(), 1);
        center.submit(&TaskEvent::new("build", TaskState::Failed).with_message("3 errors"));
        assert_eq!(center.pending_count(), 1);
        assert_eq!(center.pending()[0].state, TaskState::Failed);
    }

    #[test]
    fn center_duplicate_terminal_is_spoken_once() {
        let mut center = AnnouncementCenter::new(8);
        assert!(center.submit(&TaskEvent::new("build", TaskState::Failed)));
        assert!(!center.submit(&TaskEvent::new("build", TaskState::Failed)));
        assert_eq!(center.pending_count(), 1);
        center.next();
        assert!(!center.submit(&TaskEvent::new("build", TaskState::Failed)));
        assert_eq!(center.pending_count(), 0);
    }

    #[test]
    fn center_typing_holds_polite_but_not_assertive() {
        let mut center = AnnouncementCenter::new(8);
        center.set_typing(true);
        center.submit(&TaskEvent::new("sync", TaskState::Succeeded));
        center.submit(&TaskEvent::new("build", TaskState::Failed));
        assert_eq!(center.next().map(|a| a.state), Some(TaskState::Failed));
        assert_eq!(center.next(), None);
        center.set_typing(false);
        assert_eq!(center.next().map(|a| a.state), Some(TaskState::Succeeded));
    }

    #[test]
    fn center_editor_focus_holds_progress_but_not_results() {
        let mut center = AnnouncementCenter::new(8);
        center.set_editor_focused(true);
        center.submit(&TaskEvent::new("build", TaskState::Running).with_progress(50));
        center.submit(&TaskEvent::new("sync", TaskState::Succeeded));
        assert_eq!(center.next().map(|a| a.state), Some(TaskState::Succeeded));
        assert_eq!(center.next(), None);
        center.set_editor_focused(false);
        assert_eq!(center.next().map(|a| a.state), Some(TaskState::Running));
    }

    #[test]
    fn center_history_is_bounded() {
        let mut center = AnnouncementCenter::new(2);
        center.submit(&TaskEvent::new("build", TaskState::Succeeded));
        center.submit(&TaskEvent::new("sync", TaskState::Succeeded));
        center.submit(&TaskEvent::new("test", TaskState::Succeeded));
        assert_eq!(center.flush().len(), 3);
        assert_eq!(center.history().len(), 2);
        assert_eq!(center.history()[1].task, "test");
    }

    #[test]
    fn center_tracks_task_state_case_insensitively() {
        let mut center = AnnouncementCenter::new(8);
        center.submit(&TaskEvent::new("Build", TaskState::Failed));
        assert_eq!(center.task_state("build"), Some(TaskState::Failed));
        assert_eq!(center.task_state("BUILD"), Some(TaskState::Failed));
        assert_eq!(center.task_state("sync"), None);
    }

    #[test]
    fn center_flush_drains_eligible_announcements() {
        let mut center = AnnouncementCenter::new(8);
        center.submit(&TaskEvent::new("build", TaskState::Failed));
        center.submit(&TaskEvent::new("sync", TaskState::Succeeded));
        let spoken = center.flush();
        assert_eq!(spoken.len(), 2);
        assert_eq!(spoken[0].state, TaskState::Failed);
        assert!(center.pending().is_empty());
    }

    #[test]
    fn progress_step_zero_disables_progress() {
        let mut center = AnnouncementCenter::new(8).with_progress_step(0);
        center.submit(&TaskEvent::new("build", TaskState::Running).with_progress(50));
        assert_eq!(center.pending_count(), 0);
        center.submit(&TaskEvent::new("build", TaskState::Running));
        assert_eq!(center.pending_count(), 1);
    }

    #[test]
    fn next_on_an_empty_center_is_none() {
        let mut center = AnnouncementCenter::new(4);
        assert_eq!(center.next(), None);
        assert!(center.history().is_empty());
    }

    #[test]
    fn clear_pending_keeps_history() {
        let mut center = AnnouncementCenter::new(4);
        center.submit(&TaskEvent::new("build", TaskState::Succeeded));
        center.next();
        center.submit(&TaskEvent::new("sync", TaskState::Succeeded));
        center.clear_pending();
        assert!(center.pending().is_empty());
        assert_eq!(center.history().len(), 1);
        center.clear_history();
        assert!(center.history().is_empty());
    }

    #[test]
    fn announcement_mirrors_its_event() {
        let event = TaskEvent::new("build", TaskState::Failed).with_message("3 errors");
        let announcement = Announcement::from_event(&event);
        assert_eq!(announcement.text, "Build failed: 3 errors");
        assert_eq!(announcement.politeness, Politeness::Assertive);
        assert_eq!(announcement.task, "build");
        assert_eq!(announcement.progress, None);
        assert_eq!(announcement.to_string(), announcement.text);
        assert_eq!(event.to_string(), "Build failed: 3 errors");
    }

    #[test]
    fn same_started_event_twice_is_one_sentence() {
        let mut center = AnnouncementCenter::new(8);
        assert!(center.submit(&TaskEvent::new("build", TaskState::Running)));
        assert!(!center.submit(&TaskEvent::new("build", TaskState::Running)));
        assert_eq!(center.pending_count(), 1);
    }
}
