//! Run history behind "Rerun last configuration" (parity catalog RS-195).
//!
//! The Run action launches the configuration selected in the dropdown, but by
//! the time the user asks to rerun it that selection may have changed - or the
//! configuration may have been renamed or deleted. This module remembers what
//! was actually executed as a bounded, most-recent-first list of
//! [`RunSnapshot`] values, so a rerun repeats the real launch instead of
//! whatever happens to be selected now.
//!
//! ## Persisted format
//!
//! One run per line, newest first, fields separated by a tab:
//!
//! ```text
//! timestamp  kind  name  module  task  device  activity  arg_count  arg...
//! ```
//!
//! - `timestamp` is seconds since the Unix epoch as a `u64`.
//! - `kind` is `app`, `test`, `debug` or `profile` (see [`RunKind::key`]).
//! - `device` and `activity` are empty strings when the run did not name one.
//! - `arg_count` is the number of additional fields that follow; each one is
//!   one launch argument in order.
//! - Text fields escape backslash, tab, newline and carriage return as
//!   `\\`, `\t`, `\n` and `\r`, so a value never breaks the line structure.
//!
//! [`RunHistory::from_text`] skips lines it cannot understand instead of
//! failing: a damaged history file costs a convenience, not the IDE.

/// What a recorded run launched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RunKind {
    /// A normal app launch: build, install, start the activity.
    App,
    /// A unit or instrumented test task.
    Test,
    /// A launch that waits for a debugger before executing.
    Debug,
    /// A launch under a profiler.
    Profile,
}

impl RunKind {
    /// Every kind, in the order a UI would list them.
    pub const ALL: [RunKind; 4] = [
        RunKind::App,
        RunKind::Test,
        RunKind::Debug,
        RunKind::Profile,
    ];

    /// Stable key used by the persisted format.
    pub fn key(self) -> &'static str {
        match self {
            RunKind::App => "app",
            RunKind::Test => "test",
            RunKind::Debug => "debug",
            RunKind::Profile => "profile",
        }
    }

    /// Parse a key written by [`RunKind::key`].
    pub fn from_key(key: &str) -> Option<RunKind> {
        match key {
            "app" => Some(RunKind::App),
            "test" => Some(RunKind::Test),
            "debug" => Some(RunKind::Debug),
            "profile" => Some(RunKind::Profile),
            _ => None,
        }
    }

    /// Human-readable label for menus and tooltips.
    pub fn label(self) -> &'static str {
        match self {
            RunKind::App => "App",
            RunKind::Test => "Test",
            RunKind::Debug => "Debug",
            RunKind::Profile => "Profile",
        }
    }
}

/// One executed launch, copied out of its run configuration when it started.
///
/// A snapshot is intentionally independent of the live configuration list:
/// the configuration may be edited or deleted afterwards, while a rerun has
/// to reproduce what actually happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSnapshot {
    /// Display name of the configuration at the time it ran.
    pub name: String,
    /// What was launched.
    pub kind: RunKind,
    /// Gradle module, for example `app`.
    pub module: String,
    /// Gradle task that built the artifact, for example `app:assembleDebug`.
    pub task: String,
    /// ADB serial the run targeted, when one was pinned.
    pub device: Option<String>,
    /// Activity component, when the run started a specific one.
    pub activity: Option<String>,
    /// Extra launch arguments in order.
    pub arguments: Vec<String>,
    /// Seconds since the Unix epoch when the run started.
    pub timestamp: u64,
}

impl RunSnapshot {
    /// A snapshot with no device, activity or extra arguments.
    pub fn new(
        name: impl Into<String>,
        kind: RunKind,
        module: impl Into<String>,
        task: impl Into<String>,
        timestamp: u64,
    ) -> Self {
        RunSnapshot {
            name: name.into(),
            kind,
            module: module.into(),
            task: task.into(),
            device: None,
            activity: None,
            arguments: Vec::new(),
            timestamp,
        }
    }

    /// Attach the ADB serial the run targeted.
    pub fn with_device(mut self, serial: impl Into<String>) -> Self {
        self.device = Some(serial.into());
        self
    }

    /// Attach the activity component the run started.
    pub fn with_activity(mut self, activity: impl Into<String>) -> Self {
        self.activity = Some(activity.into());
        self
    }

