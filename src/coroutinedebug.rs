//! Kotlin coroutine debug-dump parsing for the debugger's coroutine view
//! (catalog RS-208, "Kotlin coroutine debugging").
//!
//! # Format
//!
//! A coroutine dump is line-oriented text produced by
//! `kotlinx.coroutines.debug.DebugProbes.dumpCoroutines()` or by a JVM
//! debugger's coroutine panel. This parser is deliberately tolerant: it
//! recognises the common shapes and keeps everything else in
//! [`CoroutineDump::unparsed`] instead of failing the whole dump.
//!
//! ```text
//! Coroutine dump started:
//! =======================
//! kotlinx.coroutines.DefaultDispatcher
//!   "coroutine#1":StandaloneCoroutine{Active}@1a2b3c, state: SUSPENDED
//!     at kotlinx.coroutines.DispatchedTask.run(DispatchedTask.kt:108)
//!     at com.example.ui.MainViewModel.refresh(MainViewModel.kt:41)
//!   "coroutine#2":DeferredCoroutine{Active}@4d5e6f, state: RUNNING, dispatcher: Dispatchers.IO
//!     at com.example.data.Worker.run(Worker.kt:12)
//! Coroutine dump finished
//! ```
//!
//! * A **dispatcher line** names the dispatcher context for the entries that
//!   follow it: `kotlinx.coroutines.DefaultDispatcher`, `Dispatchers.IO` or
//!   `Dispatcher: Dispatchers.IO`.
//! * A **coroutine header** is an optional quoted name, a coroutine class, a
//!   braced job state, an optional `@hex` object id and optional
//!   `key: value` suffixes (`state:`, `last state:`, `dispatcher:`).
//! * A **stack frame** is `at class.method(File.kt:line)`, with or without the
//!   leading `at`, and may be followed by any number of frames belonging to the
//!   most recent header.
//! * Indentation of headers is preserved as [`CoroutineEntry::indent`] so a
//!   nested dump can be walked as a tree with [`CoroutineDump::roots`] and
//!   [`CoroutineDump::children`].
//!
//! Parsing never panics: malformed lines are collected verbatim.

use std::fmt;

/// One JVM stack frame from a coroutine dump.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackFrame {
    /// Fully qualified class name, e.g. `com.example.Foo$Inner`.
    pub class: String,
    /// Method name, e.g. `invokeSuspend`, `run` or `<init>`.
    pub method: String,
    /// Source file name when the dump provides one.
    pub file: Option<String>,
    /// 1-based source line when the dump provides one.
    pub line: Option<u32>,
}

impl StackFrame {
    /// Parse one frame line, with or without the leading `at `.
    ///
    /// Accepted locations are `File.kt:12`, `File.kt`, `Native Method` and
    /// `Unknown Source`. Anything that does not look like
    /// `qualified.Name.method(location)` returns `None`.
    pub fn parse(line: &str) -> Option<StackFrame> {
        let mut text = line.trim();
        if let Some(rest) = text.strip_prefix("at ") {
            text = rest.trim_start();
        }
        if !text.ends_with(')') {
            return None;
        }
        let open = text.rfind('(')?;
        if open == 0 {
            return None;
        }
        // Both parens are ASCII, so these byte offsets are char boundaries.
        let location = &text[open + 1..text.len() - 1];
        let qualified = text[..open].trim();
        let (class, method) = qualified.rsplit_once('.')?;
        if class.is_empty() || method.is_empty() {
            return None;
        }
        let (file, line) = split_location(location);
        Some(StackFrame {
            class: class.to_string(),
            method: method.to_string(),
            file,
            line,
        })
    }

    /// Whether the frame belongs to the coroutine machinery itself
    /// (`kotlinx.coroutines.*` or `kotlin.coroutines.*`).
    pub fn is_coroutine_internal(&self) -> bool {
        self.class.starts_with("kotlinx.coroutines.") || self.class.starts_with("kotlin.coroutines.")
    }
}

