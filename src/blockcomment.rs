//! Block-comment toggling for editor selections.
//!
//! Android Studio's "Comment with Block Comment" action wraps the selected
//! code in the language's block delimiters - `/* ... */` for Java, Kotlin,
//! Gradle and C-family files, `<!-- ... -->` for XML and HTML - and removes
//! them again when the selection is already commented. This module is the pure
//! text model behind that action: it never touches the editor, the clipboard
//! or the file system.
//!
//! # Selection model
//!
//! Selections are **byte** ranges into the UTF-8 text, the same convention as
//! `String::replace_range`. Out-of-bounds offsets are clamped, a reversed range
//! is swapped, and an offset that lands inside a multi-byte character is moved
//! back to the previous character boundary, so no input can panic.
//!
//! An empty selection means "the current line": the line is trimmed of
//! horizontal whitespace and commented as a whole. On an empty line the pair
//! `/**/` is inserted and the caret ends between the delimiters.
//!
//! # Delimiter placement
//!
//! Delimiters are inserted exactly at the selection edges. A single space is
//! added between a delimiter and adjacent non-whitespace code, so `foo()`
//! becomes `/* foo() */` while a selection that already starts with a newline
//! becomes `/*\n...\n*/`. Uncommenting removes one such padding space when the
//! character behind it is non-whitespace, which lets comment-then-uncomment
//! round-trip for ordinary code selections.
//!
//! The returned selection covers the whole commented region after a comment
//! operation and the inner code after an uncomment operation, so the action
//! can be toggled repeatedly without reselecting.

use std::ops::Range;

/// Block-comment delimiters for one language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockSyntax {
    /// Opening delimiter, for example `/*`.
    pub open: &'static str,
    /// Closing delimiter, for example `*/`.
    pub close: &'static str,
}

impl BlockSyntax {
    /// `/* ... */`, used by Java, Kotlin, Gradle, C/C++, JavaScript and most
    /// other brace languages.
    pub const C_STYLE: Self = Self {
        open: "/*",
        close: "*/",
    };

    /// `<!-- ... -->`, used by XML, HTML and SVG.
    pub const XML: Self = Self {
        open: "<!--",
        close: "-->",
    };

    /// Delimiters for a file extension (with or without the leading dot,
    /// case-insensitive), or `None` when the language has no block comment.
    ///
    /// A full file name such as `build.gradle.kts` is accepted too; only the
    /// part after the last dot is used. Python, shell, YAML, JSON, properties
    /// and similar line-comment-only formats return `None`.
    pub fn for_extension(extension: &str) -> Option<Self> {
        let lowered = extension.trim().to_ascii_lowercase();
        let ext = lowered.rsplit('.').next().unwrap_or(lowered.as_str());
        match ext {
            "java" | "kt" | "kts" | "groovy" | "gradle" | "scala" | "c" | "h" | "cc" | "cpp"
            | "cxx" | "hpp" | "hh" | "hxx" | "m" | "mm" | "cs" | "js" | "mjs" | "cjs" | "jsx"
            | "ts" | "mts" | "cts" | "tsx" | "css" | "scss" | "less" | "php" | "go" | "rs"
            | "swift" | "dart" | "sol" | "zig" | "glsl" | "vert" | "frag" | "jsonc" | "proto"
            | "sql" => Some(Self::C_STYLE),
            "xml" | "html" | "htm" | "xhtml" | "svg" | "xsd" | "xsl" | "xslt" | "plist" => {
                Some(Self::XML)
            }
            _ => None,
        }
    }
}

/// What a toggle operation did to the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleAction {
    /// Delimiters were inserted around the selection.
    Commented,
    /// Delimiters around the selection were removed.
    Uncommented,
    /// Nothing changed: the syntax has no usable delimiter pair, or there was
    /// nothing to uncomment.
    Unchanged,
}

/// The rewritten text plus the selection to restore afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToggleResult {
    /// The complete new buffer text.
    pub text: String,
    /// Byte range to select in [`ToggleResult::text`].
    pub selection: Range<usize>,
    /// Whether delimiters were added, removed or left alone.
    pub action: ToggleAction,
}

