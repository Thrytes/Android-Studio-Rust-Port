//! R8 stack trace retracing (`RS-701`): recover original names from a crash.
//!
//! A release build renames classes and members, so a crash report only names
//! `a.b.b`. The matching ProGuard/R8 mapping file pairs every original class
//! and member with its short obfuscated name and records line-number ranges
//! for inlined code. Parsing is line based and pure: the caller owns reading
//! the mapping and the trace, this module only rewrites text. Both the original
//! method name and the original line number are recovered; a frame that cannot
//! be matched is returned unchanged so retracing never hides part of the
//! original crash.

/// One obfuscated class and the members renamed inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mapping {
    /// Original, fully qualified class name, e.g. `com.app.Main`.
    pub original: String,
    /// Obfuscated class name, e.g. `a.b`.
    pub obfuscated: String,
    /// `(original signature, obfuscated name)` pairs.
    pub members: Vec<(String, String)>,
    /// Line-number ranges attached to member lines, in file order.
    pub lines: Vec<LineRange>,
}

/// One `originalStart:originalEnd:signature:obfuscatedStart:obfuscatedEnd`
/// range from a mapping member line.
///
/// R8 records these for moved and inlined code: the obfuscated range in the
/// shipped method corresponds to the original range in `signature`, which may
/// name a different method when the frame was inlined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineRange {
    /// First original line of the range.
    pub original_start: u32,
    /// Last original line of the range.
    pub original_end: u32,
    /// Original signature this range belongs to, e.g. `void onClick(int)`.
    pub signature: String,
    /// First obfuscated line of the range.
    pub obfuscated_start: u32,
    /// Last obfuscated line of the range.
    pub obfuscated_end: u32,
    /// Obfuscated member the range was listed under.
    pub obfuscated: String,
}

/// Parse a ProGuard/R8 mapping file into classes sorted by obfuscated name.
///
/// `com.app.Main -> a.b:` starts a class and every following `->` line without
/// a trailing `:` is one of its members. Member lines that start with
/// `originalStart:originalEnd:signature:obfuscatedStart:obfuscatedEnd` also
/// contribute a [`LineRange`], which is what lets retracing restore the
/// original line number instead of only the name. Blank lines and `#` comments
/// are ignored. Members are sorted by obfuscated name too, so retracing does
/// not depend on the order R8 happened to write them in.
pub fn parse_mapping(text: &str) -> Vec<Mapping> {
    let mut mappings: Vec<Mapping> = Vec::new();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        // The obfuscated name is after the last arrow: a signature can itself
        // contain `->` in generic types.
        let Some((left, right)) = line.rsplit_once("->") else {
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
                lines: Vec::new(),
            });
        } else if let Some(current) = mappings.last_mut() {
            // A member without a preceding class header has nothing to attach
            // to, so it is skipped rather than guessed into another class.
            current
                .members
                .push((original.to_string(), obfuscated.to_string()));
            if let Some(range) = parse_line_range(original, obfuscated) {
                current.lines.push(range);
            }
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

/// Retrace one frame, restoring its class, member and line number.
///
/// `at a.b.b(SourceFile:12)` becomes `at com.app.Main.onClick(SourceFile:4)`
/// when `a.b` maps to `com.app.Main`, `b` maps to `void onClick(int)` and the
/// mapping records that obfuscated line 12 came from original line 4. The
/// source file and any trailing text are passed through byte for byte. A line
/// whose class or member is unknown is returned unchanged; a known member whose
/// line is outside every recorded range keeps the obfuscated line number rather
/// than inventing one.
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
    let mut method = member_name(signature);
    let mut line_number = parts.line;
    if parts.line > 0 {
        if let Some((range_signature, original)) =
            mapping.retrace_line_number(parts.method, parts.line)
        {
            let range_method = member_name(&range_signature);
            if !range_method.is_empty() {
                method = range_method;
            }
            line_number = original;
        }
    }
    let location = if line_number == parts.line {
        parts.location.to_string()
    } else {
        replace_location_line(parts.location, line_number)
    };
    format!(
        "{}at {}.{}{}",
        parts.indent, mapping.original, method, location
    )
}

