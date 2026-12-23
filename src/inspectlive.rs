//! On-the-fly editor inspections: keeps the diagnostics of the open buffer in
//! sync while the user types.
//!
//! Inspections run repeatedly against the same file, so a fresh run must
//! replace only that file's diagnostics and leave every other file alone.
//! The helpers here are the pure bookkeeping parts of that loop: merging runs,
//! counting and sorting the result, applying a quick fix to the buffer text,
//! and debouncing runs so a fast typist does not queue one inspection per key.
//! All line numbers are 1-based, matching editor and compiler conventions.

/// One inspection finding for a file.
///
/// `severity` is one of `"error"`, `"warning"` or `"info"`; `source` names the
/// inspection that produced it (for example `"kotlin"` or `"lint"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub path: String,
    pub line: usize,
    pub severity: String,
    pub message: String,
    pub source: String,
}

/// Replace the diagnostics of `path` with a fresh inspection run.
///
/// Other files keep their diagnostics and their relative order; the result is
/// sorted by `(path, line)` so the Problems view is stable between runs.
pub fn merge(previous: &[Diagnostic], fresh: &[Diagnostic], path: &str) -> Vec<Diagnostic> {
    let mut merged: Vec<Diagnostic> = previous
        .iter()
        .filter(|diagnostic| diagnostic.path != path)
        .cloned()
        .collect();
    merged.extend(fresh.iter().cloned());

    // Stable sort: diagnostics on the same line keep the inspection's order.
    merged.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    merged
}

/// Count findings as `(errors, warnings, info)`.
///
/// Unknown severities are ignored rather than guessed at, so a new inspection
/// cannot silently land in the wrong bucket.
pub fn counts(diagnostics: &[Diagnostic]) -> (usize, usize, usize) {
    let mut errors = 0;
    let mut warnings = 0;
    let mut info = 0;
    for diagnostic in diagnostics {
        match diagnostic.severity.as_str() {
            "error" => errors += 1,
            "warning" => warnings += 1,
            "info" => info += 1,
            _ => {}
        }
    }
    (errors, warnings, info)
}

/// Findings of `path` as shown in the editor gutter.
///
/// Sorted by line, then by severity (error before warning before info) so the
/// most important marker on a line is the one drawn first.
pub fn visible<'a>(diagnostics: &'a [Diagnostic], path: &str) -> Vec<&'a Diagnostic> {
    let mut shown: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.path == path)
        .collect();
    shown.sort_by(|a, b| {
        a.line
            .cmp(&b.line)
            .then(severity_rank(&a.severity).cmp(&severity_rank(&b.severity)))
    });
    shown
}

/// Apply a quick fix by replacing the diagnostic's line with `fix`.
///
/// Returns `None` when the line is out of range: the buffer may have changed
/// since the inspection ran, and silently editing the wrong line would be
/// worse than dropping the fix.
pub fn apply_fix(text: &str, diagnostic: &Diagnostic, fix: &str) -> Option<String> {
    if diagnostic.line == 0 {
        return None;
    }

    let mut out = String::with_capacity(text.len() + fix.len());
    let mut replaced = false;
    for (index, segment) in text.split_inclusive('\n').enumerate() {
        if index + 1 == diagnostic.line {
            replaced = true;
            // Keep the buffer's own line ending so a CRLF file stays CRLF.
            let ending = if segment.ends_with("\r\n") {
                "\r\n"
            } else if segment.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            out.push_str(fix);
            out.push_str(ending);
        } else {
            out.push_str(segment);
        }
    }

    if replaced {
        Some(out)
    } else {
        None
    }
}

/// Whether enough time has passed to run an inspection again.
///
/// `now_ms` and `last_ms` are millisecond timestamps; a clock that went
/// backwards is treated as zero elapsed time instead of firing immediately.
pub fn debounce(now_ms: u64, last_ms: u64, delay_ms: u64) -> bool {
    now_ms.saturating_sub(last_ms) >= delay_ms
}

/// One-line status for the Problems view header.
pub fn summary(diagnostics: &[Diagnostic]) -> String {
    let (errors, warnings, info) = counts(diagnostics);
    let mut line = format!(
        "{} diagnostic(s): {} error, {} warning(s)",
        diagnostics.len(),
        errors,
        warnings
    );
    // Info findings are optional noise; only mention them when present so the
    // common error/warning line stays short.
    if info > 0 {
        line.push_str(&format!(", {} info", info));
    }
    line
}

