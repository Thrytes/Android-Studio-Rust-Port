//! Related source locations reported by an inspection.
//!
//! An inspection usually points at one primary span, but some findings also
//! carry secondary spans (for example, a usage site or the other branch of a
//! condition). This module keeps that small model dependency-free so the
//! navigation UI can open the primary location first and then visit related
//! spans in the order the inspection supplied them.
//!
//! Lines are 1-based. A span runs from `line` to `end_line`; `column` is the
//! start column of the first line.

/// A source range supplied by an inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
}

impl Span {
    /// Sentinel used when an inspection has no primary location.
    fn empty() -> Span {
        Span {
            path: String::new(),
            line: 0,
            column: 0,
            end_line: 0,
        }
    }
}

/// The primary span plus labelled secondary spans from one inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub primary: Span,
    pub related: Vec<(String, Span)>,
}

/// Parse an inspection location block.
///
/// Accepted lines look like:
///
/// ```text
/// primary: path:12:5-14
/// related: label | path:30:2-31
/// ```
///
/// Unknown lines are ignored, and malformed locations do not abort the rest of
/// the block. When no valid primary line is present the primary span is empty
/// (`line == 0`), which callers can use as an "unknown location" marker.
pub fn parse(text: &str) -> Inspection {
    let mut primary = None;
    let mut related = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("primary:") {
            // Keep the first valid primary; later duplicates would otherwise
            // silently move the user's main location.
            if primary.is_none() {
                primary = parse_span(rest.trim());
            }
        } else if let Some(rest) = line.strip_prefix("related:") {
            // The label is free text, so split at the first separator and let
            // the span parser handle the remainder.
            if let Some((label, span_text)) = rest.split_once('|') {
                if let Some(span) = parse_span(span_text.trim()) {
                    related.push((label.trim().to_string(), span));
                }
            }
        }
    }

    Inspection {
        primary: primary.unwrap_or_else(Span::empty),
        related,
    }
}

/// Parse `path:line:column-end_line` (or `path:line:column`).
///
/// Splitting from the right keeps colons and hyphens that belong to the path,
/// which matters on Windows (`C:\src\Main.kt:12:5-14`).
fn parse_span(text: &str) -> Option<Span> {
    let text = text.trim();

    // A trailing `-N` is the end line. If it is not numeric, treat the whole
    // text as a single-line location so paths containing hyphens still work.
    let (location, end_line) = match text.rsplit_once('-') {
        Some((location, end)) => match end.trim().parse::<usize>() {
            Ok(end_line) => (location, Some(end_line)),
            Err(_) => (text, None),
        },
        None => (text, None),
    };

    let (path_and_line, column) = location.rsplit_once(':')?;
    let (path, line) = path_and_line.rsplit_once(':')?;
    let line = line.trim().parse::<usize>().ok()?;
    let column = column.trim().parse::<usize>().ok()?;

    Some(Span {
        path: path.trim().to_string(),
        line,
        column,
        end_line: end_line.unwrap_or(line),
    })
}

/// Spans in navigation order: the primary first, then related spans as given.
pub fn open_order(inspection: &Inspection) -> Vec<&Span> {
    let mut spans = Vec::with_capacity(1 + inspection.related.len());
    spans.push(&inspection.primary);
    spans.extend(inspection.related.iter().map(|(_, span)| span));
    spans
}

/// Distance from `line` to the span's `[line, end_line]` interval.
///
/// A line inside the span has distance zero. The subtraction is saturating so
/// an empty sentinel span (line zero) cannot underflow.
pub fn distance(span: &Span, line: usize) -> usize {
    if line < span.line {
        span.line - line
    } else {
        line.saturating_sub(span.end_line)
    }
}

