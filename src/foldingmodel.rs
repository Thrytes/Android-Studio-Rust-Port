//! Code folding model for the editor.
//!
//! `regions` finds foldable spans in a document and returns them 1-based,
//! sorted by start line, and non-overlapping. When two candidates overlap the
//! outer one wins: a region that starts inside an already kept region is
//! dropped, so folding never hides a line twice. `visible_lines` turns a set of
//! collapsed regions into a per-line visibility mask, and `toggle` maintains
//! the collapsed set.
//!
//! The scanners are deliberately simple: braces inside `"..."`, `'...'`, `//`
//! and `/* ... */` are ignored, but multi-line/raw strings and nested block
//! comments are not modelled.

/// What kind of construct a fold region covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldKind {
    ImportBlock,
    BraceBlock,
    Comment,
    XmlTag,
}

/// One foldable span of whole lines, 1-based and inclusive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldRegion {
    pub start_line: usize,
    pub end_line: usize,
    pub kind: FoldKind,
}

/// All foldable regions in `text`, sorted by start line and non-overlapping.
///
/// `extension` selects language-specific rules (`java`/`kt`/`kts` for import
/// blocks, `xml` for tags); brace and comment regions apply to every language.
/// A leading dot is accepted, so `.java` and `java` mean the same.
pub fn regions(text: &str, extension: &str) -> Vec<FoldRegion> {
    let lines: Vec<&str> = text.lines().collect();
    let extension = extension.trim_start_matches('.').to_ascii_lowercase();
    let scan = scan(text);
    let mut candidates = Vec::new();
    if matches!(extension.as_str(), "java" | "kt" | "kts") {
        candidates.extend(import_regions(&lines));
    }
    candidates.extend(brace_regions(&lines, &scan.braces));
    candidates.extend(comment_regions(&lines, &scan.block_comments));
    if extension == "xml" {
        candidates.extend(xml_regions(text));
    }
    non_overlapping(candidates)
}

/// One visibility flag per line of `text`.
///
/// A collapsed region keeps its first line visible (the fold header) and hides
/// the lines after it, up to and including its last line.
pub fn visible_lines(text: &str, collapsed: &[FoldRegion]) -> Vec<bool> {
    let line_count = text.lines().count();
    let mut visible = vec![true; line_count];
    for region in collapsed {
        let first_hidden = region.start_line.saturating_add(1);
        for line in first_hidden..=region.end_line {
            if line <= line_count {
                visible[line - 1] = false;
            }
        }
    }
    visible
}

/// Add `region` to `collapsed`, or remove it when it is already there.
pub fn toggle(collapsed: &mut Vec<FoldRegion>, region: FoldRegion) {
    if let Some(index) = collapsed.iter().position(|existing| *existing == region) {
        collapsed.remove(index);
    } else {
        collapsed.push(region);
        // Keep the set ordered so callers can walk it alongside the document.
        collapsed.sort_by_key(|region| region.start_line);
    }
}

/// Braces and block comments found outside strings and line comments.
struct Scan {
    /// `(line, brace)` for every `{` or `}` in code.
    braces: Vec<(usize, char)>,
    /// Inclusive `(start, end)` line spans of `/* ... */` comments.
    block_comments: Vec<(usize, usize)>,
}

/// What the scanner is currently inside.
#[derive(Clone, Copy)]
enum Mode {
    Normal,
    LineComment,
    BlockComment,
    String(char),
}

