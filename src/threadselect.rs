//! Threads panel model: parse a JVM thread dump and switch the selected thread.
//!
//! Android Studio's debugger lists every thread of the suspended VM in the
//! Threads panel; picking a different row switches the Frames and Variables
//! panels to that thread's stack (parity item RS-218 "Switch suspended
//! thread"). This module is that model on its own: it parses a `jstack`-style
//! dump, keeps the selection stable across refreshes, and answers the panel's
//! queries without any GUI dependency.
//!
//! # Input format
//!
//! A dump is a sequence of thread sections. Each section starts with a quoted
//! name and its thread id, optionally followed by header fields, then the
//! `java.lang.Thread.State` line and the stack frames:
//!
//! ```text
//! "main" #1 prio=5 os_prio=0 tid=0x0000000000e5a800 nid=0x1a waiting on condition [0x0000000000e5f000]
//!    java.lang.Thread.State: TIMED_WAITING (sleeping)
//! 	at java.lang.Thread.sleep(Native Method)
//! 	at com.example.Main.main(Main.java:10)
//! ```
//!
//! - The name runs from the first quote to the last quote on the header line.
//! - `#<id>` is the thread id; a header without one is not a thread.
//! - `daemon` marks a daemon thread and `prio=<n>` its priority.
//! - Every other `key=value` field (`tid=`, `nid=`, `os_prio=`, `cpu=`, ...)
//!   and the trailing `[address]` are dropped. The remaining bare words are
//!   kept as lock text, e.g. `waiting on condition` or `in Object.wait()`.
//! - `at method(File.java:12)`, `at method(Native Method)` and
//!   `at method(Unknown Source)` lines become [`Frame`]s; `- locked <...>`
//!   lines and `... N more` elisions are not frames.
//!
//! Lines outside a thread (the dump preamble, deadlock reports) are ignored.
//! Malformed sections are skipped or degraded field by field: parsing
//! arbitrary text never panics. When two sections claim the same id the first
//! one wins, so selection by id stays unambiguous.
//!
//! Everything here is std only, so this module also compiles as its own crate
//! root for standalone verification.

use std::fmt;

/// Lifecycle state of a thread, as `java.lang.Thread.State` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThreadState {
    /// Created but not started yet.
    New,
    /// Executing, or ready to execute.
    Runnable,
    /// Waiting for a monitor lock held by another thread.
    Blocked,
    /// Waiting indefinitely for another thread to act.
    Waiting,
    /// Waiting for another thread with a timeout.
    TimedWaiting,
    /// Finished.
    Terminated,
    /// The dump used a label that is not one of the Java states.
    Unknown,
}

impl ThreadState {
    /// Map a `java.lang.Thread.State` label to a state.
    ///
    /// Comparison ignores case and surrounding whitespace. Anything the JVM
    /// might print in a future version degrades to [`ThreadState::Unknown`]
    /// instead of being lost or rejected.
    pub fn from_label(label: &str) -> ThreadState {
        match label.trim().to_ascii_uppercase().as_str() {
            "NEW" => ThreadState::New,
            "RUNNABLE" => ThreadState::Runnable,
            "BLOCKED" => ThreadState::Blocked,
            "WAITING" => ThreadState::Waiting,
            "TIMED_WAITING" => ThreadState::TimedWaiting,
            "TERMINATED" => ThreadState::Terminated,
            _ => ThreadState::Unknown,
        }
    }

    /// The Java constant name, e.g. `TIMED_WAITING`.
    pub fn label(self) -> &'static str {
        match self {
            ThreadState::New => "NEW",
            ThreadState::Runnable => "RUNNABLE",
            ThreadState::Blocked => "BLOCKED",
            ThreadState::Waiting => "WAITING",
            ThreadState::TimedWaiting => "TIMED_WAITING",
            ThreadState::Terminated => "TERMINATED",
            ThreadState::Unknown => "UNKNOWN",
        }
    }

    /// Lower-case wording used by the summary line.
    pub fn summary_name(self) -> &'static str {
        match self {
            ThreadState::New => "new",
            ThreadState::Runnable => "runnable",
            ThreadState::Blocked => "blocked",
            ThreadState::Waiting => "waiting",
            ThreadState::TimedWaiting => "timed waiting",
            ThreadState::Terminated => "terminated",
            ThreadState::Unknown => "unknown",
        }
    }
}

