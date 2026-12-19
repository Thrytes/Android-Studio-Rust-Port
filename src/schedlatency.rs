//! Scheduler latency analysis for ftrace text (catalog RS-642).
//!
//! "Scheduler latency analysis: for a runnable thread show when it became
//! runnable and when a CPU actually scheduled it."
//!
//! # Input format
//!
//! The parser reads the text form of an ftrace buffer, as written by
//! `adb shell cat /sys/kernel/tracing/trace` or exported from Perfetto:
//!
//! ```text
//! # tracer: nop
//! #           TASK-PID     CPU#  |||||  TIMESTAMP  FUNCTION
//!         <idle>-0      [000] d..2  1000.000000: sched_switch: prev_comm=swapper/0 prev_pid=0 prev_prio=120 prev_state=R ==> next_comm=kworker/u8:1 next_pid=42 next_prio=120
//!  kworker/u8:1-42     [000] d..2  1000.001000: sched_wakeup: comm=RenderThread pid=1234 prio=96 target_cpu=001
//!  kworker/u8:1-42     [000] d..2  1000.002000: sched_switch: prev_comm=kworker/u8:1 prev_pid=42 prev_prio=120 prev_state=S ==> next_comm=RenderThread next_pid=1234 next_prio=96
//! ```
//!
//! - The timestamp before the event name (`1234.567890:`) is seconds with a
//!   decimal fraction. It is converted to nanoseconds with integer
//!   arithmetic; more than nine fractional digits are truncated.
//! - `sched_wakeup`, `sched_waking` and `sched_wakeup_new` mark a task
//!   runnable. `target_cpu=` names the CPU it was woken on, when recorded.
//! - `sched_switch` moves one task off a CPU and another on. A `prev_state`
//!   whose first character is `R` means the outgoing task stayed runnable, so
//!   its wait starts at the switch timestamp. Any other state means it slept
//!   or exited.
//! - The `[NNN]` field is the CPU executing the event; it is kept when
//!   present but is not required.
//! - Comment, header and unrelated event lines are ignored.
//!
//! A wait is recorded when the task is switched in while it has a pending
//! wakeup. If several wakeups arrive before the task runs, the earliest one
//! wins. A wakeup for a task that is already running on a CPU does not start
//! a wait. Lines are processed in file order; a timestamp that goes backwards
//! yields a zero wait instead of a negative one.
//!
//! Malformed lines are skipped individually. No input can panic: numbers are
//! parsed with checked arithmetic and missing fields simply drop that line.

use std::collections::{HashMap, HashSet};

/// One task (thread) named by an ftrace event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Task command name as recorded by the kernel. It may contain spaces
    /// and non-ASCII text; ftrace truncates it to 15 characters.
    pub comm: String,
    /// Thread id (`pid` in ftrace terms, `tid` in Linux terms).
    pub pid: u32,
    /// Kernel scheduling priority (`prio`), when the event carried one.
    pub prio: Option<i32>,
}

/// A `sched_wakeup`, `sched_waking` or `sched_wakeup_new` event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wakeup {
    /// Event timestamp in nanoseconds.
    pub timestamp_ns: u64,
    /// CPU that executed the wakeup, from the `[NNN]` prefix.
    pub cpu: Option<u32>,
    /// CPU the task was made runnable on, from `target_cpu=`.
    pub target_cpu: Option<u32>,
    /// The task that became runnable.
    pub task: Task,
}

/// A `sched_switch` event: `prev` left a CPU and `next` took it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    /// Event timestamp in nanoseconds.
    pub timestamp_ns: u64,
    /// CPU the switch happened on, from the `[NNN]` prefix.
    pub cpu: Option<u32>,
    /// The task that left the CPU.
    pub prev: Task,
    /// First character of `prev_state=`: `R` runnable, `S` sleeping,
    /// `D` uninterruptible, `T` stopped, `X` exited, and so on. `None` when
    /// the field is absent.
    pub prev_state: Option<char>,
    /// The task that took the CPU.
    pub next: Task,
}

/// A parsed scheduler event, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A task became runnable.
    Wakeup(Wakeup),
    /// A context switch.
    Switch(Switch),
}

impl Event {
    /// The event timestamp in nanoseconds.
    pub fn timestamp_ns(&self) -> u64 {
        match self {
            Event::Wakeup(wakeup) => wakeup.timestamp_ns,
            Event::Switch(switch) => switch.timestamp_ns,
        }
    }
}

