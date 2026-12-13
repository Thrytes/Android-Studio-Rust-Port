//! Parsing for Android ANR traces (`/data/anr/traces.txt` and Dropbox entries).
//!
//! An ANR trace is a sequence of process sections, each opened by a
//! `----- pid N at <timestamp> -----` header. A section carries the process
//! command line and then one block per thread: a quoted thread header with
//! priority, tid and state, followed by `|` metadata lines, `at` Java frames
//! and `- locked` / `- waiting to lock` monitor lines.
//!
//! [`parse`] turns that text into [`ProcessDump`] values. [`main_thread`],
//! [`blocked_threads`] and [`deadlock_candidates`] surface the parts a crash
//! report usually needs. Malformed or unrelated lines are skipped instead of
//! causing a panic, CRLF input is accepted, and a file may hold several
//! process sections.

use std::collections::{HashMap, HashSet};

/// One `at ...` Java frame of a thread dump.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JavaFrame {
    /// Fully qualified method, e.g. `com.example.Foo.bar`.
    pub method: String,
    /// Source file, e.g. `Foo.java`, when the frame names one.
    pub file: Option<String>,
    /// 1-based source line, when the frame gives a number.
    pub line: Option<u32>,
    /// True for `(Native method)` frames.
    pub native: bool,
}

/// One thread block of a process dump.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadDump {
    /// Quoted thread name from the header, e.g. `main`.
    pub name: String,
    /// Thread id from `tid=`.
    pub tid: Option<u32>,
    /// Java priority from `prio=`.
    pub prio: Option<i32>,
    /// Header state, e.g. `Blocked`, `WaitingFor`, `Native`.
    pub state: String,
    /// True when the header marks the thread `daemon`.
    pub daemon: bool,
    /// Java frames printed under the header, in trace order.
    pub frames: Vec<JavaFrame>,
    /// Monitor ids this thread holds (`- locked <id>`).
    pub held_locks: Vec<String>,
    /// Monitor id this thread is waiting for (`- waiting to lock / on <id>`).
    pub waiting_on: Option<String>,
}

/// One `----- pid N at ... -----` section of an ANR trace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessDump {
    /// Process id from the section header.
    pub pid: Option<u32>,
    /// Timestamp text from the section header, e.g. `2021-01-01 00:00:00`.
    pub timestamp: Option<String>,
    /// `Cmd line:` value, e.g. `com.example.app`.
    pub cmd_line: Option<String>,
    /// Thread blocks in the order they were printed.
    pub threads: Vec<ThreadDump>,
}

/// Parse every process section in `text`, preserving their printed order.
///
/// Recognised lines are the `----- pid N at ... -----` header, `Cmd line:`,
/// quoted thread headers, `|` metadata (skipped), `at ...` frames,
/// `- locked <id>` / `- waiting to lock <id>` / `- waiting on <id>` monitor
/// lines and `... N more` omitted-frame markers (skipped). Anything else is
/// ignored.
pub fn parse(text: &str) -> Vec<ProcessDump> {
    let mut dumps: Vec<ProcessDump> = Vec::new();
    // Index of the thread that later `at` / `-` lines belong to.
    let mut current_thread: Option<usize> = None;

    for raw in text.lines() {
        // `lines` splits CRLF, but a lone trailing CR is cheap to drop.
        let line = raw.trim_end_matches('\r').trim();

        if let Some((pid, timestamp)) = parse_process_header(line) {
            dumps.push(ProcessDump {
                pid: Some(pid),
                timestamp,
                cmd_line: None,
                threads: Vec::new(),
            });
            current_thread = None;
            continue;
        }

        let Some(dump) = dumps.last_mut() else {
            // Threads and frames before any process header have no owner.
            continue;
        };

        if let Some(cmd_line) = parse_cmd_line(line) {
            dump.cmd_line = Some(cmd_line);
            continue;
        }

        if let Some(thread) = parse_thread_header(line) {
            dump.threads.push(thread);
            current_thread = Some(dump.threads.len() - 1);
            continue;
        }

        let Some(thread) = current_thread.and_then(|index| dump.threads.get_mut(index)) else {
            continue;
        };

        if line.starts_with('|') {
            continue;
        }
        if let Some(entry) = line.strip_prefix("at ") {
            thread.frames.push(parse_frame(entry));
            continue;
        }
        if let Some(rest) = line.strip_prefix("- ") {
            parse_lock_line(rest, thread);
        }
        // `... N more` markers and everything else are ignored.
    }

    dumps
}