/// Split `File.kt:12` into a file and a line, keeping unparseable text as file.
fn split_location(location: &str) -> (Option<String>, Option<u32>) {
    let location = location.trim();
    if location.is_empty() || location == "Native Method" || location == "Unknown Source" {
        return (None, None);
    }
    match location.rsplit_once(':') {
        Some((file, number)) => {
            let file = file.trim();
            match number.trim().parse::<u32>() {
                Ok(line) => (
                    if file.is_empty() {
                        None
                    } else {
                        Some(file.to_string())
                    },
                    Some(line),
                ),
                Err(_) => (Some(location.to_string()), None),
            }
        }
        None => (Some(location.to_string()), None),
    }
}

impl fmt::Display for StackFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}(", self.class, self.method)?;
        match (&self.file, self.line) {
            (Some(file), Some(line)) => write!(f, "{file}:{line}")?,
            (Some(file), None) => f.write_str(file)?,
            (None, _) => f.write_str("Unknown Source")?,
        }
        f.write_str(")")
    }
}

/// Coarse coroutine/job family, read from the class name in a header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoroutineKind {
    /// `StandaloneCoroutine` - a `launch` without a parent job type.
    Standalone,
    /// `DeferredCoroutine` - the backing job of `async`.
    Deferred,
    /// `DispatchedCoroutine` - a coroutine started through a dispatcher.
    Dispatched,
    /// `BlockingCoroutine` - the root of `runBlocking`.
    Blocking,
    /// `ScopeCoroutine` - the job of `coroutineScope`/`supervisorScope`.
    Scope,
    /// `SupervisorJob`/`SupervisorCoroutine` - children fail independently.
    Supervisor,
    /// A plain `Job`.
    Job,
    /// Any other class name, kept verbatim.
    Other(String),
}

impl CoroutineKind {
    fn from_class(class: &str) -> CoroutineKind {
        let lower = class.to_ascii_lowercase();
        if lower.contains("deferred") {
            CoroutineKind::Deferred
        } else if lower.contains("dispatched") {
            CoroutineKind::Dispatched
        } else if lower.contains("blocking") {
            CoroutineKind::Blocking
        } else if lower.contains("scope") {
            CoroutineKind::Scope
        } else if lower.contains("supervisor") {
            CoroutineKind::Supervisor
        } else if lower.contains("standalone") {
            CoroutineKind::Standalone
        } else if lower.contains("job") {
            CoroutineKind::Job
        } else {
            CoroutineKind::Other(class.to_string())
        }
    }

    /// Short human-readable name for the family.
    pub fn label(&self) -> &str {
        match self {
            CoroutineKind::Standalone => "StandaloneCoroutine",
            CoroutineKind::Deferred => "DeferredCoroutine",
            CoroutineKind::Dispatched => "DispatchedCoroutine",
            CoroutineKind::Blocking => "BlockingCoroutine",
            CoroutineKind::Scope => "ScopeCoroutine",
            CoroutineKind::Supervisor => "SupervisorJob",
            CoroutineKind::Job => "Job",
            CoroutineKind::Other(class) => class.as_str(),
        }
    }
}

impl fmt::Display for CoroutineKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Lifecycle state of a coroutine or its backing job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoroutineState {
    /// Created but not started.
    New,
    /// The job is active.
    Active,
    /// The coroutine is actively executing (debugger state).
    Running,
    /// The coroutine is suspended at a suspension point.
    Suspended,
    /// The body finished, children are still running.
    Completing,
    /// Cancellation was requested.
    Cancelling,
    /// Cancelled and finished.
    Cancelled,
    /// Finished normally.
    Completed,
    /// The label was missing or not recognised.
    Unknown,
}