/// One measured wait: a task became runnable at `wake_ns` and a CPU
/// scheduled it at `run_ns`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Latency {
    /// Task command name at the moment it ran.
    pub comm: String,
    /// Thread id of the task that waited.
    pub pid: u32,
    /// Timestamp of the earliest pending wakeup.
    pub wake_ns: u64,
    /// Timestamp of the `sched_switch` that put the task on a CPU.
    pub run_ns: u64,
    /// CPU named by `target_cpu=` at wakeup time, when recorded.
    pub target_cpu: Option<u32>,
    /// CPU the task finally ran on.
    pub run_cpu: Option<u32>,
}

impl Latency {
    /// Wait time in nanoseconds: `run_ns - wake_ns`, saturating at zero for
    /// out-of-order timestamps.
    pub fn latency_ns(&self) -> u64 {
        self.run_ns.saturating_sub(self.wake_ns)
    }
}

/// Aggregate runnable wait statistics for one thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadStats {
    /// Thread id.
    pub pid: u32,
    /// Most recent command name seen for the thread.
    pub comm: String,
    /// Number of waits measured.
    pub samples: usize,
    /// Sum of all wait times in nanoseconds.
    pub total_ns: u64,
    /// Shortest wait in nanoseconds.
    pub min_ns: u64,
    /// Longest wait in nanoseconds.
    pub max_ns: u64,
}

impl ThreadStats {
    /// Mean wait in nanoseconds (`total_ns / samples`), or zero when there
    /// are no samples.
    pub fn avg_ns(&self) -> u64 {
        if self.samples == 0 {
            0
        } else {
            self.total_ns / self.samples as u64
        }
    }
}

/// A parsed scheduler recording together with the waits derived from it.
#[derive(Debug, Clone, Default)]
pub struct Trace {
    events: Vec<Event>,
    latencies: Vec<Latency>,
}

impl Trace {
    /// Parse ftrace text and derive runnable waits from it.
    pub fn parse(text: &str) -> Trace {
        let events = parse_events(text);
        let latencies = compute_latencies(&events);
        Trace { events, latencies }
    }

    /// Every recognized event, in file order.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Every measured wait, in the order the waiting tasks were scheduled.
    pub fn latencies(&self) -> &[Latency] {
        &self.latencies
    }

    /// Per-thread aggregates, worst maximum wait first.
    pub fn stats(&self) -> Vec<ThreadStats> {
        thread_stats(&self.latencies)
    }

    /// The `limit` longest waits, worst first.
    pub fn worst(&self, limit: usize) -> Vec<&Latency> {
        let mut sorted: Vec<&Latency> = self.latencies.iter().collect();
        sorted.sort_by(|a, b| {
            b.latency_ns()
                .cmp(&a.latency_ns())
                .then_with(|| a.pid.cmp(&b.pid))
                .then_with(|| a.wake_ns.cmp(&b.wake_ns))
        });
        sorted.truncate(limit);
        sorted
    }

    /// A short deterministic text report of the recording.
    pub fn summary(&self) -> String {
        if self.latencies.is_empty() {
            return "scheduler latency: no samples".to_string();
        }
        let stats = self.stats();
        let mut out = format!(
            "scheduler latency: {} samples across {} threads",
            self.latencies.len(),
            stats.len()
        );
        for stat in stats.iter().take(5) {
            out.push_str(&format!(
                "\n  {} ({}): n={} avg={} max={}",
                stat.comm,
                stat.pid,
                stat.samples,
                format_ns(stat.avg_ns()),
                format_ns(stat.max_ns)
            ));
        }
        out
    }
}

/// Parse ftrace text into scheduler events, skipping everything else.
pub fn parse_events(text: &str) -> Vec<Event> {
    let mut events = Vec::new();
    for line in text.lines() {
        if let Some(event) = parse_line(line) {
            events.push(event);
        }
    }
    events
}

/// Parse ftrace text and return just the runnable waits.
pub fn parse(text: &str) -> Trace {
    Trace::parse(text)
}

/// Parse ftrace text and render the short latency report.
pub fn summarize(text: &str) -> String {
    Trace::parse(text).summary()
}

/// Parse an ftrace timestamp token into nanoseconds.
///
/// The token is `seconds.fraction`, with or without the trailing colon. The
/// fraction is decimal seconds; digits beyond the ninth are truncated. Returns
/// `None` for non-numeric input or when the value does not fit in a `u64`.
pub fn parse_timestamp(token: &str) -> Option<u64> {
    let token = token.strip_suffix(':').unwrap_or(token);
    let (seconds, fraction) = token.split_once('.')?;
    if seconds.is_empty() || fraction.is_empty() {
        return None;
    }
    if !seconds.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let seconds: u64 = seconds.parse().ok()?;
    let mut nanos: u64 = 0;
    let mut digits = 0u32;
    for byte in fraction.bytes().take(9) {
        nanos = nanos * 10 + u64::from(byte - b'0');
        digits += 1;
    }
    while digits < 9 {
        nanos *= 10;
        digits += 1;
    }
    seconds
        .checked_mul(1_000_000_000)?
        .checked_add(nanos)
}

