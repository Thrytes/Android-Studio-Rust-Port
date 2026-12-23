//! Wake lock lifetime inspection from PowerManager logs.
//!
//! A wake lock lives between an `acquire` and the matching `release`, so the
//! question in a capture is always the same: where was the lock released, or
//! did the capture end while it was still held? [`lifetime`] pairs the events
//! per tag (an open pair means the capture ended held), [`held_at_end`] and
//! [`overlaps`] answer the quick checks, and [`parse_logcat`] reads the lines
//! PowerManager actually prints.

/// One wake lock acquire or release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Timestamp from the capture, in the unit the capture used.
    pub ts: u64,
    /// `acquire` or `release`.
    pub kind: String,
    /// Wake lock tag, e.g. `MyTag`.
    pub tag: String,
}

/// Parse `ts=100 acquire MyTag` / `ts=200 release MyTag` lines.
///
/// Events are sorted by timestamp; malformed lines and unknown kinds are
/// skipped so a partially written capture still yields its valid events.
pub fn parse(text: &str) -> Vec<Event> {
    let mut events = Vec::new();

    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(ts) = parts.next().and_then(|token| token.strip_prefix("ts=")) else {
            continue;
        };
        let Ok(ts) = ts.parse::<u64>() else {
            continue;
        };
        let Some(kind) = parts.next() else {
            continue;
        };
        let Some(tag) = parts.next() else {
            continue;
        };
        if kind != "acquire" && kind != "release" {
            continue;
        }
        events.push(Event {
            ts,
            kind: kind.to_string(),
            tag: tag.to_string(),
        });
    }

    sort_by_ts(&mut events);
    events
}

/// Pair acquisitions with releases for `tag`.
///
/// Each tuple is `(acquired, Some(released))`, or `(acquired, None)` when the
/// capture ended while the lock was still held. Pairs are ordered by
/// acquisition. A release without a matching acquire has no lifetime to close
/// and is ignored, and a second acquire while already held is an overlap that
/// does not start a new pair.
pub fn lifetime(events: &[Event], tag: &str) -> Vec<(u64, Option<u64>)> {
    let mut by_time: Vec<&Event> = events.iter().filter(|event| event.tag == tag).collect();
    by_time.sort_by_key(|event| event.ts);

    let mut pairs = Vec::new();
    let mut open: Option<u64> = None;
    for event in by_time {
        match event.kind.as_str() {
            "acquire" => {
                // Keep the earliest acquisition of an overlap so the pair
                // spans the whole time the lock was held.
                if open.is_none() {
                    open = Some(event.ts);
                }
            }
            "release" => {
                if let Some(acquired) = open.take() {
                    pairs.push((acquired, Some(event.ts)));
                }
            }
            _ => {}
        }
    }
    if let Some(acquired) = open {
        pairs.push((acquired, None));
    }

    pairs
}

/// Whether the last event for `tag` is an acquire.
///
/// This is the "capture ended while held" check; a tag with no events is not
/// held.
pub fn held_at_end(events: &[Event], tag: &str) -> bool {
    events
        .iter()
        .filter(|event| event.tag == tag)
        .max_by_key(|event| event.ts)
        .map(|event| event.kind == "acquire")
        .unwrap_or(false)
}

/// Whether `tag` is acquired again while already held.
pub fn overlaps(events: &[Event], tag: &str) -> bool {
    let mut by_time: Vec<&Event> = events.iter().filter(|event| event.tag == tag).collect();
    by_time.sort_by_key(|event| event.ts);

    let mut held = false;
    for event in by_time {
        match event.kind.as_str() {
            "acquire" => {
                if held {
                    return true;
                }
                held = true;
            }
            // A release without an acquire leaves the lock not held.
            "release" => held = false,
            _ => {}
        }
    }
    false
}

/// One line per tag and lifetime: `A 100..200 (100 ms)` or
/// `A 200..end (still held)`.
///
/// Tags are listed alphabetically and their lifetimes by acquisition time, so
/// two captures of the same app can be compared line by line.
pub fn report(events: &[Event]) -> Vec<String> {
    let mut tags: Vec<&str> = events.iter().map(|event| event.tag.as_str()).collect();
    tags.sort_unstable();
    tags.dedup();

    let mut lines = Vec::new();
    for tag in tags {
        for (acquired, released) in lifetime(events, tag) {
            match released {
                Some(released) => lines.push(format!(
                    "{tag} {acquired}..{released} ({} ms)",
                    released.saturating_sub(acquired)
                )),
                None => lines.push(format!("{tag} {acquired}..end (still held)")),
            }
        }
    }
    lines
}