/// One pass over `text` collecting braces and block comments.
///
/// A single state machine is enough because braces and comment spans need the
/// same string/comment awareness.
fn scan(text: &str) -> Scan {
    let mut result = Scan {
        braces: Vec::new(),
        block_comments: Vec::new(),
    };
    let mut mode = Mode::Normal;
    let mut line = 1;
    let mut block_start = 0;
    let mut escaped = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\n' {
            line += 1;
            match mode {
                // Java/Kotlin string literals do not span lines; recover from
                // an unterminated quote instead of ignoring the rest of file.
                Mode::String(_) => {
                    mode = Mode::Normal;
                    escaped = false;
                }
                Mode::LineComment => mode = Mode::Normal,
                _ => {}
            }
            continue;
        }
        match mode {
            Mode::Normal => match ch {
                '/' if chars.peek() == Some(&'/') => {
                    chars.next();
                    mode = Mode::LineComment;
                }
                '/' if chars.peek() == Some(&'*') => {
                    chars.next();
                    block_start = line;
                    mode = Mode::BlockComment;
                }
                '{' | '}' => result.braces.push((line, ch)),
                '"' | '\'' => {
                    mode = Mode::String(ch);
                    escaped = false;
                }
                _ => {}
            },
            Mode::LineComment => {}
            Mode::BlockComment => {
                if ch == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    result.block_comments.push((block_start, line));
                    mode = Mode::Normal;
                }
            }
            Mode::String(quote) => {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == quote {
                    mode = Mode::Normal;
                }
            }
        }
    }
    result
}

/// Blocks whose opening line ends with `{`, matched by brace counting.
fn brace_regions(lines: &[&str], braces: &[(usize, char)]) -> Vec<FoldRegion> {
    let mut stack = Vec::new();
    let mut regions = Vec::new();
    for &(line, brace) in braces {
        match brace {
            '{' => stack.push(line),
            '}' => {
                let Some(open_line) = stack.pop() else {
                    continue;
                };
                // A block that opens and closes on one line has nothing to fold.
                if line == open_line {
                    continue;
                }
                // Only lines that visually end with `{` are fold headers;
                // `let x = Foo {` style one-liners would confuse the outline.
                let opens_block = lines
                    .get(open_line - 1)
                    .is_some_and(|text| text.trim_end().ends_with('{'));
                if opens_block {
                    regions.push(FoldRegion {
                        start_line: open_line,
                        end_line: line,
                        kind: FoldKind::BraceBlock,
                    });
                }
            }
            _ => {}
        }
    }
    regions
}

/// Runs of adjacent `import` lines in Java/Kotlin sources.
fn import_regions(lines: &[&str]) -> Vec<FoldRegion> {
    let mut regions = Vec::new();
    let mut run_start = 0;
    for (index, line) in lines.iter().enumerate() {
        let line_no = index + 1;
        if is_import_line(line) {
            if run_start == 0 {
                run_start = line_no;
            }
        } else if run_start != 0 {
            push_run(
                &mut regions,
                run_start,
                line_no - 1,
                FoldKind::ImportBlock,
                2,
            );
            run_start = 0;
        }
    }
    if run_start != 0 {
        push_run(
            &mut regions,
            run_start,
            lines.len(),
            FoldKind::ImportBlock,
            2,
        );
    }
    regions
}

/// True for a real `import` statement, not an identifier that merely starts
/// with the same letters (`important`).
fn is_import_line(line: &str) -> bool {
    let trimmed = line.trim();
    match trimmed.strip_prefix("import") {
        Some(rest) => rest.is_empty() || rest.starts_with(|ch: char| ch.is_whitespace()),
        None => false,
    }
}

/// Multi-line `//` runs (3+ lines) and `/* ... */` spans.
fn comment_regions(lines: &[&str], block_comments: &[(usize, usize)]) -> Vec<FoldRegion> {
    let mut regions = Vec::new();
    let mut run_start = 0;
    for (index, line) in lines.iter().enumerate() {
        let line_no = index + 1;
        if line.trim_start().starts_with("//") {
            if run_start == 0 {
                run_start = line_no;
            }
        } else if run_start != 0 {
            // Two-line runs are too small to be worth folding.
            push_run(&mut regions, run_start, line_no - 1, FoldKind::Comment, 3);
            run_start = 0;
        }
    }
    if run_start != 0 {
        push_run(&mut regions, run_start, lines.len(), FoldKind::Comment, 3);
    }
    // The scanner already knows which `/*` openers are real comments, so a
    // `/*` inside a string cannot create a phantom region.
    for &(start_line, end_line) in block_comments {
        if end_line > start_line {
            regions.push(FoldRegion {
                start_line,
                end_line,
                kind: FoldKind::Comment,
            });
        }
    }
    regions
}