/// Display order for severities: most important first.
fn severity_rank(severity: &str) -> usize {
    match severity {
        "error" => 0,
        "warning" => 1,
        "info" => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnostic(path: &str, line: usize, severity: &str) -> Diagnostic {
        Diagnostic {
            path: path.to_string(),
            line,
            severity: severity.to_string(),
            message: format!("{severity} at {path}:{line}"),
            source: "test".to_string(),
        }
    }

    #[test]
    fn merge_replaces_only_the_given_path() {
        let previous = vec![
            diagnostic("a.kt", 3, "error"),
            diagnostic("b.kt", 1, "warning"),
        ];
        let fresh = vec![diagnostic("a.kt", 9, "info")];

        let merged = merge(&previous, &fresh, "a.kt");

        let a: Vec<&Diagnostic> = merged.iter().filter(|d| d.path == "a.kt").collect();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].line, 9);
        assert_eq!(a[0].severity, "info");
        assert!(merged.iter().any(|d| d.path == "b.kt" && d.line == 1));
    }

    #[test]
    fn merge_sorts_by_path_then_line() {
        let previous = vec![
            diagnostic("b.kt", 5, "error"),
            diagnostic("a.kt", 7, "error"),
        ];
        let fresh = vec![
            diagnostic("a.kt", 2, "warning"),
            diagnostic("a.kt", 1, "error"),
        ];

        let merged = merge(&previous, &fresh, "a.kt");
        let keys: Vec<(&str, usize)> = merged.iter().map(|d| (d.path.as_str(), d.line)).collect();

        // The stale a.kt:7 entry is replaced by the fresh run, not kept.
        assert_eq!(keys, vec![("a.kt", 1), ("a.kt", 2), ("b.kt", 5)]);
    }

    #[test]
    fn counts_each_severity() {
        let diagnostics = vec![
            diagnostic("a.kt", 1, "error"),
            diagnostic("a.kt", 2, "warning"),
            diagnostic("a.kt", 3, "warning"),
            diagnostic("a.kt", 4, "info"),
            diagnostic("a.kt", 5, "unknown"),
        ];

        assert_eq!(counts(&diagnostics), (1, 2, 1));
    }

    #[test]
    fn counts_empty() {
        assert_eq!(counts(&[]), (0, 0, 0));
    }

    #[test]
    fn visible_filters_by_path_and_sorts() {
        let diagnostics = vec![
            diagnostic("a.kt", 5, "info"),
            diagnostic("b.kt", 1, "error"),
            diagnostic("a.kt", 5, "error"),
            diagnostic("a.kt", 2, "warning"),
            diagnostic("a.kt", 5, "warning"),
        ];

        let shown = visible(&diagnostics, "a.kt");
        let keys: Vec<(usize, &str)> = shown
            .iter()
            .map(|d| (d.line, d.severity.as_str()))
            .collect();

        assert_eq!(
            keys,
            vec![(2, "warning"), (5, "error"), (5, "warning"), (5, "info")]
        );
    }

    #[test]
    fn apply_fix_replaces_the_line() {
        let text = "fun main() {\n    val x = 1\n}\n";
        let finding = diagnostic("a.kt", 2, "warning");

        let fixed = apply_fix(text, &finding, "    val x = 2");

        assert_eq!(fixed.as_deref(), Some("fun main() {\n    val x = 2\n}\n"));
    }

    #[test]
    fn apply_fix_keeps_crlf_endings() {
        let text = "one\r\ntwo\r\nthree";
        let finding = diagnostic("a.kt", 2, "error");

        let fixed = apply_fix(text, &finding, "TWO");

        assert_eq!(fixed.as_deref(), Some("one\r\nTWO\r\nthree"));
    }

    #[test]
    fn apply_fix_out_of_range_is_none() {
        let text = "only line";
        let finding = diagnostic("a.kt", 2, "error");

        assert_eq!(apply_fix(text, &finding, "fix"), None);
        assert_eq!(apply_fix("", &diagnostic("a.kt", 1, "error"), "fix"), None);
        assert_eq!(
            apply_fix(text, &diagnostic("a.kt", 0, "error"), "fix"),
            None
        );
    }

    #[test]
    fn debounce_waits_for_the_delay() {
        assert!(!debounce(100, 0, 200));
        assert!(!debounce(199, 0, 200));
        assert!(debounce(200, 0, 200));
        assert!(debounce(500, 0, 200));
    }

    #[test]
    fn debounce_treats_a_backwards_clock_as_zero() {
        assert!(!debounce(10, 100, 50));
    }

    #[test]
    fn summary_matches_the_example() {
        let diagnostics = vec![
            diagnostic("a.kt", 1, "error"),
            diagnostic("a.kt", 2, "warning"),
            diagnostic("a.kt", 3, "warning"),
        ];

        assert_eq!(
            summary(&diagnostics),
            "3 diagnostic(s): 1 error, 2 warning(s)"
        );
    }

    #[test]
    fn summary_empty() {
        assert_eq!(summary(&[]), "0 diagnostic(s): 0 error, 0 warning(s)");
    }
}