/// The thread named `main` of `dump`, if it was captured.
pub fn main_thread(dump: &ProcessDump) -> Option<&ThreadDump> {
    dump.threads.iter().find(|thread| thread.name == "main")
}

/// Threads whose header state mentions `Blocked` or `Waiting`.
pub fn blocked_threads(dump: &ProcessDump) -> Vec<&ThreadDump> {
    dump.threads
        .iter()
        .filter(|thread| {
            let state = thread.state.to_ascii_lowercase();
            state.contains("blocked") || state.contains("waiting")
        })
        .collect()
}

/// Describe lock cycles and wait chains that could be a deadlock.
///
/// A thread that waits on a monitor held by another waiting thread is
/// followed until the chain closes into a cycle or ends. Cycles are reported
/// once (rotated to start at the lowest thread index), as
/// `"main" (tid 1) waits <0x1> -> "worker" (tid 12) waits <0x2> -> "main" (tid 1)`.
/// One-way chains that do not close are reported as a single relation,
/// `"main" (tid 1) waits <0x1> -> "worker" (tid 12)`.
pub fn deadlock_candidates(dump: &ProcessDump) -> Vec<String> {
    let threads = &dump.threads;

    // Monitor id -> the threads that print a `- locked <id>` line for it.
    let mut holders: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, thread) in threads.iter().enumerate() {
        for lock in &thread.held_locks {
            holders.entry(lock.as_str()).or_default().push(index);
        }
    }

    let mut cycles: Vec<Vec<usize>> = Vec::new();
    let mut seen_cycles: HashSet<Vec<usize>> = HashSet::new();
    let mut cycle_edges: HashSet<(usize, usize)> = HashSet::new();

    for start in 0..threads.len() {
        let Some(first_lock) = threads[start].waiting_on.as_deref() else {
            continue;
        };
        for &first in holders_of(&holders, first_lock) {
            if first == start || threads[first].waiting_on.is_none() {
                continue;
            }

            let mut path = vec![start, first];
            let mut visited: HashMap<usize, usize> = HashMap::new();
            visited.insert(start, 0);
            visited.insert(first, 1);
            let mut current = first;

            while let Some(lock) = threads[current].waiting_on.as_deref() {
                let next = match holders_of(&holders, lock)
                    .iter()
                    .copied()
                    .find(|&holder| holder != current)
                {
                    Some(next) => next,
                    None => break,
                };

                if let Some(&position) = visited.get(&next) {
                    let cycle = path[position..].to_vec();
                    // A self-wait is not a deadlock; two or more threads are.
                    if cycle.len() >= 2 {
                        let key = canonical_cycle(cycle.clone());
                        if seen_cycles.insert(key) {
                            cycle_edges.extend(cycle_pairs(&cycle));
                            cycles.push(cycle);
                        }
                    }
                    break;
                }
                if threads[next].waiting_on.is_none() {
                    break;
                }
                visited.insert(next, path.len());
                path.push(next);
                current = next;
            }
        }
    }

    // Direct waits on a monitor held by another waiting thread that are not
    // already part of a reported cycle.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut seen_pairs: HashSet<(usize, usize)> = HashSet::new();
    for (a, thread) in threads.iter().enumerate() {
        let Some(lock) = thread.waiting_on.as_deref() else {
            continue;
        };
        for &b in holders_of(&holders, lock) {
            if b == a || threads[b].waiting_on.is_none() || cycle_edges.contains(&(a, b)) {
                continue;
            }
            if seen_pairs.insert((a, b)) {
                pairs.push((a, b));
            }
        }
    }

    let mut candidates = Vec::with_capacity(cycles.len() + pairs.len());
    for cycle in &cycles {
        candidates.push(describe_cycle(threads, cycle));
    }
    for (a, b) in pairs {
        let lock = threads[a].waiting_on.as_deref().unwrap_or("");
        candidates.push(format!(
            "{} waits <{}> -> {}",
            thread_label(&threads[a]),
            lock,
            thread_label(&threads[b])
        ));
    }
    candidates
}

/// Parse `----- pid N at <timestamp> -----`; returns the pid and timestamp.
fn parse_process_header(line: &str) -> Option<(u32, Option<String>)> {
    let rest = line.strip_prefix("----- pid ")?;
    let rest = rest.strip_suffix("-----").unwrap_or(rest).trim();
    let (pid, timestamp) = match rest.split_once(" at ") {
        Some((pid, timestamp)) => (pid.trim(), Some(timestamp.trim().to_string())),
        None => (rest, None),
    };
    let pid = pid.parse().ok()?;
    Some((pid, timestamp.filter(|value| !value.is_empty())))
}

