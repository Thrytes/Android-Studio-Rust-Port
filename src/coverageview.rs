//! Line-level coverage marks for the editor gutter, fed by JaCoCo XML.
//!
//! The Coverage tool window shows totals per class; the editor needs the
//! per-line answer instead: for one file, which lines ran and which were
//! missed. JaCoCo reports line rows inside a source file, and a report can come
//! from a different revision than the buffer on screen, so callers can check
//! [`stale_revision`] before trusting the line numbers.
//!
//! All line numbers are 1-based, matching both JaCoCo's `nr` attribute and the
//! editor.

/// One instrumented line from a JaCoCo report.
///
/// `hits` is covered instructions plus covered branches, so zero means the line
/// was instrumented but never executed. Lines with no counters at all are not
/// instrumented and never appear here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineCoverage {
    pub path: String,
    pub line: usize,
    pub hits: u64,
}

/// Parse JaCoCo XML into per-line coverage.
///
/// `<package name="com/app">` and `<sourcefile name="Foo.kt">` are joined into
/// `com/app/Foo.kt`. A line is covered when `ci + cb > 0` (hits are that sum)
/// and missed when only `mi + mb > 0`; rows with every counter at zero are not
/// instrumented and are dropped. Attribute order and quote style do not matter,
/// and malformed or truncated input is consumed as far as possible instead of
/// being rejected, because a report may still be written by a running build.
pub fn parse_jacoco_line_hits(xml: &str) -> Vec<LineCoverage> {
    let mut lines = Vec::new();
    let mut stack: Vec<Frame<'_>> = Vec::new();
    let mut pos = 0;

    while pos < xml.len() {
        let Some(offset) = xml[pos..].find('<') else {
            break;
        };
        pos += offset;
        let rest = &xml[pos..];

        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            pos += end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let Some(end) = find_doctype_end(rest) else { break };
            pos += end;
            continue;
        }

        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;

        if let Some(body) = raw
            .strip_prefix("</")
            .and_then(|body| body.strip_suffix('>'))
        {
            close_tag(&mut stack, tag_name(body));
            continue;
        }

        let Some(body) = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
        else {
            continue;
        };
        let self_closing = body.trim_end().ends_with('/');
        let content = if self_closing {
            body.trim_end().strip_suffix('/').unwrap_or(body)
        } else {
            body
        };
        let name = tag_name(content);
        if name.is_empty() {
            continue;
        }

        match name {
            "package" | "sourcefile" => {
                let value = attr_value(content, "name").unwrap_or("").to_string();
                if !self_closing {
                    stack.push(Frame { name, value });
                }
            }
            "line" => {
                // A line row only means something inside a source file; a row
                // in some other context has no path to attach to.
                let Some(file) = stack.iter().rev().find(|frame| frame.name == "sourcefile")
                else {
                    continue;
                };
                let Some(nr) = attr_value(content, "nr")
                    .and_then(|value| value.trim().parse::<usize>().ok())
                else {
                    continue;
                };
                // Line numbers are 1-based; nr="0" is malformed.
                if nr == 0 {
                    continue;
                }

                let covered = count_attr(content, "ci").saturating_add(count_attr(content, "cb"));
                let missed = count_attr(content, "mi").saturating_add(count_attr(content, "mb"));
                let hits = if covered > 0 {
                    covered
                } else if missed > 0 {
                    0
                } else {
                    // Neither instructions nor branches: not instrumented.
                    continue;
                };

                let package = stack
                    .iter()
                    .rev()
                    .find(|frame| frame.name == "package")
                    .map(|frame| frame.value.as_str())
                    .unwrap_or("");
                lines.push(LineCoverage {
                    path: join_path(package, &file.value),
                    line: nr,
                    hits,
                });
            }
            _ => {}
        }
    }

    lines
}

/// Lines that executed at least once.
pub fn covered(lines: &[LineCoverage]) -> Vec<&LineCoverage> {
    lines.iter().filter(|line| line.hits > 0).collect()
}

/// Instrumented lines that never executed.
pub fn missed(lines: &[LineCoverage]) -> Vec<&LineCoverage> {
    lines.iter().filter(|line| line.hits == 0).collect()
}

/// Lines belonging to the source file named by `path`.
///
/// JaCoCo records a package-relative path (`com/app/Foo.kt`) while the editor
/// has a project path (`C:\proj\app\src\main\java\com\app\Foo.kt`), so a
/// relative path is accepted as a suffix of an absolute one. Separators are
/// normalised and the comparison is case-insensitive, as on Windows.
pub fn for_source<'a>(lines: &'a [LineCoverage], path: &str) -> Vec<&'a LineCoverage> {
    lines
        .iter()
        .filter(|line| same_source(&line.path, path))
        .collect()
}