    /// Attach extra launch arguments.
    pub fn with_arguments(mut self, arguments: Vec<String>) -> Self {
        self.arguments = arguments;
        self
    }

    /// The Gradle task this run executed, falling back to the module name.
    pub fn build_label(&self) -> &str {
        if self.task.is_empty() {
            &self.module
        } else {
            &self.task
        }
    }

    /// Whether this snapshot describes the configuration `name` of `kind`.
    ///
    /// Name and kind together identify a configuration: an app launch and a
    /// debug launch may legitimately share a name.
    pub fn matches(&self, name: &str, kind: RunKind) -> bool {
        self.name == name && self.kind == kind
    }
}

/// Where the data for a rerun comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RerunSource {
    /// Nothing has run yet, so there is nothing to rerun.
    Empty,
    /// The configuration still exists; its current settings can be used.
    Live,
    /// The configuration was renamed or deleted; the saved snapshot is the
    /// only faithful copy of the launch.
    Snapshot,
}

/// Number of runs kept when the history file does not say otherwise.
pub const DEFAULT_CAPACITY: usize = 20;

/// Escape one text field for the line format.
///
/// Backslash, tab, newline and carriage return are the only characters that
/// would break a line, so they are the only ones escaped.
pub fn escape_field(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

/// Reverse [`escape_field`].
///
/// Returns `None` for a dangling backslash or an unknown escape, which marks
/// the whole line as malformed instead of silently changing the value.
pub fn unescape_field(value: &str) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next()? {
            '\\' => out.push('\\'),
            't' => out.push('\t'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            _ => return None,
        }
    }
    Some(out)
}

/// Encode one run as a single line, without the trailing newline.
pub fn encode(run: &RunSnapshot) -> String {
    let mut out = String::new();
    out.push_str(&run.timestamp.to_string());
    out.push('\t');
    out.push_str(run.kind.key());

    for field in [&run.name, &run.module, &run.task] {
        out.push('\t');
        out.push_str(&escape_field(field));
    }
    for field in [run.device.as_deref(), run.activity.as_deref()] {
        out.push('\t');
        out.push_str(&escape_field(field.unwrap_or("")));
    }

    out.push('\t');
    out.push_str(&run.arguments.len().to_string());
    for argument in &run.arguments {
        out.push('\t');
        out.push_str(&escape_field(argument));
    }
    out
}

/// Decode one line written by [`encode`].
///
/// Returns `None` for an empty line, a bad timestamp or kind, a missing
/// argument, an invalid escape or trailing junk. It never panics.
pub fn decode(line: &str) -> Option<RunSnapshot> {
    // Accept files written on Windows without teaching the format about CRLF.
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.is_empty() {
        return None;
    }
    let mut fields = line.split('\t');
    let timestamp = fields.next()?.parse::<u64>().ok()?;
    let kind = RunKind::from_key(fields.next()?)?;
    let name = unescape_field(fields.next()?)?;
    let module = unescape_field(fields.next()?)?;
    let task = unescape_field(fields.next()?)?;
    let device = unescape_field(fields.next()?)?;
    let activity = unescape_field(fields.next()?)?;
    let argument_count = fields.next()?.parse::<usize>().ok()?;

    let mut arguments = Vec::new();
    for _ in 0..argument_count {
        // An absurd count cannot spin: `next` runs out of fields and the `?`
        // returns from the first missing one.
        arguments.push(unescape_field(fields.next()?)?);
    }
    if fields.next().is_some() {
        return None;
    }

    Some(RunSnapshot {
        name,
        kind,
        module,
        task,
        device: (!device.is_empty()).then_some(device),
        activity: (!activity.is_empty()).then_some(activity),
        arguments,
        timestamp,
    })
}

/// Bounded, most-recent-first history of executed runs.
///
/// Recording the same name and kind again moves that run to the front instead
/// of keeping two rows for the same configuration. The oldest entries fall off
/// the back once `capacity` is reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunHistory {
    entries: Vec<RunSnapshot>,
    capacity: usize,
}

impl Default for RunHistory {
    fn default() -> Self {
        RunHistory::new()
    }
}

