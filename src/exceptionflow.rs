//! Java exception flow: from a throw, follow the call path to its handler.
//!
//! Android Studio's debugger can stop on an exception and show the frames it
//! passed through before a catch block handled it. This module keeps that
//! picture from a compact line format so the flow can be inspected without a
//! running JVM:
//!
//! ```text
//! com.app.Service.load() throws IOException catch(Exception)
//! ```
//!
//! Each non-empty line is one frame, listed from the throwing frame outward,
//! exactly like a stack trace. `throws` and `catch` are optional and their
//! types are comma separated. Lines are 1-based.

/// One frame on an exception's call path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub method: String,
    pub line: usize,
    pub throws: Vec<String>,
    pub catches: Vec<String>,
}

/// Which section of a frame line the scanner is currently reading.
enum Section {
    Method,
    Throws,
    Catch,
}

/// Parse frames, one per non-empty line.
pub fn parse(text: &str) -> Vec<Call> {
    let mut calls = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        // `catch(Exception)` puts the list right against the keyword; adding a
        // space lets one token scan handle both spellings.
        let spaced = line
            .replace("catch(", "catch (")
            .replace("throws(", "throws (");
        let mut method: Vec<&str> = Vec::new();
        let mut throws = Vec::new();
        let mut catches = Vec::new();
        let mut section = Section::Method;
        for token in spaced.split_whitespace() {
            match token {
                "throws" => section = Section::Throws,
                "catch" => section = Section::Catch,
                _ => match section {
                    Section::Method => method.push(token),
                    Section::Throws => push_types(&mut throws, token),
                    Section::Catch => push_types(&mut catches, token),
                },
            }
        }
        if method.is_empty() {
            continue;
        }
        calls.push(Call {
            method: method.join(" "),
            line: index + 1,
            throws,
            catches,
        });
    }
    calls
}

/// Split one comma separated list token and drop surrounding parentheses.
fn push_types(into: &mut Vec<String>, token: &str) {
    for part in token.split(',') {
        let name = part.trim().trim_matches(|c| c == '(' || c == ')');
        if !name.is_empty() {
            into.push(name.to_string());
        }
    }
}

/// Whether `call` has a catch clause that handles `exception`.
pub fn catches(call: &Call, exception: &str) -> bool {
    call.catches
        .iter()
        .any(|caught| catch_matches(caught, exception))
}

/// One catch type against one exception type.
fn catch_matches(caught: &str, exception: &str) -> bool {
    // These two roots sit above every Java exception type.
    if caught == "Exception" || caught == "Throwable" {
        return true;
    }
    if caught == exception {
        return true;
    }
    // A catch also covers inner classes: java.io.IOException handles
    // java.io.IOException$Corrupt. The boundary check keeps IOException from
    // matching IOExceptionWrapper.
    match exception.strip_prefix(caught) {
        Some(rest) => rest.starts_with('.') || rest.starts_with('$'),
        None => false,
    }
}

/// Whether `call` declares that it throws `exception`.
fn throws(call: &Call, exception: &str) -> bool {
    call.throws.iter().any(|thrown| thrown == exception)
}

/// Path from the first frame throwing `exception` to the first frame catching
/// it, inclusive. Frames run from the throwing frame outward, as in a stack
/// trace, so only later entries are callers that can handle the exception.
pub fn path_to_catch(calls: &[Call], exception: &str) -> Option<Vec<(String, usize)>> {
    let start = calls.iter().position(|call| throws(call, exception))?;
    let handled = calls[start..]
        .iter()
        .position(|call| catches(call, exception))?;
    Some(
        calls[start..=start + handled]
            .iter()
            .map(|call| (call.method.clone(), call.line))
            .collect(),
    )
}

/// Every frame that catches `exception`, sorted by method then line.
pub fn handlers(calls: &[Call], exception: &str) -> Vec<(String, usize)> {
    let mut found: Vec<(String, usize)> = calls
        .iter()
        .filter(|call| catches(call, exception))
        .map(|call| (call.method.clone(), call.line))
        .collect();
    found.sort();
    found
}

/// Whether any frame handles `exception`.
pub fn is_handled(calls: &[Call], exception: &str) -> bool {
    calls.iter().any(|call| catches(call, exception))
}