/// Nearest span to `line`, with the primary winning equal distances.
pub fn nearest(inspection: &Inspection, line: usize) -> Option<&Span> {
    let mut best: Option<&Span> = None;
    let mut best_distance = usize::MAX;

    // `open_order` puts the primary first, and strict `<` keeps it on a tie.
    for span in open_order(inspection) {
        let candidate_distance = distance(span, line);
        if candidate_distance < best_distance {
            best = Some(span);
            best_distance = candidate_distance;
        }
    }

    best
}

/// Label of the related span matching `span`'s path and start line.
///
/// Columns and end lines are deliberately ignored: an inspection labels a
/// location, not one exact range within a line.
pub fn label_for<'a>(inspection: &'a Inspection, span: &Span) -> Option<&'a str> {
    inspection
        .related
        .iter()
        .find(|(_, related)| related.path == span.path && related.line == span.line)
        .map(|(label, _)| label.as_str())
}

/// One-line description for a status bar or popup.
pub fn summary(inspection: &Inspection) -> String {
    format!(
        "primary {}:{}, {} related location(s)",
        inspection.primary.path,
        inspection.primary.line,
        inspection.related.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(path: &str, line: usize, column: usize, end_line: usize) -> Span {
        Span {
            path: path.to_string(),
            line,
            column,
            end_line,
        }
    }

    #[test]
    fn parses_primary_and_related() {
        let inspection =
            parse("primary: Main.kt:12:5-14\nrelated: usage | Other.kt:30:2-31\n");

        assert_eq!(inspection.primary, span("Main.kt", 12, 5, 14));
        assert_eq!(
            inspection.related,
            vec![("usage".to_string(), span("Other.kt", 30, 2, 31))]
        );
    }

    #[test]
    fn empty_primary_when_missing() {
        let inspection = parse("related: usage | Other.kt:30:2-31");

        assert_eq!(inspection.primary, span("", 0, 0, 0));
        assert_eq!(inspection.related.len(), 1);
    }

    #[test]
    fn open_order_starts_with_primary() {
        let inspection = parse(
            "primary: A.kt:1:1-2\nrelated: one | B.kt:5:1-6\nrelated: two | C.kt:9:1-10",
        );
        let paths: Vec<&str> = open_order(&inspection)
            .iter()
            .map(|span| span.path.as_str())
            .collect();

        assert_eq!(paths, vec!["A.kt", "B.kt", "C.kt"]);
    }

    #[test]
    fn nearest_uses_interval_distance() {
        let inspection = parse(
            "primary: A.kt:10:1-12\nrelated: near | B.kt:20:1-22\nrelated: far | C.kt:100:1-101",
        );

        // Inside the primary span.
        assert_eq!(nearest(&inspection, 11).unwrap().path, "A.kt");
        // Closest to the first related span.
        assert_eq!(nearest(&inspection, 21).unwrap().path, "B.kt");
    }

    #[test]
    fn nearest_tie_prefers_primary() {
        // Line 13 is one past the primary and one before the related span.
        let inspection = parse("primary: A.kt:10:1-12\nrelated: tie | B.kt:14:1-16");

        assert_eq!(nearest(&inspection, 13).unwrap().path, "A.kt");
    }

    #[test]
    fn label_found_and_missing() {
        let inspection = parse("primary: A.kt:1:1-1\nrelated: usage | B.kt:5:2-6");
        let related = &inspection.related[0].1;

        assert_eq!(label_for(&inspection, related), Some("usage"));
        assert_eq!(label_for(&inspection, &inspection.primary), None);
    }

    #[test]
    fn summary_counts_related_locations() {
        let inspection = parse(
            "primary: Main.kt:12:5-14\nrelated: one | A.kt:1:1-2\nrelated: two | B.kt:2:1-3",
        );

        assert_eq!(
            summary(&inspection),
            "primary Main.kt:12, 2 related location(s)"
        );
    }

    #[test]
    fn distance_inside_span_is_zero() {
        let span = span("A.kt", 10, 1, 20);

        assert_eq!(distance(&span, 15), 0);
        assert_eq!(distance(&span, 9), 1);
        assert_eq!(distance(&span, 21), 1);
    }
}
