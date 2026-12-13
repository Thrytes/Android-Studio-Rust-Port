//! Parsing for debugger `stop reason` lines.
//!
//! Android Studio's debugger prints one `stop reason = ...` line per stop.
//! The value after the `=` tells why the inferior stopped: a signal
//! (`signal SIGSEGV`), a user breakpoint (`breakpoint 1.1`) or a Mach/ART
//! exception (`exc_breakpoint (...)`). [`parse`] turns those lines into
//! [`Stop`] values, [`classify`] labels each one and [`is_user_breakpoint`]
//! separates a real breakpoint from an exception whose name merely contains
//! `breakpoint`. Unrelated lines are ignored and CRLF input is accepted.

/// One parsed `stop reason = ...` line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stop {
    /// Reason text after `stop reason = `, e.g. `signal SIGSEGV`.
    pub reason: String,
    /// Signal name for signal stops, e.g. `SIGSEGV`; empty when there is none.
    pub signal: String,
    /// Detail after the kind and signal name, e.g. `1.1` or `(exc=...)`.
    pub description: String,
}

/// Parse every `stop reason = ...` line in `text`, sorted by reason.
///
/// Leading whitespace and a trailing CR are tolerated, the spacing around
/// `=` is flexible, and lines that are not stop reasons are skipped.
pub fn parse(text: &str) -> Vec<Stop> {
    let mut stops: Vec<Stop> = Vec::new();

    for raw in text.lines() {
        let line = raw.trim_end_matches('\r').trim();
        let Some(rest) = line.strip_prefix("stop reason") else {
            continue;
        };
        let Some(value) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let reason = value.trim();
        if reason.is_empty() {
            continue;
        }

        let (signal, description) = split_reason(reason);
        stops.push(Stop {
            reason: reason.to_string(),
            signal,
            description,
        });
    }

    // Stable sort keeps the printed order of duplicate reasons.
    stops.sort_by(|a, b| a.reason.cmp(&b.reason));
    stops
}

/// Split a reason into its signal name and trailing description.
fn split_reason(reason: &str) -> (String, String) {
    let mut words = reason.splitn(2, char::is_whitespace);
    let kind = words.next().unwrap_or("");
    let rest = words.next().unwrap_or("").trim();

    if kind == "signal" {
        let mut parts = rest.splitn(2, char::is_whitespace);
        // A comma can trail the name in `signal SIGSEGV, ...` forms.
        let name = parts.next().unwrap_or("").trim_matches(',').to_string();
        let description = parts.next().unwrap_or("").trim().to_string();
        (name, description)
    } else {
        (String::new(), rest.to_string())
    }
}

/// First word of a reason, the part that names the stop kind.
fn kind(stop: &Stop) -> &str {
    stop.reason.split_whitespace().next().unwrap_or("")
}

/// Signal name of a signal stop, `None` for every other stop.
pub fn signal_name(stop: &Stop) -> Option<&str> {
    // An unnamed signal stop still has no name to show.
    if classify(stop) == "signal" && !stop.signal.is_empty() {
        Some(stop.signal.as_str())
    } else {
        None
    }
}

/// Label a stop as `"signal"`, `"breakpoint"`, `"exception"` or `"unknown"`.
pub fn classify(stop: &Stop) -> &'static str {
    let kind = kind(stop);
    if kind == "signal" {
        "signal"
    } else if kind == "breakpoint" {
        "breakpoint"
    } else if kind == "exception" || kind.starts_with("exc") {
        // `exc_breakpoint`, `exc_bad_access`, ... are exceptions, not
        // user breakpoints, despite the `breakpoint` substring.
        "exception"
    } else {
        "unknown"
    }
}

/// True when the stop came from a user breakpoint.
pub fn is_user_breakpoint(stop: &Stop) -> bool {
    classify(stop) == "breakpoint"
}

/// One-line tally such as `3 stop(s): 1 signal, 2 breakpoint`.
///
/// Zero-count kinds are omitted; the order is signal, breakpoint, exception,
/// unknown.
pub fn summary(stops: &[Stop]) -> String {
    let mut signal = 0usize;
    let mut breakpoint = 0usize;
    let mut exception = 0usize;
    let mut unknown = 0usize;

    for stop in stops {
        match classify(stop) {
            "signal" => signal += 1,
            "breakpoint" => breakpoint += 1,
            "exception" => exception += 1,
            _ => unknown += 1,
        }
    }

    let mut parts: Vec<String> = Vec::new();
    for (count, label) in [
        (signal, "signal"),
        (breakpoint, "breakpoint"),
        (exception, "exception"),
        (unknown, "unknown"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {label}"));
        }
    }

    let head = format!("{} stop(s)", stops.len());
    if parts.is_empty() {
        head
    } else {
        format!("{head}: {}", parts.join(", "))
    }
}

