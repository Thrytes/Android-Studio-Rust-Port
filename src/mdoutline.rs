//! Outline extraction for Markdown documents.
//!
//! Only ATX headings outside fenced code blocks are reported. The scan is
//! line based and forgiving, so it stays useful while a document is being
//! typed. Everything here is `std`-only, so the module can be compiled and
//! tested on its own with `rustc --test`.

/// One heading in the document outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// Number of leading `#` characters, 1..=6.
    pub level: usize,
    /// Heading text with the marker and any closing `#` sequence removed.
    pub text: String,
    /// 1-based line where the heading starts.
    pub line: usize,
    /// Anchor-friendly form of `text`, used for links and the outline tree.
    pub slug: String,
}

/// Collect ATX headings in document order.
///
/// Lines inside fenced code blocks (```` ``` ```` or `~~~`) are skipped, so a
/// comment in a code sample is never mistaken for a heading. Setext-style
/// underlines (`---`, `===`) are not headings and are ignored.
pub fn headings(text: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut fence: Option<Fence> = None;

    for (index, raw) in text.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let line_no = index + 1;

        // A fence only ends on a matching marker, so `#` lines between the
        // opening and closing fences are plain code.
        if let Some(open) = fence {
            if open.closes(line) {
                fence = None;
            }
            continue;
        }

        if let Some(open) = Fence::opens(line) {
            fence = Some(open);
            continue;
        }

        if let Some((level, heading_text)) = atx(line) {
            let slug = slug(&heading_text);
            out.push(Heading {
                level,
                text: heading_text,
                line: line_no,
                slug,
            });
        }
    }

    out
}

/// Anchor-friendly form of heading text.
///
/// Lowercased, spaces become `-`, and only alphanumerics and `-` survive;
/// runs of `-` collapse to one so `Hello -- World` and `Hello World` agree.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        let kept = if c == ' ' {
            Some('-')
        } else if c.is_alphanumeric() || c == '-' {
            Some(c)
        } else {
            None
        };
        if let Some(c) = kept {
            // Collapsing happens here so input dashes and converted spaces
            // share the same rule.
            if c == '-' && out.ends_with('-') {
                continue;
            }
            out.push(c);
        }
    }
    out
}

/// An open code fence: its marker and how many of them opened it.
#[derive(Clone, Copy)]
struct Fence {
    marker: char,
    length: usize,
}

impl Fence {
    /// Recognize an opening fence line, if any.
    fn opens(line: &str) -> Option<Self> {
        let trimmed = line.trim_start_matches(' ');
        // Fences may be indented by at most three spaces, like headings.
        if line.len() - trimmed.len() > 3 {
            return None;
        }
        let marker = trimmed.chars().next()?;
        if marker != '`' && marker != '~' {
            return None;
        }
        let length = trimmed.chars().take_while(|&c| c == marker).count();
        if length < 3 {
            return None;
        }
        // A backtick fence cannot hide a backtick in its info string; treating
        // such a line as code would swallow real headings, so leave it alone.
        if marker == '`' && trimmed[length..].contains('`') {
            return None;
        }
        Some(Fence { marker, length })
    }

    /// A closing fence is only the marker, repeated at least as often as the
    /// opener; longer fences stay open through shorter ones.
    fn closes(self, line: &str) -> bool {
        let trimmed = line.trim();
        trimmed.chars().take_while(|&c| c == self.marker).count() >= self.length
            && trimmed.chars().all(|c| c == self.marker)
    }
}

/// Parse an ATX heading line: up to three spaces, 1..=6 `#`, then a space,
/// tab or end of line.
fn atx(line: &str) -> Option<(usize, String)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let level = rest.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let after = &rest[level..];
    // `#hashtag` is not a heading; the marker needs a separator.
    if !after.is_empty() && !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    Some((level, clean_text(after)))
}

/// Heading text without surrounding whitespace or a closing `#` sequence.
fn clean_text(rest: &str) -> String {
    let trimmed = rest.trim();
    match closing_hashes(trimmed) {
        Some(start) => trimmed[..start].trim_end().to_string(),
        None => trimmed.to_string(),
    }
}

/// Byte offset where a trailing closing `#` run starts, when it is one.
///
/// A run counts as a closing marker only when it is separated from the text
/// by whitespace (CommonMark), so `C#` keeps its sharp.
fn closing_hashes(text: &str) -> Option<usize> {
    if !text.ends_with('#') {
        return None;
    }
    let start = text.trim_end_matches('#').len();
    if start == 0 {
        return Some(0);
    }
    let before = text[..start].chars().next_back()?;
    if before == ' ' || before == '\t' {
        Some(start)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_has_no_headings_or_slug() {
        assert!(headings("").is_empty());
        assert_eq!(slug(""), "");
    }

    #[test]
    fn finds_multiple_levels_in_order() {
        let doc = "# Title\n\nsome text\n\n## Section\n\n### Deep\n";
        let found = headings(doc);
        let summary: Vec<(usize, &str, usize)> = found
            .iter()
            .map(|h| (h.level, h.text.as_str(), h.line))
            .collect();
        assert_eq!(
            summary,
            vec![(1, "Title", 1), (2, "Section", 5), (3, "Deep", 7)]
        );
    }

    #[test]
    fn ignores_hashes_inside_fences() {
        let doc = "# Real\n```md\n# not a heading\n```\n~~~\n## also not\n~~~\n## After\n";
        let found = headings(doc);
        let texts: Vec<&str> = found.iter().map(|h| h.text.as_str()).collect();
        assert_eq!(texts, vec!["Real", "After"]);
    }

    #[test]
    fn ignores_setext_underlines_and_non_headings() {
        let doc = "Title\n===\n\nSub\n---\n\n#hashtag\n\n####### seven\n";
        assert!(headings(doc).is_empty());
    }

    #[test]
    fn strips_only_a_real_closing_hash_sequence() {
        let found = headings("## Closed ##\n# C#\n");
        let texts: Vec<&str> = found.iter().map(|h| h.text.as_str()).collect();
        assert_eq!(texts, vec!["Closed", "C#"]);
    }

    #[test]
    fn slug_drops_punctuation_and_collapses_dashes() {
        assert_eq!(slug("Hello, World!"), "hello-world");
        assert_eq!(slug("Hello -- World"), "hello-world");
        assert_eq!(slug("API: v2.0 (beta)"), "api-v20-beta");
        assert_eq!(slug("--already--dashed--"), "-already-dashed-");
    }

    #[test]
    fn heading_slug_matches_slug_function() {
        let found = headings("# Hello, World!\n");
        assert_eq!(found[0].slug, "hello-world");
    }
}