impl CoroutineState {
    /// Canonical label used when rendering.
    pub fn label(self) -> &'static str {
        match self {
            CoroutineState::New => "New",
            CoroutineState::Active => "Active",
            CoroutineState::Running => "Running",
            CoroutineState::Suspended => "Suspended",
            CoroutineState::Completing => "Completing",
            CoroutineState::Cancelling => "Cancelling",
            CoroutineState::Cancelled => "Cancelled",
            CoroutineState::Completed => "Completed",
            CoroutineState::Unknown => "Unknown",
        }
    }

    /// Whether the coroutine can no longer resume.
    pub fn is_terminal(self) -> bool {
        matches!(self, CoroutineState::Cancelled | CoroutineState::Completed)
    }

    /// Whether the coroutine is parked at a suspension point.
    pub fn is_suspended(self) -> bool {
        self == CoroutineState::Suspended
    }
}

impl fmt::Display for CoroutineState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Map a free-form state label (`Active`, `SUSPENDED (on latch)`, ...) to a state.
///
/// Matching is case-insensitive and looks at the first word only, so a label
/// with an explanatory tail still classifies. Unrecognised labels are
/// [`CoroutineState::Unknown`], never an error.
pub fn parse_state(label: &str) -> CoroutineState {
    let word = label
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .find(|part| !part.is_empty())
        .unwrap_or("");
    match word.to_ascii_uppercase().as_str() {
        "NEW" | "CREATED" => CoroutineState::New,
        "ACTIVE" => CoroutineState::Active,
        "RUNNING" | "RESUMED" => CoroutineState::Running,
        "SUSPENDED" => CoroutineState::Suspended,
        "COMPLETING" => CoroutineState::Completing,
        "CANCELLING" => CoroutineState::Cancelling,
        "CANCELLED" | "CANCELED" => CoroutineState::Cancelled,
        "COMPLETED" => CoroutineState::Completed,
        _ => CoroutineState::Unknown,
    }
}

/// One coroutine header plus the stack frames that followed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoroutineEntry {
    /// Quoted name such as `coroutine#1`, when the dump has one.
    pub name: Option<String>,
    /// Coarse family derived from the coroutine class name.
    pub kind: CoroutineKind,
    /// State written inside braces, e.g. `{Active}`.
    pub job_state: CoroutineState,
    /// Effective state: the `state:` suffix when present, else `job_state`.
    pub state: CoroutineState,
    /// Value of a `last state:` suffix, when present.
    pub last_state: Option<CoroutineState>,
    /// `@`-prefixed object identity, when it is valid hexadecimal.
    pub object_id: Option<u64>,
    /// Dispatcher from a suffix or from the nearest preceding dispatcher line.
    pub dispatcher: Option<String>,
    /// Leading whitespace width of the header, in columns (a tab counts as 4).
    pub indent: usize,
    /// Frames in dump order (innermost first).
    pub frames: Vec<StackFrame>,
}

impl CoroutineEntry {
    /// Whether this coroutine is parked at a suspension point.
    pub fn is_suspended(&self) -> bool {
        self.state.is_suspended()
    }

    /// First frame outside the coroutine machinery.
    ///
    /// This is the suspension point in user code for a suspended coroutine,
    /// or the top user frame for a running one.
    pub fn user_frame(&self) -> Option<&StackFrame> {
        self.frames.iter().find(|frame| !frame.is_coroutine_internal())
    }
}

/// A parsed coroutine dump.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoroutineDump {
    /// Parsed coroutine headers in dump order.
    pub entries: Vec<CoroutineEntry>,
    /// Lines that were neither headers, frames, dispatchers nor separators.
    pub unparsed: Vec<String>,
}