/// Record a run of lines when it spans at least `min_lines`.
fn push_run(
    regions: &mut Vec<FoldRegion>,
    start_line: usize,
    end_line: usize,
    kind: FoldKind,
    min_lines: usize,
) {
    if end_line + 1 - start_line >= min_lines {
        regions.push(FoldRegion {
            start_line,
            end_line,
            kind,
        });
    }
}

/// Opening tags paired with their matching closing tag.
///
/// Only well-formed nesting is modelled: a closing tag pairs with the
/// innermost open tag. Comments, CDATA, declarations and self-closing tags are
/// skipped so they cannot disturb the stack.
fn xml_regions(text: &str) -> Vec<FoldRegion> {
    let mut regions = Vec::new();
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut line = 1;
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if rest.starts_with("<!--") {
            index += skip_span(rest, "-->", &mut line);
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            index += skip_span(rest, "]]>", &mut line);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            index += skip_span(rest, ">", &mut line);
            continue;
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch != '<' {
            if ch == '\n' {
                line += 1;
            }
            index += ch.len_utf8();
            continue;
        }
        // A tag: everything up to the closing `>` belongs to it, even when
        // attributes wrap onto later lines.
        let Some(end) = rest.find('>') else {
            break;
        };
        let inner = &rest[1..end];
        let tag_line = line;
        line += rest[..=end].matches('\n').count();
        index += end + 1;
        let inner = inner.trim();
        if inner.is_empty() || inner.starts_with('!') || inner.starts_with('?') {
            continue;
        }
        if let Some(closing) = inner.strip_prefix('/') {
            let name = closing.trim();
            if let Some((open_name, open_line)) = stack.pop() {
                if open_name == name && tag_line > open_line {
                    regions.push(FoldRegion {
                        start_line: open_line,
                        end_line: tag_line,
                        kind: FoldKind::XmlTag,
                    });
                }
            }
        } else if !inner.ends_with('/') {
            // Self-closing tags open and close on the same line.
            let name = inner
                .split(|ch: char| ch.is_whitespace() || ch == '/')
                .next()
                .unwrap_or("");
            if !name.is_empty() {
                stack.push((name.to_string(), tag_line));
            }
        }
    }
    regions
}

/// Bytes to skip for `open ... close`, counting newlines into `line`.
fn skip_span(rest: &str, close: &str, line: &mut usize) -> usize {
    let end = rest
        .find(close)
        .map(|pos| pos + close.len())
        .unwrap_or(rest.len());
    *line += rest[..end].matches('\n').count();
    end
}

/// Sort by start line and drop any region that starts inside an already kept
/// region.
///
/// Regions are inclusive line ranges, so a region starting exactly on another
/// region's last line still overlaps and is dropped. Sorting longest-first for
/// a shared start line makes the outer region win.
fn non_overlapping(mut regions: Vec<FoldRegion>) -> Vec<FoldRegion> {
    regions.sort_by(|a, b| {
        a.start_line
            .cmp(&b.start_line)
            .then(b.end_line.cmp(&a.end_line))
            .then(kind_rank(a.kind).cmp(&kind_rank(b.kind)))
    });
    let mut kept = Vec::new();
    let mut last_end = 0;
    for region in regions {
        if region.start_line > last_end {
            last_end = region.end_line;
            kept.push(region);
        }
    }
    kept
}

