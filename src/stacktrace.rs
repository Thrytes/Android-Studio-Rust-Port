//! Parsing for the Stack Trace Analyzer.
//!
//! Java and Kotlin print exceptions as an indented tree: a header line with
//! the throwable and its message, then `at` frames, then a `Caused by:`
//! section that repeats the shape for the underlying failure. `... N more`
//! lines are omitted-frame markers, not frames.
//!
//! This module turns that text into one [`StackTrace`] per throwable. A
//! `Caused by:` trace is linked to the trace above it through
//! [`StackTrace::caused_by`], which stores the full exception text of the
//! cause, so a chain can be followed by matching `caused_by` against the
//! `exception` of the entries returned by [`parse`]. Malformed or unrelated
//! log lines are skipped instead of causing a panic.

/// One `at ...` entry of a stack trace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TraceFrame {
    /// Declaring class, e.g. `com.example.Foo` (module prefixes are dropped).
    pub class: String,
    /// Method or constructor name, e.g. `bar` or `<init>`.
    pub method: String,
    /// Source file name, e.g. `Foo.kt`, when the trace names one.
    pub file: Option<String>,
    /// 1-based source line, when the trace gives a number.
    pub line: Option<u32>,
    /// True for `(Native Method)` frames.
    pub native: bool,
}

/// One throwable from a stack trace, with the frames that belong to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StackTrace {
    /// Header text, e.g. `java.lang.RuntimeException: boom`.
    pub exception: Option<String>,
    /// Exception text of the next `Caused by:` trace, if any.
    pub caused_by: Option<String>,
    /// Frames printed under this throwable, outermost first.
    pub frames: Vec<TraceFrame>,
}

/// Parse every throwable in `text`, preserving their printed order.
///
/// Recognised lines are `Exception in thread "..." <throwable>`, a leading
/// `<throwable>[: message]`, `at ...` frames, `Caused by:` headers and
/// `... N more` markers (which are skipped). Anything else is ignored.
pub fn parse(text: &str) -> Vec<StackTrace> {
    let mut traces: Vec<StackTrace> = Vec::new();

    for raw in text.lines() {
        // `lines` already splits CRLF, but a lone trailing CR is cheap to drop.
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with("...") {
            continue;
        }

        if let Some(rest) = line.strip_prefix("Caused by:") {
            let exception = rest.trim();
            if exception.is_empty() {
                continue;
            }
            // The cause is a trace of its own; the previous trace keeps the
            // link so the chain can be walked later.
            if let Some(previous) = traces.last_mut() {
                previous.caused_by = Some(exception.to_string());
            }
            traces.push(StackTrace {
                exception: Some(exception.to_string()),
                caused_by: None,
                frames: Vec::new(),
            });
            continue;
        }

        if let Some(rest) = line.strip_prefix("at ") {
            let entry = rest.trim();
            if entry.is_empty() {
                continue;
            }
            let frame = parse_frame(entry);
            match traces.last_mut() {
                Some(trace) => trace.frames.push(frame),
                // Logcat often prints frames without their header; keep them.
                None => traces.push(StackTrace {
                    exception: None,
                    caused_by: None,
                    frames: vec![frame],
                }),
            }
            continue;
        }

        if let Some(exception) = throwable_header(line) {
            traces.push(StackTrace {
                exception: Some(exception),
                caused_by: None,
                frames: Vec::new(),
            });
        }
    }

    traces
}

/// First frame of `trace`.
///
/// A `Caused by:` chain is a sequence of separate [`StackTrace`] entries
/// linked by [`StackTrace::caused_by`]; resolve the deepest entry by
/// matching `caused_by` against `exception` in the vector from [`parse`]
/// and pass that entry here.
pub fn innermost(trace: &StackTrace) -> Option<&TraceFrame> {
    trace.frames.first()
}

/// Extract the throwable text from a header line, if the line is one.
fn throwable_header(line: &str) -> Option<String> {
    let rest = match line.strip_prefix("Exception in thread") {
        Some(after) => {
            let after = after.trim_start();
            // Thread names are quoted; skip the name and the closing quote.
            match after.strip_prefix('"') {
                Some(quoted) => match quoted.find('"') {
                    Some(end) => quoted[end + 1..].trim_start(),
                    None => after,
                },
                None => after,
            }
        }
        None => line,
    };

    if looks_like_throwable(rest) {
        Some(rest.trim().to_string())
    } else {
        None
    }
}

/// Heuristic: a dotted class name whose last segment names a throwable.
///
/// Requiring a dot keeps ordinary log lines such as `Error: could not
/// connect` from starting a trace.
fn looks_like_throwable(text: &str) -> bool {
    let head = match text.split(|c: char| c == ':' || c.is_whitespace()).next() {
        Some(head) => head,
        None => return false,
    };
    if !head.contains('.') {
        return false;
    }
    if !head
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '$' | '_'))
    {
        return false;
    }

    let last = head.rsplit('.').next().unwrap_or(head);
    last.ends_with("Exception") || last.ends_with("Error") || last.ends_with("Throwable")
}