/// One-line counts: frames, frames that throw, and catch clauses.
pub fn summary(calls: &[Call]) -> String {
    let throwing = calls.iter().filter(|call| !call.throws.is_empty()).count();
    let clauses: usize = calls.iter().map(|call| call.catches.len()).sum();
    format!(
        "{} frame(s), {} throwing, {} catch clause(s)",
        calls.len(),
        throwing,
        clauses
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_throws_and_catch() {
        let calls =
            parse("com.app.Service.load() throws IOException, RuntimeException catch(Exception)\n");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].method, "com.app.Service.load()");
        assert_eq!(calls[0].line, 1);
        assert_eq!(calls[0].throws, vec!["IOException", "RuntimeException"]);
        assert_eq!(calls[0].catches, vec!["Exception"]);
    }

    #[test]
    fn parse_accepts_lines_without_sections() {
        let calls = parse("\ncom.app.Util.work()\n");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].method, "com.app.Util.work()");
        assert_eq!(calls[0].line, 2);
        assert!(calls[0].throws.is_empty());
        assert!(calls[0].catches.is_empty());
    }

    #[test]
    fn catches_exact_type() {
        let call = frame("m", 1, &[], &["java.io.IOException"]);
        assert!(catches(&call, "java.io.IOException"));
    }

    #[test]
    fn catches_supertype_exception() {
        assert!(catches(
            &frame("m", 1, &[], &["Exception"]),
            "java.io.IOException"
        ));
        assert!(catches(
            &frame("m", 1, &[], &["Throwable"]),
            "java.io.IOException"
        ));
    }

    #[test]
    fn catches_prefix_at_segment_boundary() {
        let call = frame("m", 1, &[], &["java.io.IOException"]);
        assert!(catches(&call, "java.io.IOException$Corrupt"));
        assert!(!catches(&call, "java.io.IOExceptionWrapper"));
    }

    #[test]
    fn catches_no_match() {
        let call = frame("m", 1, &[], &["java.io.IOException"]);
        assert!(!catches(&call, "java.sql.SQLException"));
    }

    #[test]
    fn path_walks_from_throw_to_catch() {
        let calls = vec![
            frame("com.app.Repo.find()", 10, &["java.sql.SQLException"], &[]),
            frame("com.app.Service.load()", 20, &[], &[]),
            frame(
                "com.app.Controller.run()",
                30,
                &[],
                &["java.sql.SQLException"],
            ),
        ];
        assert_eq!(
            path_to_catch(&calls, "java.sql.SQLException"),
            Some(vec![
                ("com.app.Repo.find()".to_string(), 10),
                ("com.app.Service.load()".to_string(), 20),
                ("com.app.Controller.run()".to_string(), 30),
            ])
        );
    }

    #[test]
    fn path_is_none_when_unhandled() {
        let calls = vec![frame(
            "com.app.Repo.find()",
            10,
            &["java.sql.SQLException"],
            &[],
        )];
        assert_eq!(path_to_catch(&calls, "java.sql.SQLException"), None);
    }

    #[test]
    fn handlers_are_sorted() {
        let calls = vec![
            frame("b.Catch.run()", 2, &[], &["IOException"]),
            frame("a.Catch.run()", 1, &[], &["IOException"]),
        ];
        assert_eq!(
            handlers(&calls, "IOException"),
            vec![
                ("a.Catch.run()".to_string(), 1),
                ("b.Catch.run()".to_string(), 2),
            ]
        );
    }

    #[test]
    fn is_handled_checks_any_frame() {
        let calls = vec![frame("m", 1, &[], &["java.io.IOException"])];
        assert!(is_handled(&calls, "java.io.IOException"));
        assert!(!is_handled(&calls, "java.sql.SQLException"));
    }

    #[test]
    fn summary_counts_frames_throws_and_clauses() {
        let calls = vec![
            frame("a", 1, &["IOException"], &["Exception"]),
            frame(
                "b",
                2,
                &["SQLException"],
                &["IOException", "RuntimeException"],
            ),
            frame("c", 3, &[], &["Error"]),
        ];
        assert_eq!(summary(&calls), "3 frame(s), 2 throwing, 4 catch clause(s)");
    }

    #[test]
    fn empty_input_has_nothing_to_report() {
        let calls = parse("");
        assert!(calls.is_empty());
        assert_eq!(summary(&calls), "0 frame(s), 0 throwing, 0 catch clause(s)");
        assert_eq!(handlers(&calls, "Exception"), Vec::new());
        assert!(!is_handled(&calls, "Exception"));
        assert_eq!(path_to_catch(&calls, "Exception"), None);
    }

    fn frame(method: &str, line: usize, throws: &[&str], catches: &[&str]) -> Call {
        Call {
            method: method.to_string(),
            line,
            throws: throws.iter().map(|name| name.to_string()).collect(),
            catches: catches.iter().map(|name| name.to_string()).collect(),
        }
    }
}
