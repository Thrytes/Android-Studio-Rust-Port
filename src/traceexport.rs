//! Export a captured system trace as JSON or systrace text.
//!
//! Chrome tracing JSON is what Perfetto's JSON importer and `chrome://tracing`
//! read; systrace text is the ftrace format Perfetto also accepts. Both are
//! written by hand so the module stays std only and can be verified standalone
//! as its own crate root. Timestamps and durations are microseconds.

use std::collections::BTreeSet;
use std::path::Path;

/// One completed trace slice: a named interval on one thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Slice name shown in the viewer.
    pub name: String,
    /// Begin timestamp, in microseconds.
    pub ts_us: u64,
    /// Duration in microseconds.
    pub dur_us: u64,
    /// Process id owning the thread.
    pub pid: u32,
    /// Thread id the slice ran on.
    pub tid: u32,
}

/// Escape `text` for a JSON string body.
///
/// Quotes and backslashes are escaped, and every control character below
/// `U+0020` becomes `\u00XX` as the JSON grammar requires. Everything else is
/// valid UTF-8 and is kept as is.
pub fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            _ => out.push(ch),
        }
    }
    out
}

/// Serialize events as Chrome tracing JSON.
///
/// Each event is a complete slice (phase `X`) carrying its own duration, so a
/// viewer can draw it without pairing begin and end records.
pub fn to_json(events: &[Event]) -> String {
    let mut out = String::from("{\"traceEvents\":[");
    for (index, event) in events.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"name\":\"{}\",\"ph\":\"X\",\"ts\":{},\"dur\":{},\"pid\":{},\"tid\":{}}}",
            json_escape(&event.name),
            event.ts_us,
            event.dur_us,
            event.pid,
            event.tid
        ));
    }
    out.push_str("],\"displayTimeUnit\":\"ms\"}");
    out
}

/// Serialize events as systrace text: one begin/end pair per event.
pub fn to_systrace(events: &[Event]) -> String {
    let mut out = String::from("# tracer: nop\n");
    for event in events {
        let name = systrace_name(&event.name);
        // A corrupt duration must not wrap; saturating keeps the end line after
        // the begin line instead of far before it.
        let end_us = event.ts_us.saturating_add(event.dur_us);
        let begin = format!("B|{}|{name}", event.pid);
        push_systrace_line(&mut out, event, &name, event.ts_us, &begin);
        // The end marker is bare `E`: ftrace parsers close the innermost open
        // begin on the same cpu, so pid and name are not repeated.
        push_systrace_line(&mut out, event, &name, end_us, "E");
    }
    out
}

/// Export events in the named format: `"json"` or `"systrace"`.
pub fn export(events: &[Event], format: &str) -> Result<String, String> {
    match format {
        "json" => Ok(to_json(events)),
        "systrace" => Ok(to_systrace(events)),
        _ => Err(format!("unknown trace export format: {format}")),
    }
}

/// Write the exported trace to `path` in the named format.
///
/// This is the "produce a file" step: the text is exactly what [`export`]
/// returns, missing parent directories are created and the error names the
/// path that failed.
pub fn write_file(path: &Path, events: &[Event], format: &str) -> Result<(), String> {
    let text = export(events, format)?;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text)
        .map_err(|error| format!("could not write {}: {error}", path.display()))
}

/// Parse `ts_us dur_us pid tid name` lines into events.
///
/// This is the simplest capture interchange the exporter accepts; rows with a
/// missing or non-numeric field are skipped so a header cannot break the rest.
pub fn parse_events(text: &str) -> Vec<Event> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let ts_us = parts.next()?.parse().ok()?;
            let dur_us = parts.next()?.parse().ok()?;
            let pid = parts.next()?.parse().ok()?;
            let tid = parts.next()?.parse().ok()?;
            let name = parts.collect::<Vec<_>>().join(" ");
            if name.is_empty() {
                return None;
            }
            Some(Event {
                name,
                ts_us,
                dur_us,
                pid,
                tid,
            })
        })
        .collect()
}

