//! Network call-stack attribution for recorded requests.
//!
//! A recorded HTTP request arrives with the client stack that produced it:
//! okhttp, platform and Kotlin frames wrapped around the application's own
//! code. The IDE displays the whole stack, but only application frames can be
//! opened in the project's source. [`parse_stack`] turns `at ...` lines into
//! [`Frame`]s, [`app_frames`] keeps frames from the project's packages while
//! dropping the known libraries, [`first_source_frame`] finds the first frame
//! that has a file to open, [`request_trace`] pairs a request line with the
//! initiating application frame, and [`summary`] describes a stack in one line.

/// One `at ...` entry of a network call stack.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frame {
    /// Fully qualified class, e.g. `com.app.NetClient`.
    pub class: String,
    /// Method name, e.g. `fetch`.
    pub method: String,
    /// Source file name, e.g. `NetClient.kt`; empty when there is no source.
    pub file: String,
    /// 1-based source line; 0 when the frame carries no line.
    pub line: usize,
}

/// Class prefixes that are never the initiating application frame.
const LIBRARY_PREFIXES: [&str; 4] = ["android.", "java.", "okhttp3.", "kotlin."];

/// HTTP methods that can open a recorded request line.
const HTTP_METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// Parse every `at ...` frame in `text`, preserving their order.
///
/// `Native Method` and `Unknown Source` locations have no file to open, so
/// they keep an empty [`Frame::file`] and line 0. Non-frame lines (exception
/// headers, `... N more` markers, request lines) are skipped.
pub fn parse_stack(text: &str) -> Vec<Frame> {
    text.lines().filter_map(frame_from_line).collect()
}

/// Frames whose class starts with one of `packages`, in stack order.
///
/// Platform and HTTP-client frames (`android.`, `java.`, `okhttp3.`,
/// `kotlin.`) are excluded even when a caller passes one of those prefixes:
/// they are never application code worth opening.
pub fn app_frames<'a>(frames: &'a [Frame], packages: &[String]) -> Vec<&'a Frame> {
    frames
        .iter()
        .filter(|frame| {
            !is_library(&frame.class)
                && packages
                    .iter()
                    .any(|package| !package.is_empty() && frame.class.starts_with(package))
        })
        .collect()
}

/// First frame that has a source file to open.
pub fn first_source_frame<'a>(frames: &'a [Frame]) -> Option<&'a Frame> {
    frames.iter().find(|frame| !frame.file.is_empty())
}

/// Jump target for one frame: `File.kt:42`, or `File.kt` without a line.
///
/// `None` for native/unknown-source frames, which have no file an editor can
/// open.
pub fn source_location(frame: &Frame) -> Option<String> {
    if frame.file.is_empty() {
        return None;
    }
    if frame.line == 0 {
        Some(frame.file.clone())
    } else {
        Some(format!("{}:{}", frame.file, frame.line))
    }
}

/// Jump target of the first application frame that has source.
///
/// Combines [`app_frames`] and [`source_location`], so a native application
/// frame is skipped in favour of the next frame that can actually be opened.
pub fn initiating_location(frames: &[Frame], packages: &[String]) -> Option<String> {
    app_frames(frames, packages)
        .into_iter()
        .find_map(source_location)
}

/// Attribute a recorded request to the first application frame of its stack.
///
/// Returns `<METHOD> <path> -> <class>.<method>`, e.g.
/// `GET /api -> com.app.NetClient.fetch`, or `None` when the text has no
/// request line or no frame outside the known libraries.
pub fn request_trace(text: &str) -> Option<String> {
    let request = text.lines().find_map(request_line)?;
    let frames = parse_stack(text);
    let initiating = frames.iter().find(|frame| !is_library(&frame.class))?;
    let symbol = if initiating.method.is_empty() {
        initiating.class.clone()
    } else {
        format!("{}.{}", initiating.class, initiating.method)
    };
    Some(format!("{request} -> {symbol}"))
}

/// One correlated request/response exchange from a network log block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    /// `METHOD /path` from the request line.
    pub request: String,
    /// HTTP status code from the response line, when it was captured.
    pub status: Option<u16>,
    /// First application frame that initiated the request.
    pub frame: Option<Frame>,
}