impl RunHistory {
    /// An empty history with [`DEFAULT_CAPACITY`] slots.
    pub fn new() -> Self {
        RunHistory::with_capacity(DEFAULT_CAPACITY)
    }

    /// An empty history keeping at most `capacity` runs (at least one).
    pub fn with_capacity(capacity: usize) -> Self {
        RunHistory {
            entries: Vec::new(),
            capacity: capacity.max(1),
        }
    }

    /// Maximum number of runs kept.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of recorded runs.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing has been recorded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Recorded runs, most recent first.
    pub fn entries(&self) -> &[RunSnapshot] {
        &self.entries
    }

    /// Record an executed run and return whatever it displaced.
    ///
    /// Displaced entries are the replaced older run of the same name and kind
    /// (if any) followed by runs evicted by the capacity limit, oldest first.
    pub fn record(&mut self, run: RunSnapshot) -> Vec<RunSnapshot> {
        let mut removed = Vec::new();
        if let Some(index) = self
            .entries
            .iter()
            .position(|kept| kept.matches(&run.name, run.kind))
        {
            removed.push(self.entries.remove(index));
        }
        self.entries.insert(0, run);
        while self.entries.len() > self.capacity {
            match self.entries.pop() {
                Some(dropped) => removed.push(dropped),
                None => break,
            }
        }
        removed
    }

    /// The run a plain "Rerun" repeats.
    pub fn last(&self) -> Option<&RunSnapshot> {
        self.entries.first()
    }

    /// Alias of [`RunHistory::last`] that names its use.
    pub fn rerun_target(&self) -> Option<&RunSnapshot> {
        self.last()
    }

    /// Most recent run of `kind`.
    pub fn last_of_kind(&self, kind: RunKind) -> Option<&RunSnapshot> {
        self.entries.iter().find(|run| run.kind == kind)
    }

    /// The first `count` runs, clamped to what exists.
    pub fn recent(&self, count: usize) -> &[RunSnapshot] {
        &self.entries[..count.min(self.entries.len())]
    }

    /// Most recent run recorded under `name`, whatever its kind.
    pub fn find(&self, name: &str) -> Option<&RunSnapshot> {
        self.entries.iter().find(|run| run.name == name)
    }

    /// Remove the most recent run recorded under `name`.
    pub fn remove(&mut self, name: &str) -> Option<RunSnapshot> {
        let index = self.entries.iter().position(|run| run.name == name)?;
        Some(self.entries.remove(index))
    }

    /// Forget every recorded run.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Change the capacity, returning the entries dropped immediately.
    ///
    /// Dropped entries are returned oldest first, and a capacity of zero is
    /// treated as one because an empty history could never rerun anything.
    pub fn set_capacity(&mut self, capacity: usize) -> Vec<RunSnapshot> {
        self.capacity = capacity.max(1);
        let mut dropped = Vec::new();
        while self.entries.len() > self.capacity {
            match self.entries.pop() {
                Some(run) => dropped.push(run),
                None => break,
            }
        }
        dropped
    }

    /// Whether the rerun target no longer exists among the live
    /// configurations, given as `(name, kind)` pairs.
    ///
    /// A stale target is not an error: the snapshot still has everything the
    /// launch needs, but the UI should say the configuration was deleted.
    pub fn is_stale(&self, live: &[(&str, RunKind)]) -> bool {
        match self.last() {
            None => false,
            Some(run) => !live.iter().any(|(name, kind)| run.matches(name, *kind)),
        }
    }

    /// Decide where a rerun should read its configuration from.
    pub fn rerun_source(&self, live: &[(&str, RunKind)]) -> RerunSource {
        match self.last() {
            None => RerunSource::Empty,
            Some(run) if live.iter().any(|(name, kind)| run.matches(name, *kind)) => {
                RerunSource::Live
            }
            Some(_) => RerunSource::Snapshot,
        }
    }

