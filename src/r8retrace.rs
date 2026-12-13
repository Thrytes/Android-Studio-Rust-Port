//! R8 stack trace retracing (`RS-701`): recover original names from a crash.
//!
//! A release build renames classes and members, so a crash report only names
//! `a.b.b`. The matching ProGuard/R8 mapping file pairs every original class
//! and member with its short obfuscated name and records line-number ranges
//! for inlined code. Parsing is line based and pure: the caller owns reading
//! the mapping and the trace, this module only rewrites text. A frame that
//! cannot be matched is returned unchanged so retracing never hides part of
//! the original crash.

/// One obfuscated class and the members renamed inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mapping {
    /// Original, fully qualified class name, e.g. `com.app.Main`.
    pub original: String,
    /// Obfuscated class name, e.g. `a.b`.
    pub obfuscated: String,
    /// `(original signature, obfuscated name)` pairs.
    pub members: Vec<(String, String)>,
}

/// Parse a ProGuard/R8 mapping file into classes sorted by obfuscated name.
///
/// `com.app.Main -> a.b:` starts a class and every following `->` line without
/// a trailing `:` is one of its members. Blank lines and `#` comments are
/// ignored. Members are sorted by obfuscated name too, so retracing does not
/// depend on the order R8 happened to write them in.
pub fn parse_mapping(text: &str) -> Vec<Mapping> {
    let mut mappings: Vec<Mapping> = Vec::new();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let Some((left, right)) = line.split_once("->") else {
            continue;
        };
        let original = left.trim();
        let obfuscated = right.trim();
        if original.is_empty() || obfuscated.is_empty() {
            continue;
        }
        if let Some(class_name) = obfuscated.strip_suffix(':') {
            let class_name = class_name.trim();
            if class_name.is_empty() {
                continue;
            }
            mappings.push(Mapping {
                original: original.to_string(),
                obfuscated: class_name.to_string(),
                members: Vec::new(),
            });
        } else if let Some(current) = mappings.last_mut() {
            // A member without a preceding class header has nothing to attach
            // to, so it is skipped rather than guessed into another class.
            current
                .members
                .push((original.to_string(), obfuscated.to_string()));
        }
    }
    for mapping in &mut mappings {
        mapping
            .members
            .sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    }
    mappings.sort_by(|a, b| a.obfuscated.cmp(&b.obfuscated));
    mappings
}

/// Parse one `at ...` stack frame as `(class, method, line)`.
///
/// `at a.b.b(SourceFile:12)` becomes `("a.b", "b", 12)`. `Unknown Source` and
/// `Native Method` have no line to jump to and report `0`; the source file name
/// itself is kept only by [`retrace_line`], which passes the location through.
pub fn parse_frame(line: &str) -> Option<(String, String, usize)> {
    let parts = frame_parts(line)?;
    Some((
        parts.class.to_string(),
        parts.method.to_string(),
        parts.line,
    ))
}

/// Retrace one frame, restoring its class and member and keeping its location.
///
/// `at a.b.b(SourceFile:12)` becomes `at com.app.Main.onClick(SourceFile:12)`
/// when `a.b` maps to `com.app.Main` and `b` maps to `void onClick(int)`. The
/// source file, line number and any trailing text are passed through byte for
/// byte. A line whose class or member is unknown is returned unchanged.
pub fn retrace_line(mappings: &[Mapping], line: &str) -> String {
    let Some(parts) = frame_parts(line) else {
        return line.to_string();
    };
    let Some(mapping) = mappings
        .iter()
        .find(|mapping| mapping.obfuscated == parts.class)
    else {
        return line.to_string();
    };
    let Some((signature, _)) = mapping
        .members
        .iter()
        .find(|(_, obfuscated)| obfuscated == parts.method)
    else {
        return line.to_string();
    };
    format!(
        "{}at {}.{}{}",
        parts.indent,
        mapping.original,
        member_name(signature),
        parts.location
    )
}

/// `(original start line, obfuscated start line)` pairs from mapping entries.
///
/// A member line may carry
/// `originalStart:originalEnd:signature:obfuscatedStart:obfuscatedEnd`, for
/// example `12:12:void onClick(int):42:42 -> b`, which returns `(12, 42)`.
/// The pair follows the mapping file's original-to-obfuscated direction; a
/// caller retracing a crash can reverse it into a lookup. Pairs are sorted.
pub fn line_map(text: &str) -> Vec<(u32, u32)> {
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let before_arrow = match line.split_once("->") {
            Some((left, _)) => left,
            None => line,
        };
        let fields: Vec<&str> = before_arrow.split(':').collect();
        // Shorter entries are class headers or plain members without lines.
        if fields.len() < 5 {
            continue;
        }
        let original = parse_line_number(fields[0]);
        let obfuscated = parse_line_number(fields[fields.len() - 2]);
        if let (Some(original), Some(obfuscated)) = (original, obfuscated) {
            pairs.push((original, obfuscated));
        }
    }
    pairs.sort();
    pairs
}

/// Retrace every frame in `text`, keeping non-frame lines exactly as written.
///
/// The text is split on `\n` only, so `\r\n` endings and a trailing newline
/// survive the round trip.
pub fn retrace(text: &str, mapping: &str) -> String {
    let mappings = parse_mapping(mapping);
    text.split('\n')
        .map(|line| retrace_line(&mappings, line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Code part of a line, before any `#` comment.
fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(index) => &line[..index],
        None => line,
    }
}

/// Borrowed pieces of one `at ...` frame.
///
/// Slices are kept instead of owned strings so [`retrace_line`] can reuse the
/// original indentation and location text without rebuilding them.
struct FrameParts<'a> {
    indent: &'a str,
    class: &'a str,
    method: &'a str,
    /// `(SourceFile:12)` including any text after it, or `""` without one.
    location: &'a str,
    line: usize,
}

