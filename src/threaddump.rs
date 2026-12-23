//! JVM thread-dump postmortem: parse `jstack` output and find monitor deadlocks.
//!
//! A dump is a sequence of blocks, each opened by a quoted thread header:
//!
//! ```text
//! "main" #1 prio=5 os_prio=0 tid=0x0000 nid=0x1111 waiting for monitor entry
//!    java.lang.Thread.State: BLOCKED (on object monitor)
//!     at com.app.Foo.bar(Foo.java:42)
//!     - waiting to lock <0x0000> (a com.app.Lock)
//!     - locked <0x1111> (a com.app.Other)
//! ```
//!
//! Only the parts a postmortem needs are kept: the state line and the monitor
//! lines. `- waiting to lock` / `- waiting on` become [`ThreadState::waiting_on`],
//! every `- locked` entry goes into [`ThreadState::locked`]. Threads come back
//! sorted by name so the UI order is stable. Malformed lines are skipped one by
//! one instead of discarding the whole dump, and nothing panics on bad input.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

/// One thread block of a JVM thread dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadState {
    /// Quoted thread name from the header, e.g. `main`.
    pub name: String,
    /// Java state from the `java.lang.Thread.State:` line, e.g. `BLOCKED`.
    pub state: String,
    /// Monitor id the thread waits for (`- waiting to lock` / `- waiting on`).
    pub waiting_on: Option<String>,
    /// Monitor ids the thread holds, in dump order (`- locked`).
    pub locked: Vec<String>,
}

/// Parse every thread block in `text`, sorted by thread name.
///
/// A block starts at a quoted header line; later state and monitor lines attach
/// to the most recent block. Lines before the first header, frames and other
/// metadata are ignored.
pub fn parse(text: &str) -> Vec<ThreadState> {
    let mut states: Vec<ThreadState> = Vec::new();

    for raw in text.lines() {
        // `lines` already splits CRLF; a lone trailing CR is cheap to drop.
        let line = raw.trim_end_matches('\r').trim();

        if let Some(name) = thread_name(line) {
            states.push(ThreadState {
                name,
                state: String::new(),
                waiting_on: None,
                locked: Vec::new(),
            });
            continue;
        }

        let Some(thread) = states.last_mut() else {
            continue;
        };

        if let Some(rest) = line.strip_prefix("java.lang.Thread.State:") {
            // Keep the state word only; the parenthetical repeats the header.
            thread.state = rest.split_whitespace().next().unwrap_or("").to_string();
            continue;
        }

        if let Some(rest) = line.strip_prefix("- ") {
            parse_lock_line(rest, thread);
        }
    }

    states.sort_by(|a, b| a.name.cmp(&b.name));
    states
}

/// Threads that are blocked or waiting on a monitor, in input order.
///
/// A state without a `waiting_on` monitor is not blocked *on a lock* (a
/// `WAITING` thread parked on a queue, for example), so it is left out.
pub fn blocked(states: &[ThreadState]) -> Vec<&ThreadState> {
    states
        .iter()
        .filter(|thread| {
            thread.waiting_on.is_some()
                && (thread.state.contains("BLOCKED") || thread.state.contains("WAITING"))
        })
        .collect()
}

/// Names of the threads holding `waiting`, sorted.
///
/// More than one owner is possible in a malformed or mixed dump, so all of
/// them are reported instead of assuming a single holder.
pub fn owners(states: &[ThreadState], waiting: &str) -> Vec<String> {
    let mut names: Vec<String> = states
        .iter()
        .filter(|thread| thread.locked.iter().any(|lock| lock == waiting))
        .map(|thread| thread.name.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Monitor cycles: threads waiting on a lock held by another waiting thread.
///
/// Each cycle is rotated to start at its smallest name, cycles are sorted and
/// at most 20 are returned so a pathological dump cannot flood the report.
pub fn deadlocks(states: &[ThreadState]) -> Vec<Vec<String>> {
    // Edge waiter -> holder for every monitor the waiter is queued on.
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); states.len()];
    for (waiter, thread) in states.iter().enumerate() {
        let Some(lock) = &thread.waiting_on else {
            continue;
        };
        for (holder, other) in states.iter().enumerate() {
            if other.locked.iter().any(|held| held == lock) {
                edges[waiter].push(holder);
            }
        }
        edges[waiter].sort_unstable();
        edges[waiter].dedup();
    }

    let mut cycles: Vec<Vec<String>> = Vec::new();
    let mut path: Vec<usize> = Vec::new();
    let mut on_path = vec![false; states.len()];
    for start in 0..states.len() {
        path.push(start);
        on_path[start] = true;
        walk_cycles(
            start,
            start,
            states,
            &edges,
            &mut path,
            &mut on_path,
            &mut cycles,
        );
        path.pop();
        on_path[start] = false;
    }

    for cycle in &mut cycles {
        rotate_to_smallest(cycle);
    }
    cycles.sort();
    cycles.dedup();
    cycles.truncate(20);
    cycles
}