/// Parse `Cmd line: com.example.app` (or the `Cmdline:` spelling).
fn parse_cmd_line(line: &str) -> Option<String> {
    let rest = line
        .strip_prefix("Cmd line:")
        .or_else(|| line.strip_prefix("Cmdline:"))?;
    let cmd_line = rest.trim();
    if cmd_line.is_empty() {
        None
    } else {
        Some(cmd_line.to_string())
    }
}

/// Parse a quoted thread header such as
/// `"main" prio=5 tid=1 Blocked` or `"Signal Catcher" daemon prio=10 tid=2 WaitingFor`.
fn parse_thread_header(line: &str) -> Option<ThreadDump> {
    let rest = line.strip_prefix('"')?;
    let close = rest.find('"')?;
    let name = rest[..close].to_string();
    let attributes = &rest[close + 1..];

    let mut thread = ThreadDump {
        name,
        ..ThreadDump::default()
    };
    let mut state: Option<String> = None;
    let mut saw_attribute = false;

    for token in attributes.split_whitespace() {
        if token == "daemon" {
            thread.daemon = true;
            saw_attribute = true;
        } else if let Some(value) = token.strip_prefix("prio=") {
            thread.prio = value.parse().ok();
            saw_attribute = true;
        } else if let Some(value) = token.strip_prefix("tid=") {
            thread.tid = value.parse().ok();
            saw_attribute = true;
        } else if token.contains('=') {
            // Other header metadata (e.g. `sysTid=`), not interesting here.
            saw_attribute = true;
        } else if state.is_none() {
            state = Some(token.to_string());
        }
    }

    // A bare quoted string is not a thread header; require prio/tid/daemon.
    if !saw_attribute {
        return None;
    }
    thread.state = state.unwrap_or_default();
    Some(thread)
}

/// Parse the text after `at ` into a frame.
fn parse_frame(entry: &str) -> JavaFrame {
    let entry = entry.trim();
    // The source location is the trailing parenthesised group.
    let (symbol, location) = match entry.rfind('(') {
        Some(open) if entry.ends_with(')') => (&entry[..open], Some(&entry[open + 1..entry.len() - 1])),
        _ => (entry, None),
    };

    let mut frame = JavaFrame {
        method: symbol.trim().to_string(),
        ..JavaFrame::default()
    };

    if let Some(location) = location {
        let location = location.trim();
        let lower = location.to_ascii_lowercase();
        if lower == "native method" {
            frame.native = true;
        } else if lower.starts_with("unknown source") {
            // No file; some VMs still append `:line` after `Unknown Source`.
            frame.line = location
                .split_once(':')
                .and_then(|(_, line)| line.trim().parse().ok());
        } else if !location.is_empty() {
            match location.rsplit_once(':') {
                Some((file, line)) => {
                    frame.file = Some(file.to_string());
                    frame.line = line.trim().parse().ok();
                }
                None => frame.file = Some(location.to_string()),
            }
        }
    }

    frame
}

/// Parse a `- locked ...` / `- waiting to lock ...` / `- waiting on ...` line.
fn parse_lock_line(line: &str, thread: &mut ThreadDump) {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("locked ") {
        if let Some(lock) = lock_id(rest) {
            thread.held_locks.push(lock);
        }
    } else if let Some(rest) = line
        .strip_prefix("waiting to lock ")
        .or_else(|| line.strip_prefix("waiting on "))
    {
        if thread.waiting_on.is_none() {
            thread.waiting_on = lock_id(rest);
        }
    }
}

/// Extract the monitor id from `<0x...>`.
fn lock_id(text: &str) -> Option<String> {
    let open = text.find('<')?;
    let close = text[open + 1..].find('>')?;
    Some(text[open + 1..open + 1 + close].trim().to_string())
}

/// Threads holding `lock`.
fn holders_of<'a>(holders: &'a HashMap<&str, Vec<usize>>, lock: &str) -> &'a [usize] {
    holders.get(lock).map(Vec::as_slice).unwrap_or(&[])
}