/// Human-readable duration for a nanosecond count.
pub fn format_ns(ns: u64) -> String {
    if ns < 1_000 {
        format!("{ns} ns")
    } else if ns < 1_000_000 {
        format!("{:.3} us", ns as f64 / 1_000.0)
    } else {
        format!("{:.3} ms", ns as f64 / 1_000_000.0)
    }
}

/// Aggregate waits per thread, ordered by maximum wait, then total, then pid.
pub fn thread_stats(latencies: &[Latency]) -> Vec<ThreadStats> {
    let mut by_pid: HashMap<u32, ThreadStats> = HashMap::new();
    for latency in latencies {
        let entry = by_pid.entry(latency.pid).or_insert(ThreadStats {
            pid: latency.pid,
            comm: latency.comm.clone(),
            samples: 0,
            total_ns: 0,
            min_ns: u64::MAX,
            max_ns: 0,
        });
        let wait = latency.latency_ns();
        entry.comm = latency.comm.clone();
        entry.samples += 1;
        entry.total_ns = entry.total_ns.saturating_add(wait);
        entry.min_ns = entry.min_ns.min(wait);
        entry.max_ns = entry.max_ns.max(wait);
    }
    let mut stats: Vec<ThreadStats> = by_pid.into_values().collect();
    stats.sort_by(|a, b| {
        b.max_ns
            .cmp(&a.max_ns)
            .then_with(|| b.total_ns.cmp(&a.total_ns))
            .then_with(|| a.pid.cmp(&b.pid))
    });
    stats
}

/// The wait a task has accumulated but not yet spent on a CPU.
#[derive(Debug, Clone)]
struct Waiting {
    wake_ns: u64,
    target_cpu: Option<u32>,
}

/// Match wakeups with the switches that schedule the woken task.
fn compute_latencies(events: &[Event]) -> Vec<Latency> {
    let mut waiting: HashMap<u32, Waiting> = HashMap::new();
    let mut running: HashSet<u32> = HashSet::new();
    let mut latencies = Vec::new();

    for event in events {
        match event {
            Event::Wakeup(wakeup) => {
                let pid = wakeup.task.pid;
                if pid == 0 || running.contains(&pid) {
                    continue;
                }
                waiting.entry(pid).or_insert_with(|| Waiting {
                    wake_ns: wakeup.timestamp_ns,
                    target_cpu: wakeup.target_cpu,
                });
            }
            Event::Switch(switch) => {
                let prev = switch.prev.pid;
                let next = switch.next.pid;
                if prev != 0 {
                    running.remove(&prev);
                    if switch.prev_state == Some('R') {
                        waiting.entry(prev).or_insert_with(|| Waiting {
                            wake_ns: switch.timestamp_ns,
                            target_cpu: None,
                        });
                    } else {
                        waiting.remove(&prev);
                    }
                }
                if next != 0 {
                    if let Some(wait) = waiting.remove(&next) {
                        latencies.push(Latency {
                            comm: switch.next.comm.clone(),
                            pid: next,
                            wake_ns: wait.wake_ns,
                            run_ns: switch.timestamp_ns,
                            target_cpu: wait.target_cpu,
                            run_cpu: switch.cpu,
                        });
                    }
                    running.insert(next);
                }
            }
        }
    }
    latencies
}

fn parse_line(line: &str) -> Option<Event> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (timestamp_ns, cpu, rest) = split_prefix(line)?;
    let rest = rest.trim_start();
    let (name, fields) = rest
        .split_once(char::is_whitespace)
        .unwrap_or((rest, ""));
    match name.trim_end_matches(':') {
        "sched_switch" => parse_switch(timestamp_ns, cpu, fields).map(Event::Switch),
        "sched_wakeup" | "sched_waking" | "sched_wakeup_new" => {
            parse_wakeup(timestamp_ns, cpu, fields).map(Event::Wakeup)
        }
        _ => None,
    }
}

/// Split `prefix [cpu] timestamp: rest` into its timestamp, optional CPU and
/// the remainder of the line.
fn split_prefix(line: &str) -> Option<(u64, Option<u32>, &str)> {
    let mut offset = 0;
    for token in line.split_whitespace() {
        let start = offset + line[offset..].find(token)?;
        let end = start + token.len();
        if token.ends_with(':') {
            if let Some(timestamp) = parse_timestamp(token) {
                let cpu = line[..start].split_whitespace().find_map(parse_cpu_token);
                return Some((timestamp, cpu, &line[end..]));
            }
        }
        offset = end;
    }
    None
}