/// One-line count, e.g. `3 tag(s), 2 held at the end`.
pub fn summary(events: &[Event]) -> String {
    let mut tags: Vec<&str> = events.iter().map(|event| event.tag.as_str()).collect();
    tags.sort_unstable();
    tags.dedup();
    let held = tags.iter().filter(|tag| held_at_end(events, tag)).count();
    format!("{} tag(s), {} held at the end", tags.len(), held)
}

/// Parse PowerManager logcat lines.
///
/// Recognised messages are `acquireWakeLockInternal: lock=...` and
/// `releaseWakeLockInternal: lock=...`. The timestamp is the preceding
/// `HH:MM:SS.mmm` field (milliseconds since midnight) when the line has one,
/// otherwise the first number before the message, as in
/// `100 acquireWakeLockInternal: lock=MyTag`. Events are sorted by timestamp.
pub fn parse_logcat(text: &str) -> Vec<Event> {
    let mut events = Vec::new();

    for line in text.lines() {
        let Some((ts, kind, tag)) = parse_wakelock_line(line) else {
            continue;
        };
        events.push(Event {
            ts,
            kind: kind.to_string(),
            tag,
        });
    }

    sort_by_ts(&mut events);
    events
}

/// Stable sort by timestamp: equal timestamps keep capture order, which
/// matters when a release shares a millisecond with the next acquire.
fn sort_by_ts(events: &mut [Event]) {
    events.sort_by_key(|event| event.ts);
}

/// Extract `(timestamp, kind, tag)` from one logcat line.
fn parse_wakelock_line(line: &str) -> Option<(u64, &'static str, String)> {
    const ACQUIRE: &str = "acquireWakeLockInternal: lock=";
    const RELEASE: &str = "releaseWakeLockInternal: lock=";

    let acquire = line.find(ACQUIRE);
    let release = line.find(RELEASE);
    // Both markers cannot normally appear, but take the earliest if they do.
    let (start, kind, marker) = match (acquire, release) {
        (Some(a), Some(r)) if r < a => (r, "release", RELEASE),
        (Some(a), _) => (a, "acquire", ACQUIRE),
        (None, Some(r)) => (r, "release", RELEASE),
        (None, None) => return None,
    };

    let ts = line_timestamp(&line[..start])?;
    let rest = &line[start + marker.len()..];
    let tag: String = rest
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != ',')
        .collect();
    if tag.is_empty() {
        return None;
    }
    Some((ts, kind, tag))
}

/// Timestamp of the text before the wake lock message.
fn line_timestamp(prefix: &str) -> Option<u64> {
    // Threadtime output starts with a wall clock field; prefer it over the
    // pid/tid numbers that follow.
    for token in prefix.split_whitespace() {
        if let Some(ts) = time_of_day_ms(token) {
            return Some(ts);
        }
    }
    // Short captures may just prefix a counter: `100 acquireWakeLockInternal`.
    prefix.split_whitespace().find_map(|token| {
        token
            .trim_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .ok()
    })
}