/// One gutter mark per source line: `+` covered, `-` missed, ` ` untouched.
///
/// The result always has exactly `source_lines` entries. Rows past the end of
/// the source belong to another revision and are ignored here; use
/// [`stale_revision`] to detect them. When duplicate rows exist for one line,
/// a covered row wins over a missed one. `path` matches like [`for_source`].
pub fn marks(lines: &[LineCoverage], path: &str, source_lines: usize) -> Vec<String> {
    let mut marks = vec![" ".to_string(); source_lines];

    for line in lines.iter().filter(|line| same_source(&line.path, path)) {
        if line.line == 0 || line.line > source_lines {
            continue;
        }
        let mark = &mut marks[line.line - 1];
        if line.hits > 0 {
            *mark = "+".to_string();
        } else if mark.as_str() != "+" {
            *mark = "-".to_string();
        }
    }

    marks
}

/// Fraction of instrumented lines that were covered, in `0.0..=1.0`.
///
/// An empty report returns exactly `0.0` rather than NaN.
pub fn ratio(lines: &[LineCoverage]) -> f32 {
    if lines.is_empty() {
        return 0.0;
    }
    let covered = lines.iter().filter(|line| line.hits > 0).count();
    covered as f32 / lines.len() as f32
}

/// Human-readable one-line total, e.g. `42 lines: 30 covered (71%), 12 missed`.
///
/// The percentage is rounded to the nearest whole number.
pub fn summary(lines: &[LineCoverage]) -> String {
    let total = lines.len();
    let covered = lines.iter().filter(|line| line.hits > 0).count();
    let missed = total - covered;
    let percent = (ratio(lines) * 100.0).round() as u32;
    format!("{total} lines: {covered} covered ({percent}%), {missed} missed")
}

/// Whether the report mentions a line past the end of the current source.
///
/// That means the report was produced from another revision, so its line
/// numbers should not be painted onto this buffer.
pub fn stale_revision(lines: &[LineCoverage], source_lines: usize) -> bool {
    lines.iter().any(|line| line.line > source_lines)
}

/// Whether the report for one file mentions a line past the current source.
///
/// Scoped to the file: another source file from a longer revision must not
/// mark this buffer stale.
pub fn stale_revision_for(lines: &[LineCoverage], path: &str, source_lines: usize) -> bool {
    for_source(lines, path)
        .iter()
        .any(|line| line.line > source_lines)
}

/// Gutter marks for one file plus whether its report is from another revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMarks {
    /// One mark per source line: `+`, `-` or ` `.
    pub marks: Vec<String>,
    /// True when the report has lines past the end of this source.
    pub stale: bool,
}

/// Marks for one source file, with the revision check scoped to it.
pub fn file_marks(lines: &[LineCoverage], path: &str, source_lines: usize) -> FileMarks {
    FileMarks {
        marks: marks(lines, path, source_lines),
        stale: stale_revision_for(lines, path, source_lines),
    }
}

/// Compare two source paths: separators normalised, case-insensitive, with a
/// relative path allowed as a suffix of an absolute one.
fn same_source(a: &str, b: &str) -> bool {
    fn normalize(path: &str) -> String {
        path.replace('\\', "/")
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_ascii_lowercase()
    }
    let a = normalize(a);
    let b = normalize(b);
    !a.is_empty()
        && !b.is_empty()
        && (a == b || a.ends_with(&format!("/{b}")) || b.ends_with(&format!("/{a}")))
}


/// Joining a package and a file name without producing `//` or a leading `/`.
fn join_path(package: &str, file: &str) -> String {
    let package = package.trim_matches('/');
    if package.is_empty() {
        file.to_string()
    } else {
        format!("{package}/{file}")
    }
}

struct Frame<'a> {
    name: &'a str,
    value: String,
}

/// Pop the matching element and anything left open inside it.
///
/// Mismatched closing tags are ignored, while a truncated document drops stale
/// inner frames so a later line cannot attach to a file that already ended.
fn close_tag(stack: &mut Vec<Frame<'_>>, name: &str) {
    if let Some(index) = stack.iter().rposition(|frame| frame.name == name) {
        stack.truncate(index);
    }
}