/// Split one stack line into its frame pieces, or `None` when it is not a frame.
fn frame_parts(line: &str) -> Option<FrameParts<'_>> {
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    let rest = trimmed.strip_prefix("at ")?;
    let (qualified, location) = match rest.find('(') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    let qualified = qualified.trim();
    // The method is the last segment: `com.app.Main.onClick`.
    let (class, method) = qualified.rsplit_once('.')?;
    if class.is_empty() || method.is_empty() {
        return None;
    }
    Some(FrameParts {
        indent,
        class,
        method,
        location,
        line: location_line(location),
    })
}

/// 1-based line from `(File.kt:12)`, or `0` when there is no source line.
///
/// `Unknown Source`, `Native Method` and a location without a number all have
/// nothing to jump to, so they share the `0` marker.
fn location_line(location: &str) -> usize {
    let Some(inside) = location.strip_prefix('(') else {
        return 0;
    };
    // Ignore anything a log appended after the closing parenthesis.
    let inside = match inside.split_once(')') {
        Some((inside, _)) => inside,
        None => inside,
    };
    let inside = inside.trim();
    match inside.rsplit_once(':') {
        Some((_, number)) => number.trim().parse().unwrap_or(0),
        None => 0,
    }
}

/// Numeric field from a mapping line, if it is one.
fn parse_line_number(field: &str) -> Option<u32> {
    field.trim().parse().ok()
}

/// Bare member name from an original signature.
///
/// Signatures may carry a return type and an argument list: `int count` names
/// `count`, and `void onClick(android.view.View)` names `onClick`. R8 line
/// prefixes (`12:12:void onClick(int):42:42`) are ignored because the last
/// whitespace-separated token before `(` is still the name.
fn member_name(signature: &str) -> &str {
    let signature = signature.trim();
    let head = match signature.split_once('(') {
        Some((head, _)) => head,
        None => signature,
    };
    head.split_whitespace().last().unwrap_or(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAPPING: &str = "\
com.app.Main -> a.b:
    int count -> a
    void onClick(int) -> b
com.app.Helper -> c:
    void run() -> d
";

    fn mappings() -> Vec<Mapping> {
        parse_mapping(MAPPING)
    }

    #[test]
    fn parse_mapping_with_members() {
        let mappings = mappings();
        assert_eq!(mappings.len(), 2);
        // Sorted by obfuscated name, not by file order.
        assert_eq!(mappings[0].original, "com.app.Main");
        assert_eq!(mappings[0].obfuscated, "a.b");
        assert_eq!(
            mappings[0].members,
            vec![
                ("int count".to_string(), "a".to_string()),
                ("void onClick(int)".to_string(), "b".to_string()),
            ]
        );
        assert_eq!(mappings[1].obfuscated, "c");
    }

    #[test]
    fn parse_member_lines_sorted() {
        let mappings = parse_mapping(
            "\
com.app.Main -> a.b:
    void z() -> z
    void a() -> a
",
        );
        assert_eq!(
            mappings[0].members,
            vec![
                ("void a()".to_string(), "a".to_string()),
                ("void z()".to_string(), "z".to_string()),
            ]
        );
    }

    #[test]
    fn parse_frame_with_file_and_line() {
        assert_eq!(
            parse_frame("at a.b.b(SourceFile:12)"),
            Some(("a.b".to_string(), "b".to_string(), 12))
        );
        assert_eq!(
            parse_frame("    at a.b.b(Main.kt:7)"),
            Some(("a.b".to_string(), "b".to_string(), 7))
        );
    }

    #[test]
    fn parse_unknown_source_has_no_line() {
        assert_eq!(
            parse_frame("at a.b.b(Unknown Source)"),
            Some(("a.b".to_string(), "b".to_string(), 0))
        );
    }

    #[test]
    fn retrace_class_and_member() {
        assert_eq!(
            retrace_line(&mappings(), "at a.b.b(SourceFile:12)"),
            "at com.app.Main.onClick(SourceFile:12)"
        );
    }

    #[test]
    fn retrace_unknown_class_kept() {
        let line = "at x.y.z(Main.kt:1)";
        assert_eq!(retrace_line(&mappings(), line), line);
    }

    #[test]
    fn line_map_pairs_original_and_obfuscated_lines() {
        let text = "\
com.app.Main -> a.b:
    20:20:void later():50:50 -> c
    12:12:void onClick(int):42:42 -> b
";
        // Sorted, and the signature field does not confuse the split.
        assert_eq!(line_map(text), vec![(12, 42), (20, 50)]);
    }

    #[test]
    fn retrace_whole_trace_keeps_non_frame_lines() {
        let trace = "\
java.lang.RuntimeException: boom
    at a.b.b(SourceFile:12)
    at x.y.z(Main.kt:1)
Caused by: java.lang.IllegalStateException: bad
    at a.b.a(Unknown Source)
";
        assert_eq!(
            retrace(trace, MAPPING),
            "\
java.lang.RuntimeException: boom
    at com.app.Main.onClick(SourceFile:12)
    at x.y.z(Main.kt:1)
Caused by: java.lang.IllegalStateException: bad
    at com.app.Main.count(Unknown Source)
"
        );
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(parse_mapping("").is_empty());
        assert!(line_map("").is_empty());
        assert_eq!(parse_frame(""), None);
        assert_eq!(retrace("", ""), "");
        assert_eq!(
            retrace_line(&[], "at a.b.c(Main.kt:1)"),
            "at a.b.c(Main.kt:1)"
        );
    }
}