/// Comment or uncomment `selection`, depending on its current state.
///
/// If the selection (or the code immediately around it) is already wrapped in
/// the block delimiters of `syntax`, they are removed; otherwise the selection
/// is wrapped in them.
pub fn toggle(text: &str, selection: Range<usize>, syntax: BlockSyntax) -> ToggleResult {
    let range = normalize(text, selection);
    match uncomment_at(text, &range, syntax) {
        Some(result) => result,
        None => comment_at(text, &range, syntax),
    }
}

/// Comment `selection` even when it is already commented.
///
/// This is the explicit "wrap" half of [`toggle`]; it never removes existing
/// delimiters.
pub fn comment(text: &str, selection: Range<usize>, syntax: BlockSyntax) -> ToggleResult {
    let range = normalize(text, selection);
    comment_at(text, &range, syntax)
}

/// Remove one layer of block delimiters around `selection`.
///
/// Returns [`ToggleAction::Unchanged`] when the selection is not wrapped.
pub fn uncomment(text: &str, selection: Range<usize>, syntax: BlockSyntax) -> ToggleResult {
    let range = normalize(text, selection);
    match uncomment_at(text, &range, syntax) {
        Some(result) => result,
        None => unchanged(text, range),
    }
}

/// Whether `selection` is already wrapped in `syntax`'s block delimiters.
pub fn is_commented(text: &str, selection: Range<usize>, syntax: BlockSyntax) -> bool {
    let range = normalize(text, selection);
    find_wrap(text, &range, syntax).is_some()
}

/// [`toggle`] with the delimiters chosen from a file extension.
///
/// Returns `None` for formats without a block comment, such as Python or
/// properties files.
pub fn toggle_for_extension(
    text: &str,
    selection: Range<usize>,
    extension: &str,
) -> Option<ToggleResult> {
    BlockSyntax::for_extension(extension).map(|syntax| toggle(text, selection, syntax))
}

/// A pair of delimiters located in the text, ready to be deleted.
///
/// `open` covers the opening delimiter (and one padding space when it is
/// removed), `close` covers the closing delimiter likewise, and `inner` is the
/// code between the two deletion spans.
struct Wrap {
    open: Range<usize>,
    close: Range<usize>,
    inner: Range<usize>,
}

fn unchanged(text: &str, range: Range<usize>) -> ToggleResult {
    ToggleResult {
        text: text.to_string(),
        selection: range,
        action: ToggleAction::Unchanged,
    }
}

fn normalize(text: &str, selection: Range<usize>) -> Range<usize> {
    let len = text.len();
    let mut start = floor_boundary(text, selection.start.min(len));
    let mut end = floor_boundary(text, selection.end.min(len));
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    if start == end && !text.is_empty() {
        return line_content_span(text, start);
    }
    start..end
}

/// Largest character boundary at or below `index`.
fn floor_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// The line around `at`, trimmed of spaces and tabs.
///
/// The line terminator (`\n`, `\r\n` or `\r`) is excluded. A line that is only
/// whitespace collapses to an empty range at the line start.
fn line_content_span(text: &str, at: usize) -> Range<usize> {
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |index| index + 1);
    let mut end = text[at..].find('\n').map_or(text.len(), |index| at + index);
    if end > start && text.as_bytes()[end - 1] == b'\r' {
        end -= 1;
    }
    let bytes = text.as_bytes();
    let mut first = start;
    let mut last = end;
    while first < last && (bytes[first] == b' ' || bytes[first] == b'\t') {
        first += 1;
    }
    while last > first && (bytes[last - 1] == b' ' || bytes[last - 1] == b'\t') {
        last -= 1;
    }
    if first == last {
        start..start
    } else {
        first..last
    }
}

fn comment_at(text: &str, range: &Range<usize>, syntax: BlockSyntax) -> ToggleResult {
    if syntax.open.is_empty() || syntax.close.is_empty() {
        return unchanged(text, range.clone());
    }
    let selected = &text[range.start..range.end];
    let pad_open = selected
        .chars()
        .next()
        .map_or(false, |ch| !ch.is_whitespace());
    let pad_close = selected
        .chars()
        .next_back()
        .map_or(false, |ch| !ch.is_whitespace());
    let mut out = String::with_capacity(text.len() + syntax.open.len() + syntax.close.len() + 2);
    out.push_str(&text[..range.start]);
    out.push_str(syntax.open);
    if pad_open {
        out.push(' ');
    }
    out.push_str(selected);
    if pad_close {
        out.push(' ');
    }
    out.push_str(syntax.close);
    out.push_str(&text[range.end..]);
    let added =
        syntax.open.len() + syntax.close.len() + usize::from(pad_open) + usize::from(pad_close);
    ToggleResult {
        text: out,
        selection: range.start..range.end + added,
        action: ToggleAction::Commented,
    }
}