    /// Serialize the history in the format described in the module docs.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for run in &self.entries {
            out.push_str(&encode(run));
            out.push('\n');
        }
        out
    }

    /// Parse a history file, skipping malformed lines.
    ///
    /// Lines are read in order (newest first). Duplicate name-and-kind rows
    /// keep their first occurrence, and parsing stops at
    /// [`DEFAULT_CAPACITY`] entries. An empty or entirely malformed file
    /// yields an empty history, never an error.
    pub fn from_text(text: &str) -> Self {
        let mut history = RunHistory::new();
        let mut entries: Vec<RunSnapshot> = Vec::new();
        for line in text.lines() {
            let Some(run) = decode(line) else {
                continue;
            };
            if entries
                .iter()
                .any(|kept| kept.matches(&run.name, run.kind))
            {
                continue;
            }
            entries.push(run);
            if entries.len() >= history.capacity {
                break;
            }
        }
        history.entries = entries;
        history
    }

    /// One-line status such as `3 recorded run(s); last: app (app)`.
    pub fn summary(&self) -> String {
        match self.last() {
            None => "no recorded runs".to_string(),
            Some(run) => format!(
                "{} recorded run(s); last: {} ({})",
                self.entries.len(),
                run.name,
                run.kind.key()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str, kind: RunKind, task: &str, timestamp: u64) -> RunSnapshot {
        RunSnapshot::new(name, kind, "app", task, timestamp)
    }

    fn names(history: &RunHistory) -> Vec<&str> {
        history.entries().iter().map(|run| run.name.as_str()).collect()
    }

    #[test]
    fn empty_history_has_no_rerun_target() {
        let history = RunHistory::new();
        assert!(history.is_empty());
        assert_eq!(history.last(), None);
        assert_eq!(history.rerun_target(), None);
        assert_eq!(history.rerun_source(&[]), RerunSource::Empty);
        assert!(!history.is_stale(&[]));
    }

    #[test]
    fn recorded_run_becomes_the_rerun_target() {
        let mut history = RunHistory::new();
        let first = run("app", RunKind::App, "app:assembleDebug", 100);
        history.record(first.clone());
        assert_eq!(history.rerun_target(), Some(&first));
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn newest_run_is_listed_first() {
        let mut history = RunHistory::new();
        history.record(run("one", RunKind::App, "a", 1));
        history.record(run("two", RunKind::Test, "b", 2));
        history.record(run("three", RunKind::Debug, "c", 3));
        assert_eq!(names(&history), vec!["three", "two", "one"]);
    }

    #[test]
    fn recording_the_same_name_and_kind_replaces_the_older_entry() {
        let mut history = RunHistory::new();
        history.record(run("app", RunKind::App, "assembleDebug", 1));
        history.record(run("other", RunKind::App, "assembleDebug", 2));
        let removed = history.record(run("app", RunKind::App, "assembleRelease", 3));

        assert_eq!(history.len(), 2);
        assert_eq!(names(&history), vec!["app", "other"]);
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].task, "assembleDebug");
        assert_eq!(history.last().unwrap().task, "assembleRelease");
    }

    #[test]
    fn same_name_with_another_kind_is_a_separate_entry() {
        let mut history = RunHistory::new();
        history.record(run("app", RunKind::App, "assembleDebug", 1));
        history.record(run("app", RunKind::Debug, "assembleDebug", 2));
        assert_eq!(history.len(), 2);
        assert_eq!(history.last_of_kind(RunKind::App).unwrap().timestamp, 1);
        assert_eq!(history.last_of_kind(RunKind::Debug).unwrap().timestamp, 2);
    }

    #[test]
    fn history_is_bounded_by_capacity() {
        let mut history = RunHistory::with_capacity(2);
        history.record(run("one", RunKind::App, "a", 1));
        history.record(run("two", RunKind::App, "b", 2));
        let removed = history.record(run("three", RunKind::App, "c", 3));

        assert_eq!(names(&history), vec!["three", "two"]);
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].name, "one");
    }

    #[test]
    fn capacity_zero_still_keeps_one_run() {
        let mut history = RunHistory::with_capacity(0);
        assert_eq!(history.capacity(), 1);
        history.record(run("one", RunKind::App, "a", 1));
        history.record(run("two", RunKind::App, "b", 2));
        assert_eq!(names(&history), vec!["two"]);
    }

    #[test]
    fn set_capacity_returns_dropped_runs_oldest_first() {
        let mut history = RunHistory::new();
        history.record(run("one", RunKind::App, "a", 1));
        history.record(run("two", RunKind::App, "b", 2));
        history.record(run("three", RunKind::App, "c", 3));

        let dropped = history.set_capacity(1);
        assert_eq!(history.capacity(), 1);
        assert_eq!(names(&history), vec!["three"]);
        assert_eq!(
            dropped.iter().map(|run| run.name.as_str()).collect::<Vec<_>>(),
            vec!["one", "two"]
        );

        let dropped = history.set_capacity(5);
        assert!(dropped.is_empty());
        assert_eq!(history.capacity(), 5);
    }

    #[test]
    fn last_of_kind_finds_the_most_recent_of_that_kind() {
        let mut history = RunHistory::new();
        history.record(run("test-old", RunKind::Test, "test", 1));
        history.record(run("app", RunKind::App, "assemble", 2));
        history.record(run("test-new", RunKind::Test, "test", 3));
        assert_eq!(history.last_of_kind(RunKind::Test).unwrap().name, "test-new");
        assert!(history.last_of_kind(RunKind::Profile).is_none());
    }

    #[test]
    fn remove_takes_the_most_recent_named_run() {
        let mut history = RunHistory::new();
        history.record(run("app", RunKind::App, "a", 1));
        history.record(run("app", RunKind::Debug, "b", 2));
        let removed = history.remove("app").unwrap();
        assert_eq!(removed.kind, RunKind::Debug);
        assert_eq!(history.len(), 1);
        assert!(history.remove("missing").is_none());
    }

    #[test]
    fn recent_clamps_to_available_entries() {
        let mut history = RunHistory::new();
        history.record(run("one", RunKind::App, "a", 1));
        history.record(run("two", RunKind::App, "b", 2));
        assert_eq!(history.recent(1).len(), 1);
        assert_eq!(history.recent(10).len(), 2);
        assert!(history.recent(0).is_empty());
    }

    #[test]
    fn clear_empties_the_history() {
        let mut history = RunHistory::new();
        history.record(run("one", RunKind::App, "a", 1));
        history.clear();
        assert!(history.is_empty());
        assert_eq!(history.rerun_source(&[("one", RunKind::App)]), RerunSource::Empty);
    }

    #[test]
    fn rerun_source_prefers_the_live_configuration() {
        let mut history = RunHistory::new();
        history.record(run("app", RunKind::App, "a", 1));
        assert_eq!(
            history.rerun_source(&[("app", RunKind::App)]),
            RerunSource::Live
        );
        assert!(!history.is_stale(&[("app", RunKind::App)]));
    }

    #[test]
    fn rerun_source_falls_back_to_the_snapshot() {
        let mut history = RunHistory::new();
        history.record(run("app", RunKind::App, "a", 1));
        // Same name but a different kind is a different configuration.
        assert_eq!(
            history.rerun_source(&[("app", RunKind::Debug)]),
            RerunSource::Snapshot
        );
        assert!(history.is_stale(&[("app", RunKind::Debug)]));
        assert_eq!(history.rerun_source(&[]), RerunSource::Snapshot);
    }

    #[test]
    fn escape_round_trips_tabs_newlines_and_backslashes() {
        let raw = "a\tb\nc\r\nd\\e";
        let escaped = escape_field(raw);
        assert!(!escaped.contains('\t'));
        assert!(!escaped.contains('\n'));
        assert_eq!(unescape_field(&escaped).unwrap(), raw);
    }

    #[test]
    fn unescape_rejects_a_dangling_or_unknown_escape() {
        assert_eq!(unescape_field("plain"), Some("plain".to_string()));
        assert_eq!(unescape_field("bad\\"), None);
        assert_eq!(unescape_field("bad\\x"), None);
        assert_eq!(unescape_field("\\\\"), Some("\\".to_string()));
    }

    #[test]
    fn encode_and_decode_round_trip_a_full_run() {
        let original = run("my app", RunKind::Debug, "app:assembleDebug", 1_700_000_000)
            .with_device("emulator-5554")
            .with_activity("com.example/.MainActivity")
            .with_arguments(vec![
                "-Dfoo=bar baz".to_string(),
                "line\nbreak".to_string(),
                "tab\there".to_string(),
            ]);
        assert_eq!(decode(&encode(&original)), Some(original));
    }

    #[test]
    fn empty_device_and_activity_decode_as_none() {
        let original = run("app", RunKind::App, "assembleDebug", 7);
        let decoded = decode(&encode(&original)).unwrap();
        assert_eq!(decoded.device, None);
        assert_eq!(decoded.activity, None);
        assert!(decoded.arguments.is_empty());
    }

    #[test]
    fn text_round_trips_a_history() {
        let mut history = RunHistory::new();
        history.record(run("one", RunKind::App, "a", 1));
        history.record(run("two", RunKind::Test, "b", 2).with_arguments(vec!["x y".to_string()]));
        let text = history.to_text();
        assert!(text.ends_with('\n'));
        let restored = RunHistory::from_text(&text);
        assert_eq!(restored.entries(), history.entries());
    }

    #[test]
    fn from_text_skips_malformed_lines() {
        let good = encode(&run("good", RunKind::App, "task", 5));
        let text = [
            "not a run".to_string(),
            "abc\tapp\tn\tm\tt\t\t\t0".to_string(),          // bad timestamp
            "5\tsideways\tn\tm\tt\t\t\t0".to_string(),        // bad kind
            good.clone(),
            format!("{good}\ttrailing"),                       // trailing junk
            "5\tapp\tn\tm\tt\t\t\t2\tonly-one-arg".to_string(), // missing argument
            "5\tapp\tn\tm\tt\t\t\t0\t".to_string(),             // empty arg field
            String::new(),
        ]
        .join("\n");

        let history = RunHistory::from_text(&text);
        assert_eq!(names(&history), vec!["good"]);
    }

    #[test]
    fn from_text_accepts_crlf_and_skips_invalid_escapes() {
        let good = encode(&run("good", RunKind::App, "task", 5));
        let bad = "5\tapp\tna\\xme\tm\tt\t\t\t0";
        let text = format!("{good}\r\n{bad}\r\n");
        let history = RunHistory::from_text(&text);
        assert_eq!(names(&history), vec!["good"]);
    }

    #[test]
    fn from_text_keeps_the_first_duplicate_and_respects_capacity() {
        let mut lines = Vec::new();
        for index in 0..(DEFAULT_CAPACITY + 5) {
            lines.push(encode(&run(
                &format!("run-{index}"),
                RunKind::App,
                "task",
                index as u64,
            )));
        }
        // A duplicate of the first entry appears later in the file.
        lines.push(encode(&run("run-0", RunKind::App, "task", 99)));

        let history = RunHistory::from_text(&lines.join("\n"));
        assert_eq!(history.len(), DEFAULT_CAPACITY);
        assert_eq!(history.entries()[0].name, "run-0");
        assert_eq!(history.entries()[0].timestamp, 0);
        assert_eq!(history.entries().last().unwrap().name, "run-19");
    }

    #[test]
    fn decode_never_panics_on_odd_input() {
        let samples = [
            "",
            "\t",
            "\t\t\t\t\t\t\t\t",
            "1",
            "1\tapp",
            "1\tapp\tname",
            "18446744073709551616\tapp\tn\tm\tt\t\t\t0", // timestamp overflow
            "1\tapp\tn\tm\tt\t\t\t18446744073709551615",  // absurd arg count
            "1\tapp\tn\tm\tt\t\t\t0\\",
            "1\tapp\tn\tm\tt\t\t\t0\tbad\\",
            "1\tapp\tn\tm\tt\t\t\t-1",
            "\r",
            "\r\n\r\n",
        ];
        for sample in samples {
            let _ = decode(sample);
            let _ = unescape_field(sample);
        }
    }

    #[test]
    fn summary_names_the_last_run() {
        let mut history = RunHistory::new();
        assert_eq!(history.summary(), "no recorded runs");
        history.record(run("app", RunKind::App, "a", 1));
        history.record(run("debug-app", RunKind::Debug, "b", 2));
        assert_eq!(history.summary(), "2 recorded run(s); last: debug-app (debug)");
    }

    #[test]
    fn kind_keys_round_trip() {
        for kind in RunKind::ALL {
            assert_eq!(RunKind::from_key(kind.key()), Some(kind));
            assert!(!kind.label().is_empty());
        }
        assert_eq!(RunKind::from_key("unknown"), None);
    }
}