/// Tie-breaker for candidates that share both start and end line.
fn kind_rank(kind: FoldKind) -> u8 {
    match kind {
        FoldKind::ImportBlock => 0,
        FoldKind::BraceBlock => 1,
        FoldKind::Comment => 2,
        FoldKind::XmlTag => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(start_line: usize, end_line: usize, kind: FoldKind) -> FoldRegion {
        FoldRegion {
            start_line,
            end_line,
            kind,
        }
    }

    #[test]
    fn brace_block_spans_to_its_closing_brace() {
        let text = "fn main() {\n    if x {\n        y();\n    }\n}\n";
        let found = regions(text, "rs");
        assert_eq!(found, vec![region(1, 5, FoldKind::BraceBlock)]);
    }

    #[test]
    fn braces_in_strings_and_comments_are_ignored() {
        let text = "fn main() {\n    let s = \"{\";\n    // }\n    /* } */\n}\n";
        let found = regions(text, "rs");
        assert_eq!(found, vec![region(1, 5, FoldKind::BraceBlock)]);

        // A brace inside a string must not fake an extra open block either.
        let text = "fn main() {\n    let s = \"{\";\n}\n";
        assert_eq!(
            regions(text, "rs"),
            vec![region(1, 3, FoldKind::BraceBlock)]
        );
    }

    #[test]
    fn import_block_groups_adjacent_imports() {
        let text = "package a;\n\nimport java.util.List;\nimport java.util.Map;\n\nclass A {}\n";
        let found = regions(text, "java");
        assert_eq!(found, vec![region(3, 4, FoldKind::ImportBlock)]);

        // The same lines in a language without import folding stay untouched.
        assert!(regions(text, "rs").is_empty());
    }

    #[test]
    fn comment_blocks_fold_only_when_they_span_lines() {
        let text = "int x; // trailing\n// a\n// b\n// c\nint y;\n/* start\n middle\n end */\n";
        let found = regions(text, "java");
        assert_eq!(
            found,
            vec![
                region(2, 4, FoldKind::Comment),
                region(6, 8, FoldKind::Comment),
            ]
        );

        // `//` runs of two lines and one-line block comments are not folded.
        assert!(regions("// a\n// b\nint x;\n", "java").is_empty());
        assert!(regions("/* one line */\n", "java").is_empty());
    }

    #[test]
    fn xml_tags_pair_at_the_same_nesting() {
        let text = "<root>\n  <child>\n    <leaf/>\n  </child>\n</root>\n";
        // `child` starts inside `root`, so the outer region wins.
        assert_eq!(regions(text, "xml"), vec![region(1, 5, FoldKind::XmlTag)]);

        // Sibling tags do not overlap and both stay.
        let text = "<a>\n</a>\n<b>\n</b>\n";
        assert_eq!(
            regions(text, "xml"),
            vec![
                region(1, 2, FoldKind::XmlTag),
                region(3, 4, FoldKind::XmlTag),
            ]
        );
    }

    #[test]
    fn regions_need_at_least_two_lines() {
        assert!(regions("fn main() {}\n", "rs").is_empty());
        assert!(regions("import a.b;\n", "java").is_empty());
        assert!(regions("// only one line\n", "java").is_empty());
        assert!(regions("/* one line */\n", "java").is_empty());
        assert!(regions("<a></a>\n", "xml").is_empty());
    }

    #[test]
    fn visible_lines_masks_the_folded_body() {
        let text = "fn main() {\n    a();\n    b();\n}\n";
        assert_eq!(visible_lines(text, &[]), vec![true, true, true, true]);

        let folded = [region(1, 4, FoldKind::BraceBlock)];
        // The header line stays visible; the body and closing brace hide.
        assert_eq!(
            visible_lines(text, &folded),
            vec![true, false, false, false]
        );
    }

    #[test]
    fn toggle_adds_then_removes_a_region() {
        let mut collapsed = Vec::new();
        let target = region(3, 6, FoldKind::Comment);
        toggle(&mut collapsed, target.clone());
        assert_eq!(collapsed, vec![target.clone()]);
        toggle(&mut collapsed, target);
        assert!(collapsed.is_empty());
    }

    #[test]
    fn overlapping_regions_keep_the_outer_one() {
        // The import run starts inside the class block, so it is dropped.
        let text = "class A {\nimport a.b;\nimport c.d;\n}\n";
        let found = regions(text, "java");
        assert_eq!(found, vec![region(1, 4, FoldKind::BraceBlock)]);
    }
}