/// `HH:MM:SS.mmm` as milliseconds since midnight, if `token` is a clock.
fn time_of_day_ms(token: &str) -> Option<u64> {
    let (clock, fraction) = token.split_once('.').unwrap_or((token, ""));
    let mut fields = clock.split(':');
    let hours: u64 = fields.next()?.parse().ok()?;
    let minutes: u64 = fields.next()?.parse().ok()?;
    let seconds: u64 = fields.next()?.parse().ok()?;
    if fields.next().is_some() {
        return None;
    }

    let millis = if fraction.is_empty() {
        0
    } else {
        if !fraction.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let value: u64 = fraction.parse().ok()?;
        // Logcat prints three digits; scale anything else to milliseconds.
        match fraction.len() {
            1 => value * 100,
            2 => value * 10,
            3 => value,
            len => value / 10u64.pow((len - 3) as u32),
        }
    };

    Some(((hours * 60 + minutes) * 60 + seconds) * 1000 + millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(ts: u64, kind: &str, tag: &str) -> Event {
        Event {
            ts,
            kind: kind.to_string(),
            tag: tag.to_string(),
        }
    }

    fn clock(hours: u64, minutes: u64, seconds: u64, millis: u64) -> u64 {
        ((hours * 60 + minutes) * 60 + seconds) * 1000 + millis
    }

    #[test]
    fn parse_two_events_sorted() {
        let text = "ts=200 release MyTag\nts=100 acquire MyTag\n";
        assert_eq!(
            parse(text),
            vec![
                event(100, "acquire", "MyTag"),
                event(200, "release", "MyTag"),
            ]
        );
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let text = "\
ts=abc acquire A
ts=10 hold B
acquire C
ts=20 acquire
ts=30 acquire C extra ignored
";
        assert_eq!(parse(text), vec![event(30, "acquire", "C")]);
    }

    #[test]
    fn lifetime_pairs_acquire_with_release() {
        let events = vec![
            event(100, "acquire", "A"),
            event(120, "acquire", "B"),
            event(200, "release", "A"),
            event(260, "release", "B"),
        ];
        assert_eq!(lifetime(&events, "A"), vec![(100, Some(200))]);
        assert_eq!(lifetime(&events, "B"), vec![(120, Some(260))]);
        assert_eq!(lifetime(&events, "missing"), Vec::new());
    }

    #[test]
    fn lifetime_sorts_by_time_not_input_order() {
        let events = vec![event(200, "release", "A"), event(100, "acquire", "A")];
        assert_eq!(lifetime(&events, "A"), vec![(100, Some(200))]);
    }

    #[test]
    fn lifetime_open_when_capture_ends_held() {
        let events = vec![
            event(100, "acquire", "A"),
            event(150, "release", "A"),
            event(200, "acquire", "A"),
        ];
        assert_eq!(lifetime(&events, "A"), vec![(100, Some(150)), (200, None)]);
    }

    #[test]
    fn lifetime_ignores_release_without_acquire() {
        let events = vec![event(10, "release", "A"), event(20, "acquire", "A")];
        assert_eq!(lifetime(&events, "A"), vec![(20, None)]);
    }

    #[test]
    fn held_at_end_true_and_false() {
        let held = vec![
            event(10, "acquire", "A"),
            event(30, "release", "A"),
            event(40, "acquire", "A"),
        ];
        assert!(held_at_end(&held, "A"));

        let released = vec![event(10, "acquire", "A"), event(30, "release", "A")];
        assert!(!held_at_end(&released, "A"));
        assert!(!held_at_end(&released, "missing"));
    }

    #[test]
    fn overlaps_true_and_false() {
        let nested = vec![
            event(10, "acquire", "A"),
            event(20, "acquire", "A"),
            event(30, "release", "A"),
        ];
        assert!(overlaps(&nested, "A"));

        let sequential = vec![
            event(10, "acquire", "A"),
            event(20, "release", "A"),
            event(30, "acquire", "A"),
        ];
        assert!(!overlaps(&sequential, "A"));
        assert!(!overlaps(&sequential, "missing"));
    }

    #[test]
    fn parse_logcat_threadtime_lines() {
        let text = "\
01-02 03:04:05.678  1234  5678 I PowerManagerService: acquireWakeLockInternal: lock=MyTag, flags=0x1
01-02 03:04:10.000  1234  5678 I PowerManagerService: releaseWakeLockInternal: lock=MyTag
01-02 03:04:11.000  1234  5678 I PowerManagerService: acquireWakeLockInternal: lock=Other
";
        let events = parse_logcat(text);
        assert_eq!(
            events,
            vec![
                event(clock(3, 4, 5, 678), "acquire", "MyTag"),
                event(clock(3, 4, 10, 0), "release", "MyTag"),
                event(clock(3, 4, 11, 0), "acquire", "Other"),
            ]
        );
    }

    #[test]
    fn parse_logcat_plain_number_timestamp() {
        let text = "\
100 acquireWakeLockInternal: lock=A
250 releaseWakeLockInternal: lock=A
";
        assert_eq!(
            parse_logcat(text),
            vec![event(100, "acquire", "A"), event(250, "release", "A")]
        );
    }

    #[test]
    fn parse_logcat_ignores_unrelated_lines() {
        let text = "\
01-02 03:04:05.678  1234  5678 I PowerManagerService: something else
acquireWakeLockInternal: lock=NoTs
01-02 03:04:05.678  1234  5678 I PowerManagerService: acquireWakeLockInternal: lock=
";
        assert_eq!(parse_logcat(text), Vec::new());
    }

    #[test]
    fn summary_counts_tags_and_held() {
        let events = vec![
            event(10, "acquire", "A"),
            event(20, "acquire", "B"),
            event(30, "release", "A"),
            event(40, "acquire", "C"),
        ];
        assert_eq!(summary(&events), "3 tag(s), 2 held at the end");
    }

    #[test]
    fn report_names_each_lifetime() {
        let events = vec![
            event(100, "acquire", "A"),
            event(150, "release", "A"),
            event(200, "acquire", "A"),
            event(10, "acquire", "B"),
            event(20, "release", "B"),
        ];
        assert_eq!(
            report(&events),
            vec![
                "A 100..150 (50 ms)".to_string(),
                "A 200..end (still held)".to_string(),
                "B 10..20 (10 ms)".to_string(),
            ]
        );
        assert!(report(&[]).is_empty());
    }

    #[test]
    fn empty_text() {
        assert_eq!(parse(""), Vec::new());
        assert_eq!(parse_logcat(""), Vec::new());
        assert_eq!(summary(&[]), "0 tag(s), 0 held at the end");
        assert!(!held_at_end(&[], "A"));
        assert!(!overlaps(&[], "A"));
        assert_eq!(lifetime(&[], "A"), Vec::new());
    }
}
