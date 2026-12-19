//! Postmortem JVM thread dump analysis (catalog RS-601).
//!
//! A postmortem dump is the text `jstack`, `kill -3`, the debugger's "Dump
//! Threads" action or a crash report leaves behind: one section per thread
//! with its state, stack frames and monitors. Reading one by hand is mostly
//! three questions - what is each thread doing, who holds the monitor it
//! waits for, and do the waits form a cycle - so this module parses the dump
//! ([`parse`]) and answers them ([`monitor_graph`], [`deadlocks`],
//! [`wait_chains`], [`summary`]).
//!
//! # Input format
//!
//! ```text
//! "worker-1" #12 prio=5 os_prio=0 tid=0x0000000012b6a000 nid=0x2b waiting for monitor entry [0x0000000013a0f000]
//!    java.lang.Thread.State: BLOCKED (on object monitor)
//! 	at com.example.Cache.put(Cache.java:42)
//! 	- waiting to lock <0x000000076b5a2b40> (a com.example.Cache)
//! 	- locked <0x000000076b0a0c20> (a java.lang.Object)
//! ```
//!
//! - A thread section starts with a quoted name and at least one header
//!   field (`#id`, `prio=`, `tid=`, `sysTid=` or `nid=`). `daemon` marks a
//!   daemon thread and `prio=` becomes [`ThreadInfo::priority`]. Junk lines
//!   that merely start with a quote (the deadlock report's `"Thread-1":`)
//!   are not sections.
//! - `java.lang.Thread.State:` names the state ([`ThreadState`]). Dumps that
//!   only print a word in the header (`Native`, `Running`, `Waiting`, ART's
//!   `Blocked`) still get a best-effort state.
//! - `at method(File.java:12)` lines become [`Frame`]s.
//! - `- locked <id>` adds a held monitor, and `- waiting to lock <id>`,
//!   `- waiting on <id>` or `- parking to wait for <id>` records the
//!   [`Wait`]. Monitor ids are normalised so the same monitor printed with
//!   different padding still compares equal.
//!
//! Parsing is line-oriented and never panics: unknown lines are skipped, a
//! truncated section keeps what was already read, and CRLF input is
//! accepted. Threads are keyed by name, like the Threads panel, so a JVM
//! that reuses one name for two live threads collapses those sections.
//!
//! Everything here is std only, so this module also compiles as its own
//! crate root for standalone verification.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Lifecycle state of one thread.
///
/// The first six variants mirror `java.lang.Thread.State`; [`Unknown`] keeps
/// a dump readable when a JVM prints something newer.
///
/// [`Unknown`]: ThreadState::Unknown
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
    /// A label this module does not know.
    Unknown,
}

impl ThreadState {
    /// Map a `java.lang.Thread.State` label to a state.
    ///
    /// Comparison ignores case and surrounding whitespace, and only the
    /// first word is read, so `TIMED_WAITING (sleeping)` maps to
    /// [`ThreadState::TimedWaiting`]. Anything unrecognised degrades to
    /// [`ThreadState::Unknown`] instead of being rejected.
    pub fn from_label(label: &str) -> ThreadState {
        match label
            .trim()
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_uppercase()
            .as_str()
        {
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

    /// Lower-case wording for a summary line.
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

/// One `at ...` stack frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Fully qualified method, e.g. `com.example.Main.main`.
    pub method: String,
    /// Source file, e.g. `Main.java`; `None` for native code, unknown
    /// sources or a dump without positions.
    pub file: Option<String>,
    /// 1-based source line, when the dump printed a numeric one.
    pub line: Option<u32>,
    /// True for `(Native Method)` frames.
    pub native: bool,
}

/// Why a thread is waiting on a monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WaitKind {
    /// `- waiting to lock`: entering a `synchronized` block or method.
    ToLock,
    /// `- waiting on`: `Object.wait()` (the monitor is released while
    /// waiting).
    On,
    /// `- parking to wait for`: a `LockSupport` / `AQS` condition.
    Parking,
}

impl WaitKind {
    /// The wording the dump uses, without the leading dash.
    pub fn label(self) -> &'static str {
        match self {
            WaitKind::ToLock => "waiting to lock",
            WaitKind::On => "waiting on",
            WaitKind::Parking => "parking to wait for",
        }
    }
}

/// One monitor a thread waits for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Wait {
    /// Which flavour of wait the dump printed.
    pub kind: WaitKind,
    /// Normalised monitor id, e.g. `0x76b5a2b40`.
    pub monitor: String,
}

/// One thread section of a dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadInfo {
    /// Quoted thread name, e.g. `main`.
    pub name: String,
    /// `#<n>` thread number when the dump printed one.
    pub id: Option<u64>,
    /// True when the header contains the `daemon` word.
    pub daemon: bool,
    /// `prio=<n>` scheduling priority.
    pub priority: Option<i32>,
    /// Parsed or inferred thread state.
    pub state: ThreadState,
    /// Stack frames in dump order (top frame first).
    pub frames: Vec<Frame>,
    /// Monitors this thread holds, normalised and de-duplicated.
    pub held_locks: Vec<String>,
    /// The monitor this thread is waiting for, when it is waiting.
    pub waiting: Option<Wait>,
}

