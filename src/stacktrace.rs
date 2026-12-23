//! Java/Kotlin stack-trace parsing for clickable test failures.
//!
//! Test reports and crash logs arrive as plain text that mixes exception
//! headers, frames and elision markers (`... 3 more`). The IDE turns each frame
//! into a link to its source location, so frames are kept in order and each one
//! records where it came from. Native and unknown-source frames have no
//! location to jump to; they are marked instead of dropped so the displayed
//! stack still matches the log.

/// One `at ...` entry from a Java/Kotlin stack trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Fully qualified class, e.g. `com.example.NoteValidator`.
    pub class: String,
    /// Method or constructor name; constructors keep `<init>`.
    pub method: String,
    /// Source file name, e.g. `NoteValidator.java` or `NoteValidator.kt`.
    pub file: Option<String>,
    /// 1-based line number when the trace carries one.
    pub line: Option<usize>,
    /// True for `(Native Method)`: there is no source to jump to.
    pub native: bool,
}

/// Parse every Java/Kotlin frame in `text`, in order.
///
/// `Caused by:` headers and `... N more` markers are not frames and are
/// skipped; platform frames (`android.*`, `java.*`, `kotlin.*`) are kept so the
/// displayed stack stays complete.
pub fn parse(text: &str) -> Vec<Frame> {
    text.lines().filter_map(frame_from_line).collect()
}

/// First frame that can be opened in an editor: a file and line, not native.
pub fn first_source_frame(frames: &[Frame]) -> Option<&Frame> {
    frames
        .iter()
        .find(|frame| !frame.native && frame.file.is_some() && frame.line.is_some())
}

/// First line that is not a frame, trimmed: the exception header.
///
/// Works on a full trace as well as on a bare header, so callers can show the
/// message next to the frame list without a separate pass.
pub fn exception_message(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("at ") && !line.starts_with("... "))
        .map(str::to_string)
}

/// One frame from one line, or `None` when the line is not an `at` frame.
fn frame_from_line(raw: &str) -> Option<Frame> {
    let rest = raw.trim().strip_prefix("at ")?.trim();
    if rest.is_empty() {
        return None;
    }
    // `Class.method(File.java:42)`; a trace without a location still names code.
    let (qualified, location) = match rest.split_once('(') {
        Some((qualified, tail)) => {
            // The location ends at the first `)`; some logs append text after it.
            let location = tail.split_once(')').map_or(tail, |(inside, _)| inside);
            (qualified.trim(), Some(location))
        }
        None => (rest, None),
    };
    if qualified.is_empty() {
        return None;
    }
    let (class, method) = split_qualified(qualified);
    let (file, line, native) = match location {
        Some(location) => parse_location(location),
        None => (None, None, false),
    };
    Some(Frame {
        class,
        method,
        file,
        line,
        native,
    })
}

/// Split `com.example.Foo.bar` at the last dot: the method is what follows it.
fn split_qualified(qualified: &str) -> (String, String) {
    match qualified.rsplit_once('.') {
        Some((class, method)) => (class.to_string(), method.to_string()),
        // Defensive: a bare name has no method part; keep it as the class.
        None => (qualified.to_string(), String::new()),
    }
}