impl fmt::Display for ThreadState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// One stack frame from an `at ...` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// `pkg.Class.method`, as printed by the dump.
    pub method: String,
    /// Source file, e.g. `Main.java`; `None` when the dump gave no location.
    pub file: Option<String>,
    /// 1-based source line, when the dump gave a numeric one.
    pub line: Option<u32>,
    /// `at method(Native Method)`.
    pub native: bool,
}

impl Frame {
    /// Location part: `Main.java:10`, `Native Method`, `Unknown Source` or a
    /// bare file name.
    pub fn location(&self) -> String {
        if self.native {
            return "Native Method".to_string();
        }
        match (&self.file, self.line) {
            (Some(file), Some(line)) => format!("{file}:{line}"),
            (Some(file), None) => file.clone(),
            (None, _) => "Unknown Source".to_string(),
        }
    }

    /// Full frame text, e.g. `com.example.Main.main(Main.java:10)`.
    pub fn display(&self) -> String {
        format!("{}({})", self.method, self.location())
    }
}

/// One thread of the dump: identity, status and its stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadInfo {
    /// Id from `#<id>`; unique within a parsed list.
    pub id: u64,
    /// Quoted name, e.g. `main` or `OkHttp Dispatcher`.
    pub name: String,
    /// Whether the header carried the `daemon` marker.
    pub daemon: bool,
    /// `prio=<n>` when it fit in a byte.
    pub priority: Option<u8>,
    /// Header words that describe what the thread is doing, e.g.
    /// `waiting on condition`.
    pub lock: String,
    /// Parsed `java.lang.Thread.State`; `Unknown` when the dump omitted it.
    pub state: ThreadState,
    /// Text in parentheses after the state, e.g. `parking`.
    pub state_detail: String,
    /// Stack frames in dump order, top of the stack first.
    pub frames: Vec<Frame>,
}

impl ThreadInfo {
    /// Innermost frame, i.e. where the thread is executing right now.
    pub fn top_frame(&self) -> Option<&Frame> {
        self.frames.first()
    }

    /// Short identity, e.g. `main #1`.
    pub fn short_label(&self) -> String {
        format!("{} #{}", self.name, self.id)
    }

    /// One-line Threads panel entry:
    /// `main #1 WAITING at com.example.Main.main(Main.java:10)`.
    pub fn describe(&self) -> String {
        let mut out = self.short_label();
        if self.daemon {
            out.push_str(" daemon");
        }
        out.push(' ');
        out.push_str(self.state.label());
        if let Some(frame) = self.top_frame() {
            out.push_str(" at ");
            out.push_str(&frame.display());
        }
        out
    }
}

/// Parse the thread sections of a dump.
///
/// Sections keep dump order. A section without a quoted name or a numeric
/// `#<id>` is dropped, and a duplicated id keeps the first section.
pub fn parse_threads(text: &str) -> Vec<ThreadInfo> {
    let mut threads: Vec<ThreadInfo> = Vec::new();
    let mut current: Option<ThreadInfo> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('"') {
            // Any quoted line closes the previous section, even when it is a
            // malformed header or a deadlock report entry.
            if let Some(thread) = current.take() {
                push_thread(&mut threads, thread);
            }
            current = parse_header(line);
            continue;
        }
        let Some(thread) = current.as_mut() else {
            continue;
        };
        if line.starts_with("java.lang.Thread.State:") {
            apply_state_line(thread, line);
        } else if let Some(frame) = parse_frame(line) {
            thread.frames.push(frame);
        }
    }
    if let Some(thread) = current.take() {
        push_thread(&mut threads, thread);
    }
    threads
}

