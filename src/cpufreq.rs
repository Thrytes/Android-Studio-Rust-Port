//! CPU frequency trace inspection (parity catalog RS-651).
//!
//! A frequency trace is a flat list of `ts=... cpu=... khz=...` samples: each
//! line says that core `cpu` ran at `khz` from timestamp `ts` until its next
//! sample. [`parse`] reads that text and the query helpers answer what a trace
//! inspector asks: the frequency at a timestamp ([`at`]), one core's timeline
//! ([`history`]), its time-weighted mean over a window ([`average`]), which
//! cores appear ([`cores`]) and a one-line digest ([`summary`]).
//!
//! Malformed lines are skipped instead of causing a panic, and CRLF input is
//! accepted.

use std::collections::BTreeSet;

/// One frequency sample for a CPU core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreqEvent {
    /// Timestamp in the trace's time base.
    pub ts: u64,
    /// Core index the sample belongs to.
    pub cpu: u32,
    /// Frequency in kHz that holds from `ts` until the next sample.
    pub khz: u64,
}

/// Parse `ts=100 cpu=0 khz=1800000` lines, sorted by core then timestamp.
///
/// Tokens may appear in any order and unknown keys are ignored, so extra
/// fields from richer trace formats do not break parsing. A line is kept only
/// when it carries a valid `ts`, `cpu` and `khz`.
pub fn parse(text: &str) -> Vec<FreqEvent> {
    let mut events = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        let mut ts = None;
        let mut cpu = None;
        let mut khz = None;
        for token in line.split_whitespace() {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            match key {
                "ts" => ts = value.parse().ok(),
                "cpu" => cpu = value.parse().ok(),
                "khz" => khz = value.parse().ok(),
                _ => {}
            }
        }

        if let (Some(ts), Some(cpu), Some(khz)) = (ts, cpu, khz) {
            events.push(FreqEvent { ts, cpu, khz });
        }
    }

    // Every later query walks one core at a time, so group them up front.
    events.sort_by_key(|e| (e.cpu, e.ts));
    events
}

/// Latest frequency at or before `ts` for `cpu`, if that core has a sample by then.
pub fn at(events: &[FreqEvent], cpu: u32, ts: u64) -> Option<u64> {
    // The most recent sample at or before the timestamp is the one in effect.
    events
        .iter()
        .filter(|e| e.cpu == cpu && e.ts <= ts)
        .max_by_key(|e| e.ts)
        .map(|e| e.khz)
}

/// `(ts, khz)` samples of one core, sorted by timestamp.
pub fn history(events: &[FreqEvent], cpu: u32) -> Vec<(u64, u64)> {
    let mut points: Vec<(u64, u64)> = events
        .iter()
        .filter(|e| e.cpu == cpu)
        .map(|e| (e.ts, e.khz))
        .collect();
    points.sort_by_key(|p| p.0);
    points
}

/// Time-weighted average frequency of `cpu` over `[from, to]`, 0 when unknown.
///
/// A sample holds until the next one, so a value before `from` still counts
/// inside the window and the last sample extends through `to`. Time before
/// the first sample has no known frequency and is not counted; if no part of
/// the window is covered the result is 0.
pub fn average(events: &[FreqEvent], cpu: u32, from: u64, to: u64) -> u64 {
    if to <= from {
        return 0;
    }

    let points = history(events, cpu);
    // u128 keeps span * kHz far away from overflow on long traces.
    let mut weighted: u128 = 0;
    let mut covered: u128 = 0;

    for (i, &(ts, khz)) in points.iter().enumerate() {
        // The last known sample holds open-ended, so clamp it to the window.
        let end = points.get(i + 1).map(|p| p.0).unwrap_or(to);
        let start = ts.max(from);
        let end = end.min(to);
        if end <= start {
            continue;
        }

        let span = (end - start) as u128;
        weighted += span * khz as u128;
        covered += span;
    }

    if covered == 0 {
        0
    } else {
        (weighted / covered) as u64
    }
}

/// Human-readable frequency: `1.80 GHz` at or above 1 GHz, else `900 MHz`.
pub fn format_khz(khz: u64) -> String {
    if khz >= 1_000_000 {
        // Two decimals is the precision Android tooling prints for GHz.
        format!("{:.2} GHz", khz as f64 / 1_000_000.0)
    } else {
        // Sub-GHz values are conventionally shown as whole MHz.
        format!("{} MHz", khz / 1000)
    }
}

