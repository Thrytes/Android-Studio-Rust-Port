//! Turns Android render failures into jump targets.
//!
//! A failed layout inflation is reported as a stack trace where the useful
//! facts are spread over several lines: the XML file and line number, the
//! class that failed to inflate, or the resource id that could not be
//! resolved. [`parse`] pulls those facts out of one line, [`link`] picks the
//! best target for a click, and [`class_path`] maps a binary class name to
//! the source path used by the editor.

/// One render failure with every target that could be recovered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderFailure {
    pub message: String,
    pub class: Option<String>,
    pub resource: Option<String>,
    pub line: Option<usize>,
}

const INFLATE_MARKER: &str = "Error inflating class";
const LINE_MARKER: &str = "Binary XML file line #";
const RESOURCE_ID_MARKER: &str = "Resource ID #";
const RESOURCE_REF_MARKER: &str = "Couldn't resolve resource ";

/// Parse one log line, returning `None` when it carries no render marker.
///
/// The whole trimmed line is kept as [`RenderFailure::message`] because the
/// surrounding stack frames are what the user sees in the log; only the
/// jump target fields are extracted.
pub fn parse(line: &str) -> Option<RenderFailure> {
    let message = line.trim();
    if message.is_empty() {
        return None;
    }

    let line_number = find_line(message);
    let class_marker = message.contains(INFLATE_MARKER);
    let class = find_class(message);
    let resource = find_resource(message);

    // A marker must be present. Stack-trace lines without one are noise and
    // would otherwise all become empty failures.
    if line_number.is_none() && !class_marker && resource.is_none() {
        return None;
    }

    Some(RenderFailure {
        message: message.to_string(),
        class,
        resource,
        line: line_number,
    })
}

/// Parse every render failure in a log, in output order.
pub fn parse_log(text: &str) -> Vec<RenderFailure> {
    text.lines().filter_map(parse).collect()
}

/// Best jump target for a failure: a class beats a resource, which beats a line.
///
/// A class name lands in source, a resource id lands in the resource file,
/// and a bare line number is the weakest fallback because it needs the XML
/// file from the surrounding message.
pub fn link(failure: &RenderFailure) -> String {
    if let Some(class) = &failure.class {
        format!("class: {class}")
    } else if let Some(resource) = &failure.resource {
        format!("resource: {resource}")
    } else if let Some(line) = failure.line {
        format!("line: {line}")
    } else {
        "no target".to_string()
    }
}

/// Map a binary class name to a source path: `android.widget.Foo` becomes
/// `android/widget/Foo`. Inner classes keep their `$` separator because that
/// is how they are named on disk.
pub fn class_path(class: &str) -> String {
    class.replace('.', "/")
}

/// Remove duplicate failures while preserving the first occurrence order.
pub fn dedupe(failures: &[RenderFailure]) -> Vec<RenderFailure> {
    let mut seen = std::collections::HashSet::new();
    let mut unique = Vec::new();

    for failure in failures {
        let key = (
            failure.message.as_str(),
            failure.class.as_deref(),
            failure.resource.as_deref(),
            failure.line,
        );
        if seen.insert(key) {
            unique.push(failure.clone());
        }
    }

    unique
}

/// Extract the 1-based line number from `Binary XML file line #12`.
fn find_line(text: &str) -> Option<usize> {
    let rest = text.split_once(LINE_MARKER)?.1;
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();

    // An empty or overflowing number is not a usable target.
    digits.parse().ok()
}

/// Extract the class name after `Error inflating class`.
fn find_class(text: &str) -> Option<String> {
    let rest = text.split_once(INFLATE_MARKER)?.1;
    let token = rest.trim_start().split_whitespace().next()?;
    let token = token.trim_end_matches(|c: char| matches!(c, ':' | ',' | ';' | ')'));

    // `<unknown>` is Android's placeholder when inflation failed before a
    // class could be named; there is nothing to jump to in that case.
    if token.is_empty() || token == "<unknown>" {
        None
    } else {
        Some(token.to_string())
    }
}