/// adb command that sends `signal` to `pid` on `serial`.
pub fn signal_command(serial: &str, pid: u32, signal: &str) -> String {
    format!("adb -s {serial} shell kill -{signal} {pid}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Stop {
        let mut stops = parse(line);
        assert_eq!(stops.len(), 1, "expected exactly one stop in {line:?}");
        stops.remove(0)
    }

    #[test]
    fn parses_signal_stop() {
        let stop = one("stop reason = signal SIGSEGV");

        assert_eq!(stop.reason, "signal SIGSEGV");
        assert_eq!(stop.signal, "SIGSEGV");
        assert_eq!(stop.description, "");
    }

    #[test]
    fn parses_breakpoint_stop() {
        let stop = one("stop reason = breakpoint 1.1");

        assert_eq!(stop.reason, "breakpoint 1.1");
        assert_eq!(stop.signal, "");
        assert_eq!(stop.description, "1.1");
    }

    #[test]
    fn parses_exception_stop() {
        let stop = one("stop reason = exc_breakpoint (exc=EXC_BREAKPOINT, code=1)");

        assert_eq!(stop.reason, "exc_breakpoint (exc=EXC_BREAKPOINT, code=1)");
        assert_eq!(stop.signal, "");
        assert_eq!(stop.description, "(exc=EXC_BREAKPOINT, code=1)");
    }

    #[test]
    fn parses_sorted_by_reason() {
        let text = "\
            stop reason = signal SIGSEGV\r\n\
            not a stop reason\n\
            stop reason = exc_breakpoint (exc=EXC_BREAKPOINT)\n\
            stop reason = breakpoint 2.1\n";

        let stops = parse(text);
        let reasons: Vec<&str> = stops.iter().map(|stop| stop.reason.as_str()).collect();

        assert_eq!(
            reasons,
            [
                "breakpoint 2.1",
                "exc_breakpoint (exc=EXC_BREAKPOINT)",
                "signal SIGSEGV",
            ]
        );
    }

    #[test]
    fn signal_name_is_some_for_signal_stops() {
        let stop = one("stop reason = signal SIGABRT");

        assert_eq!(signal_name(&stop), Some("SIGABRT"));
    }

    #[test]
    fn signal_name_is_none_for_other_stops() {
        let breakpoint = one("stop reason = breakpoint 1.1");
        let exception = one("stop reason = exc_breakpoint (exc=EXC_BREAKPOINT)");

        assert_eq!(signal_name(&breakpoint), None);
        assert_eq!(signal_name(&exception), None);
    }

    #[test]
    fn classifies_each_kind() {
        let signal = one("stop reason = signal SIGSEGV");
        let breakpoint = one("stop reason = breakpoint 1.1");
        let exception = one("stop reason = exc_breakpoint (exc=EXC_BREAKPOINT)");
        let unknown = one("stop reason = watchdog fired");

        assert_eq!(classify(&signal), "signal");
        assert_eq!(classify(&breakpoint), "breakpoint");
        assert_eq!(classify(&exception), "exception");
        assert_eq!(classify(&unknown), "unknown");
    }

    #[test]
    fn only_breakpoint_reasons_are_user_breakpoints() {
        let breakpoint = one("stop reason = breakpoint 1.1");
        let exception = one("stop reason = exc_breakpoint (exc=EXC_BREAKPOINT)");
        let signal = one("stop reason = signal SIGSEGV");

        assert!(is_user_breakpoint(&breakpoint));
        assert!(!is_user_breakpoint(&exception));
        assert!(!is_user_breakpoint(&signal));
    }

    #[test]
    fn builds_signal_command() {
        assert_eq!(
            signal_command("emulator-5554", 1234, "SIGSEGV"),
            "adb -s emulator-5554 shell kill -SIGSEGV 1234"
        );
    }

    #[test]
    fn summarizes_mixed_stops() {
        let stops = parse(
            "stop reason = signal SIGSEGV\n\
             stop reason = breakpoint 1.1\n\
             stop reason = breakpoint 2.1\n",
        );

        assert_eq!(summary(&stops), "3 stop(s): 1 signal, 2 breakpoint");
    }

    #[test]
    fn empty_input_has_no_stops() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 stop(s)");
    }
}