fn parse_cpu_token(token: &str) -> Option<u32> {
    token.strip_prefix('[')?.strip_suffix(']')?.parse().ok()
}

fn parse_wakeup(timestamp_ns: u64, cpu: Option<u32>, fields: &str) -> Option<Wakeup> {
    let task = parse_task(fields, "")?;
    let target_cpu = token_after(fields, "target_cpu=").and_then(|value| value.parse().ok());
    Some(Wakeup {
        timestamp_ns,
        cpu,
        target_cpu,
        task,
    })
}

fn parse_switch(timestamp_ns: u64, cpu: Option<u32>, fields: &str) -> Option<Switch> {
    let (prev_text, next_text) = fields.split_once("==>")?;
    let prev = parse_task(prev_text, "prev_")?;
    let next = parse_task(next_text, "next_")?;
    let prev_state = token_after(prev_text, "prev_state=").and_then(|value| value.chars().next());
    Some(Switch {
        timestamp_ns,
        cpu,
        prev,
        prev_state,
        next,
    })
}

fn parse_task(text: &str, prefix: &str) -> Option<Task> {
    let comm_key = format!("{prefix}comm=");
    let pid_key = format!("{prefix}pid=");
    let prio_key = format!("{prefix}prio=");
    let comm = field_until(text, &comm_key, &pid_key)?;
    let pid = token_after(text, &pid_key)?.parse::<u32>().ok()?;
    let prio = token_after(text, &prio_key).and_then(|value| value.parse::<i32>().ok());
    Some(Task {
        comm: comm.to_string(),
        pid,
        prio,
    })
}

/// The value after `key`, up to (not including) `stop`, trimmed of
/// surrounding whitespace. `None` when the key is absent or the value empty.
fn field_until<'a>(text: &'a str, key: &str, stop: &str) -> Option<&'a str> {
    let start = text.find(key)? + key.len();
    let rest = &text[start..];
    let end = rest.find(stop).unwrap_or(rest.len());
    let value = rest[..end].trim();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// The first whitespace-delimited value after `key`.