/// Check that brackets are balanced outside strings and every quote is closed.
///
/// This is a structural sanity check for generated JSON, not a full parser: it
/// verifies `[]`/`{}` nesting and string termination, including backslash
/// escapes, but does not reject stray text between tokens.
pub fn validate_json(text: &str) -> bool {
    let mut stack: Vec<char> = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for ch in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '[' => stack.push(']'),
            '{' => stack.push('}'),
            ']' | '}' if stack.pop() != Some(ch) => {
                return false;
            }
            _ => {}
        }
    }
    // An unterminated string (including a trailing backslash) is invalid too.
    !in_string && stack.is_empty()
}

/// One-line description: event count, distinct threads and total duration.
pub fn summary(events: &[Event]) -> String {
    let threads: BTreeSet<(u32, u32)> = events.iter().map(|event| (event.pid, event.tid)).collect();
    // Durations come from external traces, so the sum saturates instead of
    // wrapping on corrupt input.
    let total_us = events
        .iter()
        .fold(0u64, |sum, event| sum.saturating_add(event.dur_us));
    format!(
        "{} event(s), {} thread(s), {total_us} us total",
        events.len(),
        threads.len()
    )
}

/// Task name for a systrace line.
///
/// Lines are newline separated and the begin marker is `|` separated, so a
/// control character or pipe inside an event name would corrupt the trace;
/// those become `_`.
fn systrace_name(name: &str) -> String {
    name.chars()
        .map(|ch| match ch {
            '|' => '_',
            ch if ch.is_control() => '_',
            _ => ch,
        })
        .collect()
}