/// Rotate `cycle` so it starts at the lowest thread index, for deduplication.
fn canonical_cycle(cycle: Vec<usize>) -> Vec<usize> {
    let min = match cycle.iter().min() {
        Some(&min) => min,
        None => return cycle,
    };
    let position = cycle.iter().position(|&value| value == min).unwrap_or(0);
    let mut cycle = cycle;
    cycle.rotate_left(position);
    cycle
}

/// Directed edges of a cycle: each thread waits on a lock held by the next.
fn cycle_pairs(cycle: &[usize]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::with_capacity(cycle.len());
    for (index, &thread) in cycle.iter().enumerate() {
        pairs.push((thread, cycle[(index + 1) % cycle.len()]));
    }
    pairs
}

/// `"main" (tid 1)`, or just `"main"` when the tid is unknown.
fn thread_label(thread: &ThreadDump) -> String {
    match thread.tid {
        Some(tid) => format!("\"{}\" (tid {})", thread.name, tid),
        None => format!("\"{}\"", thread.name),
    }
}

/// Format a cycle as a chain of threads and the locks they wait on.
fn describe_cycle(threads: &[ThreadDump], cycle: &[usize]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for &index in cycle {
        parts.push(thread_label(&threads[index]));
        if let Some(lock) = &threads[index].waiting_on {
            parts.push(format!("waits <{}> ->", lock));
        }
    }
    parts.push(thread_label(&threads[cycle[0]]));
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[&str]) -> String {
        lines.join("\n")
    }

    fn frame(method: &str, file: Option<&str>, line: Option<u32>, native: bool) -> JavaFrame {
        JavaFrame {
            method: method.to_string(),
            file: file.map(str::to_string),
            line,
            native,
        }
    }

    /// A realistic two-process `traces.txt` excerpt with native frames,
    /// omitted-frame markers, monitor lines and a main/worker lock cycle.
    fn sample_traces() -> &'static str {
        r#"----- pid 1234 at 2021-01-01 00:00:00 -----
Cmd line: com.example.app
Build fingerprint: 'google/sdk/phone:11/RKQ1/123:user/release-keys'
"main" prio=5 tid=1 Blocked
  | group="main" sCount=1 dsCount=0 obj=0x1000 self=0x2000
  | sysTid=1234 nice=0 cgrp=default sched=0/0 handle=0x3000
  | state=S schedstat=( 123 456 789 ) utm=1 stm=2 core=0 HZ=100
  | stack=0x7f00000000-0x7f00002000 stackSize=8MB
  | held mutexes=
  at com.example.MainActivity.onCreate(MainActivity.java:42)
  at android.app.Activity.performCreate(Activity.java:8000)
  at android.os.Looper.loop(Looper.java:223)
  - waiting to lock <0x0abc> (a java.lang.Object) held by thread 12
  - locked <0x0def> (a java.lang.Object)
"worker" prio=5 tid=12 Blocked
  | group="main" sCount=1 dsCount=0 obj=0x4000 self=0x5000
  at com.example.Worker.run(Worker.kt:7)
  - waiting to lock <0x0def> (a java.lang.Object) held by thread 1
  - locked <0x0abc> (a java.lang.Object)
"binder:1234_1" prio=5 tid=8 Native
  at android.os.BinderProxy.transactNative(Native method)
  ... 23 more
----- pid 5678 at 2021-01-01 00:05:00 -----
Cmd line: com.example.other
"main" prio=5 tid=1 Native
  | group="main" sCount=1 dsCount=0
  at android.os.MessageQueue.nativePollOnce(Native method)
  at android.os.Looper.loop(Looper.java:223)
"Signal Catcher" daemon prio=10 tid=2 WaitingFor
  at art::SignalCatcher::Run(SignalCatcher.cc)
"FinalizerDaemon" daemon prio=5 tid=3 Waiting
  at java.lang.Object.wait(Native method)
  - waiting on <0x1234> (a java.lang.ref.ReferenceQueue)