/// A parsed thread dump.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadDump {
    /// Thread sections in the order they were printed.
    pub threads: Vec<ThreadInfo>,
}

impl ThreadDump {
    /// Number of thread sections.
    pub fn len(&self) -> usize {
        self.threads.len()
    }

    /// True when the dump held no thread sections.
    pub fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }

    /// First thread with this exact name.
    pub fn thread(&self, name: &str) -> Option<&ThreadInfo> {
        self.threads.iter().find(|thread| thread.name == name)
    }

    /// First thread whose `#<n>` header id matches.
    pub fn thread_by_id(&self, id: u64) -> Option<&ThreadInfo> {
        self.threads.iter().find(|thread| thread.id == Some(id))
    }

    /// Threads that are not daemons - the application's own work.
    pub fn application_threads(&self) -> impl Iterator<Item = &ThreadInfo> {
        self.threads.iter().filter(|thread| !thread.daemon)
    }

    /// Threads marked `daemon` in their header.
    pub fn daemon_threads(&self) -> impl Iterator<Item = &ThreadInfo> {
        self.threads.iter().filter(|thread| thread.daemon)
    }

    /// Threads that are waiting for a monitor.
    pub fn threads_waiting(&self) -> impl Iterator<Item = &ThreadInfo> {
        self.threads.iter().filter(|thread| thread.waiting.is_some())
    }
}

/// Parse every thread section in `text`.
///
/// Recognised lines are quoted thread headers, `java.lang.Thread.State:`,
/// `at ...` frames and `- locked` / `- waiting to lock` / `- waiting on` /
/// `- parking to wait for` monitor lines. Everything else - the dump
/// preamble, `|` metadata, the deadlock report, `... N more` elisions - is
/// skipped. A header line that is not a real section (the deadlock report's
/// `"Thread-1":`) also ends the current section so its lines cannot leak
/// into the previous thread.
pub fn parse(text: &str) -> ThreadDump {
    let mut threads: Vec<ThreadInfo> = Vec::new();
    let mut current: Option<usize> = None;

    for raw in text.lines() {
        // `lines` already splits CRLF; a lone trailing CR is cheap to drop.
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();

        if trimmed.starts_with('"') {
            match parse_header(trimmed) {
                Some(header) => {
                    threads.push(header);
                    current = Some(threads.len() - 1);
                }
                None => current = None,
            }
            continue;
        }

        let Some(index) = current else { continue };
        let thread = &mut threads[index];

        if trimmed.starts_with("java.lang.Thread.State:") {
            let label = trimmed["java.lang.Thread.State:".len()..].trim();
            thread.state = ThreadState::from_label(label);
            continue;
        }

        if trimmed.starts_with("at ") {
            if let Some(frame) = parse_frame(trimmed) {
                thread.frames.push(frame);
            }
            continue;
        }

        if let Some((kind, monitor)) = parse_monitor_line(trimmed) {
            match kind {
                MonitorLine::Held => {
                    if !thread.held_locks.contains(&monitor) {
                        thread.held_locks.push(monitor);
                    }
                }
                MonitorLine::Wait(wait_kind) => {
                    if thread.waiting.is_none() {
                        thread.waiting = Some(Wait {
                            kind: wait_kind,
                            monitor,
                        });
                    }
                }
            }
        }
    }

    ThreadDump { threads }
}

/// Header outcome of one lock line.
enum MonitorLine {
    /// `- locked <id>`.
    Held,
    /// `- waiting ... <id>`.
    Wait(WaitKind),
}

/// Parse a quoted thread header, rejecting quote-led lines that are not
/// sections (no `#id`, `prio=`, `tid=`, `sysTid=` or `nid=` field).
fn parse_header(line: &str) -> Option<ThreadInfo> {
    if !line.starts_with('"') {
        return None;
    }
    // Thread names are printed verbatim between the outer quotes, so the
    // last quote closes the name even when the name itself contains one.
    let end = line.rfind('"')?;
    if end == 0 {
        return None;
    }
    let name = line[1..end].trim();
    if name.is_empty() {
        return None;
    }
    let rest = line[end + 1..].trim();

    let id = hash_id(rest);
    let priority = field_number(rest, "prio=").map(|value| value as i32);
    let has_field = id.is_some()
        || priority.is_some()
        || rest.contains("tid=")
        || rest.contains("sysTid=")
        || rest.contains("nid=");
    if !has_field {
        return None;
    }

    Some(ThreadInfo {
        name: name.to_string(),
        id,
        daemon: rest.split_whitespace().any(|word| word == "daemon"),
        priority,
        state: state_from_header(rest),
        frames: Vec::new(),
        held_locks: Vec::new(),
        waiting: None,
    })
}

/// Best-effort state from header words, used when no
/// `java.lang.Thread.State:` line follows (ART dumps).
fn state_from_header(rest: &str) -> ThreadState {
    let lower = rest.to_ascii_lowercase();
    // Most specific wording first.
    if lower.contains("sleeping") || lower.contains("timed waiting") || lower.contains("waiting with timeout") {
        ThreadState::TimedWaiting
    } else if lower.contains("monitor entry") || lower.contains("blocked") {
        ThreadState::Blocked
    } else if lower.contains("waiting") || lower.contains("parked") || lower.contains("parking") {
        ThreadState::Waiting
    } else if lower.contains("runnable") || lower.contains("running") || lower.contains("native") {
        ThreadState::Runnable
    } else {
        ThreadState::Unknown
    }
}