/// One ftrace line:
/// `<name>-<pid> (<tid>) [000] .... <ts>: tracing_mark_write: <marker>`.
///
/// Cpu `000` and flags `....` are fixed because a single captured stream has no
/// per-cpu placement. Timestamps stay integer microseconds, the unit of this
/// module.
fn push_systrace_line(out: &mut String, event: &Event, name: &str, ts_us: u64, marker: &str) {
    out.push_str(&format!(
        "{name}-{} ({}) [000] .... {ts_us}: tracing_mark_write: {marker}\n",
        event.pid, event.tid
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Event> {
        vec![
            Event {
                name: "draw".to_string(),
                ts_us: 100,
                dur_us: 50,
                pid: 7,
                tid: 8,
            },
            Event {
                name: "layout".to_string(),
                ts_us: 400,
                dur_us: 300,
                pid: 7,
                tid: 9,
            },
            Event {
                name: "measure".to_string(),
                ts_us: 200,
                dur_us: 100,
                pid: 7,
                tid: 8,
            },
        ]
    }

    #[test]
    fn json_escape_handles_quotes_backslashes_and_controls() {
        assert_eq!(json_escape("plain"), "plain");
        assert_eq!(json_escape("say \"hi\""), "say \\\"hi\\\"");
        assert_eq!(json_escape("a\\b"), "a\\\\b");
        assert_eq!(
            json_escape("line\nbreak\tend"),
            "line\\u000abreak\\u0009end"
        );
        assert_eq!(json_escape("\u{1}\u{1f}"), "\\u0001\\u001f");
        assert_eq!(json_escape("utf8 ok: \u{00e9}"), "utf8 ok: \u{00e9}");
    }

    #[test]
    fn to_json_has_trace_events_and_every_event() {
        let events = sample();
        let json = to_json(&events);
        assert!(json.starts_with("{\"traceEvents\":["));
        assert!(json.ends_with("],\"displayTimeUnit\":\"ms\"}"));
        for event in &events {
            assert!(json.contains(&event.name), "{}", event.name);
            assert!(json.contains(&format!("\"ts\":{}", event.ts_us)));
            assert!(json.contains(&format!("\"dur\":{}", event.dur_us)));
            assert!(json.contains(&format!("\"pid\":{}", event.pid)));
            assert!(json.contains(&format!("\"tid\":{}", event.tid)));
        }
        assert_eq!(json.matches("\"ph\":\"X\"").count(), events.len());
    }

    #[test]
    fn validate_json_accepts_balanced_text() {
        assert!(validate_json(""));
        assert!(validate_json("{}"));
        assert!(validate_json("[[]]"));
        assert!(validate_json(
            "{\"traceEvents\":[{\"name\":\"a\"}],\"displayTimeUnit\":\"ms\"}"
        ));
        // Brackets and braces inside strings are data, not structure.
        assert!(validate_json("\"a [ } b\""));
        assert!(validate_json("\"quote \\\" inside\""));
    }

    #[test]
    fn validate_json_rejects_unbalanced_or_unclosed_text() {
        assert!(!validate_json("["));
        assert!(!validate_json("]"));
        assert!(!validate_json("[}"));
        assert!(!validate_json("{\"a\":1"));
        assert!(!validate_json("\"unterminated"));
        assert!(!validate_json("\"trailing escape\\"));
    }

    #[test]
    fn to_systrace_writes_header_and_begin_end_pairs() {
        let events = sample();
        let text = to_systrace(&events);
        assert!(text.starts_with("# tracer: nop\n"));
        assert!(text.contains("draw-7 (8) [000] .... 100: tracing_mark_write: B|7|draw"));
        assert!(text.contains("draw-7 (8) [000] .... 150: tracing_mark_write: E"));
        assert!(text.contains("layout-7 (9) [000] .... 400: tracing_mark_write: B|7|layout"));
        assert!(text.contains("layout-7 (9) [000] .... 700: tracing_mark_write: E"));
        // One begin and one end line per event, plus the header.
        assert_eq!(text.lines().count(), events.len() * 2 + 1);
    }

    #[test]
    fn export_dispatches_on_the_format_name() {
        let events = sample();
        assert_eq!(export(&events, "json"), Ok(to_json(&events)));
        assert_eq!(export(&events, "systrace"), Ok(to_systrace(&events)));
        assert!(export(&events, "perfetto").is_err());
    }

    #[test]
    fn summary_counts_events_threads_and_microseconds() {
        assert_eq!(summary(&sample()), "3 event(s), 2 thread(s), 450 us total");
    }

    #[test]
    fn empty_traces_export_cleanly() {
        let events: Vec<Event> = Vec::new();
        assert_eq!(
            to_json(&events),
            "{\"traceEvents\":[],\"displayTimeUnit\":\"ms\"}"
        );
        assert_eq!(to_systrace(&events), "# tracer: nop\n");
        assert_eq!(summary(&events), "0 event(s), 0 thread(s), 0 us total");
        assert_eq!(export(&events, "json"), Ok(to_json(&events)));
    }

    #[test]
    fn parse_events_reads_rows_and_skips_junk() {
        let events = parse_events("100 50 7 8 draw\nheader row\n200 100 7 9 layout main\n");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].name, "draw");
        assert_eq!(
            (
                events[0].ts_us,
                events[0].dur_us,
                events[0].pid,
                events[0].tid
            ),
            (100, 50, 7, 8)
        );
        assert_eq!(events[1].name, "layout main");
        assert!(parse_events("").is_empty());
    }

    #[test]
    fn write_file_produces_a_viewer_readable_trace() {
        let dir = std::env::temp_dir().join(format!("rstudio-trace-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Missing parent directories are created for the export.
        let json_path = dir.join("nested").join("trace.json");
        write_file(&json_path, &sample(), "json").expect("json export");
        let text = std::fs::read_to_string(&json_path).expect("written file");
        assert!(
            validate_json(&text),
            "exported JSON must be structurally valid"
        );
        assert!(text.contains("\"name\":\"draw\""));

        let systrace_path = dir.join("trace.txt");
        write_file(&systrace_path, &sample(), "systrace").expect("systrace export");
        assert!(std::fs::read_to_string(&systrace_path)
            .unwrap()
            .contains("B|7|draw"));

        // An unknown format writes nothing and names the format.
        let bad = dir.join("bad.trace");
        let error = write_file(&bad, &sample(), "perfetto").expect_err("unknown format");
        assert!(error.contains("perfetto"), "unexpected error: {error}");
        assert!(!bad.exists(), "a rejected format must not create the file");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