/// Unique core indices in ascending order.
pub fn cores(events: &[FreqEvent]) -> Vec<u32> {
    // BTreeSet gives uniqueness and ordering in one step.
    let set: BTreeSet<u32> = events.iter().map(|e| e.cpu).collect();
    set.into_iter().collect()
}

/// One-line digest, e.g. `2 core(s), 4 event(s), max 2.40 GHz`.
pub fn summary(events: &[FreqEvent]) -> String {
    let max = events.iter().map(|e| e.khz).max().unwrap_or(0);
    format!(
        "{} core(s), {} event(s), max {}",
        cores(events).len(),
        events.len(),
        format_khz(max)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(ts: u64, cpu: u32, khz: u64) -> FreqEvent {
        FreqEvent { ts, cpu, khz }
    }

    #[test]
    fn parse_two_sorted() {
        let text = "ts=200 cpu=0 khz=2400000\r\nts=100 cpu=0 khz=1800000\n\
                    ts=50 cpu=1 khz=900000\nbogus line\nts=10 cpu=0 khz=1000000\n";
        assert_eq!(
            parse(text),
            vec![
                ev(10, 0, 1_000_000),
                ev(100, 0, 1_800_000),
                ev(200, 0, 2_400_000),
                ev(50, 1, 900_000),
            ]
        );
    }

    #[test]
    fn at_exact() {
        let events = vec![ev(10, 0, 1), ev(20, 0, 2), ev(30, 0, 3)];
        assert_eq!(at(&events, 0, 20), Some(2));
    }

    #[test]
    fn at_before() {
        let events = vec![ev(10, 0, 1), ev(20, 0, 2), ev(30, 0, 3)];
        // Between samples the earlier one is still in effect.
        assert_eq!(at(&events, 0, 25), Some(2));
    }

    #[test]
    fn at_none() {
        let events = vec![ev(10, 0, 1)];
        assert_eq!(at(&events, 0, 5), None);
        assert_eq!(at(&events, 1, 10), None);
    }

    #[test]
    fn history_sorted() {
        let events = vec![ev(30, 0, 3), ev(10, 0, 1), ev(20, 1, 9)];
        assert_eq!(history(&events, 0), vec![(10, 1), (30, 3)]);
    }

    #[test]
    fn average_weighted() {
        // 1000 kHz for [0, 100), 2000 kHz for [100, 200).
        let events = vec![ev(0, 0, 1000), ev(100, 0, 2000)];
        assert_eq!(average(&events, 0, 0, 100), 1000);
        assert_eq!(average(&events, 0, 0, 200), 1500);
        // A window straddling the switch keeps the time weights.
        assert_eq!(average(&events, 0, 50, 150), 1500);
        // A sample before the window still sets the frequency inside it.
        assert_eq!(average(&events, 0, 150, 200), 2000);
    }

    #[test]
    fn average_none_zero() {
        assert_eq!(average(&[], 0, 0, 100), 0);
        let events = vec![ev(100, 0, 1000)];
        // The window ends before the first sample: nothing known yet.
        assert_eq!(average(&events, 0, 0, 50), 0);
        assert_eq!(average(&events, 1, 100, 200), 0);
        assert_eq!(average(&events, 0, 100, 100), 0);
    }

    #[test]
    fn format_ghz() {
        assert_eq!(format_khz(1_800_000), "1.80 GHz");
        assert_eq!(format_khz(2_400_000), "2.40 GHz");
    }

    #[test]
    fn format_mhz() {
        assert_eq!(format_khz(900_000), "900 MHz");
        assert_eq!(format_khz(0), "0 MHz");
    }

    #[test]
    fn cores_unique_sorted() {
        let events = vec![ev(0, 2, 1), ev(0, 0, 1), ev(1, 2, 1)];
        assert_eq!(cores(&events), vec![0, 2]);
    }

    #[test]
    fn summary_counts() {
        let events = vec![
            ev(0, 0, 1_800_000),
            ev(1, 0, 2_400_000),
            ev(2, 1, 900_000),
            ev(3, 1, 900_000),
        ];
        assert_eq!(summary(&events), "2 core(s), 4 event(s), max 2.40 GHz");
    }

    #[test]
    fn empty() {
        assert!(parse("").is_empty());
        assert_eq!(cores(&[]), Vec::<u32>::new());
        assert_eq!(summary(&[]), "0 core(s), 0 event(s), max 0 MHz");
        assert_eq!(at(&[], 0, 0), None);
        assert_eq!(history(&[], 0), Vec::new());
        assert_eq!(average(&[], 0, 0, 10), 0);
    }
}