/// Count classes and members in a mapping, for a dialog header.
pub fn summary(mappings: &[Mapping]) -> String {
    let members: usize = mappings.iter().map(|mapping| mapping.members.len()).sum();
    format!("{} class(es), {} member(s)", mappings.len(), members)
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
/// Names and line numbers are restored per frame (see [`retrace_line`]).
/// The text is split on `\n` only, so `\r\n` endings and a trailing newline
/// survive the round trip.
pub fn retrace(text: &str, mapping: &str) -> String {
    let mappings = parse_mapping(mapping);
    text.split('\n')
        .map(|line| retrace_line(&mappings, line))
        .collect::<Vec<_>>()
        .join("\n")
}

impl Mapping {
    /// Original `(signature, line)` for obfuscated `line` in `method`.
    ///
    /// Several ranges can cover one line because inlined code shares the
    /// obfuscated method body. The narrowest range is the most specific frame;
    /// on a tie the later entry wins, matching R8's outer-then-inlined order.
    fn retrace_line_number(&self, method: &str, line: usize) -> Option<(&str, usize)> {
        let line = u32::try_from(line).ok()?;
        let mut best: Option<&LineRange> = None;
        for range in &self.lines {
            if range.obfuscated != method
                || line < range.obfuscated_start
                || line > range.obfuscated_end
            {
                continue;
            }
            let span = |range: &LineRange| range.obfuscated_end - range.obfuscated_start;
            match best {
                Some(current) if span(current) < span(range) => {}
                _ => best = Some(range),
            }
        }
        let range = best?;
        let offset = line - range.obfuscated_start;
        let original =
            (range.original_start + offset).min(range.original_end.max(range.original_start));
        Some((range.signature.as_str(), original as usize))
    }
}

/// Parse the line-number fields of one mapping member line.
///
/// `12:12:void onClick(int):42:42` yields `LineRange { original_start: 12,
/// original_end: 12, signature: "void onClick(int)", obfuscated_start: 42,
/// obfuscated_end: 42 }`. Lines without at least five fields are plain member
/// entries and contribute no range.
fn parse_line_range(original: &str, obfuscated: &str) -> Option<LineRange> {
    let fields: Vec<&str> = original.split(':').collect();
    if fields.len() < 5 {
        return None;
    }
    let original_start = fields[0].trim().parse().ok()?;
    let original_end = fields[1].trim().parse().ok()?;
    let signature = fields[2..fields.len() - 2].join(":");
    let obfuscated_start = fields[fields.len() - 2].trim().parse().ok()?;
    let obfuscated_end = fields[fields.len() - 1].trim().parse().ok()?;
    Some(LineRange {
        original_start,
        original_end,
        signature,
        obfuscated_start,
        obfuscated_end,
        obfuscated: obfuscated.to_string(),
    })
}

/// Replace the line number inside a frame location, keeping file and tail.
///
/// `(Main.kt:12)` becomes `(Main.kt:4)`. A location without a numeric line
/// (`Unknown Source`, `Native Method`, `(Foo.kt)`) is returned unchanged.
fn replace_location_line(location: &str, line: usize) -> String {
    if !location.starts_with('(') {
        return location.to_string();
    }
    let Some(close) = location.find(')') else {
        return location.to_string();
    };
    let inside = &location[1..close];
    let tail = &location[close + 1..];
    match inside.rsplit_once(':') {
        Some((file, number))
            if !file.trim().is_empty() && number.trim().parse::<usize>().is_ok() =>
        {
            format!("({file}:{line}){tail}")
        }
        _ => location.to_string(),
    }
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

    /// Line-number mapping for moved and inlined code: the outer method spans
    /// obfuscated 100..102, an inlined method claims 101, and a field has no
    /// line information at all.
    const LINE_MAPPING: &str = "\
com.app.Main -> a.b:
    1:1:int count -> a
    10:12:void outer():100:102 -> b
    2:2:void inlined():101:101 -> b
";

    fn line_mappings() -> Vec<Mapping> {
        parse_mapping(LINE_MAPPING)
    }

    #[test]
    fn retrace_remaps_line_number_through_the_mapping() {
        let mappings = line_mappings();
        assert_eq!(
            retrace_line(&mappings, "at a.b.b(Main.kt:100)"),
            "at com.app.Main.outer(Main.kt:10)"
        );
        // Inside a range the offset is kept: 102 is two past the start.
        assert_eq!(
            retrace_line(&mappings, "at a.b.b(Main.kt:102)"),
            "at com.app.Main.outer(Main.kt:12)"
        );
    }

    #[test]
    fn inline_range_wins_over_the_enclosing_method() {
        // 101 is inside both ranges; the inlined entry is narrower.
        assert_eq!(
            retrace_line(&line_mappings(), "at a.b.b(Main.kt:101)"),
            "at com.app.Main.inlined(Main.kt:2)"
        );
    }

    #[test]
    fn member_without_line_information_keeps_its_line() {
        assert_eq!(
            retrace_line(&line_mappings(), "at a.b.a(Main.kt:7)"),
            "at com.app.Main.count(Main.kt:7)"
        );
    }

    #[test]
    fn line_outside_every_range_is_kept() {
        // The name is known but the line is not: do not invent one.
        assert_eq!(
            retrace_line(&line_mappings(), "at a.b.b(Main.kt:999)"),
            "at com.app.Main.outer(Main.kt:999)"
        );
    }

    #[test]
    fn unknown_source_keeps_its_location() {
        assert_eq!(
            retrace_line(&line_mappings(), "at a.b.b(Unknown Source)"),
            "at com.app.Main.outer(Unknown Source)"
        );
    }

    #[test]
    fn retrace_keeps_crlf_and_the_trailing_newline() {
        assert_eq!(
            retrace("at a.b.b(Main.kt:100)\r\n", LINE_MAPPING),
            "at com.app.Main.outer(Main.kt:10)\r\n"
        );
    }

    #[test]
    fn mapping_summary_counts_classes_and_members() {
        assert_eq!(summary(&line_mappings()), "1 class(es), 3 member(s)");
        assert_eq!(summary(&[]), "0 class(es), 0 member(s)");
    }
}