impl CoroutineDump {
    /// Parse a coroutine dump, keeping unrecognised lines in `unparsed`.
    pub fn parse(text: &str) -> CoroutineDump {
        let mut dump = CoroutineDump::default();
        let mut dispatcher: Option<String> = None;
        for raw in text.lines() {
            // `lines()` strips `\n` only, so a CRLF file leaves a trailing `\r`.
            let line = raw.trim_end_matches('\r');
            let trimmed = line.trim();
            if trimmed.is_empty() || is_header_line(trimmed) {
                continue;
            }
            if let Some(frame) = StackFrame::parse(line) {
                match dump.entries.last_mut() {
                    Some(entry) => entry.frames.push(frame),
                    None => dump.unparsed.push(line.to_string()),
                }
                continue;
            }
            if let Some(name) = dispatcher_name(line) {
                dispatcher = Some(name);
                continue;
            }
            match parse_entry(line) {
                Some(mut entry) => {
                    entry.indent = indent_columns(line);
                    if entry.dispatcher.is_none() {
                        entry.dispatcher = dispatcher.clone();
                    }
                    dump.entries.push(entry);
                }
                None => dump.unparsed.push(line.to_string()),
            }
        }
        dump
    }

    /// Whether no coroutine header was parsed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Nearest preceding entry with a smaller indent, i.e. the job parent.
    ///
    /// Returns `None` for a root entry or an out-of-range index.
    pub fn parent(&self, index: usize) -> Option<usize> {
        let entry = self.entries.get(index)?;
        self.entries[..index]
            .iter()
            .rposition(|candidate| candidate.indent < entry.indent)
    }

    /// Indices of entries without a parent, in dump order.
    pub fn roots(&self) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&index| self.parent(index).is_none())
            .collect()
    }

    /// Direct children of an entry, in dump order.
    pub fn children(&self, index: usize) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&candidate| self.parent(candidate) == Some(index))
            .collect()
    }

    /// Indices of entries whose effective state is suspended.
    pub fn suspended(&self) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.is_suspended())
            .map(|(index, _)| index)
            .collect()
    }

    /// First entry with exactly this quoted name.
    pub fn find_by_name(&self, name: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.name.as_deref() == Some(name))
    }

    /// Counts of entries by state group.
    pub fn summary(&self) -> DumpSummary {
        let mut summary = DumpSummary::default();
        for entry in &self.entries {
            summary.total += 1;
            match entry.state {
                CoroutineState::Active | CoroutineState::Running => summary.active += 1,
                CoroutineState::Suspended => summary.suspended += 1,
                CoroutineState::Cancelling | CoroutineState::Cancelled => summary.cancelled += 1,
                CoroutineState::Completed => summary.completed += 1,
                _ => summary.other += 1,
            }
        }
        summary
    }

    /// Render a normalised dump that parses back to the same entries.
    ///
    /// Header states are canonicalised, so an entry whose suffix state equals
    /// its braced state loses the redundant suffix on the round trip.
    pub fn render(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for CoroutineDump {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for entry in &self.entries {
            for _ in 0..entry.indent {
                f.write_str(" ")?;
            }
            if let Some(name) = &entry.name {
                write!(f, "\"{name}\":")?;
            }
            write!(f, "{}", entry.kind)?;
            write!(f, "{{{}}}", entry.job_state.label())?;
            if let Some(id) = entry.object_id {
                write!(f, "@{id:x}")?;
            }
            if entry.state != entry.job_state {
                write!(f, ", state: {}", entry.state.label())?;
            }
            if let Some(last) = entry.last_state {
                write!(f, ", last state: {}", last.label())?;
            }
            if let Some(dispatcher) = &entry.dispatcher {
                write!(f, ", dispatcher: {dispatcher}")?;
            }
            f.write_str("\n")?;
            for frame in &entry.frames {
                writeln!(f, "\tat {frame}")?;
            }
        }
        Ok(())
    }
}

/// Aggregate counts for a parsed dump.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DumpSummary {
    /// Number of coroutine entries.
    pub total: usize,
    /// Entries in `Active` or `Running`.
    pub active: usize,
    /// Entries in `Suspended`.
    pub suspended: usize,
    /// Entries in `Cancelling` or `Cancelled`.
    pub cancelled: usize,
    /// Entries in `Completed`.
    pub completed: usize,
    /// Everything else: `New`, `Completing`, `Unknown`.
    pub other: usize,
}