/// Decode the `(...)` part of a frame into file, line and native flag.
fn parse_location(location: &str) -> (Option<String>, Option<usize>, bool) {
    let location = location.trim();
    if location == "Native Method" {
        return (None, None, true);
    }
    // `(Unknown Source)` and Android's `(Unknown Source:0)` name no real file.
    if location.starts_with("Unknown Source") {
        return (None, None, false);
    }
    if location.is_empty() {
        return (None, None, false);
    }
    match location.rsplit_once(':') {
        Some((file, number)) if !file.is_empty() => {
            // A malformed line number keeps the file: the jump can still open it.
            (Some(file.to_string()), number.trim().parse().ok(), false)
        }
        _ => (Some(location.to_string()), None, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real-world shape: Java and Kotlin frames, a platform frame, native and
    /// unknown locations, then a cause with an elided tail.
    const MIXED: &str = "\
java.lang.AssertionError: expected 2
\tat com.example.NoteValidator.rejectsBlankTitle(NoteValidator.java:42)
\tat com.example.NoteValidator.validate(NoteValidator.kt:12)
\tat android.app.Instrumentation.callActivityOnStart(Instrumentation.java:1453)
\tat java.lang.reflect.Method.invoke(Native Method)
\tat com.example.Shadow.run(Unknown Source)
Caused by: java.lang.IllegalStateException: blank
\tat com.example.NoteValidator.<init>(NoteValidator.java:10)
\t... 3 more";

    #[test]
    fn mixed_java_kotlin_trace_keeps_frames_in_order() {
        let frames = parse(MIXED);
        assert_eq!(frames.len(), 6, "{frames:?}");

        assert_eq!(frames[0].class, "com.example.NoteValidator");
        assert_eq!(frames[0].method, "rejectsBlankTitle");
        assert_eq!(frames[0].file.as_deref(), Some("NoteValidator.java"));
        assert_eq!(frames[0].line, Some(42));
        assert!(!frames[0].native);

        // Kotlin frames use `.kt` but the same shape.
        assert_eq!(frames[1].file.as_deref(), Some("NoteValidator.kt"));
        assert_eq!(frames[1].line, Some(12));

        // Platform frames are kept, not filtered out.
        assert_eq!(frames[2].class, "android.app.Instrumentation");

        // Native Method: flagged, with no file or line.
        assert!(frames[3].native);
        assert_eq!(frames[3].file, None);
        assert_eq!(frames[3].line, None);

        // Unknown Source: no location, but not native.
        assert!(!frames[4].native);
        assert_eq!(frames[4].file, None);
        assert_eq!(frames[4].line, None);

        // Constructor frames keep the `<init>` method name.
        assert_eq!(frames[5].method, "<init>");
        assert_eq!(frames[5].line, Some(10));
    }

    #[test]
    fn first_source_frame_skips_native_and_unknown() {
        let frames = parse(MIXED);
        assert_eq!(
            first_source_frame(&frames).map(|frame| frame.method.as_str()),
            Some("rejectsBlankTitle")
        );

        // Starting at the native frame: native and Unknown Source are skipped,
        // so the constructor is the first frame with file + line.
        let first = first_source_frame(&frames[3..]).expect("constructor frame");
        assert_eq!(first.method, "<init>");

        assert_eq!(first_source_frame(&[]), None);
    }

    #[test]
    fn exception_message_is_the_first_non_frame_line() {
        assert_eq!(
            exception_message(MIXED).as_deref(),
            Some("java.lang.AssertionError: expected 2")
        );
        // A trace without a header has no message to show.
        assert_eq!(
            exception_message("\tat com.example.Foo.bar(Foo.java:1)\n\t... 3 more"),
            None
        );
    }

    #[test]
    fn empty_input_is_empty() {
        assert!(parse("").is_empty());
        assert_eq!(first_source_frame(&[]), None);
        assert_eq!(exception_message(""), None);
    }

    #[test]
    fn malformed_lines_never_panic() {
        let text = "at\nat \nat Foo\nat Foo.bar(\nat Foo.bar(Foo.java:notanumber)\nnot a frame";
        let frames = parse(text);
        // `at Foo` lacks a location and `Foo.bar(` lacks a closing paren; both
        // still yield frames, and the bad line number is dropped.
        assert_eq!(frames.len(), 3, "{frames:?}");
        assert_eq!(frames[0].class, "Foo");
        assert_eq!(frames[0].method, "");
        assert_eq!(frames[1].class, "Foo");
        assert_eq!(frames[1].method, "bar");
        assert_eq!(frames[2].file.as_deref(), Some("Foo.java"));
        assert_eq!(frames[2].line, None);
    }
}