/// Parse one header line into a thread skeleton.
fn parse_header(line: &str) -> Option<ThreadInfo> {
    // The last quote on the line closes the name; taking the last one keeps
    // names that themselves contain a quote intact.
    let close = line.rfind('"')?;
    if close == 0 {
        return None;
    }
    let name = &line[1..close];
    if name.is_empty() {
        return None;
    }
    let mut id = None;
    let mut daemon = false;
    let mut priority = None;
    let mut lock_words: Vec<&str> = Vec::new();
    for token in line[close + 1..].split_whitespace() {
        if let Some(number) = token.strip_prefix('#') {
            id = number.parse::<u64>().ok();
        } else if token == "daemon" {
            daemon = true;
        } else if let Some(value) = token.strip_prefix("prio=") {
            priority = value.parse::<u8>().ok();
        } else if token.contains('=') {
            // tid=, nid=, os_prio=, cpu=, elapsed= ...: not shown in the panel.
        } else if token.starts_with('[') && token.ends_with(']') {
            // Native thread address.
        } else {
            lock_words.push(token);
        }
    }
    let id = id?;
    Some(ThreadInfo {
        id,
        name: name.to_string(),
        daemon,
        priority,
        lock: lock_words.join(" "),
        state: ThreadState::Unknown,
        state_detail: String::new(),
        frames: Vec::new(),
    })
}

/// Apply a `java.lang.Thread.State: LABEL (detail)` line to `thread`.
fn apply_state_line(thread: &mut ThreadInfo, line: &str) {
    let Some(rest) = line.strip_prefix("java.lang.Thread.State:") else {
        return;
    };
    let rest = rest.trim();
    let (label, detail) = match rest.find('(') {
        Some(open) => (
            rest[..open].trim(),
            rest[open..]
                .trim()
                .trim_start_matches('(')
                .trim_end_matches(')')
                .trim(),
        ),
        None => (rest, ""),
    };
    thread.state = ThreadState::from_label(label);
    thread.state_detail = detail.to_string();
}

/// Parse one `at ...` frame line; `None` for anything else.
fn parse_frame(line: &str) -> Option<Frame> {
    let body = line.strip_prefix("at ")?.trim();
    if body.is_empty() {
        return None;
    }
    let (method, location) = match body.rfind('(') {
        Some(open) if body.ends_with(')') => (&body[..open], Some(&body[open + 1..body.len() - 1])),
        _ => (body, None),
    };
    let method = method.trim();
    if method.is_empty() {
        return None;
    }
    let mut frame = Frame {
        method: method.to_string(),
        file: None,
        line: None,
        native: false,
    };
    if let Some(location) = location {
        let location = location.trim();
        if location.eq_ignore_ascii_case("native method") {
            frame.native = true;
        } else if let Some((file, line)) = location.rsplit_once(':') {
            frame.file = Some(file.trim().to_string());
            frame.line = line.trim().parse::<u32>().ok();
        } else if !location.is_empty() {
            frame.file = Some(location.to_string());
        }
    }
    Some(frame)
}

/// Append `thread` unless a section with the same id was already kept.
fn push_thread(threads: &mut Vec<ThreadInfo>, thread: ThreadInfo) {
    if threads.iter().any(|existing| existing.id == thread.id) {
        return;
    }
    threads.push(thread);
}

/// What a [`ThreadList::refresh`] did to the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshOutcome {
    /// The selected thread is still in the new dump (same id).
    Kept,
    /// The selected thread is gone; the thread at the old index was selected
    /// instead (clamped to the end when the list shrank).
    Fallback,
    /// No thread is selected after the refresh: nothing was selected before,
    /// or the new dump is empty.
    Cleared,
}

/// Filter applied by the Threads panel search box and its toggles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Case-insensitive substring matched against the thread name and the
    /// top frame method. Empty matches every thread.
    pub query: String,
    /// When set, only threads in this state pass.
    pub state: Option<ThreadState>,
    /// Hide daemon threads (JIT, GC and other VM workers).
    pub hide_daemon: bool,
}

impl Filter {
    /// Whether `thread` survives this filter.
    pub fn matches(&self, thread: &ThreadInfo) -> bool {
        if self.hide_daemon && thread.daemon {
            return false;
        }
        if let Some(state) = self.state {
            if thread.state != state {
                return false;
            }
        }
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        if thread.name.to_lowercase().contains(&query) {
            return true;
        }
        thread
            .top_frame()
            .map(|frame| frame.method.to_lowercase().contains(&query))
            .unwrap_or(false)
    }
}