fn uncomment_at(text: &str, range: &Range<usize>, syntax: BlockSyntax) -> Option<ToggleResult> {
    let wrap = find_wrap(text, range, syntax)?;
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..wrap.open.start]);
    out.push_str(&text[wrap.inner.start..wrap.inner.end]);
    out.push_str(&text[wrap.close.end..]);
    let selection = wrap.open.start..wrap.open.start + wrap.inner.len();
    Some(ToggleResult {
        text: out,
        selection,
        action: ToggleAction::Uncommented,
    })
}

/// Locate one layer of block delimiters around `range`.
///
/// The delimiters may sit inside the selection (surrounded by nothing but
/// whitespace) or immediately outside it, optionally separated from it by
/// horizontal whitespace.
fn find_wrap(text: &str, range: &Range<usize>, syntax: BlockSyntax) -> Option<Wrap> {
    if syntax.open.is_empty() || syntax.close.is_empty() {
        return None;
    }
    if let Some(wrap) = wrap_from_span(text, range.clone(), syntax) {
        return Some(wrap);
    }
    let mut before = range.start;
    while before > 0 && matches!(text.as_bytes()[before - 1], b' ' | b'\t') {
        before -= 1;
    }
    let mut after = range.end;
    while after < text.len() && matches!(text.as_bytes()[after], b' ' | b'\t') {
        after += 1;
    }
    if before >= syntax.open.len()
        && text.len() - after >= syntax.close.len()
        && text[..before].ends_with(syntax.open)
        && text[after..].starts_with(syntax.close)
    {
        return wrap_from_span(
            text,
            before - syntax.open.len()..after + syntax.close.len(),
            syntax,
        );
    }
    None
}

