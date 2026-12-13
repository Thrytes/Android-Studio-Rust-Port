//! Thread-only suspension policy for the debugger.
//!
//! Hitting a breakpoint stops exactly one thread; the rest of the process keeps
//! running. This module models that policy on a small fixture: every thread has
//! a `suspended` flag and a counter that only advances while the thread runs.
//!
//! The listing format is one thread per line, `name counter`:
//!
//! ```text
//! worker 5
//! main 3
//! ```
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

/// One debuggee thread: its name, whether a breakpoint stopped it, and how far
/// its body has advanced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    pub name: String,
    pub suspended: bool,
    pub counter: u32,
}

/// Parse a thread listing of `name counter` lines.
///
/// Malformed lines are skipped one by one instead of failing the whole
/// listing: a debugger snapshot can end in a truncated line, and losing every
/// thread over it would be worse. The result is sorted by name so the fixture
/// order is stable across runs.
pub fn parse(text: &str) -> Vec<Thread> {
    let mut threads: Vec<Thread> = Vec::new();
    for raw in text.lines() {
        // Split on the last whitespace so thread names may contain spaces.
        let Some((name, counter)) = raw.trim().rsplit_once(char::is_whitespace) else {
            continue;
        };
        let name = name.trim();
        let Ok(counter) = counter.trim().parse::<u32>() else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        threads.push(Thread {
            name: name.to_string(),
            suspended: false,
            counter,
        });
    }
    threads.sort_by(|a, b| a.name.cmp(&b.name));
    threads
}

/// Suspend exactly the thread named `name`, resuming every other thread.
///
/// An unknown name suspends nothing: the breakpoint may belong to a thread
/// that already exited, which is a normal race, not an error. Sorted by name.
pub fn suspend_only(threads: &[Thread], name: &str) -> Vec<Thread> {
    let mut out: Vec<Thread> = threads
        .iter()
        .map(|thread| Thread {
            name: thread.name.clone(),
            suspended: thread.name == name,
            counter: thread.counter,
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Resume every thread.
///
/// Counters are kept: resuming continues from where the breakpoint stopped.
pub fn resume(threads: &[Thread]) -> Vec<Thread> {
    threads
        .iter()
        .map(|thread| Thread {
            suspended: false,
            ..thread.clone()
        })
        .collect()
}

/// Advance the counter of the thread named `name` if it is running.
///
/// A suspended thread must not advance: its counter is exactly the state the
/// user is inspecting at the breakpoint. Saturating add keeps a long-running
/// fixture from panicking at `u32::MAX`.
pub fn increment(threads: &[Thread], name: &str) -> Vec<Thread> {
    threads
        .iter()
        .map(|thread| {
            let mut next = thread.clone();
            if next.name == name && !next.suspended {
                next.counter = next.counter.saturating_add(1);
            }
            next
        })
        .collect()
}

/// Check the suspension policy held between two snapshots.
///
/// True when every thread suspended in `before` kept its counter, and at least
/// one thread that was running in `before` advanced. A suspended thread that
/// vanished from `after` counts as failure: its state cannot be proven
/// unchanged. No suspended thread or no progress also gives false, because an
/// empty check must not look like a pass.
pub fn verify(before: &[Thread], after: &[Thread]) -> bool {
    let mut suspended_held = false;
    let mut other_advanced = false;
    for old in before {
        let Some(new) = after.iter().find(|thread| thread.name == old.name) else {
            if old.suspended {
                return false;
            }
            continue;
        };
        if old.suspended {
            if new.counter != old.counter {
                return false;
            }
            suspended_held = true;
        } else if new.counter > old.counter {
            other_advanced = true;
        }
    }
    suspended_held && other_advanced
}

/// One-line count for the threads panel, e.g.
/// `2 thread(s), 1 suspended, counters worker=5 main=3`.
///
/// Counters keep the input order so the line matches the fixture listing.
pub fn summary(threads: &[Thread]) -> String {
    let suspended = threads.iter().filter(|thread| thread.suspended).count();
    let mut out = format!(
        "{} thread(s), {} suspended, counters",
        threads.len(),
        suspended
    );
    for thread in threads {
        out.push_str(&format!(" {}={}", thread.name, thread.counter));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(name: &str, suspended: bool, counter: u32) -> Thread {
        Thread {
            name: name.to_string(),
            suspended,
            counter,
        }
    }

    #[test]
    fn parse_two_sorted() {
        let threads = parse("worker 5\nmain 3\n");
        assert_eq!(
            threads,
            vec![thread("main", false, 3), thread("worker", false, 5)]
        );
    }

    #[test]
    fn suspend_only_one_thread() {
        // main was suspended before; suspending worker must resume it.
        let threads = vec![thread("main", true, 1), thread("worker", false, 2)];
        let out = suspend_only(&threads, "worker");
        assert_eq!(
            out,
            vec![thread("main", false, 1), thread("worker", true, 2)]
        );
    }

    #[test]
    fn suspend_unknown_suspends_none() {
        let out = suspend_only(&[thread("main", true, 1)], "missing");
        assert!(out.iter().all(|thread| !thread.suspended));
    }

    #[test]
    fn resume_clears_suspension() {
        let out = resume(&[thread("main", true, 1), thread("worker", true, 2)]);
        assert!(out.iter().all(|thread| !thread.suspended));
        assert_eq!(out[0].counter, 1);
        assert_eq!(out[1].counter, 2);
    }

    #[test]
    fn increment_running_only() {
        let threads = vec![thread("main", false, 1), thread("worker", false, 7)];
        let out = increment(&threads, "main");
        assert_eq!(out[0].counter, 2);
        // Only the named thread advances.
        assert_eq!(out[1].counter, 7);
    }

    #[test]
    fn increment_skips_suspended() {
        let out = increment(&[thread("worker", true, 7)], "worker");
        assert_eq!(out[0].counter, 7);
    }

    #[test]
    fn verify_true_and_false() {
        let before = vec![thread("main", false, 1), thread("worker", true, 7)];
        let good = vec![thread("main", false, 2), thread("worker", true, 7)];
        assert!(verify(&before, &good));
        // The suspended thread advanced: policy violated.
        let suspended_advanced = vec![thread("main", false, 2), thread("worker", true, 8)];
        assert!(!verify(&before, &suspended_advanced));
        // Nothing ran: no progress to confirm.
        assert!(!verify(&before, &before));
    }

    #[test]
    fn summary_counts_and_counters() {
        let threads = vec![thread("worker", true, 5), thread("main", false, 3)];
        assert_eq!(
            summary(&threads),
            "2 thread(s), 1 suspended, counters worker=5 main=3"
        );
    }

    #[test]
    fn empty_listing() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 thread(s), 0 suspended, counters");
        assert!(!verify(&[], &[]));
    }
}