/// First `#<digits>` number in a header tail.
fn hash_id(text: &str) -> Option<u64> {
    let mut rest = text;
    while let Some(index) = rest.find('#') {
        let after = &rest[index + 1..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits.parse().ok();
        }
        rest = after;
    }
    None
}

/// Numeric value of a `key=<digits>` field.
fn field_number(text: &str, key: &str) -> Option<u64> {
    let start = text.find(key)? + key.len();
    let digits: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// Parse one `at ...` frame line.
fn parse_frame(line: &str) -> Option<Frame> {
    let inner = line.strip_prefix("at ")?.trim();
    let (method, location) = match inner.rfind('(') {
        Some(index) if inner.ends_with(')') => (&inner[..index], &inner[index + 1..inner.len() - 1]),
        _ => (inner, ""),
    };
    let method = method.trim();
    if method.is_empty() {
        return None;
    }
    let native = location.trim() == "Native Method";
    let (file, line_number) = match location.rsplit_once(':') {
        Some((file, digits)) => match digits.trim().parse::<u32>() {
            Ok(number) if !file.trim().is_empty() => (Some(file.trim().to_string()), Some(number)),
            _ => (None, None),
        },
        None => (None, None),
    };
    Some(Frame {
        method: method.to_string(),
        file,
        line: line_number,
        native,
    })
}

/// Parse `- locked` / `- waiting to lock` / `- waiting on` /
/// `- parking to wait for` lines into their kind and normalised monitor id.
fn parse_monitor_line(line: &str) -> Option<(MonitorLine, String)> {
    let (kind, rest) = if let Some(rest) = line.strip_prefix("- locked") {
        (MonitorLine::Held, rest)
    } else if let Some(rest) = line.strip_prefix("- waiting to lock") {
        (MonitorLine::Wait(WaitKind::ToLock), rest)
    } else if let Some(rest) = line.strip_prefix("- waiting on") {
        (MonitorLine::Wait(WaitKind::On), rest)
    } else if let Some(rest) = line.strip_prefix("- parking to wait for") {
        (MonitorLine::Wait(WaitKind::Parking), rest)
    } else {
        return None;
    };
    let monitor = monitor_id(rest)?;
    Some((kind, monitor))
}

/// Extract and normalise the `<...>` monitor id of a lock line.
///
/// Hex ids are compared by value, so `<0x000000076b5a2b40>` and
/// `<0x76b5a2b40>` are the same monitor. Anything that is not a hex number
/// is kept lower-cased as printed.
fn monitor_id(text: &str) -> Option<String> {
    let start = text.find('<')?;
    let end = text[start..].find('>')? + start;
    let raw = text[start + 1..end].trim();
    if raw.is_empty() {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix("0x") {
        if let Ok(value) = u64::from_str_radix(hex, 16) {
            return Some(format!("0x{value:x}"));
        }
    }
    Some(lower)
}

/// Who holds and who wants each monitor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MonitorGraph {
    /// Monitor -> threads holding it, sorted and unique.
    owners: BTreeMap<String, Vec<String>>,
    /// Monitor -> threads waiting for it, sorted and unique.
    waiters: BTreeMap<String, Vec<String>>,
}

impl MonitorGraph {
    /// Threads holding `monitor`, sorted by name.
    pub fn owners(&self, monitor: &str) -> &[String] {
        self.owners.get(monitor).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Threads waiting for `monitor`, sorted by name.
    pub fn waiters(&self, monitor: &str) -> &[String] {
        self.waiters.get(monitor).map(Vec::as_slice).unwrap_or(&[])
    }

    /// First owner of `monitor`, when anyone holds it.
    pub fn owner_of(&self, monitor: &str) -> Option<&str> {
        self.owners(monitor).first().map(String::as_str)
    }

    /// Every monitor mentioned by a lock line, sorted.
    pub fn monitors(&self) -> Vec<&str> {
        let mut all: BTreeSet<&str> = BTreeSet::new();
        all.extend(self.owners.keys().map(String::as_str));
        all.extend(self.waiters.keys().map(String::as_str));
        all.into_iter().collect()
    }

    /// Monitors that are held by someone and wanted by someone else.
    pub fn contended(&self) -> Vec<&str> {
        self.monitors()
            .into_iter()
            .filter(|monitor| !self.owners(monitor).is_empty() && !self.waiters(monitor).is_empty())
            .collect()
    }

    /// Threads waiting for a monitor that currently has an owner.
    pub fn blocked_threads(&self) -> Vec<&str> {
        let mut names: BTreeSet<&str> = BTreeSet::new();
        for (monitor, waiters) in &self.waiters {
            if !self.owners(monitor).is_empty() {
                names.extend(waiters.iter().map(String::as_str));
            }
        }
        names.into_iter().collect()
    }
}

/// Build the monitor ownership / waiting graph of a dump.
pub fn monitor_graph(dump: &ThreadDump) -> MonitorGraph {
    let mut graph = MonitorGraph::default();
    for thread in &dump.threads {
        for monitor in &thread.held_locks {
            graph
                .owners
                .entry(monitor.clone())
                .or_default()
                .push(thread.name.clone());
        }
        if let Some(wait) = &thread.waiting {
            graph
                .waiters
                .entry(wait.monitor.clone())
                .or_default()
                .push(thread.name.clone());
        }
    }
    for names in graph.owners.values_mut() {
        names.sort();
        names.dedup();
    }
    for names in graph.waiters.values_mut() {
        names.sort();
        names.dedup();
    }
    graph
}

/// A wait-for cycle: each thread waits for the monitor held by the next
/// one, and the last waits for the first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Deadlock {
    /// Participating thread names, rotated to start at the smallest name.
    pub threads: Vec<String>,
    /// `monitors[i]` is waited for by `threads[i]` and held by
    /// `threads[(i + 1) % len]`.
    pub monitors: Vec<String>,
}

impl Deadlock {
    /// Number of threads in the cycle.
    pub fn len(&self) -> usize {
        self.threads.len()
    }

    /// True when the cycle is empty (never produced by [`deadlocks`]).
    pub fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }
}