/// Parse the text after `at ` into a frame.
fn parse_frame(entry: &str) -> TraceFrame {
    // The source location is the trailing parenthesised group.
    let (symbol, location) = match entry.rfind('(') {
        Some(open) if entry.ends_with(')') => {
            (&entry[..open], Some(&entry[open + 1..entry.len() - 1]))
        }
        _ => (entry, None),
    };

    // Java 9+ prefixes the declaring module: `java.base/java.lang.Thread.run`.
    let symbol = symbol.trim();
    let symbol = symbol.rsplit('/').next().unwrap_or(symbol);

    let (class, method) = match symbol.rsplit_once('.') {
        Some((class, method)) => (class.to_string(), method.to_string()),
        None => (String::new(), symbol.to_string()),
    };

    let mut frame = TraceFrame {
        class,
        method,
        file: None,
        line: None,
        native: false,
    };

    if let Some(location) = location {
        let location = location.trim();
        if location == "Native Method" {
            frame.native = true;
        } else if let Some(rest) = location.strip_prefix("Unknown Source") {
            // `Unknown Source` has no file; some VMs still append a line.
            frame.line = rest
                .strip_prefix(':')
                .and_then(|line| line.trim().parse().ok());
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

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[&str]) -> String {
        lines.join("\n")
    }

    fn frame(
        class: &str,
        method: &str,
        file: Option<&str>,
        line: Option<u32>,
        native: bool,
    ) -> TraceFrame {
        TraceFrame {
            class: class.to_string(),
            method: method.to_string(),
            file: file.map(str::to_string),
            line,
            native,
        }
    }

    #[test]
    fn single_trace() {
        let input = text(&[
            "Exception in thread \"main\" java.lang.RuntimeException: boom",
            "\tat com.example.Foo.bar(Foo.kt:42)",
            "\tat com.example.Foo.baz(Foo.java:7)",
        ]);

        let traces = parse(&input);

        assert_eq!(traces.len(), 1);
        let trace = &traces[0];
        assert_eq!(
            trace.exception.as_deref(),
            Some("java.lang.RuntimeException: boom")
        );
        assert_eq!(trace.caused_by, None);
        assert_eq!(
            trace.frames,
            vec![
                frame("com.example.Foo", "bar", Some("Foo.kt"), Some(42), false),
                frame("com.example.Foo", "baz", Some("Foo.java"), Some(7), false),
            ]
        );
    }

    #[test]
    fn leading_exception_without_thread() {
        let input = text(&[
            "java.lang.IllegalStateException: bad state",
            "\tat com.example.Service.run(Service.java:10)",
        ]);

        let traces = parse(&input);

        assert_eq!(traces.len(), 1);
        assert_eq!(
            traces[0].exception.as_deref(),
            Some("java.lang.IllegalStateException: bad state")
        );
        assert_eq!(traces[0].frames.len(), 1);
    }

    #[test]
    fn nested_caused_by_chain() {
        let input = text(&[
            "java.lang.RuntimeException: outer",
            "\tat com.example.A.a(A.kt:1)",
            "Caused by: java.lang.IllegalStateException: mid",
            "\tat com.example.B.b(B.kt:2)",
            "Caused by: java.lang.NullPointerException: inner",
            "\tat com.example.C.c(C.kt:3)",
        ]);

        let traces = parse(&input);

        assert_eq!(traces.len(), 3);
        assert_eq!(
            traces[0].exception.as_deref(),
            Some("java.lang.RuntimeException: outer")
        );
        assert_eq!(
            traces[0].caused_by.as_deref(),
            Some("java.lang.IllegalStateException: mid")
        );
        assert_eq!(
            traces[1].caused_by.as_deref(),
            Some("java.lang.NullPointerException: inner")
        );
        assert_eq!(traces[2].caused_by, None);
        assert_eq!(traces[1].frames.len(), 1);
        assert_eq!(traces[2].frames.len(), 1);

        // Resolving the chain across the vector reaches the innermost trace.
        let deepest = traces.iter().find(|t| t.caused_by.is_none()).unwrap();
        assert_eq!(
            innermost(deepest),
            Some(&frame("com.example.C", "c", Some("C.kt"), Some(3), false))
        );
    }

    #[test]
    fn native_and_unknown_source_frames() {
        let input = text(&[
            "java.lang.RuntimeException: x",
            "\tat com.example.Native.call(Native Method)",
            "\tat com.example.Mystery.hidden(Unknown Source)",
            "\tat com.example.Known.ok(Known.kt:9)",
        ]);

        let traces = parse(&input);

        assert_eq!(
            traces[0].frames,
            vec![
                frame("com.example.Native", "call", None, None, true),
                frame("com.example.Mystery", "hidden", None, None, false),
                frame("com.example.Known", "ok", Some("Known.kt"), Some(9), false),
            ]
        );
    }

    #[test]
    fn omitted_frames_marker_is_skipped() {
        let input = text(&[
            "java.lang.RuntimeException: x",
            "\tat com.example.A.a(A.kt:1)",
            "\t... 23 more",
            "Caused by: java.lang.Error: y",
            "\tat com.example.B.b(B.kt:2)",
            "\t... 2 more",
        ]);

        let traces = parse(&input);

        assert_eq!(traces.len(), 2);
        assert_eq!(traces[0].frames.len(), 1);
        assert_eq!(traces[1].frames.len(), 1);
        assert_eq!(traces[0].caused_by.as_deref(), Some("java.lang.Error: y"));
    }

    #[test]
    fn garbage_lines_are_ignored() {
        let input = text(&[
            "--------- beginning of crash",
            "12-12 10:00:00.123  1234  5678 E AndroidRuntime: hello",
            "Error: could not connect",
            "not a stack trace at all",
            "\t... 5 more",
        ]);

        assert!(parse(&input).is_empty());
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(parse("   \n\n\t\n").is_empty());
    }

    #[test]
    fn crlf_input_matches_lf() {
        let lf = text(&[
            "Exception in thread \"main\" java.lang.RuntimeException: boom",
            "\tat com.example.Foo.bar(Foo.kt:42)",
            "Caused by: java.lang.IllegalStateException: inner",
            "\tat com.example.Bar.fail(Bar.java:10)",
        ]);
        let crlf = lf.replace('\n', "\r\n");

        let traces = parse(&crlf);

        assert_eq!(traces, parse(&lf));
        assert_eq!(traces.len(), 2);
        assert_eq!(traces[1].frames[0].line, Some(10));
    }

    #[test]
    fn frames_without_header_form_a_trace() {
        let input = text(&[
            "\tat com.example.A.a(A.kt:1)",
            "\tat com.example.B.b(B.kt:2)",
        ]);

        let traces = parse(&input);

        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0].exception, None);
        assert_eq!(traces[0].frames.len(), 2);
    }

    #[test]
    fn frame_location_variants() {
        let input = text(&[
            "java.lang.RuntimeException: x",
            "\tat com.example.NoLine.here(Foo.kt)",
            "\tat java.base/java.lang.Thread.run(Thread.java:840)",
            "\tat com.example.Foo.<init>(Foo.kt:5)",
        ]);

        let traces = parse(&input);

        assert_eq!(
            traces[0].frames,
            vec![
                frame("com.example.NoLine", "here", Some("Foo.kt"), None, false),
                frame(
                    "java.lang.Thread",
                    "run",
                    Some("Thread.java"),
                    Some(840),
                    false
                ),
                frame("com.example.Foo", "<init>", Some("Foo.kt"), Some(5), false),
            ]
        );
    }

    #[test]
    fn innermost_returns_first_frame() {
        let input = text(&[
            "java.lang.RuntimeException: outer",
            "\tat com.example.A.a(A.kt:1)",
            "Caused by: java.lang.IllegalStateException: inner",
            "\tat com.example.B.b(B.kt:2)",
        ]);
        let traces = parse(&input);
        let deepest = traces.iter().find(|t| t.caused_by.is_none()).unwrap();

        assert_eq!(
            innermost(deepest),
            Some(&frame("com.example.B", "b", Some("B.kt"), Some(2), false))
        );
        assert_eq!(innermost(&StackTrace::default()), None);
    }

    #[test]
    fn independent_threads_do_not_link() {
        let input = text(&[
            "Exception in thread \"a\" java.lang.RuntimeException: one",
            "\tat A.a(A.kt:1)",
            "Exception in thread \"b\" java.lang.Error: two",
            "\tat B.b(B.kt:2)",
        ]);

        let traces = parse(&input);

        assert_eq!(traces.len(), 2);
        assert_eq!(traces[0].caused_by, None);
        assert_eq!(traces[1].caused_by, None);
    }

    #[test]
    fn caused_by_without_parent_starts_a_trace() {
        let input = text(&[
            "Caused by: java.lang.Error: lonely",
            "\tat A.a(A.kt:1)",
        ]);

        let traces = parse(&input);

        assert_eq!(traces.len(), 1);
        assert_eq!(
            traces[0].exception.as_deref(),
            Some("java.lang.Error: lonely")
        );
        assert_eq!(traces[0].caused_by, None);
    }
}