/// Element name at the start of a tag body.
fn tag_name(body: &str) -> &str {
    let body = body.trim_start();
    let end = body
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Value of `wanted`, ignoring attribute order and quote style.
fn attr_value<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = tag.trim_start();
    // Skip the element name; it is not an attribute.
    let name_end = rest
        .find(|c: char| c.is_whitespace())
        .unwrap_or(rest.len());
    rest = &rest[name_end..];

    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }

        let eq = rest.find('=')?;
        let name = rest[..eq].trim();
        rest = rest[eq + 1..].trim_start();

        let value;
        match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let after = &rest[quote.len_utf8()..];
                let end = after.find(quote)?;
                value = &after[..end];
                rest = &after[end + quote.len_utf8()..];
            }
            Some(_) => {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                value = &rest[..end];
                rest = &rest[end..];
            }
            None => return None,
        }

        if name == wanted {
            return Some(value);
        }
    }
}

/// Numeric attribute, with missing or invalid values counting as zero.
fn count_attr(tag: &str, name: &str) -> u64 {
    attr_value(tag, name)
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(0)
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attributes.
fn find_tag_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;

    for (index, &byte) in bytes.iter().enumerate().skip(1) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// Find the end of `<!...>`, allowing a DOCTYPE internal subset to contain `>`.
fn find_doctype_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;
    let mut brackets = 0usize;

    for (index, &byte) in bytes.iter().enumerate().skip(2) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                b'>' if brackets == 0 => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!DOCTYPE report PUBLIC "-//JACOCO//DTD Report 1.1//EN" "report.dtd">
<report name="demo">
  <package name="com/app">
    <sourcefile name="Foo.kt">
      <line nr="3" mi="0" ci="4" mb="0" cb="0"/>
      <line nr="4" mi="2" ci="0" mb="0" cb="0"/>
      <line nr="5" mi="1" ci="2" mb="1" cb="1"/>
      <line nr="6" mi="0" ci="0" mb="0" cb="0"/>
    </sourcefile>
    <sourcefile name="Bar.kt">
      <line nr="1" mi="1" ci="0" mb="0" cb="0"/>
    </sourcefile>
  </package>
  <package name="com/other">
    <sourcefile name="Baz.kt">
      <line nr="2" mi="1" ci="1" mb="0" cb="0"/>
    </sourcefile>
  </package>
</report>"#;

    fn close_enough(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn parses_covered_and_missed_lines() {
        let lines = parse_jacoco_line_hits(SAMPLE);

        assert_eq!(lines.len(), 5);
        assert_eq!(
            lines[0],
            LineCoverage {
                path: "com/app/Foo.kt".to_string(),
                line: 3,
                hits: 4,
            }
        );
        // No covered instructions: the line is instrumented but missed.
        assert_eq!(
            lines[1],
            LineCoverage {
                path: "com/app/Foo.kt".to_string(),
                line: 4,
                hits: 0,
            }
        );
        // Covered instructions win over missed ones on the same line.
        assert_eq!(
            lines[2],
            LineCoverage {
                path: "com/app/Foo.kt".to_string(),
                line: 5,
                hits: 3,
            }
        );
        // Every counter at zero means the line was never instrumented.
        assert!(!lines.iter().any(|line| line.line == 6));
    }

    #[test]
    fn joins_package_and_source_file() {
        let xml = r#"<report>
            <package name="com/app">
                <sourcefile name="Foo.kt">
                    <line nr="1" mi="0" ci="1" mb="0" cb="0"/>
                </sourcefile>
            </package>
            <package name='com/app/'>
                <sourcefile name='Trailing.kt'>
                    <line nr='2' mi='0' ci='2' mb='0' cb='0'/>
                </sourcefile>
            </package>
            <sourcefile name="NoPackage.kt">
                <line nr="3" mi="1" ci="0" mb="0" cb="0"/>
            </sourcefile>
        </report>"#;

        let lines = parse_jacoco_line_hits(xml);

        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].path, "com/app/Foo.kt");
        // A trailing slash on the package must not produce `com/app//`.
        assert_eq!(lines[1].path, "com/app/Trailing.kt");
        assert_eq!(lines[2].path, "NoPackage.kt");
    }

    #[test]
    fn filters_covered_and_missed() {
        let lines = parse_jacoco_line_hits(SAMPLE);

        let hit = covered(&lines);
        let miss = missed(&lines);

        assert_eq!(hit.len(), 3);
        assert_eq!(miss.len(), 2);
        assert!(hit.iter().all(|line| line.hits > 0));
        assert!(miss.iter().all(|line| line.hits == 0));
        assert!(miss.iter().any(|line| line.path == "com/app/Bar.kt"));
    }

    #[test]
    fn marks_one_symbol_per_source_line() {
        let lines = parse_jacoco_line_hits(SAMPLE);

        let gutter = marks(&lines, "com/app/Foo.kt", 6);
        assert_eq!(gutter.len(), 6);
        assert_eq!(gutter[0], " ");
        assert_eq!(gutter[1], " ");
        assert_eq!(gutter[2], "+"); // line 3
        assert_eq!(gutter[3], "-"); // line 4
        assert_eq!(gutter[4], "+"); // line 5
        assert_eq!(gutter[5], " "); // line 6 was not instrumented

        // Rows past the source are dropped, never indexed out of bounds.
        let short = marks(&lines, "com/app/Foo.kt", 3);
        assert_eq!(short.len(), 3);
        assert_eq!(short[2], "+");

        // Unknown files still get one blank mark per line.
        assert_eq!(marks(&lines, "missing.kt", 2), vec![" ", " "]);    }

    #[test]
    fn ratio_is_covered_over_total() {
        let lines = parse_jacoco_line_hits(SAMPLE);

        assert!(close_enough(ratio(&lines), 0.6));
        assert_eq!(ratio(&[]), 0.0);

        let all_hit = [LineCoverage {
            path: "A.kt".to_string(),
            line: 1,
            hits: 2,
        }];
        assert_eq!(ratio(&all_hit), 1.0);
    }

    #[test]
    fn summary_counts_lines() {
        assert_eq!(
            summary(&parse_jacoco_line_hits(SAMPLE)),
            "5 lines: 3 covered (60%), 2 missed"
        );
        assert_eq!(summary(&[]), "0 lines: 0 covered (0%), 0 missed");
    }

    #[test]
    fn stale_revision_detects_lines_past_the_source() {
        let lines = parse_jacoco_line_hits(SAMPLE);

        // The highest instrumented line is 5.
        assert!(!stale_revision(&lines, 5));
        assert!(stale_revision(&lines, 4));
        assert!(!stale_revision(&[], 0));
    }

    #[test]
    fn source_paths_match_by_suffix_and_case() {
        let lines = parse_jacoco_line_hits(SAMPLE);

        assert_eq!(for_source(&lines, "com/app/Foo.kt").len(), 3);
        assert_eq!(
            for_source(&lines, r"C:\proj\app\src\main\java\com\app\Foo.kt").len(),
            3
        );
        assert_eq!(for_source(&lines, "COM/APP/FOO.KT").len(), 3);
        assert!(for_source(&lines, "Other.kt").is_empty());

        // The gutter works with the project path the editor actually has.
        let gutter = marks(&lines, r"C:\proj\app\src\main\java\com\app\Foo.kt", 6);
        assert_eq!(gutter[2], "+");
        assert_eq!(gutter[3], "-");
        assert_eq!(gutter[4], "+");
    }

    #[test]
    fn staleness_is_scoped_to_the_matched_file() {
        let lines = vec![
            LineCoverage {
                path: "com/app/Foo.kt".to_string(),
                line: 3,
                hits: 1,
            },
            LineCoverage {
                path: "com/app/Bar.kt".to_string(),
                line: 90,
                hits: 1,
            },
        ];
        // The whole report is stale because of Bar...
        assert!(stale_revision(&lines, 10));
        // ...but Foo is not: its highest line is 3.
        assert!(!stale_revision_for(&lines, "com/app/Foo.kt", 10));
        assert!(stale_revision_for(&lines, "com/app/Bar.kt", 10));
        assert!(!stale_revision_for(&lines, "missing.kt", 10));
    }

    #[test]
    fn file_marks_combines_gutter_and_revision() {
        let lines = parse_jacoco_line_hits(SAMPLE);

        let fresh = file_marks(&lines, "com/app/Foo.kt", 5);
        assert!(!fresh.stale);
        assert_eq!(fresh.marks.len(), 5);
        assert_eq!(fresh.marks[2], "+");

        let stale = file_marks(&lines, "com/app/Foo.kt", 4);
        assert!(stale.stale);
        assert_eq!(stale.marks.len(), 4);
    }

    #[test]
    fn empty_xml_has_no_lines() {
        assert!(parse_jacoco_line_hits("").is_empty());
        assert!(parse_jacoco_line_hits("<report name='empty'/>").is_empty());
        assert!(parse_jacoco_line_hits("not xml at all <").is_empty());
    }
}
