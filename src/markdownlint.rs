//! Markdown inspection warnings for the Markdown plugin.
//!
//! `lint` reports style problems with 1-based line numbers so the editor can
//! jump straight to them. Fenced code blocks are tracked before any rule runs,
//! because code is full of long lines, tabs and hash-prefixed comments that
//! would otherwise drown the real findings. Everything here is `std`-only and
//! never panics: text is walked by characters, never sliced at byte offsets.

/// Longest line, in characters, allowed outside code fences.
const MAX_LINE: usize = 120;

/// One inspection rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    HeadingJump,
    TrailingSpace,
    TabIndent,
    LongLine,
    UnclosedFence,
    DuplicateHeading,
}

/// One finding, anchored at a 1-based `line`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub line: usize,
    pub rule: Rule,
    pub message: String,
}

/// Lint `text` and return every finding, ordered by line.
pub fn lint(text: &str) -> Vec<Issue> {
    let mut out = Vec::new();
    let mut fence: Option<Fence> = None;
    let mut prev_heading: Option<usize> = None;
    let mut seen_headings: Vec<String> = Vec::new();

    for (index, raw) in text.split('\n').enumerate() {
        let line_no = index + 1;
        // On CRLF input the CR belongs to the line break, not the content, so
        // trailing-space and length checks see exactly what the user typed.
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if let Some(open) = fence {
            if open.closes(line) {
                fence = None;
            }
            // Everything between the fences is code; fence lines included.
            continue;
        }
        if let Some(open) = Fence::opening(line, line_no) {
            fence = Some(open);
            continue;
        }

        if line.ends_with(' ') || line.ends_with('\t') {
            out.push(Issue {
                line: line_no,
                rule: Rule::TrailingSpace,
                message: "trailing whitespace".to_string(),
            });
        }

        // Only leading whitespace is indentation; a tab elsewhere is content.
        if line
            .chars()
            .take_while(|c| c.is_whitespace())
            .any(|c| c == '\t')
        {
            out.push(Issue {
                line: line_no,
                rule: Rule::TabIndent,
                message: "tab used for indentation".to_string(),
            });
        }

        // Count characters, not bytes: the limit is about visible width.
        let width = line.chars().count();
        if width > MAX_LINE {
            out.push(Issue {
                line: line_no,
                rule: Rule::LongLine,
                message: format!("line is {width} characters (limit {MAX_LINE})"),
            });
        }

        if let Some(level) = heading_level(line) {
            if let Some(prev) = prev_heading {
                if level > prev + 1 {
                    out.push(Issue {
                        line: line_no,
                        rule: Rule::HeadingJump,
                        message: format!("heading level jumps from {prev} to {level}"),
                    });
                }
            }
            prev_heading = Some(level);

            let title = heading_text(line, level);
            let key = title.to_lowercase();
            // An empty heading cannot be a meaningful duplicate.
            if !key.is_empty() {
                if seen_headings.contains(&key) {
                    out.push(Issue {
                        line: line_no,
                        rule: Rule::DuplicateHeading,
                        message: format!("duplicate heading \"{title}\""),
                    });
                } else {
                    seen_headings.push(key);
                }
            }
        }
    }

    // An unclosed fence is only known at the end, but belongs to its opening
    // line; a stable sort keeps the list in document order for the panel.
    if let Some(open) = fence {
        out.push(Issue {
            line: open.line,
            rule: Rule::UnclosedFence,
            message: "fenced code block is never closed".to_string(),
        });
    }
    out.sort_by_key(|issue| issue.line);
    out
}

/// Short stable name for `rule`, used to group findings in the UI.
pub fn rule_name(rule: Rule) -> &'static str {
    match rule {
        Rule::HeadingJump => "heading-jump",
        Rule::TrailingSpace => "trailing-space",
        Rule::TabIndent => "tab-indent",
        Rule::LongLine => "long-line",
        Rule::UnclosedFence => "unclosed-fence",
        Rule::DuplicateHeading => "duplicate-heading",
    }
}

/// An open fenced code block: its marker, the marker run length, and the
/// 1-based line where it started (kept for the unclosed-fence report).
#[derive(Debug, Clone, Copy)]
struct Fence {
    marker: char,
    len: usize,
    line: usize,
}

impl Fence {
    /// Opening fence: three or more backticks or tildes, plus an ignored info
    /// string such as ```` ```rust ````.
    fn opening(line: &str, line_no: usize) -> Option<Fence> {
        let trimmed = line.trim_start();
        let marker = trimmed.chars().next()?;
        if marker != '`' && marker != '~' {
            return None;
        }
        let len = trimmed.chars().take_while(|&c| c == marker).count();
        if len < 3 {
            return None;
        }
        Some(Fence {
            marker,
            len,
            line: line_no,
        })
    }