----- end 5678 -----
"#
    }

    #[test]
    fn parses_multiple_processes() {
        let dumps = parse(sample_traces());

        assert_eq!(dumps.len(), 2);
        assert_eq!(dumps[0].pid, Some(1234));
        assert_eq!(
            dumps[0].timestamp.as_deref(),
            Some("2021-01-01 00:00:00")
        );
        assert_eq!(dumps[0].cmd_line.as_deref(), Some("com.example.app"));
        assert_eq!(dumps[0].threads.len(), 3);
        assert_eq!(dumps[1].pid, Some(5678));
        assert_eq!(
            dumps[1].timestamp.as_deref(),
            Some("2021-01-01 00:05:00")
        );
        assert_eq!(dumps[1].cmd_line.as_deref(), Some("com.example.other"));
        assert_eq!(dumps[1].threads.len(), 3);
    }

    #[test]
    fn thread_header_fields() {
        let dumps = parse(sample_traces());

        let main = &dumps[0].threads[0];
        assert_eq!(main.name, "main");
        assert_eq!(main.tid, Some(1));
        assert_eq!(main.prio, Some(5));
        assert_eq!(main.state, "Blocked");
        assert!(!main.daemon);

        let catcher = &dumps[1].threads[1];
        assert_eq!(catcher.name, "Signal Catcher");
        assert_eq!(catcher.state, "WaitingFor");
        assert!(catcher.daemon);
        assert_eq!(catcher.prio, Some(10));
        assert_eq!(catcher.tid, Some(2));
    }

    #[test]
    fn java_frames_and_native_frames() {
        let dumps = parse(sample_traces());

        let main = &dumps[0].threads[0];
        assert_eq!(main.frames.len(), 3);
        assert_eq!(
            main.frames[0],
            frame(
                "com.example.MainActivity.onCreate",
                Some("MainActivity.java"),
                Some(42),
                false
            )
        );

        let binder = &dumps[0].threads[2];
        // `... 23 more` is an omitted-frame marker, not a frame.
        assert_eq!(binder.frames.len(), 1);
        assert_eq!(
            binder.frames[0],
            frame("android.os.BinderProxy.transactNative", None, None, true)
        );
    }

    #[test]
    fn lock_lines() {
        let dumps = parse(sample_traces());

        let main = &dumps[0].threads[0];
        assert_eq!(main.waiting_on.as_deref(), Some("0x0abc"));
        assert_eq!(main.held_locks, vec!["0x0def".to_string()]);

        let worker = &dumps[0].threads[1];
        assert_eq!(worker.waiting_on.as_deref(), Some("0x0def"));
        assert_eq!(worker.held_locks, vec!["0x0abc".to_string()]);

        let finalizer = &dumps[1].threads[2];
        assert_eq!(finalizer.waiting_on.as_deref(), Some("0x1234"));
        assert!(finalizer.held_locks.is_empty());
    }

    #[test]
    fn main_and_blocked_threads() {
        let dumps = parse(sample_traces());

        let main = main_thread(&dumps[0]).unwrap();
        assert_eq!(main.name, "main");
        assert_eq!(main.tid, Some(1));
        assert_eq!(main.state, "Blocked");

        let blocked = blocked_threads(&dumps[0]);
        assert_eq!(blocked.len(), 2);
        assert_eq!(blocked[0].name, "main");
        assert_eq!(blocked[1].name, "worker");

        let waiting = blocked_threads(&dumps[1]);
        assert_eq!(waiting.len(), 2);
        assert!(waiting.iter().any(|thread| thread.name == "Signal Catcher"));
        assert!(waiting
            .iter()
            .any(|thread| thread.name == "FinalizerDaemon"));

        assert!(main_thread(&ProcessDump::default()).is_none());
        assert!(blocked_threads(&ProcessDump::default()).is_empty());
    }

    #[test]
    fn deadlock_candidates_two_thread_cycle() {
        let dumps = parse(sample_traces());

        let candidates = deadlock_candidates(&dumps[0]);
        assert_eq!(candidates.len(), 1, "{candidates:?}");
        assert!(candidates[0].contains("\"main\" (tid 1)"));
        assert!(candidates[0].contains("\"worker\" (tid 12)"));
        assert!(candidates[0].contains("<0x0abc>"));
        assert!(candidates[0].contains("<0x0def>"));

        // The second process has a waiting thread but no lock holder.
        assert!(deadlock_candidates(&dumps[1]).is_empty());
    }

    #[test]
    fn deadlock_candidates_three_thread_cycle() {
        let input = text(&[
            "----- pid 7 at 2022-02-02 02:02:02 -----",
            "\"A\" prio=5 tid=1 Blocked",
            "  - waiting to lock <0x1> (a java.lang.Object) held by thread 2",
            "  - locked <0x3> (a java.lang.Object)",
            "\"B\" prio=5 tid=2 Blocked",
            "  - waiting to lock <0x2> (a java.lang.Object) held by thread 3",
            "  - locked <0x1> (a java.lang.Object)",
            "\"C\" prio=5 tid=3 Blocked",
            "  - waiting to lock <0x3> (a java.lang.Object) held by thread 1",
            "  - locked <0x2> (a java.lang.Object)",
        ]);
        let dumps = parse(&input);

        let candidates = deadlock_candidates(&dumps[0]);
        assert_eq!(candidates.len(), 1, "{candidates:?}");
        assert!(candidates[0].contains("\"A\" (tid 1)"));
        assert!(candidates[0].contains("\"B\" (tid 2)"));
        assert!(candidates[0].contains("\"C\" (tid 3)"));
        // The cycle is reported once, not once per starting thread.
        assert_eq!(candidates[0].matches("\"A\" (tid 1)").count(), 2);
    }

    #[test]
    fn no_deadlock_when_holder_is_not_waiting() {
        let input = text(&[
            "----- pid 1 at 2020-01-01 00:00:00 -----",
            "\"main\" prio=5 tid=1 Blocked",
            "  - waiting to lock <0x1> (a java.lang.Object) held by thread 2",
            "\"worker\" prio=5 tid=2 Native",
            "  - locked <0x1> (a java.lang.Object)",
        ]);
        let dumps = parse(&input);

        assert!(deadlock_candidates(&dumps[0]).is_empty());
        assert_eq!(dumps[0].threads[0].waiting_on.as_deref(), Some("0x1"));
        assert_eq!(
            dumps[0].threads[1].held_locks,
            vec!["0x1".to_string()]
        );
    }

    #[test]
    fn waiting_pair_without_cycle_is_reported() {
        let input = text(&[
            "----- pid 1 at 2020-01-01 00:00:00 -----",
            "\"main\" prio=5 tid=1 Blocked",
            "  - waiting to lock <0x1> (a java.lang.Object) held by thread 2",
            "\"worker\" prio=5 tid=2 Waiting",
            "  - waiting on <0x2> (a java.lang.Object)",
            "  - locked <0x1> (a java.lang.Object)",
        ]);
        let dumps = parse(&input);

        let candidates = deadlock_candidates(&dumps[0]);
        assert_eq!(candidates.len(), 1, "{candidates:?}");
        assert!(candidates[0].contains("\"main\" (tid 1) waits <0x1>"));
        assert!(candidates[0].contains("\"worker\" (tid 2)"));
    }

    #[test]
    fn process_without_cmd_line() {
        let input = text(&[
            "----- pid 9 at 2020-12-31 23:59:59 -----",
            "\"main\" prio=5 tid=1 Native",
            "  at foo.Bar.baz(Bar.java:1)",
        ]);
        let dumps = parse(&input);

        assert_eq!(dumps.len(), 1);
        assert_eq!(dumps[0].pid, Some(9));
        assert_eq!(dumps[0].cmd_line, None);
        assert_eq!(dumps[0].threads[0].frames.len(), 1);
    }

    #[test]
    fn garbage_lines_are_ignored() {
        let input = text(&[
            "--------- beginning of crash",
            "not a trace at all",
            "\"unterminated",
            "----- pid abc at ??? -----",
            "  at orphan.Frame.beforeAnyProcess(Orphan.java:1)",
            "----- pid 42 at 2020-01-01 00:00:00 -----",
            "  at orphan.Frame.beforeAnyThread(Orphan.java:2)",
            "\"main\" prio=5 tid=1 Native",
            "  random garbage",
            "  | group=\"main\" sCount=1",
            "  at ok.Frame.kept(Ok.kt:3)",
            "  - locked nope",
            "  ... 4 more",
        ]);
        let dumps = parse(&input);

        assert_eq!(dumps.len(), 1);
        assert_eq!(dumps[0].pid, Some(42));
        assert_eq!(dumps[0].threads.len(), 1);
        assert_eq!(dumps[0].threads[0].frames.len(), 1);
        assert_eq!(dumps[0].threads[0].frames[0].method, "ok.Frame.kept");
        assert!(dumps[0].threads[0].held_locks.is_empty());
        assert_eq!(dumps[0].threads[0].waiting_on, None);
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(parse("   \n\n\t\n").is_empty());
        assert!(parse("----- end 1234 -----").is_empty());
    }

    #[test]
    fn crlf_input_matches_lf() {
        let lf = sample_traces();
        let crlf = lf.replace('\n', "\r\n");

        let from_crlf = parse(&crlf);

        assert_eq!(from_crlf, parse(lf));
        assert_eq!(from_crlf.len(), 2);
        assert_eq!(from_crlf[0].threads[0].frames[0].line, Some(42));
    }
}