fn token_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let start = text.find(key)? + key.len();
    let rest = &text[start..];
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    if end == 0 {
        None
    } else {
        Some(&rest[..end])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wakeups(text: &str) -> Vec<Wakeup> {
        parse_events(text)
            .into_iter()
            .filter_map(|event| match event {
                Event::Wakeup(wakeup) => Some(wakeup),
                Event::Switch(_) => None,
            })
            .collect()
    }

    #[test]
    fn parses_wakeup_fields() {
        let text = " kworker/u8:1-42 [000] d..2 1000.001000: sched_wakeup: comm=RenderThread pid=1234 prio=96 target_cpu=001";
        let events = parse_events(text);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].timestamp_ns(), 1_000_001_000_000);
        match &events[0] {
            Event::Wakeup(wakeup) => {
                assert_eq!(wakeup.task.comm, "RenderThread");
                assert_eq!(wakeup.task.pid, 1234);
                assert_eq!(wakeup.task.prio, Some(96));
                assert_eq!(wakeup.cpu, Some(0));
                assert_eq!(wakeup.target_cpu, Some(1));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn parses_switch_fields() {
        let text = " app-100 [002] d..2 20.000000: sched_switch: prev_comm=app prev_pid=100 prev_prio=96 prev_state=R+ ==> next_comm=other next_pid=200 next_prio=120";
        let events = parse_events(text);
        assert_eq!(events.len(), 1);
        match &events[0] {
            Event::Switch(switch) => {
                assert_eq!(switch.cpu, Some(2));
                assert_eq!(switch.prev.comm, "app");
                assert_eq!(switch.prev.pid, 100);
                assert_eq!(switch.prev.prio, Some(96));
                assert_eq!(switch.prev_state, Some('R'));
                assert_eq!(switch.next.comm, "other");
                assert_eq!(switch.next.pid, 200);
                assert_eq!(switch.next.prio, Some(120));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn wakeup_to_switch_is_a_latency() {
        let text = "\
 kworker-42 [000] d..2 1000.001000: sched_wakeup: comm=RenderThread pid=1234 prio=96 target_cpu=001
 kworker-42 [000] d..2 1000.002000: sched_switch: prev_comm=kworker prev_pid=42 prev_prio=120 prev_state=S ==> next_comm=RenderThread next_pid=1234 next_prio=96
";
        let trace = Trace::parse(text);
        assert_eq!(trace.events().len(), 2);
        assert_eq!(trace.latencies().len(), 1);
        let latency = &trace.latencies()[0];
        assert_eq!(latency.comm, "RenderThread");
        assert_eq!(latency.pid, 1234);
        assert_eq!(latency.wake_ns, 1_000_001_000_000);
        assert_eq!(latency.run_ns, 1_000_002_000_000);
        assert_eq!(latency.latency_ns(), 1_000_000);
        assert_eq!(latency.target_cpu, Some(1));
        assert_eq!(latency.run_cpu, Some(0));
    }

    #[test]
    fn runnable_prev_state_starts_a_wait() {
        let text = "\
 app-100 [000] 20.000000: sched_switch: prev_comm=app prev_pid=100 prev_prio=96 prev_state=R ==> next_comm=other next_pid=200 next_prio=120
 other-200 [000] 20.000500: sched_switch: prev_comm=other prev_pid=200 prev_prio=120 prev_state=S ==> next_comm=app next_pid=100 next_prio=96
";
        let trace = Trace::parse(text);
        assert_eq!(trace.latencies().len(), 1);
        assert_eq!(trace.latencies()[0].pid, 100);
        assert_eq!(trace.latencies()[0].latency_ns(), 500_000);
    }

    #[test]
    fn sleeping_prev_state_does_not_start_a_wait() {
        let text = "\
 app-100 [000] 20.000000: sched_switch: prev_comm=app prev_pid=100 prev_prio=96 prev_state=S ==> next_comm=other next_pid=200 next_prio=120
 other-200 [000] 20.000500: sched_switch: prev_comm=other prev_pid=200 prev_prio=120 prev_state=S ==> next_comm=app next_pid=100 next_prio=96
";
        let trace = Trace::parse(text);
        assert!(trace.latencies().is_empty());
    }

    #[test]
    fn earliest_wakeup_wins() {
        let text = "\
 t-1 [000] 30.001000: sched_wakeup: comm=app pid=100 prio=96 target_cpu=001
 t-1 [000] 30.002000: sched_waking: comm=app pid=100 prio=96 target_cpu=000
 t-1 [000] 30.003000: sched_switch: prev_comm=x prev_pid=1 prev_prio=120 prev_state=S ==> next_comm=app next_pid=100 next_prio=96
";
        let trace = Trace::parse(text);
        assert_eq!(trace.latencies().len(), 1);
        assert_eq!(trace.latencies()[0].wake_ns, 30_001_000_000);
        assert_eq!(trace.latencies()[0].latency_ns(), 2_000_000);
        assert_eq!(trace.latencies()[0].target_cpu, Some(1));
    }

    #[test]
    fn wakeup_of_running_task_is_ignored() {
        let text = "\
 a-1 [000] 10.000000: sched_switch: prev_comm=idle prev_pid=0 prev_prio=120 prev_state=R ==> next_comm=app next_pid=100 next_prio=96
 x-1 [000] 10.001000: sched_wakeup: comm=app pid=100 prio=96 target_cpu=000
 a-1 [000] 10.002000: sched_switch: prev_comm=app prev_pid=100 prev_prio=96 prev_state=S ==> next_comm=other next_pid=200 next_prio=120
 o-1 [000] 10.003000: sched_switch: prev_comm=other prev_pid=200 prev_prio=120 prev_state=S ==> next_comm=app next_pid=100 next_prio=96
";
        let trace = Trace::parse(text);
        assert!(trace.latencies().is_empty());
    }

    #[test]
    fn wakeup_new_is_recognized() {
        let text = "\
 t-1 [000] 40.000000: sched_wakeup_new: comm=new pid=300 prio=120 target_cpu=002
 t-1 [000] 40.000250: sched_switch: prev_comm=x prev_pid=1 prev_prio=120 prev_state=S ==> next_comm=new next_pid=300 next_prio=120
";
        let trace = Trace::parse(text);
        assert_eq!(trace.latencies().len(), 1);
        assert_eq!(trace.latencies()[0].latency_ns(), 250_000);
        assert_eq!(trace.latencies()[0].target_cpu, Some(2));
        assert_eq!(trace.latencies()[0].run_cpu, Some(0));
    }

    #[test]
    fn comm_may_contain_spaces() {
        let text = " t-1 [000] 1.000000: sched_switch: prev_comm=my thread prev_pid=7 prev_prio=120 prev_state=S ==> next_comm=other thread next_pid=8 next_prio=120";
        let events = parse_events(text);
        match &events[0] {
            Event::Switch(switch) => {
                assert_eq!(switch.prev.comm, "my thread");
                assert_eq!(switch.next.comm, "other thread");
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn comm_may_be_non_ascii() {
        let text = " t-1 [000] 1.000000: sched_wakeup: comm=线程·一 pid=9 prio=1";
        let wakeup = &wakeups(text)[0];
        assert_eq!(wakeup.task.comm, "线程·一");
        assert_eq!(wakeup.task.pid, 9);
    }

    #[test]
    fn negative_prio_is_kept() {
        let text = " t-1 [000] 1.000000: sched_wakeup: comm=rt pid=9 prio=-8";
        assert_eq!(wakeups(text)[0].task.prio, Some(-8));
    }

    #[test]
    fn missing_prio_is_none() {
        let text = " t-1 [000] 1.000000: sched_wakeup: comm=app pid=9";
        assert_eq!(wakeups(text)[0].task.prio, None);
    }

    #[test]
    fn missing_cpu_prefix_is_none() {
        let text = "1.000000: sched_wakeup: comm=app pid=9";
        let wakeup = &wakeups(text)[0];
        assert_eq!(wakeup.cpu, None);
        assert_eq!(wakeup.task.pid, 9);
    }

    #[test]
    fn multiple_cpus_are_independent() {
        let text = "\
 cpu0-1 [000] 60.000000: sched_wakeup: comm=app pid=100 prio=1 target_cpu=001
 cpu1-2 [001] 60.000100: sched_wakeup: comm=bg pid=200 prio=2 target_cpu=000
 cpu0-1 [000] 60.000200: sched_switch: prev_comm=cpu0 prev_pid=1 prev_prio=120 prev_state=S ==> next_comm=bg next_pid=200 next_prio=2
 cpu1-2 [001] 60.000300: sched_switch: prev_comm=cpu1 prev_pid=2 prev_prio=120 prev_state=S ==> next_comm=app next_pid=100 next_prio=1
";
        let trace = Trace::parse(text);
        assert_eq!(trace.latencies().len(), 2);
        assert_eq!(trace.latencies()[0].pid, 200);
        assert_eq!(trace.latencies()[0].run_cpu, Some(0));
        assert_eq!(trace.latencies()[0].latency_ns(), 100_000);
        assert_eq!(trace.latencies()[1].pid, 100);
        assert_eq!(trace.latencies()[1].run_cpu, Some(1));
        assert_eq!(trace.latencies()[1].latency_ns(), 300_000);
    }

    #[test]
    fn stats_aggregate_per_thread() {
        let text = "\
 t-1 [000] 100.000000: sched_wakeup: comm=alpha pid=100 prio=1 target_cpu=000
 t-1 [000] 100.001000: sched_switch: prev_comm=t prev_pid=1 prev_prio=120 prev_state=S ==> next_comm=alpha next_pid=100 next_prio=1
 t-1 [000] 100.001500: sched_switch: prev_comm=alpha prev_pid=100 prev_prio=1 prev_state=S ==> next_comm=t next_pid=1 next_prio=120
 t-1 [000] 100.002000: sched_wakeup: comm=alpha pid=100 prio=1 target_cpu=000
 t-1 [000] 100.005000: sched_switch: prev_comm=t prev_pid=1 prev_prio=120 prev_state=S ==> next_comm=alpha next_pid=100 next_prio=1
 t-1 [000] 100.010000: sched_wakeup: comm=beta pid=200 prio=2 target_cpu=000
 t-1 [000] 100.012000: sched_switch: prev_comm=t prev_pid=1 prev_prio=120 prev_state=S ==> next_comm=beta next_pid=200 next_prio=2
";
        let trace = Trace::parse(text);
        assert_eq!(trace.latencies().len(), 3);
        let stats = trace.stats();
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0].pid, 100);
        assert_eq!(stats[0].comm, "alpha");
        assert_eq!(stats[0].samples, 2);
        assert_eq!(stats[0].min_ns, 1_000_000);
        assert_eq!(stats[0].max_ns, 3_000_000);
        assert_eq!(stats[0].total_ns, 4_000_000);
        assert_eq!(stats[0].avg_ns(), 2_000_000);
        assert_eq!(stats[1].pid, 200);
        assert_eq!(stats[1].samples, 1);
        assert_eq!(stats[1].max_ns, 2_000_000);
    }

    #[test]
    fn worst_is_sorted_by_latency() {
        let text = "\
 t-1 [000] 70.000000: sched_wakeup: comm=a pid=1 prio=1
 t-1 [000] 70.001000: sched_switch: prev_comm=t prev_pid=9 prev_prio=120 prev_state=S ==> next_comm=a next_pid=1 next_prio=1
 t-1 [000] 70.002000: sched_wakeup: comm=b pid=2 prio=1
 t-1 [000] 70.005000: sched_switch: prev_comm=t prev_pid=9 prev_prio=120 prev_state=S ==> next_comm=b next_pid=2 next_prio=1
 t-1 [000] 70.006000: sched_wakeup: comm=c pid=3 prio=1
 t-1 [000] 70.010000: sched_switch: prev_comm=t prev_pid=9 prev_prio=120 prev_state=S ==> next_comm=c next_pid=3 next_prio=1
";
        let trace = Trace::parse(text);
        let worst = trace.worst(2);
        assert_eq!(worst.len(), 2);
        assert_eq!(worst[0].pid, 3);
        assert_eq!(worst[1].pid, 2);
        assert_eq!(trace.worst(0).len(), 0);
        assert_eq!(trace.worst(99).len(), 3);
    }

    #[test]
    fn summary_reports_samples_and_threads() {
        let text = "\
 t-1 [000] 100.000000: sched_wakeup: comm=alpha pid=100 prio=1 target_cpu=000
 t-1 [000] 100.001000: sched_switch: prev_comm=t prev_pid=1 prev_prio=120 prev_state=S ==> next_comm=alpha next_pid=100 next_prio=1
 t-1 [000] 100.002000: sched_wakeup: comm=beta pid=200 prio=2
 t-1 [000] 100.005000: sched_switch: prev_comm=t prev_pid=1 prev_prio=120 prev_state=S ==> next_comm=beta next_pid=200 next_prio=2
";
        let summary = summarize(text);
        assert!(summary.starts_with("scheduler latency: 2 samples across 2 threads"));
        assert!(summary.contains("beta (200): n=1 avg=3.000 ms max=3.000 ms"));
        assert!(summary.contains("alpha (100): n=1 avg=1.000 ms max=1.000 ms"));
    }

    #[test]
    fn empty_summary_is_stable() {
        assert_eq!(
            summarize(""),
            "scheduler latency: no samples".to_string()
        );
        assert_eq!(Trace::parse("").stats().len(), 0);
    }

    #[test]
    fn parses_crlf_input() {
        let text = " t-1 [000] 1.000000: sched_wakeup: comm=app pid=1 prio=1\r\n t-1 [000] 1.000500: sched_switch: prev_comm=x prev_pid=2 prev_prio=1 prev_state=S ==> next_comm=app next_pid=1 next_prio=1\r\n";
        let trace = Trace::parse(text);
        assert_eq!(trace.latencies().len(), 1);
        assert_eq!(trace.latencies()[0].latency_ns(), 500_000);
    }

    #[test]
    fn unrelated_events_and_headers_are_ignored() {
        let text = "\
# tracer: nop
#
 app-1 [000] 1.000000: tracing_mark_write: B|123|section
 app-1 [000] 1.000100: power/cpu_frequency: cpu_id=0 state=1800000
 app-1 [000] 1.000200: sched_stat_runtime: comm=app pid=1 runtime=1000 [ns]
";
        assert!(parse_events(text).is_empty());
        assert!(Trace::parse(text).latencies().is_empty());
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let lines = [
            "sched_switch: prev_comm=a prev_pid=1 prev_prio=1 prev_state=R",
            "1.000: sched_switch: prev_comm=a prev_pid=1 prev_prio=1 prev_state=R",
            "1.000: sched_switch: prev_comm=a prev_pid=1 prev_prio=1 prev_state=R ==> next_comm=b",
            "1.000: sched_switch: prev_comm=a prev_pid=x prev_prio=1 prev_state=R ==> next_comm=b next_pid=2 next_prio=2",
            "1.000: sched_switch: prev_comm=a prev_pid=1 prev_prio=1 prev_state=R ==> next_comm=b next_pid=2.5 next_prio=2",
            "1.000: sched_wakeup: comm= pid=1",
            "1.000: sched_wakeup: pid=1",
            "1.000: sched_wakeup: comm=a pid=abc",
            "18446744073709551616.000000: sched_wakeup: comm=a pid=1",
            "1.2.3: sched_wakeup: comm=a pid=1",
            ".000: sched_wakeup: comm=a pid=1",
            "1.: sched_wakeup: comm=a pid=1",
            "1.000",
            "nonsense",
            "[]: sched_wakeup: comm=a pid=1",
        ];
        for line in lines {
            assert!(
                parse_events(line).is_empty(),
                "expected no event from {line:?}"
            );
        }
    }

    #[test]
    fn arbitrary_text_never_panics() {
        let nasty = [
            "",
            " ",
            "\r\n\r\n",
            "#",
            "::::",
            "1.000: sched_switch: ==>",
            "1.000: sched_switch: prev_comm= prev_pid=0 prev_prio= prev_state= ==> next_comm= next_pid= next_prio=",
            "999999999999999999999.999999999999999999999: sched_switch: prev_comm=a prev_pid=4294967295 prev_prio=-2147483648 prev_state=R ==> next_comm=b next_pid=4294967295 next_prio=2147483647",
            "1.000: sched_wakeup: comm=a\u{2028}b pid=1 prio=1 target_cpu=99999999999999999999",
            "1.000: sched_wakeup: comm=a pid=-1",
            "1.000: sched_wakeup: comm=a pid=1 target_cpu=-1",
            "\u{feff}1.000: sched_wakeup: comm=a pid=1",
            "1.000: sched_switch: prev_comm=a prev_pid=1 prev_prio=1 prev_state=D|K ==> next_comm=b next_pid=2 next_prio=2",
            "1.000: sched_switch: prev_comm=a prev_pid=1 prev_prio=1 prev_state= ==> next_comm=b next_pid=2 next_prio=2",
        ];
        for text in nasty {
            // Must simply not panic; the derived waits must be consistent with
            // the events that were recognized.
            let trace = Trace::parse(text);
            let wake_count = trace
                .events()
                .iter()
                .filter(|event| matches!(event, Event::Wakeup(_)))
                .count();
            assert!(trace.latencies().len() <= wake_count + trace.events().len());
            for latency in trace.latencies() {
                assert!(latency.run_ns >= latency.wake_ns);
            }
        }
    }

    #[test]
    fn overflowing_timestamps_are_rejected() {
        assert_eq!(parse_timestamp("18446744073709551616.0:"), None);
        assert_eq!(parse_timestamp("18446744073.709551616"), None);
        assert_eq!(parse_timestamp("18446744073.709551615"), Some(u64::MAX));
    }

    #[test]
    fn timestamp_parsing() {
        assert_eq!(parse_timestamp("1000.001000:"), Some(1_000_001_000_000));
        assert_eq!(parse_timestamp("1.5"), Some(1_500_000_000));
        assert_eq!(parse_timestamp("0.000000001"), Some(1));
        assert_eq!(parse_timestamp("1.123456789123"), Some(1_123_456_789));
        assert_eq!(parse_timestamp("0.0"), Some(0));
        assert_eq!(parse_timestamp("1.0:"), Some(1_000_000_000));
        for bad in ["", "1", ".5", "1.", "a.5", "1.a", "-1.0", "1.2.3"] {
            assert_eq!(parse_timestamp(bad), None, "token {bad:?}");
        }
    }

    #[test]
    fn format_ns_units() {
        assert_eq!(format_ns(999), "999 ns");
        assert_eq!(format_ns(1_500), "1.500 us");
        assert_eq!(format_ns(1_500_000), "1.500 ms");
        assert_eq!(format_ns(0), "0 ns");
    }

    #[test]
    fn backwards_timestamp_saturates() {
        let text = "\
 t-1 [000] 90.000000: sched_wakeup: comm=app pid=100 prio=1
 t-1 [000] 80.000000: sched_switch: prev_comm=x prev_pid=1 prev_prio=120 prev_state=S ==> next_comm=app next_pid=100 next_prio=1
";
        let trace = Trace::parse(text);
        assert_eq!(trace.latencies().len(), 1);
        assert_eq!(trace.latencies()[0].latency_ns(), 0);
    }

    #[test]
    fn idle_task_is_not_tracked() {
        let text = "\
 <idle>-0 [000] 1.000000: sched_wakeup: comm=swapper/0 pid=0 prio=120 target_cpu=000
 <idle>-0 [000] 1.001000: sched_switch: prev_comm=swapper/0 prev_pid=0 prev_prio=120 prev_state=R ==> next_comm=app next_pid=100 next_prio=96
 <idle>-0 [000] 1.002000: sched_wakeup: comm=swapper/0 pid=0 prio=120 target_cpu=000
 <idle>-0 [000] 1.003000: sched_switch: prev_comm=app prev_pid=100 prev_prio=96 prev_state=S ==> next_comm=swapper/0 next_pid=0 next_prio=120
";
        let trace = Trace::parse(text);
        assert!(trace.latencies().is_empty());
    }

    #[test]
    fn event_timestamp_accessor() {
        let events = parse_events(
            " t-1 [000] 1.000000: sched_wakeup: comm=a pid=1\n t-1 [000] 2.000000: sched_switch: prev_comm=a prev_pid=1 prev_prio=1 prev_state=S ==> next_comm=b next_pid=2 next_prio=2\n",
        );
        assert_eq!(events[0].timestamp_ns(), 1_000_000_000);
        assert_eq!(events[1].timestamp_ns(), 2_000_000_000);
    }
}