impl Exchange {
    /// One-line text for the event list, e.g. `GET /api 200 -> com.app.NetClient.fetch`.
    pub fn summary(&self) -> String {
        let status = self
            .status
            .map(|code| format!(" {code}"))
            .unwrap_or_default();
        let frame = self
            .frame
            .as_ref()
            .map(|frame| {
                if frame.method.is_empty() {
                    frame.class.clone()
                } else {
                    format!("{}.{}", frame.class, frame.method)
                }
            })
            .unwrap_or_else(|| "unattributed".to_string());
        format!("{}{status} -> {frame}", self.request)
    }
}

/// Correlate one recorded exchange: request line, response status and frame.
///
/// `None` without a request line; a missing response line or application frame
/// leaves that field empty instead of dropping the event.
pub fn exchange(text: &str) -> Option<Exchange> {
    let request = text.lines().find_map(request_line)?;
    let frame = parse_stack(text)
        .into_iter()
        .find(|frame| !is_library(&frame.class));
    Some(Exchange {
        request,
        status: status_code(text),
        frame,
    })
}

/// HTTP status code from a response line.
///
/// Accepts the wire form (`HTTP/1.1 200 OK`) and the arrow form network logs
/// use (`<-- 200`, `--> 200`). The code must be three digits in `100..=599`.
pub fn status_code(text: &str) -> Option<u16> {
    for raw in text.lines() {
        let line = raw.trim();
        let line = line
            .strip_prefix("<--")
            .or_else(|| line.strip_prefix("-->"))
            .unwrap_or(line)
            .trim();
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        let candidate = if first.starts_with("HTTP/") {
            parts.next().unwrap_or("")
        } else {
            first
        };
        if let Ok(code) = candidate.parse::<u16>() {
            if (100..=599).contains(&code) {
                return Some(code);
            }
        }
    }
    None
}

/// One-line description, e.g. `4 frame(s), 2 with source`.
pub fn summary(frames: &[Frame]) -> String {
    let with_source = frames
        .iter()
        .filter(|frame| !frame.file.is_empty())
        .count();
    format!("{} frame(s), {} with source", frames.len(), with_source)
}

/// One `at Class.method(File.kt:42)` line as a frame, or `None` for other lines.
fn frame_from_line(raw: &str) -> Option<Frame> {
    // Trace lines are indented, sometimes with a tab, and may sit inside a log.
    let rest = raw.trim().strip_prefix("at ")?.trim();
    if rest.is_empty() {
        return None;
    }

    // `Class.method(File.kt:42)`; the location ends at the first `)` because
    // some records append text after it.
    let (qualified, location) = match rest.split_once('(') {
        Some((qualified, tail)) => {
            let location = tail.split_once(')').map_or(tail, |(inside, _)| inside);
            (qualified.trim(), Some(location))
        }
        None => (rest, None),
    };
    if qualified.is_empty() {
        return None;
    }

    let (class, method) = split_qualified(qualified);
    let (file, line) = location.map(parse_location).unwrap_or_default();
    Some(Frame {
        class,
        method,
        file,
        line,
    })
}

/// Split `com.example.Foo.bar` at the last dot into class and method.
fn split_qualified(qualified: &str) -> (String, String) {
    match qualified.rsplit_once('.') {
        Some((class, method)) => (class.to_string(), method.to_string()),
        // Defensive: a bare name has no method part; keep it as the class.
        None => (qualified.to_string(), String::new()),
    }
}

/// Decode the `(...)` part of a frame into file and 1-based line.
fn parse_location(location: &str) -> (String, usize) {
    let location = location.trim();
    // Native and unknown-source frames name no file that an editor can open.
    if location.is_empty()
        || location.eq_ignore_ascii_case("native method")
        || location.starts_with("Unknown Source")
    {
        return (String::new(), 0);
    }
    match location.rsplit_once(':') {
        // A malformed line number keeps the file: the jump can still open it.
        Some((file, number)) if !file.is_empty() => {
            (file.to_string(), number.trim().parse().unwrap_or(0))
        }
        _ => (location.to_string(), 0),
    }
}