/// Find every wait-for cycle between threads of `dump`.
///
/// An edge `A -> B` means A waits for a monitor that B holds. Cycles are
/// returned once each, rotated so the smallest thread name comes first.
/// A one-thread cycle is reported only for `- waiting to lock` and
/// `- parking to wait for`; `- waiting on` is `Object.wait()`, which
/// releases the monitor, so a thread waiting on a monitor it still lists as
/// held is normal and not a deadlock.
pub fn deadlocks(dump: &ThreadDump) -> Vec<Deadlock> {
    let graph = monitor_graph(dump);

    // Adjacency with the monitor that carries each edge.
    let mut adjacency: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for thread in &dump.threads {
        let Some(wait) = &thread.waiting else { continue };
        let mut edges: Vec<(String, String)> = graph
            .owners(&wait.monitor)
            .iter()
            .filter(|owner| !(wait.kind == WaitKind::On && **owner == thread.name))
            .map(|owner| (owner.clone(), wait.monitor.clone()))
            .collect();
        edges.sort();
        edges.dedup();
        adjacency
            .entry(thread.name.clone())
            .or_default()
            .extend(edges);
    }

    let mut colour: BTreeMap<String, u8> = BTreeMap::new(); // 1 on stack, 2 done
    let mut found: BTreeSet<(Vec<String>, Vec<String>)> = BTreeSet::new();

    for start in adjacency.keys() {
        if colour.get(start).copied().unwrap_or(0) != 0 {
            continue;
        }
        colour.insert(start.clone(), 1);
        let mut path: Vec<String> = vec![start.clone()];
        // `edges[i]` carries `path[i] -> path[i + 1]`.
        let mut edges: Vec<String> = Vec::new();
        let mut stack: Vec<(String, usize)> = vec![(start.clone(), 0)];

        loop {
            let Some(top) = stack.last_mut() else { break };
            let node = top.0.clone();
            let index = top.1;
            let neighbours = adjacency.get(&node).map(Vec::as_slice).unwrap_or(&[]);

            if index < neighbours.len() {
                let (next, monitor) = neighbours[index].clone();
                stack.last_mut().expect("stack not empty").1 += 1;
                match colour.get(&next).copied().unwrap_or(0) {
                    1 => {
                        let Some(position) = path.iter().position(|name| *name == next) else {
                            continue;
                        };
                        let cycle_threads = path[position..].to_vec();
                        let mut cycle_monitors = edges[position..].to_vec();
                        cycle_monitors.push(monitor);
                        if cycle_threads.len() == cycle_monitors.len() {
                            found.insert((cycle_threads, cycle_monitors));
                        }
                    }
                    0 => {
                        colour.insert(next.clone(), 1);
                        path.push(next.clone());
                        edges.push(monitor);
                        stack.push((next, 0));
                    }
                    _ => {}
                }
            } else {
                colour.insert(node, 2);
                stack.pop();
                path.pop();
                edges.pop();
            }
        }
    }

    found
        .into_iter()
        .map(|(threads, monitors)| canonical_cycle(threads, monitors))
        .collect()
}

/// Rotate a cycle so it starts at its smallest thread name.
fn canonical_cycle(threads: Vec<String>, monitors: Vec<String>) -> Deadlock {
    let len = threads.len();
    if len == 0 {
        return Deadlock {
            threads,
            monitors,
        };
    }
    let start = (0..len).min_by_key(|&index| &threads[index]).unwrap_or(0);
    let mut rotated_threads = Vec::with_capacity(len);
    let mut rotated_monitors = Vec::with_capacity(len);
    for offset in 0..len {
        rotated_threads.push(threads[(start + offset) % len].clone());
        rotated_monitors.push(monitors[(start + offset) % len].clone());
    }
    Deadlock {
        threads: rotated_threads,
        monitors: rotated_monitors,
    }
}