/// Threads panel content plus the current selection.
///
/// The selection is an index, so adjacent-thread moves stay cheap, but it is
/// always exposed as a thread id so a refresh can recognise the same thread
/// even when the dump reordered it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadList {
    threads: Vec<ThreadInfo>,
    selected: Option<usize>,
}

impl ThreadList {
    /// An empty list with no selection.
    pub fn new() -> ThreadList {
        ThreadList::default()
    }

    /// Wrap already parsed threads; nothing is selected yet.
    pub fn from_threads(threads: Vec<ThreadInfo>) -> ThreadList {
        ThreadList {
            threads,
            selected: None,
        }
    }

    /// Parse a dump and wrap it; nothing is selected yet.
    pub fn parse(text: &str) -> ThreadList {
        ThreadList::from_threads(parse_threads(text))
    }

    /// Number of threads.
    pub fn len(&self) -> usize {
        self.threads.len()
    }

    /// Whether the dump had no usable thread section.
    pub fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }

    /// All threads in dump order.
    pub fn threads(&self) -> &[ThreadInfo] {
        &self.threads
    }

    /// The thread with `id`, if any.
    pub fn get(&self, id: u64) -> Option<&ThreadInfo> {
        self.threads.iter().find(|thread| thread.id == id)
    }

    /// Position of the thread with `id` in dump order.
    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.threads.iter().position(|thread| thread.id == id)
    }

    /// Index of the selected thread.
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// Id of the selected thread.
    pub fn selected_id(&self) -> Option<u64> {
        self.selected
            .and_then(|index| self.threads.get(index))
            .map(|thread| thread.id)
    }

    /// The selected thread.
    pub fn selected(&self) -> Option<&ThreadInfo> {
        self.selected.and_then(|index| self.threads.get(index))
    }

    /// Select the thread with `id`.
    ///
    /// Returns `false` and leaves the selection untouched when the id is not
    /// in the list (the panel keeps showing the old thread until a refresh).
    pub fn select(&mut self, id: u64) -> bool {
        match self.index_of(id) {
            Some(index) => {
                self.selected = Some(index);
                true
            }
            None => false,
        }
    }

    /// Select by position in dump order.
    ///
    /// Returns `false` and leaves the selection untouched when out of range.
    pub fn select_index(&mut self, index: usize) -> bool {
        if index < self.threads.len() {
            self.selected = Some(index);
            true
        } else {
            false
        }
    }

    /// Select the next thread, wrapping past the end; with nothing selected
    /// this selects the first thread. Returns the new id.
    pub fn select_next(&mut self) -> Option<u64> {
        let len = self.threads.len();
        if len == 0 {
            self.selected = None;
            return None;
        }
        let index = match self.selected {
            Some(current) if current + 1 < len => current + 1,
            _ => 0,
        };
        self.selected = Some(index);
        Some(self.threads[index].id)
    }

    /// Select the previous thread, wrapping before the start; with nothing
    /// selected this selects the last thread. Returns the new id.
    pub fn select_prev(&mut self) -> Option<u64> {
        let len = self.threads.len();
        if len == 0 {
            self.selected = None;
            return None;
        }
        let index = match self.selected {
            Some(current) if current > 0 && current < len => current - 1,
            _ => len - 1,
        };
        self.selected = Some(index);
        Some(self.threads[index].id)
    }

    /// Forget the selection.
    pub fn clear_selection(&mut self) {
        self.selected = None;
    }

    /// Replace the threads with a fresh parse of `text`, keeping the selection
    /// on the same thread whenever it still exists.
    pub fn refresh(&mut self, text: &str) -> RefreshOutcome {
        let previous_id = self.selected_id();
        let previous_index = self.selected;
        self.threads = parse_threads(text);
        match previous_id {
            Some(id) => match self.index_of(id) {
                Some(index) => {
                    self.selected = Some(index);
                    RefreshOutcome::Kept
                }
                None if self.threads.is_empty() => {
                    self.selected = None;
                    RefreshOutcome::Cleared
                }
                None => {
                    let index = previous_index
                        .unwrap_or(0)
                        .min(self.threads.len().saturating_sub(1));
                    self.selected = Some(index);
                    RefreshOutcome::Fallback
                }
            },
            None => {
                self.selected = None;
                RefreshOutcome::Cleared
            }
        }
    }

    /// Indices of the threads that pass `filter`, in dump order.
    ///
    /// Filtering is a view concern: the selection is not changed when the
    /// selected thread is filtered out, so clearing the filter brings it back.
    pub fn visible(&self, filter: &Filter) -> Vec<usize> {
        self.threads
            .iter()
            .enumerate()
            .filter(|(_, thread)| filter.matches(thread))
            .map(|(index, _)| index)
            .collect()
    }

    /// Non-zero state counts in [`ThreadState`] declaration order.
    pub fn counts(&self) -> Vec<(ThreadState, usize)> {
        const ORDER: [ThreadState; 7] = [
            ThreadState::New,
            ThreadState::Runnable,
            ThreadState::Blocked,
            ThreadState::Waiting,
            ThreadState::TimedWaiting,
            ThreadState::Terminated,
            ThreadState::Unknown,
        ];
        ORDER
            .iter()
            .filter_map(|&state| {
                let count = self.threads.iter().filter(|thread| thread.state == state).count();
                (count > 0).then_some((state, count))
            })
            .collect()
    }

    /// One-line summary for the panel toolbar:
    /// `4 threads: 1 runnable, 1 blocked, 1 waiting, 1 timed waiting`.
    pub fn summary_line(&self) -> String {
        if self.threads.is_empty() {
            return "no threads".to_string();
        }
        let parts: Vec<String> = self
            .counts()
            .iter()
            .map(|(state, count)| format!("{count} {}", state.summary_name()))
            .collect();
        format!(
            "{} thread{}: {}",
            self.threads.len(),
            if self.threads.len() == 1 { "" } else { "s" },
            parts.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Realistic jstack dump: four threads, one daemon, every state kind used
    /// by the panel, plus native, source and elided frames.
    const DUMP: &str = "\
2026-05-12 10:24:11
Full thread dump OpenJDK 64-Bit Server VM (17.0.9+9 mixed mode):

\"main\" #1 prio=5 os_prio=0 tid=0x0000000000e5a800 nid=0x1a waiting on condition [0x0000000000e5f000]
   java.lang.Thread.State: TIMED_WAITING (sleeping)
\tat java.lang.Thread.sleep(Native Method)
\tat java.lang.Thread.sleep(Thread.java:490)
\tat com.example.Main.main(Main.java:10)

\"OkHttp Dispatcher\" #22 daemon prio=5 os_prio=0 tid=0x0000000000f1c000 nid=0x2b waiting on condition [0x0000000000f1e000]
   java.lang.Thread.State: WAITING (parking)
\tat jdk.internal.misc.Unsafe.park(Native Method)
\tat java.util.concurrent.locks.LockSupport.park(LockSupport.java:211)
\tat okhttp3.Dispatcher$1.run(Dispatcher.kt:42)

\"RenderThread\" #45 prio=7 os_prio=0 tid=0x00000000012a4000 nid=0x33 runnable [0x00000000012a5000]
   java.lang.Thread.State: RUNNABLE
\tat android.view.Choreographer.doFrame(Choreographer.java:937)
\t... 12 more

\"worker-1\" #46 prio=5 os_prio=0 tid=0x00000000012b0000 nid=0x34 waiting for monitor entry [0x00000000012b1000]
   java.lang.Thread.State: BLOCKED (on object monitor)
\tat com.example.Cache.put(Cache.java:88)
\t- waiting to lock <0x000000076b2c3a10> (a java.util.HashMap)
";

    #[test]
    fn parses_threads_with_state_frames_and_header_fields() {
        let list = ThreadList::parse(DUMP);
        assert_eq!(list.len(), 4);
        let ids: Vec<u64> = list.threads().iter().map(|thread| thread.id).collect();
        assert_eq!(ids, vec![1, 22, 45, 46]);

        let main = list.get(1).expect("main thread");
        assert_eq!(main.name, "main");
        assert_eq!(main.state, ThreadState::TimedWaiting);
        assert_eq!(main.state_detail, "sleeping");
        assert_eq!(main.lock, "waiting on condition");
        assert_eq!(main.priority, Some(5));
        assert!(!main.daemon);
        assert_eq!(main.frames.len(), 3);
        assert!(main.frames[0].native);
        assert_eq!(main.frames[2].file.as_deref(), Some("Main.java"));
        assert_eq!(main.frames[2].line, Some(10));

        let okhttp = list.get(22).expect("dispatcher");
        assert!(okhttp.daemon);
        assert_eq!(okhttp.state, ThreadState::Waiting);
        assert_eq!(okhttp.frames.len(), 3);

        let render = list.get(45).expect("render thread");
        assert_eq!(render.state, ThreadState::Runnable);
        // `... 12 more` is an elision, not a frame.
        assert_eq!(render.frames.len(), 1);

        let worker = list.get(46).expect("worker");
        assert_eq!(worker.state, ThreadState::Blocked);
        assert_eq!(worker.lock, "waiting for monitor entry");
        // `- waiting to lock ...` is lock detail, not a frame either.
        assert_eq!(worker.frames.len(), 1);
    }

    #[test]
    fn preamble_and_trailing_deadlock_report_are_ignored() {
        let text = format!(
            "{DUMP}\nFound one Java-level deadlock:\n\"worker-1\":\n  waiting to lock monitor 0x1 (object 0x2, a java.util.HashMap),\n  which is held by \"main\"\n"
        );
        let list = ThreadList::parse(&text);
        assert_eq!(list.len(), 4);
        assert_eq!(list.get(46).expect("worker").frames.len(), 1);
    }

    #[test]
    fn unterminated_header_is_skipped_and_later_threads_still_parse() {
        let text = "\"broken #1 prio=5\n\"ok\" #2 prio=5\n   java.lang.Thread.State: RUNNABLE\n";
        let list = ThreadList::parse(text);
        assert_eq!(list.len(), 1);
        assert_eq!(list.threads()[0].name, "ok");
        assert_eq!(list.threads()[0].state, ThreadState::Runnable);
    }

    #[test]
    fn header_without_id_is_not_a_thread() {
        let text = "\"anonymous\" prio=5\n\"real\" #7\n";
        let list = ThreadList::parse(text);
        assert_eq!(list.len(), 1);
        assert_eq!(list.threads()[0].id, 7);
    }

    #[test]
    fn duplicate_thread_ids_keep_the_first_section() {
        let text = "\"first\" #3\n\"second\" #3\n\"third\" #4\n";
        let list = ThreadList::parse(text);
        assert_eq!(list.len(), 2);
        assert_eq!(list.get(3).expect("first kept").name, "first");
        assert_eq!(list.get(4).expect("third").name, "third");
    }

    #[test]
    fn unknown_state_label_degrades_to_unknown_with_detail() {
        let text = "\"t\" #1\n   java.lang.Thread.State: TRANSITIONING (yield)\n";
        let list = ThreadList::parse(text);
        let thread = &list.threads()[0];
        assert_eq!(thread.state, ThreadState::Unknown);
        assert_eq!(thread.state_detail, "yield");
    }

    #[test]
    fn frames_without_a_location_keep_the_bare_method() {
        let text = "\"t\" #1\n\tat nativePoll\n\tat com.example.Foo.bar(Unknown Source)\n\tat com.example.Foo.baz(Foo.kt:12)\n";
        let list = ThreadList::parse(text);
        let frames = &list.threads()[0].frames;
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].method, "nativePoll");
        assert_eq!(frames[0].location(), "Unknown Source");
        assert_eq!(frames[1].file.as_deref(), Some("Unknown Source"));
        assert_eq!(frames[1].line, None);
        assert_eq!(frames[2].location(), "Foo.kt:12");
    }

    #[test]
    fn header_fields_are_classified_and_unknown_fields_do_not_leak_into_lock_text() {
        let text =
            "\"t\" #5 daemon prio=300 os_prio=0 cpu=12.5ms elapsed=1.2s tid=0x1 nid=0x2 in Object.wait() [0x3]\n";
        let list = ThreadList::parse(text);
        let thread = &list.threads()[0];
        assert!(thread.daemon);
        // 300 does not fit in a u8, so the priority is dropped, not truncated.
        assert_eq!(thread.priority, None);
        assert_eq!(thread.lock, "in Object.wait()");
    }

    #[test]
    fn state_labels_map_to_the_java_thread_states() {
        assert_eq!(ThreadState::from_label("RUNNABLE"), ThreadState::Runnable);
        assert_eq!(
            ThreadState::from_label(" timed_waiting "),
            ThreadState::TimedWaiting
        );
        assert_eq!(ThreadState::from_label("BLOCKED"), ThreadState::Blocked);
        assert_eq!(ThreadState::from_label("WAITING"), ThreadState::Waiting);
        assert_eq!(ThreadState::from_label("NEW"), ThreadState::New);
        assert_eq!(ThreadState::from_label("TERMINATED"), ThreadState::Terminated);
        assert_eq!(ThreadState::from_label("bogus"), ThreadState::Unknown);
        assert_eq!(ThreadState::TimedWaiting.label(), "TIMED_WAITING");
        assert_eq!(ThreadState::TimedWaiting.to_string(), "TIMED_WAITING");
    }

    #[test]
    fn select_switches_thread_by_id_and_keeps_a_missing_selection() {
        let mut list = ThreadList::parse(DUMP);
        assert_eq!(list.selected_id(), None);
        assert!(list.select(22));
        assert_eq!(list.selected_id(), Some(22));
        assert_eq!(
            list.selected().expect("selected thread").name,
            "OkHttp Dispatcher"
        );
        // A stale id must not lose the current thread.
        assert!(!list.select(999));
        assert_eq!(list.selected_id(), Some(22));
        assert!(list.select_index(0));
        assert_eq!(list.selected_id(), Some(1));
        assert!(!list.select_index(9));
        assert_eq!(list.selected_id(), Some(1));
    }

    #[test]
    fn next_and_prev_wrap_around_the_thread_list() {
        let mut list = ThreadList::parse(DUMP);
        assert_eq!(list.select_next(), Some(1));
        assert_eq!(list.select_next(), Some(22));
        assert_eq!(list.select_prev(), Some(1));
        // Before the first entry wraps to the last one.
        assert_eq!(list.select_prev(), Some(46));
        assert_eq!(list.select_next(), Some(1));
    }

    #[test]
    fn an_empty_list_has_nothing_to_select() {
        let mut list = ThreadList::parse("");
        assert!(list.is_empty());
        assert_eq!(list.select_next(), None);
        assert_eq!(list.select_prev(), None);
        assert_eq!(list.selected_id(), None);
        assert!(!list.select(1));
    }

    #[test]
    fn refresh_keeps_the_selected_thread_when_it_survives_reordering() {
        let mut list = ThreadList::parse(DUMP);
        assert!(list.select(45));
        let reordered = "\"worker-1\" #46\n\"RenderThread\" #45\n\"main\" #1\n";
        assert_eq!(list.refresh(reordered), RefreshOutcome::Kept);
        assert_eq!(list.selected_id(), Some(45));
        assert_eq!(list.selected_index(), Some(1));
    }

    #[test]
    fn refresh_falls_back_to_the_nearest_index_when_the_thread_is_gone() {
        let mut list = ThreadList::parse(DUMP);
        assert!(list.select(22)); // index 1
        let without_okhttp = "\"main\" #1\n\"RenderThread\" #45\n\"worker-1\" #46\n";
        assert_eq!(list.refresh(without_okhttp), RefreshOutcome::Fallback);
        assert_eq!(list.selected_id(), Some(45)); // old index 1, clamped
    }

    #[test]
    fn refresh_to_an_empty_dump_clears_the_selection() {
        let mut list = ThreadList::parse(DUMP);
        assert!(list.select(1));
        assert_eq!(list.refresh(""), RefreshOutcome::Cleared);
        assert!(list.is_empty());
        assert_eq!(list.selected_id(), None);
    }

    #[test]
    fn refresh_without_a_previous_selection_stays_cleared() {
        let mut list = ThreadList::parse(DUMP);
        assert_eq!(list.refresh(DUMP), RefreshOutcome::Cleared);
        assert_eq!(list.selected_id(), None);
    }

    #[test]
    fn filter_matches_name_and_top_frame_case_insensitively() {
        let list = ThreadList::parse(DUMP);
        let by_name = list.visible(&Filter {
            query: "okhttp".to_string(),
            ..Filter::default()
        });
        assert_eq!(by_name, vec![1]);
        let by_frame = list.visible(&Filter {
            query: "CHOREOGRAPHER".to_string(),
            ..Filter::default()
        });
        assert_eq!(by_frame, vec![2]);
        assert_eq!(list.visible(&Filter::default()), vec![0, 1, 2, 3]);
    }

    #[test]
    fn filter_narrows_by_state_and_hides_daemons() {
        let list = ThreadList::parse(DUMP);
        let blocked = list.visible(&Filter {
            state: Some(ThreadState::Blocked),
            ..Filter::default()
        });
        assert_eq!(blocked, vec![3]);
        let no_daemon = list.visible(&Filter {
            hide_daemon: true,
            ..Filter::default()
        });
        assert_eq!(no_daemon, vec![0, 2, 3]);
        let nothing = list.visible(&Filter {
            query: "zzz".to_string(),
            ..Filter::default()
        });
        assert!(nothing.is_empty());
    }

    #[test]
    fn counts_and_summary_line_report_each_state_once() {
        let list = ThreadList::parse(DUMP);
        assert_eq!(
            list.counts(),
            vec![
                (ThreadState::Runnable, 1),
                (ThreadState::Blocked, 1),
                (ThreadState::Waiting, 1),
                (ThreadState::TimedWaiting, 1),
            ]
        );
        assert_eq!(
            list.summary_line(),
            "4 threads: 1 runnable, 1 blocked, 1 waiting, 1 timed waiting"
        );
    }

    #[test]
    fn an_empty_list_summarises_as_no_threads() {
        let list = ThreadList::parse("");
        assert_eq!(list.summary_line(), "no threads");
        assert!(list.counts().is_empty());
    }

    #[test]
    fn describe_renders_the_threads_panel_label() {
        let list = ThreadList::parse(DUMP);
        assert_eq!(
            list.get(1).expect("main").describe(),
            "main #1 TIMED_WAITING at java.lang.Thread.sleep(Native Method)"
        );
        assert_eq!(
            list.get(46).expect("worker").describe(),
            "worker-1 #46 BLOCKED at com.example.Cache.put(Cache.java:88)"
        );
        let bare = ThreadInfo {
            id: 9,
            name: "idle".to_string(),
            daemon: true,
            priority: None,
            lock: String::new(),
            state: ThreadState::Waiting,
            state_detail: String::new(),
            frames: Vec::new(),
        };
        assert_eq!(bare.describe(), "idle #9 daemon WAITING");
        assert_eq!(bare.short_label(), "idle #9");
        assert!(bare.top_frame().is_none());
    }

    #[test]
    fn arbitrary_input_never_panics() {
        let samples = [
            "",
            "\"",
            "\"\"",
            "\"only-open #1",
            "\"name\" #notanumber prio=999 daemon",
            "at",
            "at ()",
            "at (Foo.java:1)",
            "java.lang.Thread.State:",
            "java.lang.Thread.State: (",
            "\"t\" #1\n   java.lang.Thread.State: WAITING (\n\tat x.y(z.java:999999999999999999999)\n",
            "\u{1F600} #1 » weird",
            "\"t\" #1 prio=5\n\tat a(b:c:d)\n",
            "\r\n\r\n\"t\" #1\r\n\tat x(Y.java:2)\r\n",
            "\"t\" #1\n\tat\n\tat (\n\tat )(\n",
        ];
        for sample in samples {
            let parsed = ThreadList::parse(sample);
            let _ = parsed.summary_line();
            let _ = parsed.visible(&Filter {
                query: "a".to_string(),
                ..Filter::default()
            });
            let mut list = parsed;
            let _ = list.select_next();
            let _ = list.refresh(sample);
        }
    }
}
