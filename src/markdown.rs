//! Block-level Markdown parsing for the editor preview.
//!
//! Only block structure is recognized: ATX headings, paragraphs, bullets,
//! quotes and fenced code. Inline markup stays in the text because the UI
//! renders it plainly. Everything here is `std`-only, so the module can also
//! be compiled and tested on its own with `rustc --test`.

/// What a block is; headings carry their level (1..=6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Heading(usize),
    Paragraph,
    Bullet,
    Quote,
    Code,
}

/// One parsed block: the kind plus the text with block markers removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    pub text: String,
}

/// Split `text` into block-level elements.
///
/// Blank lines only separate blocks, so they never produce output of their
/// own; empty input therefore yields an empty vector.
pub fn blocks(text: &str) -> Vec<Block> {
    let lines = source_lines(text);
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
        } else if let Some((marker, len)) = fence_start(line) {
            let (content, next) = code_block(&lines, i + 1, marker, len);
            out.push(Block {
                kind: BlockKind::Code,
                text: content,
            });
            i = next;
        } else if let Some(level) = heading_level(line) {
            out.push(Block {
                kind: BlockKind::Heading(level),
                text: heading_text(line, level),
            });
            i += 1;
        } else if let Some(content) = bullet_text(line) {
            out.push(Block {
                kind: BlockKind::Bullet,
                text: content,
            });
            i += 1;
        } else if let Some(content) = quote_text(line) {
            out.push(Block {
                kind: BlockKind::Quote,
                text: content,
            });
            i += 1;
        } else {
            let (content, next) = paragraph(&lines, i);
            out.push(Block {
                kind: BlockKind::Paragraph,
                text: content,
            });
            i = next;
        }
    }
    out
}

/// Split on `\n` and drop the `\r` of CRLF input, so Windows files parse the
/// same as Unix ones and code blocks do not keep stray carriage returns.
fn source_lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

/// Number of leading `#` when the line is an ATX heading.
fn heading_level(line: &str) -> Option<usize> {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    match line[hashes..].chars().next() {
        // ATX headings need a space (or nothing) after the hashes; `#tag`
        // is ordinary text.
        None | Some(' ') | Some('\t') => Some(hashes),
        Some(_) => None,
    }
}

/// Heading text without the leading hashes and surrounding whitespace.
fn heading_text(line: &str, level: usize) -> String {
    line[level..].trim().to_string()
}

/// Opening fence: three or more backticks or tildes, plus an ignored info
/// string such as ```` ```rust ````.
fn fence_start(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|&c| c == marker).count();
    if len >= 3 {
        Some((marker, len))
    } else {
        None
    }
}

/// Closing fence: at least as long as the opener and nothing else after it,
/// so a line like ```` ```rust ```` inside code does not end the block.
fn fence_end(line: &str, marker: char, min_len: usize) -> bool {
    let trimmed = line.trim_start();
    let len = trimmed.chars().take_while(|&c| c == marker).count();
    len >= min_len && trimmed[len..].trim().is_empty()
}

/// Collect inner lines verbatim (joined with `\n`) and return the index just
/// past the closing fence. An unclosed fence runs to the end of the input,
/// which is what editors usually show.
fn code_block(lines: &[&str], start: usize, marker: char, min_len: usize) -> (String, usize) {
    let mut inner = Vec::new();
    let mut i = start;
    while i < lines.len() {
        if fence_end(lines[i], marker, min_len) {
            return (inner.join("\n"), i + 1);
        }
        inner.push(lines[i]);
        i += 1;
    }
    (inner.join("\n"), i)
}

/// Bullet text for `-`, `*` or `+` followed by a space.
fn bullet_text(line: &str) -> Option<String> {
    let mut chars = line.chars();
    let marker = chars.next()?;
    if !matches!(marker, '-' | '*' | '+') {
        return None;
    }
    // The space is part of the marker; `-5` or `*ptr` stay plain text.
    let rest = chars.as_str().strip_prefix(' ')?;
    Some(rest.to_string())
}

/// Quote text with `>` and one optional following space removed.
fn quote_text(line: &str) -> Option<String> {
    let rest = line.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest).to_string())
}