/// Follow each waiting thread through the owners it waits behind.
///
/// One chain per waiting thread, in dump order. Chain `[A, B, C]` means A
/// waits for a monitor held by B and B waits for one held by C (C does not
/// wait, or the chain would continue). A chain stops at a thread that is not
/// waiting, at an unowned monitor, or when a name would repeat.
pub fn wait_chains(dump: &ThreadDump) -> Vec<Vec<String>> {
    let graph = monitor_graph(dump);
    let mut lookup: BTreeMap<&str, &ThreadInfo> = BTreeMap::new();
    for thread in &dump.threads {
        lookup.entry(thread.name.as_str()).or_insert(thread);
    }

    let mut chains = Vec::new();
    for thread in &dump.threads {
        if thread.waiting.is_none() {
            continue;
        }
        let mut chain = vec![thread.name.clone()];
        let mut seen: BTreeSet<String> = chain.iter().cloned().collect();
        let mut current = thread.name.as_str();
        while let Some(next) = lookup
            .get(current)
            .and_then(|owner| owner.waiting.as_ref())
            .and_then(|wait| graph.owner_of(&wait.monitor))
        {
            if !seen.insert(next.to_string()) {
                break;
            }
            chain.push(next.to_string());
            current = next;
        }
        chains.push(chain);
    }
    chains
}

/// One-line counts taken from a dump.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// Thread sections parsed.
    pub threads: usize,
    /// Sections marked `daemon`.
    pub daemons: usize,
    /// Threads whose state is [`ThreadState::Blocked`].
    pub blocked: usize,
    /// Threads with a monitor wait recorded.
    pub waiting: usize,
    /// Distinct threads that participate in at least one deadlock.
    pub deadlocked: usize,
    /// Thread count per state.
    pub by_state: BTreeMap<ThreadState, usize>,
}