/// True for platform, language and HTTP-client classes.
fn is_library(class: &str) -> bool {
    LIBRARY_PREFIXES
        .iter()
        .any(|prefix| class.starts_with(prefix))
}

/// Extract `<METHOD> <path>` from a request line such as `GET /api HTTP/1.1`.
fn request_line(raw: &str) -> Option<String> {
    // Network logs often prefix the request line with a direction marker.
    let line = raw.trim().strip_prefix('>').unwrap_or(raw.trim()).trim();
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    if !HTTP_METHODS.contains(&method) {
        return None;
    }
    let path = parts.next()?;
    if !path.starts_with('/') {
        return None;
    }
    Some(format!("{method} {path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(class: &str, method: &str, file: &str, line: usize) -> Frame {
        Frame {
            class: class.to_string(),
            method: method.to_string(),
            file: file.to_string(),
            line,
        }
    }

    /// A recorded request with the usual okhttp/platform/library surround.
    fn sample_stack() -> &'static str {
        concat!(
            "GET /api HTTP/1.1\n",
            "\tat okhttp3.RealCall.execute(RealCall.kt:12)\n",
            "\tat com.app.NetClient.fetch(NetClient.kt:42)\n",
            "\tat android.os.Handler.dispatchMessage(Handler.java:106)\n",
            "\tat java.lang.reflect.Method.invoke(Native Method)\n",
            "\tat kotlin.collections.CollectionsKt.first(CollectionsKt.kt:1)\n",
            "\tat com.app.Ui.load(Ui.kt:7)\n",
        )
    }

    #[test]
    fn parses_two_frames_in_order() {
        let text = concat!(
            "java.lang.IllegalStateException: boom\n",
            "\tat com.app.NetClient.fetch(NetClient.kt:42)\n",
            "\tat com.app.Ui.load(Ui.kt:7)\n",
        );

        assert_eq!(
            parse_stack(text),
            vec![
                frame("com.app.NetClient", "fetch", "NetClient.kt", 42),
                frame("com.app.Ui", "load", "Ui.kt", 7),
            ]
        );
    }

    #[test]
    fn native_method_has_no_source() {
        let frames = parse_stack("\tat android.os.BinderProxy.transactNative(Native Method)\n");

        assert_eq!(
            frames,
            vec![frame(
                "android.os.BinderProxy",
                "transactNative",
                "",
                0
            )]
        );
    }

    #[test]
    fn app_frames_match_package_prefixes() {
        let frames = parse_stack(sample_stack());
        let packages = vec!["com.app".to_string()];

        let app = app_frames(&frames, &packages);

        assert_eq!(app.len(), 2);
        assert_eq!(app[0].class, "com.app.NetClient");
        assert_eq!(app[0].method, "fetch");
        assert_eq!(app[1].class, "com.app.Ui");
        assert_eq!(app[1].method, "load");
    }

    #[test]
    fn app_frames_exclude_libraries() {
        let frames = parse_stack(sample_stack());
        // Every library prefix is offered as if it were an app package.
        let packages: Vec<String> = ["com", "android", "java", "okhttp3", "kotlin"]
            .iter()
            .map(|package| package.to_string())
            .collect();

        let app = app_frames(&frames, &packages);

        assert_eq!(app.len(), 2);
        assert!(app.iter().all(|frame| frame.class.starts_with("com.app.")));
    }

    #[test]
    fn first_source_frame_skips_native_frames() {
        let frames = parse_stack(concat!(
            "\tat android.os.BinderProxy.transactNative(Native Method)\n",
            "\tat com.app.NetClient.fetch(NetClient.kt:42)\n",
            "\tat com.app.Ui.load(Ui.kt:7)\n",
        ));

        let first = first_source_frame(&frames).unwrap();
        assert_eq!(first.class, "com.app.NetClient");
        assert_eq!(first.file, "NetClient.kt");

        // No frame at all, and a stack of only native frames, have no source.
        assert!(first_source_frame(&[]).is_none());
        let native = parse_stack("\tat java.lang.Object.wait(Native Method)\n");
        assert!(first_source_frame(&native).is_none());
    }

    #[test]
    fn request_trace_names_initiating_app_frame() {
        assert_eq!(
            request_trace(sample_stack()).as_deref(),
            Some("GET /api -> com.app.NetClient.fetch")
        );

        // No request line.
        assert!(request_trace("\tat com.app.NetClient.fetch(NetClient.kt:42)\n").is_none());
        // Request line but only library frames.
        let library_only = concat!(
            "GET /api HTTP/1.1\n",
            "\tat okhttp3.RealCall.execute(RealCall.kt:12)\n",
            "\tat android.os.Handler.dispatchMessage(Handler.java:106)\n",
        );
        assert!(request_trace(library_only).is_none());
    }

    #[test]
    fn initiating_location_is_the_first_openable_app_frame() {
        let frames = parse_stack(sample_stack());
        let packages = vec!["com.app".to_string()];
        assert_eq!(
            initiating_location(&frames, &packages).as_deref(),
            Some("NetClient.kt:42")
        );
        // A native application frame is skipped for one with a file.
        let native = parse_stack(concat!(
            "\tat com.app.Native.go(Native Method)\n",
            "\tat com.app.Ui.load(Ui.kt:7)\n",
        ));
        assert_eq!(
            initiating_location(&native, &packages).as_deref(),
            Some("Ui.kt:7")
        );
        // A frame without a line still opens its file.
        let no_line = parse_stack("\tat com.app.Ui.load(Ui.kt)\n");
        assert_eq!(
            initiating_location(&no_line, &packages).as_deref(),
            Some("Ui.kt")
        );
        assert_eq!(initiating_location(&[], &packages), None);
    }

    #[test]
    fn summary_counts_frames_with_source() {
        let frames = parse_stack(concat!(
            "\tat com.app.A.a(A.kt:1)\n",
            "\tat java.lang.Object.wait(Native Method)\n",
            "\tat com.app.B.b(B.kt:2)\n",
            "\tat android.os.BinderProxy.transactNative(Native Method)\n",
        ));

        assert_eq!(summary(&frames), "4 frame(s), 2 with source");
    }

    #[test]
    fn empty_text_parses_to_nothing() {
        assert!(parse_stack("").is_empty());
        assert!(parse_stack("   \n\n\t\n").is_empty());
        assert!(app_frames(&[], &["com.app".to_string()]).is_empty());
        assert!(first_source_frame(&[]).is_none());
        assert!(request_trace("").is_none());
        assert_eq!(summary(&[]), "0 frame(s), 0 with source");
    }

    #[test]
    fn status_code_reads_wire_and_arrow_forms() {
        assert_eq!(status_code("HTTP/1.1 200 OK"), Some(200));
        assert_eq!(status_code("<-- 404 Not Found"), Some(404));
        assert_eq!(status_code("--> 204"), Some(204));
        // Request lines and out-of-range numbers are not statuses.
        assert_eq!(status_code("GET /api HTTP/1.1"), None);
        assert_eq!(status_code("HTTP/1.1 999 Nope"), None);
        assert_eq!(status_code(""), None);
    }

    #[test]
    fn exchange_correlates_request_status_and_frame() {
        let text = concat!(
            "GET /api HTTP/1.1\n",
            "HTTP/1.1 200 OK\n",
            "\tat okhttp3.RealCall.execute(RealCall.kt:12)\n",
            "\tat com.app.NetClient.fetch(NetClient.kt:42)\n",
        );
        let event = exchange(text).unwrap();
        assert_eq!(event.request, "GET /api");
        assert_eq!(event.status, Some(200));
        assert_eq!(event.frame.as_ref().unwrap().class, "com.app.NetClient");
        assert_eq!(event.summary(), "GET /api 200 -> com.app.NetClient.fetch");
    }

    #[test]
    fn exchange_keeps_an_event_without_status_or_frame() {
        let event = exchange("POST /save HTTP/1.1\n").unwrap();
        assert_eq!(event.status, None);
        assert_eq!(event.frame, None);
        assert_eq!(event.summary(), "POST /save -> unattributed");
        assert!(exchange("no request here").is_none());
    }
}