/// Whether a line begins a new block, which ends a running paragraph.
fn starts_block(line: &str) -> bool {
    fence_start(line).is_some()
        || heading_level(line).is_some()
        || bullet_text(line).is_some()
        || quote_text(line).is_some()
}

/// Join consecutive plain lines into one paragraph with single spaces and
/// return the index of the line that ended it.
fn paragraph(lines: &[&str], start: usize) -> (String, usize) {
    let mut parts = Vec::new();
    let mut i = start;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() || starts_block(line) {
            break;
        }
        parts.push(line.trim());
        i += 1;
    }
    (parts.join(" "), i)
}

/// One inline link: its label and destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub label: String,
    pub target: String,
}

/// Inline links `[label](target)` in `text`, in source order.
///
/// The first `](` after a `[` closes the label, so simple documents parse
/// exactly; nested brackets and escapes stay inside the label text.
pub fn links(text: &str) -> Vec<Link> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find("](") else {
            break;
        };
        let label = &after[..close];
        let tail = &after[close + 2..];
        let Some(end) = tail.find(')') else {
            break;
        };
        let target = tail[..end].trim();
        if !label.is_empty() && !target.is_empty() {
            found.push(Link {
                label: label.to_string(),
                target: target.to_string(),
            });
        }
        rest = &tail[end + 1..];
    }
    found
}

/// Whether `target` points at a document instead of a URL or anchor.
pub fn is_local(target: &str) -> bool {
    let target = target.trim();
    !target.is_empty()
        && !target.starts_with('#')
        && !target.contains("://")
        && !target.starts_with("mailto:")
        && !target.starts_with("tel:")
}