/// Extract a resource id (`0x7f0b0012`) or a resource reference
/// (`@string/foo`) from one of the resource markers.
fn find_resource(text: &str) -> Option<String> {
    if let Some(rest) = text.split_once(RESOURCE_ID_MARKER).map(|(_, rest)| rest) {
        let id: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        if !id.is_empty() {
            return Some(id);
        }
    }

    let rest = text.split_once(RESOURCE_REF_MARKER)?.1;
    let token = rest.trim_start().split_whitespace().next()?;
    let token = token.trim_end_matches(|c: char| matches!(c, ',' | ';' | ')' | ':'));

    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inflating_class_with_line() {
        let failure =
            parse("Binary XML file line #12: Error inflating class android.widget.Foo").unwrap();

        assert_eq!(
            failure.message,
            "Binary XML file line #12: Error inflating class android.widget.Foo"
        );
        assert_eq!(failure.class.as_deref(), Some("android.widget.Foo"));
        assert_eq!(failure.resource, None);
        assert_eq!(failure.line, Some(12));
    }

    #[test]
    fn parses_unknown_class_without_target() {
        let failure = parse("Error inflating class <unknown>").unwrap();

        assert_eq!(failure.class, None);
        assert_eq!(failure.resource, None);
        assert_eq!(failure.line, None);
    }

    #[test]
    fn parses_inflate_exception_line_only() {
        let failure = parse("android.view.InflateException: Binary XML file line #7").unwrap();

        assert_eq!(failure.class, None);
        assert_eq!(failure.resource, None);
        assert_eq!(failure.line, Some(7));
    }

    #[test]
    fn parses_resource_id() {
        let failure = parse("Resource ID #0x7f0b0012").unwrap();

        assert_eq!(failure.resource.as_deref(), Some("0x7f0b0012"));
    }

    #[test]
    fn parses_string_reference() {
        let failure = parse("Couldn't resolve resource @string/foo").unwrap();

        assert_eq!(failure.resource.as_deref(), Some("@string/foo"));
    }

    #[test]
    fn parses_not_found_exception() {
        let failure = parse("Resources$NotFoundException: Resource ID #0x7f0b0012").unwrap();

        assert_eq!(failure.resource.as_deref(), Some("0x7f0b0012"));
    }

    #[test]
    fn ignores_unrelated_line() {
        assert_eq!(parse("BUILD SUCCESSFUL in 3s"), None);
    }

    #[test]
    fn parse_log_keeps_two_failures_in_order() {
        let log = "\
Binary XML file line #12: Error inflating class android.widget.Foo
some unrelated frame
Couldn't resolve resource @string/foo
";
        let failures = parse_log(log);

        assert_eq!(failures.len(), 2);
        assert_eq!(failures[0].class.as_deref(), Some("android.widget.Foo"));
        assert_eq!(failures[1].resource.as_deref(), Some("@string/foo"));
    }

    #[test]
    fn link_prefers_class_over_resource() {
        let failure = RenderFailure {
            message: "m".to_string(),
            class: Some("android.widget.Foo".to_string()),
            resource: Some("0x7f0b0012".to_string()),
            line: Some(3),
        };

        assert_eq!(link(&failure), "class: android.widget.Foo");
    }

    #[test]
    fn class_path_uses_slashes_and_keeps_inner_classes() {
        assert_eq!(class_path("android.widget.Foo"), "android/widget/Foo");
        assert_eq!(
            class_path("android.widget.Foo$Bar"),
            "android/widget/Foo$Bar"
        );
    }

    #[test]
    fn dedupe_removes_exact_repeats_and_keeps_order() {
        let first = RenderFailure {
            message: "Binary XML file line #12".to_string(),
            class: None,
            resource: None,
            line: Some(12),
        };
        let repeat = first.clone();
        let other = RenderFailure {
            message: "Binary XML file line #13".to_string(),
            class: None,
            resource: None,
            line: Some(13),
        };

        assert_eq!(
            dedupe(&[first.clone(), repeat, other.clone()]),
            vec![first, other]
        );
    }
}