/// Parse a coroutine dump. Convenience wrapper for [`CoroutineDump::parse`].
pub fn parse_dump(text: &str) -> CoroutineDump {
    CoroutineDump::parse(text)
}

/// Whether a line is dump scaffolding rather than a coroutine record.
fn is_header_line(trimmed: &str) -> bool {
    trimmed.starts_with("Coroutine dump")
        || trimmed.starts_with("Dumping coroutines")
        || trimmed.chars().all(|c| c == '=' || c == '-' || c == ' ')
}

/// Columns of leading whitespace, counting a tab as four columns.
fn indent_columns(line: &str) -> usize {
    let mut columns = 0;
    for c in line.chars() {
        match c {
            ' ' => columns += 1,
            '\t' => columns += 4,
            _ => break,
        }
    }
    columns
}

/// Recognise a dispatcher-context line such as `Dispatchers.IO`.
fn dispatcher_name(line: &str) -> Option<String> {
    let text = line.trim();
    if text.is_empty() || text.contains('{') || text.contains('@') {
        return None;
    }
    if let Some(rest) = text.strip_prefix("Dispatcher:") {
        let rest = rest.trim();
        return if rest.is_empty() {
            None
        } else {
            Some(rest.to_string())
        };
    }
    if text.starts_with("Dispatchers.") && !text.contains(char::is_whitespace) {
        return Some(text.to_string());
    }
    let looks_like_dispatcher = text.ends_with("Dispatcher")
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '$' | '-'));
    if looks_like_dispatcher {
        Some(text.to_string())
    } else {
        None
    }
}

/// A coroutine class token: identifier characters only, e.g. `DeferredCoroutine`.
fn is_class_token(token: &str) -> bool {
    !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.'))
}