/// Path of a local link target, resolved against the document's directory.
///
/// An `#anchor` or `?query` is dropped, separators are normalized and `.`/`..`
/// segments are collapsed. Absolute targets (leading `/` or a drive) are kept
/// as given. `None` for URLs, pure anchors and empty targets.
pub fn local_path(document: &str, target: &str) -> Option<String> {
    if !is_local(target) {
        return None;
    }
    let target = target.split(['#', '?']).next().unwrap_or("").trim();
    if target.is_empty() {
        return None;
    }
    let normalized = target.replace('\\', "/");
    let is_absolute =
        normalized.starts_with('/') || (normalized.len() >= 2 && normalized.as_bytes()[1] == b':');
    if is_absolute {
        return Some(normalized);
    }

    let document = document.replace('\\', "/");
    let directory = document.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut parts: Vec<&str> = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    for segment in normalized.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(blocks: &[Block]) -> Vec<BlockKind> {
        blocks.iter().map(|b| b.kind).collect()
    }

    #[test]
    fn empty_input_yields_no_blocks() {
        assert!(blocks("").is_empty());
        assert!(blocks("\n\n").is_empty());
    }

    #[test]
    fn mixed_document() {
        let doc = r#"# Title

First line
second line.

- one
* two
+ three

> quoted

```
# inside code
- inside code
```

## Sub
"#;
        let got = blocks(doc);
        assert_eq!(
            kinds(&got),
            vec![
                BlockKind::Heading(1),
                BlockKind::Paragraph,
                BlockKind::Bullet,
                BlockKind::Bullet,
                BlockKind::Bullet,
                BlockKind::Quote,
                BlockKind::Code,
                BlockKind::Heading(2),
            ]
        );
        assert_eq!(got[0].text, "Title");
        assert_eq!(got[1].text, "First line second line.");
        assert_eq!(got[2].text, "one");
        assert_eq!(got[4].text, "three");
        assert_eq!(got[5].text, "quoted");
        assert_eq!(got[6].text, "# inside code\n- inside code");
        assert_eq!(got[7].text, "Sub");
    }

    #[test]
    fn code_fence_keeps_lines_verbatim() {
        let doc = "```rust\n# not heading\n- not bullet\n  indented\n```\n";
        assert_eq!(
            blocks(doc),
            vec![Block {
                kind: BlockKind::Code,
                text: "# not heading\n- not bullet\n  indented".to_string(),
            }]
        );
    }

    #[test]
    fn tilde_fence_is_not_closed_by_backticks() {
        let got = blocks("~~~\n```\nstill code\n~~~\nafter\n");
        assert_eq!(got[0].kind, BlockKind::Code);
        assert_eq!(got[0].text, "```\nstill code");
        assert_eq!(
            got[1],
            Block {
                kind: BlockKind::Paragraph,
                text: "after".to_string(),
            }
        );
    }

    #[test]
    fn unclosed_fence_runs_to_the_end() {
        assert_eq!(
            blocks("```\ncode\nmore"),
            vec![Block {
                kind: BlockKind::Code,
                text: "code\nmore".to_string(),
            }]
        );
    }

    #[test]
    fn paragraph_lines_join_with_one_space() {
        let got = blocks("one\ntwo\n   three\n\nnext");
        assert_eq!(
            got[0],
            Block {
                kind: BlockKind::Paragraph,
                text: "one two three".to_string(),
            }
        );
        assert_eq!(
            got[1],
            Block {
                kind: BlockKind::Paragraph,
                text: "next".to_string(),
            }
        );
    }

    #[test]
    fn quote_and_bullet_strip_their_markers() {
        let got = blocks("> quote\n- bullet\n* star\n+ plus");
        assert_eq!(
            got[0],
            Block {
                kind: BlockKind::Quote,
                text: "quote".to_string(),
            }
        );
        assert_eq!(
            got[1],
            Block {
                kind: BlockKind::Bullet,
                text: "bullet".to_string(),
            }
        );
        assert_eq!(
            got[2],
            Block {
                kind: BlockKind::Bullet,
                text: "star".to_string(),
            }
        );
        assert_eq!(
            got[3],
            Block {
                kind: BlockKind::Bullet,
                text: "plus".to_string(),
            }
        );
    }

    #[test]
    fn heading_needs_one_to_six_hashes_and_a_space() {
        assert_eq!(blocks("####### deep")[0].kind, BlockKind::Paragraph);
        assert_eq!(blocks("#hashtag")[0].kind, BlockKind::Paragraph);
        assert_eq!(blocks("###### six")[0].kind, BlockKind::Heading(6));
        assert_eq!(blocks("# lone hash")[0].text, "lone hash");
    }

    #[test]
    fn crlf_lines_lose_the_carriage_return() {
        let got = blocks("# Title\r\n\r\ntext\r\n");
        assert_eq!(
            got[0],
            Block {
                kind: BlockKind::Heading(1),
                text: "Title".to_string(),
            }
        );
        assert_eq!(
            got[1],
            Block {
                kind: BlockKind::Paragraph,
                text: "text".to_string(),
            }
        );
    }

    #[test]
    fn finds_inline_links_in_order() {
        let found = links("See [guide](docs/guide.md) and [site](https://example.com).");
        assert_eq!(found.len(), 2);
        assert_eq!(
            found[0],
            Link {
                label: "guide".to_string(),
                target: "docs/guide.md".to_string(),
            }
        );
        assert_eq!(found[1].target, "https://example.com");
        assert!(links("no links here").is_empty());
    }

    #[test]
    fn local_path_resolves_against_the_document() {
        assert_eq!(
            local_path("app/README.md", "docs/guide.md").as_deref(),
            Some("app/docs/guide.md")
        );
        assert_eq!(
            local_path("README.md", "./src/../docs/a.md").as_deref(),
            Some("docs/a.md")
        );
        assert_eq!(
            local_path("app/README.md", "other.md#part").as_deref(),
            Some("app/other.md")
        );
        // Windows separators normalize before resolution.
        assert_eq!(
            local_path("app\\README.md", "docs\\guide.md").as_deref(),
            Some("app/docs/guide.md")
        );
        assert_eq!(
            local_path("app/README.md", "/abs/x.md").as_deref(),
            Some("/abs/x.md")
        );
        assert_eq!(local_path("app/README.md", "https://example.com"), None);
        assert_eq!(local_path("app/README.md", "#section"), None);
    }

    #[test]
    fn external_and_anchor_targets_are_not_local() {
        assert!(is_local("docs/a.md"));
        assert!(!is_local("https://example.com"));
        assert!(!is_local("#anchor"));
        assert!(!is_local("mailto:a@b.c"));
        assert!(!is_local(""));
    }
}