/// Count states, waits and deadlocked threads of `dump`.
pub fn summary(dump: &ThreadDump) -> Summary {
    let mut by_state: BTreeMap<ThreadState, usize> = BTreeMap::new();
    for thread in &dump.threads {
        *by_state.entry(thread.state).or_insert(0) += 1;
    }
    let mut deadlocked: BTreeSet<&str> = BTreeSet::new();
    for deadlock in deadlocks(dump) {
        for name in deadlock.threads {
            // Names are owned by the dump; find the matching section.
            if let Some(thread) = dump.thread(&name) {
                deadlocked.insert(thread.name.as_str());
            }
        }
    }
    Summary {
        threads: dump.threads.len(),
        daemons: dump.threads.iter().filter(|thread| thread.daemon).count(),
        blocked: dump
            .threads
            .iter()
            .filter(|thread| thread.state == ThreadState::Blocked)
            .count(),
        waiting: dump.threads_waiting().count(),
        deadlocked: deadlocked.len(),
        by_state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A realistic HotSpot dump: a healthy contention pair, a parked worker,
    /// a daemon, and a two-thread deadlock.
    const SAMPLE: &str = r#"2026-12-16 12:00:00
Full thread dump Java HotSpot(TM) 64-Bit Server VM (25.292-b10 mixed mode):

"Reference Handler" #2 daemon prio=10 os_prio=2 tid=0x0000000012a80000 nid=0x1a2c waiting on condition [0x000000001350f000]
   java.lang.Thread.State: WAITING (on object monitor)
	at java.lang.Object.wait(Native Method)
	- waiting on <0x000000076b4c8a10> (a java.lang.ref.ReferenceQueue$Lock)
	at java.lang.ref.Reference$ReferenceHandler.run(Reference.java:153)

"main" #1 prio=5 os_prio=0 tid=0x0000000000e5a800 nid=0x1a runnable [0x0000000002d7f000]
   java.lang.Thread.State: RUNNABLE
	at com.example.Main.main(Main.java:10)

"worker-1" #12 prio=5 os_prio=0 tid=0x0000000012b6a000 nid=0x2b waiting for monitor entry [0x0000000013a0f000]
   java.lang.Thread.State: BLOCKED (on object monitor)
	at com.example.Cache.put(Cache.java:42)
	- waiting to lock <0x000000076b5a2b40> (a com.example.Cache)

"worker-2" #13 prio=5 os_prio=0 tid=0x0000000012b6c000 nid=0x2c runnable [0x0000000013b0f000]
   java.lang.Thread.State: RUNNABLE
	at com.example.Cache.put(Cache.java:40)
	- locked <0x000000076b5a2b40> (a com.example.Cache)
	at com.example.Main$1.run(Main.java:30)

"pool-1-thread-1" #14 prio=5 os_prio=0 tid=0x0000000012b6d800 nid=0x2d waiting on condition [0x0000000013c0f000]
   java.lang.Thread.State: WAITING (parking)
	at sun.misc.Unsafe.park(Native Method)
	- parking to wait for  <0x000000076b6c3c80> (a java.util.concurrent.locks.AbstractQueuedSynchronizer$ConditionObject)
	at com.example.Queue.take(Queue.java:18)
	- locked <0x000000076b6d4d90> (a java.util.concurrent.locks.ReentrantLock$NonfairSync)

"Thread-1" #21 prio=5 os_prio=0 tid=0x0000000012b70000 nid=0x30 waiting for monitor entry [0x0000000013e0f000]
   java.lang.Thread.State: BLOCKED (on object monitor)
	at com.example.B.b(B.java:20)
	- waiting to lock <0x000000076b0a0b10> (a java.lang.Object)
	- locked <0x000000076b0a0c20> (a java.lang.Object)

"Thread-0" #20 prio=5 os_prio=0 tid=0x0000000012b6e000 nid=0x2f waiting for monitor entry [0x0000000013d0f000]
   java.lang.Thread.State: BLOCKED (on object monitor)
	at com.example.A.a(A.java:10)
	- waiting to lock <0x000000076b0a0c20> (a java.lang.Object)
	- locked <0x000000076b0a0b10> (a java.lang.Object)

Found one Java-level deadlock:
=============================
"Thread-1":
  waiting to lock monitor 0x0000000012b70064 (object 0x000000076b0a0b10, a java.lang.Object),
  which is held by "Thread-0"
"Thread-0":
  waiting to lock monitor 0x0000000012b6e064 (object 0x000000076b0a0c20, a java.lang.Object),
  which is held by "Thread-1"

Java stack information for the threads listed above:
===================================================
"Thread-1":
	at com.example.B.b(B.java:20)
	- waiting to lock <0x000000076b0a0b10> (a java.lang.Object)
	- locked <0x000000076b0a0c20> (a java.lang.Object)
"Thread-0":
	at com.example.A.a(A.java:10)
	- waiting to lock <0x000000076b0a0c20> (a java.lang.Object)
	- locked <0x000000076b0a0b10> (a java.lang.Object)

Found 1 deadlock.
"#;

    /// An ART-style dump: no `Thread.State:` lines, `|` metadata, CRLF.
    const ART: &str = "\"main\" prio=5 tid=1 Native\r\n  | group=\"main\" sCount=1 dsCount=0 flags=1 obj=0x72c00000 self=0x7f0c1a2b0000 sysTid=1234\r\n  | state=S schedstat=( 1000 2000 3000 ) utm=12 stm=3 core=0 HZ=100\r\n  at com.example.Main.main(Main.java:10)\r\n\r\n\"JDWP\" daemon prio=10 tid=4 Waiting\r\n  | group=\"system\" sCount=1 dsCount=0 obj=0x72c01000 self=0x7f0c1a2b1000 sysTid=1300\r\n  at art::Runtime::Shutdown(art_runtime.cc:42)\r\n";

    #[test]
    fn parses_header_fields() {
        let dump = parse(SAMPLE);
        let worker = dump.thread("worker-1").expect("worker-1 parsed");
        assert_eq!(worker.id, Some(12));
        assert!(!worker.daemon);
        assert_eq!(worker.priority, Some(5));
        assert_eq!(worker.state, ThreadState::Blocked);
        let reference = dump.thread("Reference Handler").expect("daemon parsed");
        assert!(reference.daemon);
        assert_eq!(reference.priority, Some(10));
        assert_eq!(reference.state, ThreadState::Waiting);
    }

    #[test]
    fn parses_frames_with_positions() {
        let dump = parse(SAMPLE);
        let main = dump.thread("main").expect("main parsed");
        assert_eq!(main.frames.len(), 1);
        let frame = &main.frames[0];
        assert_eq!(frame.method, "com.example.Main.main");
        assert_eq!(frame.file.as_deref(), Some("Main.java"));
        assert_eq!(frame.line, Some(10));
        assert!(!frame.native);
    }

    #[test]
    fn parses_native_frames() {
        let dump = parse(SAMPLE);
        let pool = dump.thread("pool-1-thread-1").expect("pool thread parsed");
        let native = &pool.frames[0];
        assert_eq!(native.method, "sun.misc.Unsafe.park");
        assert!(native.native);
        assert_eq!(native.file, None);
        assert_eq!(native.line, None);
    }

    #[test]
    fn records_held_and_waiting_monitors() {
        let dump = parse(SAMPLE);
        let worker = dump.thread("worker-1").expect("worker-1 parsed");
        assert_eq!(worker.waiting.as_ref().unwrap().kind, WaitKind::ToLock);
        assert!(worker.held_locks.is_empty());

        let holder = dump.thread("worker-2").expect("worker-2 parsed");
        assert_eq!(holder.held_locks, vec!["0x76b5a2b40".to_string()]);

        let parked = dump.thread("pool-1-thread-1").expect("pool thread parsed");
        assert_eq!(parked.waiting.as_ref().unwrap().kind, WaitKind::Parking);
        assert_eq!(parked.held_locks, vec!["0x76b6d4d90".to_string()]);
    }

    #[test]
    fn normalises_monitor_ids() {
        let text = "\"a\" #1 prio=5 tid=0x1 nid=0x2 waiting for monitor entry\n   java.lang.Thread.State: BLOCKED (on object monitor)\n\t- waiting to lock <0x000000076b5a2b40> (a X)\n\n\"b\" #2 prio=5 tid=0x3 nid=0x4 runnable\n   java.lang.Thread.State: RUNNABLE\n\t- locked <0x76B5A2B40> (a X)\n";
        let dump = parse(text);
        assert_eq!(dump.thread("a").unwrap().waiting.as_ref().unwrap().monitor, "0x76b5a2b40");
        assert_eq!(dump.thread("b").unwrap().held_locks, vec!["0x76b5a2b40".to_string()]);
        assert_eq!(monitor_graph(&dump).contended(), vec!["0x76b5a2b40"]);
    }

    #[test]
    fn detects_two_thread_deadlock() {
        let deadlocks = deadlocks(&parse(SAMPLE));
        assert_eq!(deadlocks.len(), 1, "exactly one deadlock: {deadlocks:?}");
        let deadlock = &deadlocks[0];
        assert_eq!(deadlock.threads, vec!["Thread-0".to_string(), "Thread-1".to_string()]);
        assert_eq!(deadlock.monitors.len(), 2);
        // Thread-0 waits for the monitor held by Thread-1.
        assert_eq!(deadlock.monitors[0], "0x76b0a0c20");
        assert_eq!(deadlock.monitors[1], "0x76b0a0b10");
        assert_eq!(deadlock.len(), 2);
    }

    #[test]
    fn detects_self_deadlock() {
        let text = "\"selfish\" #1 prio=5 tid=0x1 nid=0x2 waiting for monitor entry\n   java.lang.Thread.State: BLOCKED (on object monitor)\n\t- waiting to lock <0x10> (a X)\n\t- locked <0x10> (a X)\n";
        let dump = parse(text);
        let deadlocks = deadlocks(&dump);
        assert_eq!(deadlocks.len(), 1);
        assert_eq!(deadlocks[0].threads, vec!["selfish".to_string()]);
        assert_eq!(deadlocks[0].monitors, vec!["0x10".to_string()]);
    }

    #[test]
    fn object_wait_is_not_a_self_deadlock() {
        // Object.wait() releases the monitor, so `- waiting on` a monitor the
        // thread also lists as held must not be reported as a cycle.
        let text = "\"waiter\" #1 prio=5 tid=0x1 nid=0x2 in Object.wait()\n   java.lang.Thread.State: WAITING (on object monitor)\n\tat java.lang.Object.wait(Native Method)\n\t- waiting on <0x20> (a java.lang.Object)\n\t- locked <0x20> (a java.lang.Object)\n";
        assert!(deadlocks(&parse(text)).is_empty());
    }

    #[test]
    fn detects_multiple_disjoint_deadlocks() {
        let text = "\"a1\" #1 prio=5 tid=0x1\n   java.lang.Thread.State: BLOCKED (on object monitor)\n\t- waiting to lock <0x1> (a X)\n\t- locked <0x2> (a X)\n\n\"a2\" #2 prio=5 tid=0x2\n   java.lang.Thread.State: BLOCKED (on object monitor)\n\t- waiting to lock <0x2> (a X)\n\t- locked <0x1> (a X)\n\n\"b1\" #3 prio=5 tid=0x3\n   java.lang.Thread.State: BLOCKED (on object monitor)\n\t- waiting to lock <0x3> (a X)\n\t- locked <0x4> (a X)\n\n\"b2\" #4 prio=5 tid=0x4\n   java.lang.Thread.State: BLOCKED (on object monitor)\n\t- waiting to lock <0x4> (a X)\n\t- locked <0x3> (a X)\n";
        let deadlocks = deadlocks(&parse(text));
        assert_eq!(deadlocks.len(), 2);
        assert_eq!(deadlocks[0].threads, vec!["a1".to_string(), "a2".to_string()]);
        assert_eq!(deadlocks[1].threads, vec!["b1".to_string(), "b2".to_string()]);
    }

    #[test]
    fn acyclic_wait_is_not_a_deadlock() {
        let dump = parse(SAMPLE);
        // worker-1 -> worker-2 and worker-2 does not wait.
        assert!(deadlocks(&dump).iter().all(|deadlock| {
            !deadlock.threads.contains(&"worker-1".to_string())
                && !deadlock.threads.contains(&"worker-2".to_string())
        }));
    }

    #[test]
    fn deadlock_report_section_is_not_a_thread() {
        let dump = parse(SAMPLE);
        // The report repeats thread names without header fields; only the
        // real sections may exist.
        assert_eq!(dump.threads.len(), 7);
        let thread0 = dump.thread("Thread-0").expect("real section");
        assert_eq!(thread0.frames.len(), 1);
    }

    #[test]
    fn monitor_graph_reports_owners_waiters_and_contention() {
        let graph = monitor_graph(&parse(SAMPLE));
        assert_eq!(graph.owners("0x76b5a2b40"), &["worker-2".to_string()]);
        assert_eq!(graph.waiters("0x76b5a2b40"), &["worker-1".to_string()]);
        assert_eq!(graph.owner_of("0x76b5a2b40"), Some("worker-2"));
        assert!(graph.owners("0xdead").is_empty());
        assert!(graph.contended().contains(&"0x76b5a2b40"));
        assert!(graph.blocked_threads().contains(&"worker-1"));
        assert!(graph.monitors().contains(&"0x76b0a0b10"));
    }

    #[test]
    fn wait_chains_follow_owners() {
        let chains = wait_chains(&parse(SAMPLE));
        assert!(chains.iter().any(|chain| chain
            == &vec!["worker-1".to_string(), "worker-2".to_string()]));
        // A deadlocked thread loops back to itself and stops.
        let thread0 = chains
            .iter()
            .find(|chain| chain[0] == "Thread-0")
            .expect("chain for Thread-0");
        assert_eq!(
            thread0,
            &vec!["Thread-0".to_string(), "Thread-1".to_string()]
        );
    }

    #[test]
    fn summary_counts_states_and_deadlocks() {
        let summary = summary(&parse(SAMPLE));
        assert_eq!(summary.threads, 7);
        assert_eq!(summary.daemons, 1);
        assert_eq!(summary.blocked, 3);
        assert_eq!(summary.waiting, 5);
        assert_eq!(summary.deadlocked, 2);
        assert_eq!(summary.by_state.get(&ThreadState::Runnable), Some(&2));
        assert_eq!(summary.by_state.get(&ThreadState::Waiting), Some(&2));
        assert_eq!(summary.by_state.get(&ThreadState::Unknown), None);
    }

    #[test]
    fn art_dump_infers_state_from_header() {
        let dump = parse(ART);
        assert_eq!(dump.len(), 2);
        let main = dump.thread("main").expect("main parsed");
        assert_eq!(main.id, None);
        assert_eq!(main.state, ThreadState::Runnable);
        assert_eq!(main.frames.len(), 1);
        let jdwp = dump.thread("JDWP").expect("JDWP parsed");
        assert!(jdwp.daemon);
        assert_eq!(jdwp.state, ThreadState::Waiting);
    }

    #[test]
    fn state_labels_round_trip() {
        assert_eq!(ThreadState::from_label("TIMED_WAITING (sleeping)"), ThreadState::TimedWaiting);
        assert_eq!(ThreadState::from_label(" blocked "), ThreadState::Blocked);
        assert_eq!(ThreadState::from_label("something new"), ThreadState::Unknown);
        assert_eq!(ThreadState::Unknown.summary_name(), "unknown");
        assert_eq!(ThreadState::Runnable.to_string(), "RUNNABLE");
    }

    #[test]
    fn empty_input_is_an_empty_dump() {
        let dump = parse("");
        assert!(dump.is_empty());
        assert_eq!(dump.len(), 0);
        assert!(deadlocks(&dump).is_empty());
        assert!(wait_chains(&dump).is_empty());
        assert_eq!(summary(&dump), Summary::default());
    }

    #[test]
    fn garbage_never_panics() {
        let inputs = [
            "\u{0}\u{1}\u{2}",
            "\"unterminated",
            "\"\"",
            "\"name with no fields\"",
            "at ",
            "- locked",
            "- locked <>",
            "- waiting to lock <not hex> (a X)",
            "\"a\" #999999999999999999999999 prio=999999999999999999999 tid=",
            "java.lang.Thread.State:",
            "at A.b",
            "at A.b(",
            "at A.b()",
            "at (File.java:1)",
            "\"a\" #1\n- waiting to lock <0x1>\n\"b\" #2\n- locked <0x1>\n",
            "\u{1F600}\"emoji\" #7 prio=5\n\u{1F600} at \u{1F600}",
        ];
        for input in inputs {
            let dump = parse(input);
            let _ = deadlocks(&dump);
            let _ = wait_chains(&dump);
            let _ = summary(&dump);
            let _ = monitor_graph(&dump);
        }
    }

    #[test]
    fn truncated_section_keeps_partial_data() {
        let text = "\"half\" #9 prio=5 tid=0x1\n   java.lang.Thread.State: BLOCKED (on object monitor)\n\tat com.example.Half.run(Half.java:3)\n\t- waiting to lock";
        let dump = parse(text);
        let half = dump.thread("half").expect("header kept");
        assert_eq!(half.frames.len(), 1);
        assert!(half.waiting.is_none());
    }

    #[test]
    fn lock_line_without_monitor_is_ignored() {
        let text = "\"a\" #1 prio=5\n\t- locked (a X)\n\t- waiting to lock\n";
        let thread = parse(text).thread("a").unwrap().clone();
        assert!(thread.held_locks.is_empty());
        assert!(thread.waiting.is_none());
    }

    #[test]
    fn thread_lookup_by_name_and_id() {
        let dump = parse(SAMPLE);
        assert_eq!(dump.thread_by_id(20).map(|thread| thread.name.as_str()), Some("Thread-0"));
        assert!(dump.thread_by_id(999).is_none());
        assert!(dump.thread("does-not-exist").is_none());
        assert_eq!(dump.application_threads().count(), 6);
        assert_eq!(dump.daemon_threads().count(), 1);
    }

    #[test]
    fn duplicate_monitor_lines_are_deduplicated() {
        let text = "\"a\" #1 prio=5\n\t- locked <0x5> (a X)\n\t- locked <0x5> (a X)\n\t- locked <0x6> (a X)\n";
        let thread = parse(text).thread("a").unwrap().clone();
        assert_eq!(thread.held_locks, vec!["0x5".to_string(), "0x6".to_string()]);
    }

    #[test]
    fn crlf_and_lone_cr_are_accepted() {
        let text = "\"a\" #1 prio=5\r\n   java.lang.Thread.State: RUNNABLE\r\n\tat A.b(C.java:1)\r\n";
        let dump = parse(text);
        let thread = dump.thread("a").expect("parsed");
        assert_eq!(thread.state, ThreadState::Runnable);
        assert_eq!(thread.frames[0].method, "A.b");
        assert_eq!(thread.frames[0].line, Some(1));
    }

    #[test]
    fn wait_kinds_keep_their_labels() {
        assert_eq!(WaitKind::ToLock.label(), "waiting to lock");
        assert_eq!(WaitKind::On.label(), "waiting on");
        assert_eq!(WaitKind::Parking.label(), "parking to wait for");
    }
}