    /// Closing fence: at least as long as the opener and nothing but
    /// whitespace after it, so ```` ```rust ```` inside code does not close.
    fn closes(&self, line: &str) -> bool {
        let trimmed = line.trim_start();
        let len = trimmed
            .chars()
            .take_while(|&c| c == self.marker)
            .count();
        len >= self.len && trimmed.chars().skip(len).all(|c| c.is_whitespace())
    }
}

/// ATX heading level (1..=6), or `None` for ordinary text.
fn heading_level(line: &str) -> Option<usize> {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    match line.chars().nth(hashes) {
        // A heading needs a space (or nothing) after the hashes: `#tag` is
        // ordinary text and seven hashes are not a heading at all.
        None | Some(' ') | Some('\t') => Some(hashes),
        Some(_) => None,
    }
}

/// Heading text without the leading hashes and surrounding whitespace.
fn heading_text(line: &str, level: usize) -> String {
    line.chars().skip(level).collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(text: &str) -> Vec<(usize, Rule)> {
        lint(text).into_iter().map(|i| (i.line, i.rule)).collect()
    }

    #[test]
    fn clean_document_has_no_issues() {
        let doc = "# Title\n\nSome text.\n\n## Section\n\n```rust\n# not a heading\n```\n";
        assert!(lint(doc).is_empty());
        assert!(lint("").is_empty());
    }

    #[test]
    fn heading_jump_reported() {
        assert_eq!(rules("# one\n### three\n"), vec![(2, Rule::HeadingJump)]);
        // The first heading may start anywhere, and going back down is fine.
        assert!(lint("### three\n# one\n").is_empty());
        assert!(lint("## two\n").is_empty());
    }

    #[test]
    fn trailing_space_reported() {
        assert_eq!(rules("text \n"), vec![(1, Rule::TrailingSpace)]);
        assert_eq!(rules("text\t\n"), vec![(1, Rule::TrailingSpace)]);
        assert!(lint("text\n").is_empty());
    }

    #[test]
    fn tab_indent_reported() {
        assert_eq!(rules("\tindented\n"), vec![(1, Rule::TabIndent)]);
        // A tab inside the line is content, not indentation.
        assert!(lint("a\tb\n").is_empty());
    }

    #[test]
    fn long_line_reported() {
        let long = "x".repeat(MAX_LINE + 1);
        assert_eq!(rules(&long), vec![(1, Rule::LongLine)]);
        assert!(lint(&"x".repeat(MAX_LINE)).is_empty());
        // Width is counted in characters, so multibyte text is not punished.
        assert!(lint(&"é".repeat(MAX_LINE)).is_empty());
    }

    #[test]
    fn unclosed_fence_reported_at_opener() {
        assert_eq!(
            rules("text\n```rust\ncode\n"),
            vec![(2, Rule::UnclosedFence)]
        );
    }

    #[test]
    fn rules_suppressed_inside_fences() {
        let doc = "```\n# a\n### b   \n\tindented\n```\n";
        assert!(lint(doc).is_empty());
        let wide = format!("```\n{}\n```\n", "x".repeat(MAX_LINE + 1));
        assert!(lint(&wide).is_empty());
    }

    #[test]
    fn fence_needs_matching_marker() {
        // A shorter inner run is code, not a closer.
        assert!(lint("````\n```\nstill code\n````\n").is_empty());
        // A tilde fence is not closed by backticks.
        assert_eq!(
            rules("~~~\ntext\n```\n"),
            vec![(1, Rule::UnclosedFence)]
        );
    }

    #[test]
    fn duplicate_heading_reported_case_insensitive() {
        assert_eq!(
            rules("# Title\n## title\n"),
            vec![(2, Rule::DuplicateHeading)]
        );
        // Headings inside code do not count.
        assert!(lint("# Title\n```\n# title\n```\n").is_empty());
    }

    #[test]
    fn crlf_lines_lint_the_same() {
        assert_eq!(rules("ok\r\ntext \r\n"), vec![(2, Rule::TrailingSpace)]);
    }

    #[test]
    fn rule_names_are_stable() {
        assert_eq!(rule_name(Rule::HeadingJump), "heading-jump");
        assert_eq!(rule_name(Rule::TrailingSpace), "trailing-space");
        assert_eq!(rule_name(Rule::TabIndent), "tab-indent");
        assert_eq!(rule_name(Rule::LongLine), "long-line");
        assert_eq!(rule_name(Rule::UnclosedFence), "unclosed-fence");
        assert_eq!(rule_name(Rule::DuplicateHeading), "duplicate-heading");
    }
}