/// One line describing the dump: thread count, blocked count, deadlock count.
pub fn summary(states: &[ThreadState]) -> String {
    format!(
        "{} thread(s): {} blocked, {} deadlock(s)",
        states.len(),
        blocked(states).len(),
        deadlocks(states).len()
    )
}

/// Thread name from a quoted header line, or `None` when it is not a header.
///
/// Names are printed verbatim between quotes, so the first closing quote ends
/// the name; the `#id prio=...` attributes after it are not needed here.
fn thread_name(line: &str) -> Option<String> {
    let rest = line.strip_prefix('"')?;
    let close = rest.find('"')?;
    Some(rest[..close].to_string())
}

/// Attach one `- locked` / `- waiting ...` monitor line to `thread`.
fn parse_lock_line(line: &str, thread: &mut ThreadState) {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("locked ") {
        if let Some(lock) = lock_id(rest) {
            thread.locked.push(lock);
        }
    } else if let Some(rest) = line
        .strip_prefix("waiting to lock ")
        .or_else(|| line.strip_prefix("waiting on "))
    {
        // The first wait is the one the thread is actually parked on; later
        // entries are re-locks printed while unwinding.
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

/// Ordering for cycle discovery: name first, index breaks duplicate names.
fn order_key(states: &[ThreadState], index: usize) -> (&str, usize) {
    (states[index].name.as_str(), index)
}

/// Depth-first walk from `start`, collecting simple cycles.
///
/// Only nodes greater than `start` are entered, so every cycle is found once,
/// from its smallest member, instead of once per rotation.
fn walk_cycles(
    start: usize,
    current: usize,
    states: &[ThreadState],
    edges: &[Vec<usize>],
    path: &mut Vec<usize>,
    on_path: &mut [bool],
    cycles: &mut Vec<Vec<String>>,
) {
    for &next in &edges[current] {
        if next == start {
            // Closing the path back to its start is one monitor cycle.
            cycles.push(
                path.iter()
                    .map(|&index| states[index].name.clone())
                    .collect(),
            );
        } else if !on_path[next] && order_key(states, next) > order_key(states, start) {
            path.push(next);
            on_path[next] = true;
            walk_cycles(start, next, states, edges, path, on_path, cycles);
            path.pop();
            on_path[next] = false;
        }
    }
}

/// Rotate `cycle` so it starts at its lexicographically smallest name.
fn rotate_to_smallest(cycle: &mut [String]) {
    let Some(min) = cycle.iter().min() else {
        return;
    };
    let position = cycle.iter().position(|name| name == min).unwrap_or(0);
    cycle.rotate_left(position);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str, state: &str, waiting: Option<&str>, locked: &[&str]) -> ThreadState {
        ThreadState {
            name: name.to_string(),
            state: state.to_string(),
            waiting_on: waiting.map(str::to_string),
            locked: locked.iter().map(|lock| lock.to_string()).collect(),
        }
    }

    const TWO_THREADS: &str = r##"
"worker" #12 prio=5 os_prio=0 tid=0x0000 nid=0x2222 waiting for monitor entry
   java.lang.Thread.State: BLOCKED (on object monitor)
	at com.app.Work.run(Work.java:20)
	- waiting to lock <0x0000> (a com.app.Lock)
	- locked <0x1111> (a com.app.Other)

"main" #1 prio=5 os_prio=0 tid=0x0000 nid=0x1111 runnable
   java.lang.Thread.State: RUNNABLE
	at com.app.Main.main(Main.java:5)
"##;

    #[test]
    fn parse_two_threads_sorted_by_name() {
        let states = parse(TWO_THREADS);
        assert_eq!(states.len(), 2);
        assert_eq!(states[0].name, "main");
        assert_eq!(states[0].state, "RUNNABLE");
        assert_eq!(states[1].name, "worker");
        assert_eq!(states[1].state, "BLOCKED");
        assert_eq!(states[1].waiting_on.as_deref(), Some("0x0000"));
    }

    #[test]
    fn parse_collects_every_locked_monitor() {
        let dump = r##""t" #1 prio=5
   java.lang.Thread.State: RUNNABLE
	- locked <0x1> (a com.app.First)
	- locked <0x2> (a com.app.Second)
"##;
        let states = parse(dump);
        assert_eq!(states[0].locked, vec!["0x1".to_string(), "0x2".to_string()]);
    }

    #[test]
    fn parse_waiting_on_condition() {
        let dump = r##""t" #1 prio=5
   java.lang.Thread.State: WAITING (on object monitor)
	- waiting on <0xabc> (a java.lang.Object)
"##;
        let states = parse(dump);
        assert_eq!(states[0].waiting_on.as_deref(), Some("0xabc"));
    }

    #[test]
    fn blocked_keeps_only_waiting_blocked_or_waiting_threads() {
        let states = vec![
            state("blocked", "BLOCKED", Some("0x1"), &[]),
            state("waiting", "WAITING", Some("0x2"), &[]),
            state("no-lock", "BLOCKED", None, &[]),
            state("runnable", "RUNNABLE", Some("0x3"), &[]),
        ];
        let names: Vec<&str> = blocked(&states).iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["blocked", "waiting"]);
    }

    #[test]
    fn owners_lists_threads_holding_the_lock_sorted() {
        let states = vec![
            state("z-holder", "RUNNABLE", None, &["0x1"]),
            state("a-holder", "RUNNABLE", None, &["0x1", "0x2"]),
            state("waiter", "BLOCKED", Some("0x1"), &[]),
        ];
        assert_eq!(
            owners(&states, "0x1"),
            vec!["a-holder".to_string(), "z-holder".to_string()]
        );
    }

    #[test]
    fn owners_unknown_lock_is_empty() {
        let states = vec![state("holder", "RUNNABLE", None, &["0x1"])];
        assert!(owners(&states, "0x9").is_empty());
    }

    #[test]
    fn deadlock_between_two_threads() {
        let dump = r##""b" #2 prio=5
   java.lang.Thread.State: BLOCKED (on object monitor)
	- waiting to lock <0x2> (a com.app.Second)
	- locked <0x1> (a com.app.First)

"a" #1 prio=5
   java.lang.Thread.State: BLOCKED (on object monitor)
	- waiting to lock <0x1> (a com.app.First)
	- locked <0x2> (a com.app.Second)
"##;
        let states = parse(dump);
        assert_eq!(
            deadlocks(&states),
            vec![vec!["a".to_string(), "b".to_string()]]
        );
    }

    #[test]
    fn self_deadlock_is_one_thread_cycle() {
        let states = vec![state("solo", "BLOCKED", Some("0x1"), &["0x1"])];
        assert_eq!(deadlocks(&states), vec![vec!["solo".to_string()]]);
    }

    #[test]
    fn wait_chain_without_cycle_is_not_a_deadlock() {
        let states = vec![
            state("a", "BLOCKED", Some("0x1"), &[]),
            state("b", "RUNNABLE", None, &["0x1"]),
        ];
        assert!(deadlocks(&states).is_empty());
    }

    #[test]
    fn summary_counts_threads_blocked_and_deadlocks() {
        let states = vec![
            state("a", "BLOCKED", Some("0x1"), &["0x2"]),
            state("b", "BLOCKED", Some("0x2"), &["0x1"]),
            state("c", "RUNNABLE", None, &[]),
            state("d", "RUNNABLE", None, &[]),
        ];
        assert_eq!(summary(&states), "4 thread(s): 2 blocked, 1 deadlock(s)");
    }

    #[test]
    fn empty_text_has_nothing() {
        let states = parse("");
        assert!(states.is_empty());
        assert!(blocked(&states).is_empty());
        assert!(owners(&states, "0x1").is_empty());
        assert!(deadlocks(&states).is_empty());
        assert_eq!(summary(&states), "0 thread(s): 0 blocked, 0 deadlock(s)");
    }
}