/// Extract delimiters from a candidate span, ignoring surrounding whitespace.
fn wrap_from_span(text: &str, span: Range<usize>, syntax: BlockSyntax) -> Option<Wrap> {
    let content = text.get(span.clone())?;
    let lead = content.len() - content.trim_start().len();
    let trail = content.len() - content.trim_end().len();
    let open_at = span.start + lead;
    let close_end = span.end - trail;
    if close_end < open_at || close_end - open_at < syntax.open.len() + syntax.close.len() {
        return None;
    }
    if !text[open_at..].starts_with(syntax.open) || !text[..close_end].ends_with(syntax.close) {
        return None;
    }
    let mut open_end = open_at + syntax.open.len();
    let mut close_at = close_end - syntax.close.len();
    let inner = &text[open_end..close_at];
    // Drop one padding space per side, but only when real code follows it.
    if inner.starts_with(' ')
        && inner[1..]
            .chars()
            .next()
            .map_or(false, |ch| !ch.is_whitespace())
    {
        open_end += 1;
    }
    if inner.ends_with(' ')
        && inner[..inner.len() - 1]
            .chars()
            .next_back()
            .map_or(false, |ch| !ch.is_whitespace())
    {
        close_at -= 1;
    }
    Some(Wrap {
        open: open_at..open_end,
        close: close_at..close_end,
        inner: open_end..close_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: BlockSyntax = BlockSyntax::C_STYLE;
    const XML: BlockSyntax = BlockSyntax::XML;

    #[test]
    fn extension_lookup_maps_languages() {
        assert_eq!(BlockSyntax::for_extension("java"), Some(C));
        assert_eq!(BlockSyntax::for_extension(".KT"), Some(C));
        assert_eq!(BlockSyntax::for_extension("xml"), Some(XML));
        assert_eq!(BlockSyntax::for_extension("build.gradle.kts"), Some(C));
        assert_eq!(BlockSyntax::for_extension("index.html"), Some(XML));
        assert_eq!(BlockSyntax::for_extension("py"), None);
        assert_eq!(BlockSyntax::for_extension("properties"), None);
        assert_eq!(BlockSyntax::for_extension(""), None);
    }

    #[test]
    fn comments_a_java_selection() {
        let result = toggle("int x = 1;", 0..10, C);
        assert_eq!(result.text, "/* int x = 1; */");
        assert_eq!(result.selection, 0..16);
        assert_eq!(result.action, ToggleAction::Commented);
    }

    #[test]
    fn toggling_twice_restores_the_text() {
        let text = "int x = 1;";
        let first = toggle(text, 0..10, C);
        let second = toggle(&first.text, first.selection.clone(), C);
        assert_eq!(second.text, text);
        assert_eq!(second.selection, 0..10);
        assert_eq!(second.action, ToggleAction::Uncommented);
    }

    #[test]
    fn comments_xml_with_markup_delimiters() {
        let result = toggle("<TextView />", 0..12, XML);
        assert_eq!(result.text, "<!-- <TextView /> -->");
        assert_eq!(result.selection, 0..21);
    }

    #[test]
    fn wraps_a_multiline_selection() {
        let result = toggle("first\nsecond", 0..12, C);
        assert_eq!(result.text, "/* first\nsecond */");
        assert_eq!(result.selection, 0..18);
    }

    #[test]
    fn no_padding_against_whitespace() {
        let result = toggle("\ncode\n", 0..6, C);
        assert_eq!(result.text, "/*\ncode\n*/");
        assert_eq!(result.selection, 0..10);
    }

    #[test]
    fn empty_selection_comments_the_current_line() {
        let result = toggle("val x = 1\nother", 3..3, C);
        assert_eq!(result.text, "/* val x = 1 */\nother");
        assert_eq!(result.selection, 0..15);
    }

    #[test]
    fn empty_selection_on_blank_line_inserts_pair() {
        let result = toggle("a\n\nb", 2..2, C);
        assert_eq!(result.text, "a\n/**/\nb");
        assert_eq!(result.selection, 2..6);
    }

    #[test]
    fn uncomments_when_selection_is_inside_the_delimiters() {
        let result = toggle("/* code */", 3..7, C);
        assert_eq!(result.text, "code");
        assert_eq!(result.selection, 0..4);
        assert_eq!(result.action, ToggleAction::Uncommented);
    }

    #[test]
    fn uncomments_when_selection_wraps_the_delimiters() {
        let result = toggle("/* code */", 0..10, C);
        assert_eq!(result.text, "code");
        assert_eq!(result.selection, 0..4);
    }

    #[test]
    fn is_commented_accepts_both_selection_shapes() {
        assert!(is_commented("/* code */", 3..7, C));
        assert!(is_commented("/* code */", 0..10, C));
        assert!(is_commented("<a/>", 0..4, XML) == false);
        assert!(!is_commented("code only", 0..4, C));
    }

    #[test]
    fn extension_toggle_dispatches_and_rejects_plain_text() {
        let result = toggle_for_extension("x = 1", 0..5, "java").unwrap();
        assert_eq!(result.text, "/* x = 1 */");
        assert!(toggle_for_extension("x", 0..1, "py").is_none());
    }

    #[test]
    fn out_of_bounds_selection_is_clamped() {
        let result = toggle("abc", 1..100, C);
        assert_eq!(result.text, "a/* bc */");
        assert_eq!(result.selection, 1..9);
    }

    #[test]
    fn reversed_selection_is_swapped() {
        assert_eq!(toggle("abc", 3..1, C), toggle("abc", 1..3, C));
    }

    #[test]
    fn selection_inside_a_multibyte_char_snaps_back() {
        // `é` occupies bytes 1..3; offset 2 is not a char boundary.
        let result = toggle("aé b", 2..4, C);
        assert_eq!(result.text, "a/* é */b");
        assert_eq!(result.selection, 1..9);
    }

    #[test]
    fn unicode_selection_keeps_byte_offsets() {
        let result = toggle("héllo", 0..6, C);
        assert_eq!(result.text, "/* héllo */");
        assert_eq!(result.selection, 0..12);
    }

    #[test]
    fn empty_delimiters_leave_text_alone() {
        let plain = BlockSyntax {
            open: "",
            close: "",
        };
        let result = toggle("abc", 0..3, plain);
        assert_eq!(result.action, ToggleAction::Unchanged);
        assert_eq!(result.text, "abc");
        assert_eq!(result.selection, 0..3);
    }

    #[test]
    fn uncomment_without_delimiters_is_unchanged() {
        let result = uncomment("plain code", 0..10, C);
        assert_eq!(result.action, ToggleAction::Unchanged);
        assert_eq!(result.text, "plain code");
        assert_eq!(result.selection, 0..10);
    }

    #[test]
    fn whitespace_padded_selection_round_trips() {
        let first = toggle("  code  ", 0..8, C);
        assert_eq!(first.text, "/*  code  */");
        let second = toggle(&first.text, first.selection.clone(), C);
        assert_eq!(second.text, "  code  ");
        assert_eq!(second.selection, 0..8);
    }

    #[test]
    fn crlf_text_keeps_its_line_breaks() {
        let result = toggle("a\r\nb", 0..4, C);
        assert_eq!(result.text, "/* a\r\nb */");
        assert_eq!(result.selection, 0..10);
    }

    #[test]
    fn nested_comment_loses_only_the_outer_layer() {
        let text = "/* outer /* inner */ */";
        assert_eq!(text.len(), 23);
        let result = toggle(text, 0..23, C);
        assert_eq!(result.text, "outer /* inner */");
        assert_eq!(result.selection, 0..17);
    }

    #[test]
    fn existing_delimiters_inside_are_wrapped_then_restored() {
        let first = toggle("/* a */ b", 0..9, C);
        assert_eq!(first.text, "/* /* a */ b */");
        let second = toggle(&first.text, first.selection.clone(), C);
        assert_eq!(second.text, "/* a */ b");
    }

    #[test]
    fn caret_toggle_round_trips() {
        let first = toggle("val x = 1", 3..3, C);
        assert_eq!(first.text, "/* val x = 1 */");
        let second = toggle(&first.text, first.selection.clone(), C);
        assert_eq!(second.text, "val x = 1");
    }

    #[test]
    fn empty_text_toggles_to_an_empty_pair() {
        let first = toggle("", 0..0, C);
        assert_eq!(first.text, "/**/");
        assert_eq!(first.selection, 0..4);
        let second = toggle(&first.text, first.selection.clone(), C);
        assert_eq!(second.text, "");
        assert_eq!(second.action, ToggleAction::Uncommented);
    }

    #[test]
    fn whitespace_only_line_gets_a_pair_at_line_start() {
        let result = toggle("  \n", 1..1, C);
        assert_eq!(result.text, "/**/  \n");
        assert_eq!(result.selection, 0..4);
    }

    #[test]
    fn huge_offsets_never_panic() {
        let result = toggle("int x = 1;", usize::MAX..usize::MAX, C);
        assert_eq!(result.text, "/* int x = 1; */");
        let result = toggle("int x = 1;", 5..usize::MAX, C);
        assert_eq!(result.text, "int x/* = 1; */");
    }

    #[test]
    fn explicit_comment_always_wraps() {
        let result = comment("/* x */", 0..7, C);
        assert_eq!(result.text, "/* /* x */ */");
        assert_eq!(result.action, ToggleAction::Commented);
    }

    #[test]
    fn malformed_ranges_and_texts_never_panic() {
        let samples = ["", " ", "/*", "*/", "/**/", "é", "\r\n", "/* é */", "<!-- -->"];
        let ranges = [
            0..0,
            0..1,
            1..0,
            usize::MAX..0,
            0..usize::MAX,
            usize::MAX..usize::MAX,
        ];
        for text in samples {
            for range in &ranges {
                for syntax in [C, XML] {
                    let result = toggle(text, range.clone(), syntax);
                    assert_eq!(result.text.is_char_boundary(result.selection.start), true);
                    assert!(result.text.is_char_boundary(result.selection.end));
                    assert!(result.selection.start <= result.selection.end);
                    assert!(result.selection.end <= result.text.len());
                    let _ = is_commented(text, range.clone(), syntax);
                    let _ = comment(text, range.clone(), syntax);
                    let _ = uncomment(text, range.clone(), syntax);
                }
            }
        }
    }
}
