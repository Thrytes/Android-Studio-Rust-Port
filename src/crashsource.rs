//! Crash-to-source navigation for Logcat.
//!
//! A crash row in Logcat is plain text, but the useful action is opening the
//! first frame that belongs to the app being developed - not the platform and
//! framework frames that surround it. This module parses `at` frames into a
//! class/file/line triple, filters them by the project's packages, and formats
//! the target the editor should open.

/// One source-bearing frame from a Java/Kotlin crash log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Fully qualified class of the frame.
    pub class: String,
    /// Source file name as printed in the trace, e.g. `Main.kt`.
    pub file: String,
    /// 1-based line number inside `file`.
    pub line: usize,
}

/// Parse every frame that has a real source location, in log order.
///
/// Native frames, `Unknown Source` frames and frames without a numeric line
/// are skipped: [`Frame`] promises a file and line, and a link to nowhere is
/// worse than no link. The class keeps its package so callers can decide
/// whether the frame belongs to the app.
pub fn parse_crash(text: &str) -> Vec<Frame> {
    text.lines().filter_map(frame_from_line).collect()
}

fn frame_from_line(raw: &str) -> Option<Frame> {
    let rest = raw.trim().strip_prefix("at ")?.trim();
    if rest.is_empty() {
        return None;
    }
    let (qualified, location) = match rest.split_once('(') {
        Some((qualified, tail)) => {
            // Some logs append text after the closing paren; the location ends
            // at the first `)`.
            let location = tail.split_once(')').map_or(tail, |(inside, _)| inside);
            (qualified.trim(), location)
        }
        // No parentheses: no file and line, so nothing to open.
        None => return None,
    };
    let (class, _method) = qualified.rsplit_once('.')?;
    if class.is_empty() {
        return None;
    }
    let (file, line) = parse_location(location)?;
    Some(Frame {
        class: class.to_string(),
        file,
        line,
    })
}

/// Decode `File.java:42` into its file and line.
fn parse_location(location: &str) -> Option<(String, usize)> {
    let location = location.trim();
    if location.is_empty() || location == "Native Method" || location.starts_with("Unknown Source")
    {
        return None;
    }
    let (file, number) = location.rsplit_once(':')?;
    let file = file.trim();
    if file.is_empty() {
        return None;
    }
    let line = number.trim().parse().ok()?;
    Some((file.to_string(), line))
}

/// First frame whose class belongs to one of `packages`.
///
/// A package matches its own class and its subpackages only: `com.example`
/// matches `com.example.Main` and `com.example.ui.Main`, never
/// `com.exampleother.Main`. Exact matching like that is what keeps the link
/// pointing at the app instead of a library that shares a name prefix.
pub fn first_app_frame<'a>(frames: &'a [Frame], packages: &[String]) -> Option<&'a Frame> {
    frames.iter().find(|frame| {
        packages
            .iter()
            .any(|package| belongs_to(&frame.class, package))
    })
}

fn belongs_to(class: &str, package: &str) -> bool {
    let package = package.trim().trim_end_matches('.');
    if package.is_empty() {
        return false;
    }
    class == package
        || class
            .strip_prefix(package)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// Editor target for a frame, e.g. `Main.kt:42`.
pub fn open_target(frame: &Frame) -> String {
    format!("{}:{}", frame.file, frame.line)
}

/// One-line description of a parsed crash.
pub fn summary(frames: &[Frame]) -> String {
    match frames.first() {
        None => "no crash frames".to_string(),
        Some(first) => {
            let files = {
                let mut names: Vec<&str> = frames.iter().map(|frame| frame.file.as_str()).collect();
                names.sort_unstable();
                names.dedup();
                names.len()
            };
            format!(
                "{} crash frame(s) in {} file(s); first: {} at {}",
                frames.len(),
                files,
                first.class,
                open_target(first)
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CRASH: &str = "\
java.lang.NullPointerException: title was null
\tat com.example.ui.NoteScreen.onStart(NoteScreen.kt:42)
\tat androidx.compose.runtime.Composer.changed(Composer.java:12)
\tat com.example.data.NoteRepository.load(NoteRepository.kt:88)
\tat java.lang.reflect.Method.invoke(Native Method)
\tat com.example.Shadow.run(Unknown Source:0)
Caused by: java.lang.IllegalStateException: empty
\tat com.example.ui.NoteScreen.<init>(NoteScreen.kt:7)";

    #[test]
    fn parses_only_frames_with_file_and_line() {
        let frames = parse_crash(CRASH);
        assert_eq!(frames.len(), 4, "{frames:?}");
        assert_eq!(frames[0].class, "com.example.ui.NoteScreen");
        assert_eq!(frames[0].file, "NoteScreen.kt");
        assert_eq!(frames[0].line, 42);
        // The constructor keeps its inner-class-free class name and line.
        assert_eq!(frames[3].class, "com.example.ui.NoteScreen");
        assert_eq!(frames[3].line, 7);
    }

    #[test]
    fn first_app_frame_skips_platform_and_library_frames() {
        let frames = parse_crash(CRASH);
        let packages = vec!["com.example".to_string()];
        let frame = first_app_frame(&frames, &packages).expect("app frame");
        assert_eq!(frame.class, "com.example.ui.NoteScreen");
        assert_eq!(open_target(frame), "NoteScreen.kt:42");
    }

    #[test]
    fn package_prefix_must_end_on_a_boundary() {
        let frames = vec![Frame {
            class: "com.exampleother.Main".to_string(),
            file: "Main.kt".to_string(),
            line: 1,
        }];
        let packages = vec!["com.example".to_string()];
        assert_eq!(first_app_frame(&frames, &packages), None);
        assert_eq!(
            first_app_frame(&frames, &["com.exampleother".to_string()])
                .map(open_target)
                .as_deref(),
            Some("Main.kt:1")
        );
    }

    #[test]
    fn exact_package_and_subpackage_match() {
        assert!(belongs_to("com.example", "com.example"));
        assert!(belongs_to("com.example.ui.Main", "com.example"));
        assert!(belongs_to("com.example.ui.Main", "com.example."));
        assert!(!belongs_to("com.exampleother.Main", "com.example"));
        assert!(!belongs_to("com.example.ui.Main", ""));
    }

    #[test]
    fn malformed_lines_are_ignored() {
        let text = "at\nat Foo\nat Foo.bar(\nat Foo.bar(Foo.java:notanumber)\nnot a frame";
        assert!(parse_crash(text).is_empty());
    }

    #[test]
    fn summary_reports_counts_and_the_first_frame() {
        assert_eq!(summary(&[]), "no crash frames");
        let frames = parse_crash(CRASH);
        assert_eq!(
            summary(&frames),
            "4 crash frame(s) in 3 file(s); first: com.example.ui.NoteScreen at NoteScreen.kt:42"
        );
    }
}