/// Text inside the first pair of double quotes, if any.
fn quoted_name(before: &str) -> Option<String> {
    let start = before.find('"')? + 1;
    let rest = &before[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Parse one coroutine header line.
///
/// Shape: `[indent]["name":]Class{JobState}[@hex][, key: value]*`.
fn parse_entry(line: &str) -> Option<CoroutineEntry> {
    let trimmed = line.trim();
    let open = trimmed.find('{')?;
    let close = open + 1 + trimmed[open + 1..].find('}')?;
    let before = trimmed[..open].trim();
    let brace_state = &trimmed[open + 1..close];

    let kind_token = before.rsplit(':').next().unwrap_or("").trim();
    let kind_token = kind_token
        .strip_prefix("Coroutine ")
        .unwrap_or(kind_token)
        .trim();
    if !is_class_token(kind_token) {
        return None;
    }
    let first = kind_token.chars().next()?;
    if !first.is_ascii_uppercase() {
        return None;
    }

    let rest = trimmed[close + 1..].trim_start();
    if !(rest.is_empty() || rest.starts_with('@') || rest.starts_with(',')) {
        return None;
    }

    let mut object_id = None;
    let mut suffix = rest;
    if let Some(after_at) = rest.strip_prefix('@') {
        let hex_len = after_at
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(after_at.len());
        if hex_len > 0 {
            // An overflowing id is kept as `None` rather than failing the entry.
            object_id = u64::from_str_radix(&after_at[..hex_len], 16).ok();
        }
        suffix = &after_at[hex_len..];
    }

    let mut state = None;
    let mut last_state = None;
    let mut dispatcher = None;
    for part in suffix.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((key, value)) = part.split_once(':') {
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            match key.as_str() {
                "state" => state = Some(parse_state(value)),
                "last state" => last_state = Some(parse_state(value)),
                "dispatcher" => {
                    if !value.is_empty() {
                        dispatcher = Some(value.to_string());
                    }
                }
                _ => {}
            }
        }
    }

    let job_state = parse_state(brace_state);
    let effective_state = match state {
        Some(CoroutineState::Unknown) | None => job_state,
        Some(state) => state,
    };
    Some(CoroutineEntry {
        name: quoted_name(before),
        kind: CoroutineKind::from_class(kind_token),
        job_state,
        state: effective_state,
        last_state,
        object_id,
        dispatcher,
        indent: 0,
        frames: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Flush-left on purpose: the indentation is part of the fixture.
    const SAMPLE: &str = "Coroutine dump started:
=======================
kotlinx.coroutines.DefaultDispatcher
  \"coroutine#1\":StandaloneCoroutine{Active}@1a2b3c, state: SUSPENDED
\tat kotlinx.coroutines.DispatchedTask.run(DispatchedTask.kt:108)
\tat com.example.ui.MainViewModel.refresh(MainViewModel.kt:41)
\tat com.example.data.Repo.load(Repo.kt:23)
  \"coroutine#2\":DeferredCoroutine{Active}@4d5e6f, state: RUNNING, dispatcher: Dispatchers.IO
\tat com.example.data.Worker.run(Worker.kt:12)
Dispatchers.IO
  Job:SupervisorJobImpl{Active}@7f8e9d
\tat com.example.App.init(App.kt:7)
Coroutine dump finished
";

    #[test]
    fn parses_a_realistic_dump() {
        let dump = CoroutineDump::parse(SAMPLE);
        assert_eq!(dump.entries.len(), 3);
        assert!(dump.unparsed.is_empty(), "unparsed: {:?}", dump.unparsed);
        let first = &dump.entries[0];
        assert_eq!(first.name.as_deref(), Some("coroutine#1"));
        assert_eq!(first.kind, CoroutineKind::Standalone);
        assert_eq!(first.job_state, CoroutineState::Active);
        assert_eq!(first.state, CoroutineState::Suspended);
        assert_eq!(first.object_id, Some(0x1a2b3c));
        assert_eq!(
            first.dispatcher.as_deref(),
            Some("kotlinx.coroutines.DefaultDispatcher")
        );
        assert_eq!(first.frames.len(), 3);
    }

    #[test]
    fn dispatchers_are_inherited_and_overridden() {
        let dump = CoroutineDump::parse(SAMPLE);
        // Explicit suffix wins over the surrounding dispatcher context.
        assert_eq!(
            dump.entries[1].dispatcher.as_deref(),
            Some("Dispatchers.IO")
        );
        // No suffix: the entry inherits the last dispatcher line.
        assert_eq!(dump.entries[2].dispatcher.as_deref(), Some("Dispatchers.IO"));
    }

    #[test]
    fn state_labels_are_case_insensitive_and_tolerant() {
        assert_eq!(parse_state("SUSPENDED"), CoroutineState::Suspended);
        assert_eq!(parse_state("suspended (on latch)"), CoroutineState::Suspended);
        assert_eq!(parse_state("Active"), CoroutineState::Active);
        assert_eq!(parse_state("Canceled"), CoroutineState::Cancelled);
        assert_eq!(parse_state("COMPLETING"), CoroutineState::Completing);
        assert_eq!(parse_state(""), CoroutineState::Unknown);
        assert_eq!(parse_state("???"), CoroutineState::Unknown);
    }

    #[test]
    fn parses_last_state_suffix() {
        let dump = CoroutineDump::parse("\"c\":Job{Active}@1, state: Active, last state: Cancelled");
        let entry = &dump.entries[0];
        assert_eq!(entry.last_state, Some(CoroutineState::Cancelled));
        assert_eq!(entry.state, CoroutineState::Active);
    }

    #[test]
    fn parses_stack_frames() {
        let frame = StackFrame::parse("\tat com.example.Foo$Inner.lambda$run$0(Foo.kt:12)")
            .expect("frame should parse");
        assert_eq!(frame.class, "com.example.Foo$Inner");
        assert_eq!(frame.method, "lambda$run$0");
        assert_eq!(frame.file.as_deref(), Some("Foo.kt"));
        assert_eq!(frame.line, Some(12));

        let frame =
            StackFrame::parse("at java.lang.Thread.run(Thread.java)").expect("frame without line");
        assert_eq!(frame.file.as_deref(), Some("Thread.java"));
        assert_eq!(frame.line, None);

        let frame = StackFrame::parse("at sun.reflect.NativeMethodAccessorImpl.invoke0(Native Method)")
            .expect("native frame");
        assert_eq!(frame.file, None);
        assert_eq!(frame.line, None);

        let frame = StackFrame::parse("at com.example.Bar.baz(Unknown Source)")
            .expect("unknown-source frame");
        assert_eq!(frame.file, None);
        assert_eq!(frame.line, None);
    }

    #[test]
    fn malformed_frames_are_rejected() {
        for bad in [
            "",
            "nonsense",
            "at foo.bar",
            "at (Foo.kt:1)",
            "at .method(Foo.kt:1)",
            "at foo.(Foo.kt:1)",
            "at foo.bar(Foo.kt:1",
        ] {
            assert!(StackFrame::parse(bad).is_none(), "{bad:?} should not parse");
        }
    }

    #[test]
    fn indentation_forms_a_tree() {
        let dump = CoroutineDump::parse(
            "\"root\":StandaloneCoroutine{Active}@a\n  \"child1\":DeferredCoroutine{Active}@b\n    \"grandchild\":DeferredCoroutine{Active}@c\n  \"child2\":DeferredCoroutine{Active}@d",
        );
        assert_eq!(dump.roots(), vec![0]);
        assert_eq!(dump.children(0), vec![1, 3]);
        assert_eq!(dump.children(1), vec![2]);
        assert_eq!(dump.parent(2), Some(1));
        assert_eq!(dump.parent(0), None);
        // Out-of-range indices are safe.
        assert_eq!(dump.parent(99), None);
        assert!(dump.children(99).is_empty());
    }

    #[test]
    fn summary_counts_states() {
        let dump = CoroutineDump::parse(SAMPLE);
        let summary = dump.summary();
        assert_eq!(summary.total, 3);
        assert_eq!(summary.active, 2);
        assert_eq!(summary.suspended, 1);
        assert_eq!(summary.cancelled, 0);
        assert_eq!(summary.completed, 0);
        assert_eq!(summary.other, 0);
    }

    #[test]
    fn finds_entries_by_name() {
        let dump = CoroutineDump::parse(SAMPLE);
        assert_eq!(dump.find_by_name("coroutine#2"), Some(1));
        assert_eq!(dump.find_by_name("missing"), None);
        assert_eq!(dump.suspended(), vec![0]);
    }

    #[test]
    fn user_frame_skips_coroutine_machinery() {
        let dump = CoroutineDump::parse(SAMPLE);
        let frame = dump.entries[0].user_frame().expect("user frame");
        assert_eq!(frame.class, "com.example.ui.MainViewModel");
        assert_eq!(frame.method, "refresh");
    }

    #[test]
    fn terminal_and_suspended_predicates() {
        assert!(CoroutineState::Cancelled.is_terminal());
        assert!(CoroutineState::Completed.is_terminal());
        assert!(!CoroutineState::Suspended.is_terminal());
        assert!(CoroutineState::Suspended.is_suspended());
        assert!(!CoroutineState::Active.is_suspended());
    }

    #[test]
    fn render_reparses_to_the_same_model() {
        let dump = CoroutineDump::parse(SAMPLE);
        let rendered = dump.render();
        let round = CoroutineDump::parse(&rendered);
        assert_eq!(round.entries.len(), dump.entries.len());
        for (original, reparsed) in dump.entries.iter().zip(round.entries.iter()) {
            assert_eq!(original.name, reparsed.name);
            assert_eq!(original.kind, reparsed.kind);
            assert_eq!(original.state, reparsed.state);
            assert_eq!(original.dispatcher, reparsed.dispatcher);
            assert_eq!(original.frames, reparsed.frames);
        }
        assert!(rendered
            .contains("at com.example.ui.MainViewModel.refresh(MainViewModel.kt:41)"));
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "{",
            "}",
            "@",
            "at ",
            "at ()",
            "at . ()",
            "at foo(",
            "\"unterminated:StandaloneCoroutine{Active}@zzzz",
            "Coroutine{",
            "{{{{{{",
            "@@@",
            ":",
            "\"a\"",
            "???",
            "   ",
            "\t\t",
            "\"x\":Job{Suspended}@ffffffffffffffffffffffff",
            "🚀{Active}@1",
            "at 🚀.🛠(🚀.kt:9)",
            "Job{Active}@, state:, last state:, dispatcher:",
        ];
        for sample in samples {
            let dump = CoroutineDump::parse(sample);
            let _ = dump.summary();
            let _ = dump.render();
            for index in 0..dump.entries.len() + 2 {
                let _ = dump.parent(index);
                let _ = dump.children(index);
            }
        }
    }

    #[test]
    fn every_prefix_of_a_dump_parses_without_panicking() {
        for end in 0..=SAMPLE.len() {
            if SAMPLE.is_char_boundary(end) {
                let _ = CoroutineDump::parse(&SAMPLE[..end]);
            }
        }
    }

    #[test]
    fn windows_line_endings_are_handled() {
        let crlf = SAMPLE.replace('\n', "\r\n");
        let dump = CoroutineDump::parse(&crlf);
        assert_eq!(dump.entries.len(), 3);
        assert!(dump.unparsed.is_empty(), "unparsed: {:?}", dump.unparsed);
        assert_eq!(
            dump.entries[0].frames[0].file.as_deref(),
            Some("DispatchedTask.kt")
        );
    }

    #[test]
    fn empty_input_is_an_empty_dump() {
        let dump = CoroutineDump::parse("");
        assert!(dump.is_empty());
        assert!(dump.unparsed.is_empty());
        assert_eq!(dump.summary(), DumpSummary::default());
        assert_eq!(dump.render(), "");
        assert_eq!(parse_dump(""), dump);
    }

    #[test]
    fn frames_without_a_header_are_unparsed() {
        let dump = CoroutineDump::parse("at a.B.c(C.kt:1)\n\"x\":Job{Active}@1");
        assert_eq!(dump.entries.len(), 1);
        assert_eq!(dump.unparsed, vec!["at a.B.c(C.kt:1)".to_string()]);
        assert!(dump.entries[0].frames.is_empty());
    }

    #[test]
    fn object_ids_are_hex_or_none() {
        let dump = CoroutineDump::parse(
            "\"a\":Job{Active}@1A2B\n\"b\":Job{Active}@zz\n\"c\":Job{Active}@",
        );
        assert_eq!(dump.entries[0].object_id, Some(0x1a2b));
        assert_eq!(dump.entries[1].object_id, None);
        assert_eq!(dump.entries[2].object_id, None);
    }

    #[test]
    fn dump_scaffolding_is_skipped() {
        let dump = CoroutineDump::parse(
            "Coroutine dump started:\n=====\n-----\nDumping coroutines:\nCoroutine dump finished",
        );
        assert!(dump.entries.is_empty());
        assert!(dump.unparsed.is_empty());
    }

    #[test]
    fn classifies_coroutine_kinds() {
        let dump = CoroutineDump::parse(
            "A:DeferredCoroutine{Active}@1\nB:SupervisorJobImpl{Active}@2\nC:ScopeCoroutine{Active}@3\nD:WeirdThing{Active}@4",
        );
        assert_eq!(dump.entries[0].kind, CoroutineKind::Deferred);
        assert_eq!(dump.entries[1].kind, CoroutineKind::Supervisor);
        assert_eq!(dump.entries[2].kind, CoroutineKind::Scope);
        assert_eq!(
            dump.entries[3].kind,
            CoroutineKind::Other("WeirdThing".to_string())
        );
        assert_eq!(dump.entries[3].kind.label(), "WeirdThing");
    }
}
