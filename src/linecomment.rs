//! Toggle line comments for editor selections (catalog RS-031).
//!
//! Android Studio's "Comment with Line Comment" action (`Ctrl+/`) prefixes
//! every selected line with the language's line-comment marker and removes it
//! again when the whole block is already commented. This module is the pure
//! text model behind that action: it never touches the editor, the clipboard
//! or the file system.
//!
//! # Text format
//!
//! The input is an arbitrary UTF-8 buffer. Lines end with `\n`, `\r\n` or a
//! lone `\r` (old Mac files); one buffer may mix all three. Line terminators
//! are treated as data: a toggle only edits line contents and never rewrites
//! a terminator, so a CRLF document stays CRLF and a file without a final
//! break keeps that property. The sequence after the last terminator counts
//! as a line too, even when empty, so a caret at the very end of `"a\n"` sits
//! on an empty line rather than on `a`.
//!
//! # Selection model
//!
//! Selections are **byte** ranges into the UTF-8 text, the same convention as
//! `String::replace_range`. Out-of-bounds offsets are clamped, a reversed
//! range is swapped, and an offset that lands inside a multi-byte character
//! is moved back to the previous character boundary, so no input can panic.
//!
//! Line comments apply to whole lines: the selection expands from the first
//! line it touches through the last line it touches. An end offset sitting
//! exactly at the start of a line does not select that line - the rule
//! Android Studio uses - unless the selection is empty.
//!
//! # Toggle semantics
//!
//! - If every non-blank line in the range already starts with the marker
//!   after its indentation, one marker is removed from each line.
//! - Otherwise a marker plus one space is inserted after the indentation of
//!   every non-blank line that does not have one yet. Already-commented lines
//!   are never double-commented.
//! - Whitespace-only lines are left untouched and ignored when deciding
//!   whether the block is commented.
//! - Removing a marker also removes one space directly after it, so `// x`
//!   round-trips to `x` while `//  x` keeps its second space.
//!
//! The returned selection covers the affected lines from the start of the
//! first to the end of the last (terminator included), adjusted for inserted
//! or removed markers, so the action can be toggled repeatedly.

use std::ops::Range;

/// Line-comment syntax for one language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineSyntax {
    /// Marker that starts a line comment, for example `//` or `#`.
    ///
    /// An empty marker is unusable: all operations report "unchanged" and
    /// [`is_commented`] returns `false`.
    pub marker: &'static str,
}

impl LineSyntax {
    /// `//`, used by Java, Kotlin, Gradle, C-family languages and most
    /// brace-and-semicolon languages.
    pub const C_STYLE: Self = Self { marker: "//" };

    /// `#`, used by shell, Python, YAML, TOML, properties and Ruby.
    pub const HASH: Self = Self { marker: "#" };

    /// `--`, used by SQL, Lua and Haskell.
    pub const DASH: Self = Self { marker: "--" };

    /// A syntax with an explicit marker.
    pub const fn new(marker: &'static str) -> Self {
        Self { marker }
    }

    /// Whether the marker can be used at all.
    pub fn is_usable(&self) -> bool {
        !self.marker.is_empty()
    }

    /// Syntax for a file extension (with or without the leading dot,
    /// case-insensitive), or `None` when the format has no line comment.
    ///
    /// A full file name such as `build.gradle.kts` is accepted too; only the
    /// part after the last dot is used, so `local.properties` resolves as
    /// `properties`. XML, HTML, JSON and Markdown return `None`: they either
    /// have no line comment or are handled by the block-comment model.
    pub fn for_extension(extension: &str) -> Option<Self> {
        let lowered = extension.trim().to_ascii_lowercase();
        let ext = lowered.rsplit('.').next().unwrap_or(lowered.as_str());
        match ext {
            "java" | "kt" | "kts" | "groovy" | "gradle" | "scala" | "c" | "h" | "cc" | "cpp"
            | "cxx" | "hpp" | "hh" | "hxx" | "m" | "mm" | "cs" | "js" | "mjs" | "cjs" | "jsx"
            | "ts" | "mts" | "cts" | "tsx" | "css" | "scss" | "less" | "php" | "go" | "rs"
            | "swift" | "dart" | "sol" | "zig" | "glsl" | "vert" | "frag" | "jsonc" | "proto" => {
                Some(Self::C_STYLE)
            }
            "py" | "pyw" | "sh" | "bash" | "zsh" | "fish" | "yaml" | "yml" | "toml" | "ini"
            | "cfg" | "conf" | "properties" | "rb" | "pl" | "pm" | "r" | "jl" | "ex" | "exs"
            | "tf" | "hcl" | "nix" | "dockerfile" | "makefile" | "mk" | "ps1" | "awk" => {
                Some(Self::HASH)
            }
            "sql" | "lua" | "hs" | "elm" | "ada" | "vhdl" => Some(Self::DASH),
            _ => None,
        }
    }
}

/// What a toggle operation did to the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleAction {
    /// Markers were inserted on one or more lines.
    Commented,
    /// Markers were removed from one or more lines.
    Uncommented,
    /// Nothing changed: no usable marker, or no non-blank line to act on.
    Unchanged,
}

/// The rewritten text plus the selection to restore afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToggleResult {
    /// The complete new buffer text.
    pub text: String,
    /// Byte range to select in [`ToggleResult::text`].
    pub selection: Range<usize>,
    /// Whether markers were added, removed or left alone.
    pub action: ToggleAction,
}

impl ToggleResult {
    /// Whether the buffer actually changed.
    pub fn changed(&self) -> bool {
        self.action != ToggleAction::Unchanged
    }
}

/// Comment or uncomment `selection`, depending on its current state.
///
/// The whole block is uncommented when every non-blank line is already
/// commented; otherwise only the lines without a marker are commented.
pub fn toggle(text: &str, selection: Range<usize>, syntax: LineSyntax) -> ToggleResult {
    rewrite(text, normalize(text, selection), syntax, Request::Toggle)
}

/// Comment `selection` even when parts of it are already commented.
///
/// Lines that already carry the marker are left as they are, so a marker is
/// never stacked on the same line.
pub fn comment(text: &str, selection: Range<usize>, syntax: LineSyntax) -> ToggleResult {
    rewrite(text, normalize(text, selection), syntax, Request::Comment)
}

/// Remove one layer of line-comment markers from `selection`.
///
/// Returns [`ToggleAction::Unchanged`] when no selected line is commented.
pub fn uncomment(text: &str, selection: Range<usize>, syntax: LineSyntax) -> ToggleResult {
    rewrite(text, normalize(text, selection), syntax, Request::Uncomment)
}

/// Whether every non-blank line in `selection` starts with the marker.
///
/// A selection with no non-blank line is not considered commented.
pub fn is_commented(text: &str, selection: Range<usize>, syntax: LineSyntax) -> bool {
    if !syntax.is_usable() {
        return false;
    }
    let range = normalize(text, selection);
    let lines = scan_lines(text);
    let (first, last) = affected(&lines, &range);
    let mut non_blank = 0;
    for line in &lines[first..=last] {
        let body = &line.text[indent_len(line.text)..];
        if body.is_empty() {
            continue;
        }
        non_blank += 1;
        if !body.starts_with(syntax.marker) {
            return false;
        }
    }
    non_blank > 0
}

/// [`toggle`] with the marker chosen from a file extension.
///
/// Returns `None` for formats without a line comment, such as XML or JSON.
pub fn toggle_for_extension(
    text: &str,
    selection: Range<usize>,
    extension: &str,
) -> Option<ToggleResult> {
    LineSyntax::for_extension(extension).map(|syntax| toggle(text, selection, syntax))
}

/// The full lines touched by `selection`, as a byte range.
///
/// The range runs from the start of the first touched line to the end of the
/// last one, terminators included. Useful for callers that want to show which
/// lines a toggle would rewrite.
pub fn selected_line_range(text: &str, selection: Range<usize>) -> Range<usize> {
    let range = normalize(text, selection);
    let lines = scan_lines(text);
    let (first, last) = affected(&lines, &range);
    lines[first].start..lines[last].end
}

/// Which operation the caller asked for.
#[derive(Clone, Copy)]
enum Request {
    Toggle,
    Comment,
    Uncomment,
}

/// The resolved direction of an operation.
#[derive(Clone, Copy)]
enum Mode {
    Comment,
    Uncomment,
}

/// One line of the buffer: content plus its terminator.
struct Line<'a> {
    /// Byte offset of the first character.
    start: usize,
    /// Byte offset just past the terminator (or the end of the buffer).
    end: usize,
    /// The line without its terminator.
    text: &'a str,
}

/// Split `text` into lines, keeping terminators as part of each line.
///
/// A buffer with `n` terminators has `n + 1` lines: the part after the last
/// terminator is always present, even when empty.
fn scan_lines(text: &str) -> Vec<Line<'_>> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                lines.push(Line {
                    start,
                    end: index + 1,
                    text: &text[start..index],
                });
                index += 1;
                start = index;
            }
            b'\r' => {
                let next = if bytes.get(index + 1) == Some(&b'\n') {
                    index + 2
                } else {
                    index + 1
                };
                lines.push(Line {
                    start,
                    end: next,
                    text: &text[start..index],
                });
                index = next;
                start = index;
            }
            _ => index += 1,
        }
    }
    lines.push(Line {
        start,
        end: bytes.len(),
        text: &text[start..],
    });
    lines
}

/// Index of the line containing `offset`.
///
/// The offset is in bounds, so the last line whose start is at or before it is
/// the answer; for the end of a buffer with a final terminator that is the
/// trailing empty line.
fn line_index(lines: &[Line<'_>], offset: usize) -> usize {
    let mut index = 0;
    for (candidate, line) in lines.iter().enumerate() {
        if line.start <= offset {
            index = candidate;
        } else {
            break;
        }
    }
    index
}

/// First and last line touched by `range`.
///
/// An end offset at the start of a line belongs to the previous line, except
/// for an empty selection where the caret simply sits on that line.
fn affected(lines: &[Line<'_>], range: &Range<usize>) -> (usize, usize) {
    let first = line_index(lines, range.start);
    let mut last = line_index(lines, range.end);
    if last > first && range.end == lines[last].start && range.end > range.start {
        last -= 1;
    }
    (first, last)
}

/// Byte length of the leading spaces and tabs.
fn indent_len(line: &str) -> usize {
    line.char_indices()
        .find(|(_, c)| *c != ' ' && *c != '\t')
        .map(|(index, _)| index)
        .unwrap_or(line.len())
}

/// Largest character boundary at or below `index`.
fn floor_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Clamp, order and boundary-align a byte selection.
fn normalize(text: &str, selection: Range<usize>) -> Range<usize> {
    let len = text.len();
    let mut start = floor_boundary(text, selection.start.min(len));
    let mut end = floor_boundary(text, selection.end.min(len));
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    start..end
}

/// One replacement of a byte range with text.
struct Edit {
    start: usize,
    end: usize,
    insert: String,
}

/// Apply non-overlapping, ascending edits to `text`.
fn apply(text: &str, edits: &[Edit]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for edit in edits {
        out.push_str(&text[cursor..edit.start]);
        out.push_str(&edit.insert);
        cursor = edit.end;
    }
    out.push_str(&text[cursor..]);
    out
}

/// A result that leaves the buffer and selection alone.
fn unchanged(text: &str, range: Range<usize>) -> ToggleResult {
    ToggleResult {
        text: text.to_string(),
        selection: range,
        action: ToggleAction::Unchanged,
    }
}

/// Per-line facts needed to decide and build edits.
struct LineInfo {
    /// Byte offset where the marker would go / already is.
    marker_at: usize,
    /// Whether the content after indentation starts with the marker.
    commented: bool,
    /// Whether the line has no content after its indentation.
    blank: bool,
}

fn line_info(line: &Line<'_>, marker: &str) -> LineInfo {
    let indent = indent_len(line.text);
    let body = &line.text[indent..];
    LineInfo {
        marker_at: line.start + indent,
        commented: body.starts_with(marker),
        blank: body.is_empty(),
    }
}

/// Shared implementation of toggle, comment and uncomment.
fn rewrite(
    text: &str,
    range: Range<usize>,
    syntax: LineSyntax,
    request: Request,
) -> ToggleResult {
    if !syntax.is_usable() {
        return unchanged(text, range);
    }
    let lines = scan_lines(text);
    let (first, last) = affected(&lines, &range);
    let infos: Vec<LineInfo> = lines[first..=last]
        .iter()
        .map(|line| line_info(line, syntax.marker))
        .collect();

    let non_blank = infos.iter().filter(|info| !info.blank).count();
    let commented = infos
        .iter()
        .filter(|info| !info.blank && info.commented)
        .count();
    let mode = match request {
        Request::Toggle if non_blank > 0 && commented == non_blank => Mode::Uncomment,
        Request::Uncomment => Mode::Uncomment,
        _ => Mode::Comment,
    };

    let mut edits = Vec::new();
    for info in &infos {
        match mode {
            Mode::Comment if !info.blank && !info.commented => edits.push(Edit {
                start: info.marker_at,
                end: info.marker_at,
                insert: format!("{} ", syntax.marker),
            }),
            Mode::Uncomment if info.commented => {
                let mut end = info.marker_at + syntax.marker.len();
                if text[end..].starts_with(' ') {
                    end += 1;
                }
                edits.push(Edit {
                    start: info.marker_at,
                    end,
                    insert: String::new(),
                });
            }
            _ => {}
        }
    }

    if edits.is_empty() {
        return unchanged(text, range);
    }

    let delta: isize = edits
        .iter()
        .map(|edit| edit.insert.len() as isize - (edit.end - edit.start) as isize)
        .sum();
    let selection_end = (lines[last].end as isize + delta) as usize;
    let action = match mode {
        Mode::Comment => ToggleAction::Commented,
        Mode::Uncomment => ToggleAction::Uncommented,
    };
    ToggleResult {
        text: apply(text, &edits),
        selection: lines[first].start..selection_end,
        action,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toggle_c(text: &str, selection: Range<usize>) -> ToggleResult {
        toggle(text, selection, LineSyntax::C_STYLE)
    }

    #[test]
    fn single_line_caret_is_commented() {
        let result = toggle_c("val x = 1\nval y = 2\n", 3..3);
        assert_eq!(result.text, "// val x = 1\nval y = 2\n");
        assert_eq!(result.selection, 0..13);
        assert_eq!(result.action, ToggleAction::Commented);
        assert!(result.changed());
    }

    #[test]
    fn multiline_selection_keeps_indentation() {
        let text = "fun f() {\n    val a = 1\n    val b = 2\n}\n";
        let result = toggle_c(text, 12..37);
        assert_eq!(
            result.text,
            "fun f() {\n    // val a = 1\n    // val b = 2\n}\n"
        );
        assert_eq!(result.selection, 10..44);
    }

    #[test]
    fn selection_ending_at_a_line_start_excludes_that_line() {
        let result = toggle_c("a\nb\nc\n", 0..2);
        assert_eq!(result.text, "// a\nb\nc\n");
        assert_eq!(result.selection, 0..5);
    }

    #[test]
    fn selection_covering_only_a_terminator_belongs_to_the_previous_line() {
        let result = toggle_c("a\nb\n", 1..2);
        assert_eq!(result.text, "// a\nb\n");
    }

    #[test]
    fn toggle_uncomments_a_fully_commented_block() {
        let result = toggle_c("// a\n// b\n", 0..8);
        assert_eq!(result.text, "a\nb\n");
        assert_eq!(result.selection, 0..4);
        assert_eq!(result.action, ToggleAction::Uncommented);
    }

    #[test]
    fn mixed_block_only_comments_missing_lines() {
        let result = toggle_c("// a\nb\n", 0..6);
        assert_eq!(result.text, "// a\n// b\n");
        assert_eq!(result.selection, 0..10);
    }

    #[test]
    fn two_toggles_round_trip_a_plain_block() {
        let text = "    a\n    b\n";
        let first = toggle_c(text, 0..12);
        assert_eq!(first.text, "    // a\n    // b\n");
        assert_eq!(first.selection, 0..18);
        let second = toggle_c(&first.text, first.selection.clone());
        assert_eq!(second.text, text);
        assert_eq!(second.selection, 0..12);
        assert_eq!(second.action, ToggleAction::Uncommented);
    }

    #[test]
    fn crlf_terminators_are_preserved() {
        let result = toggle_c("val a = 1\r\nval b = 2\r\n", 0..12);
        assert_eq!(result.text, "// val a = 1\r\n// val b = 2\r\n");
        assert_eq!(result.selection, 0..28);
    }

    #[test]
    fn lone_cr_is_a_line_break() {
        let result = toggle_c("a\rb\r", 0..3);
        assert_eq!(result.text, "// a\r// b\r");
        assert_eq!(result.selection, 0..10);
    }

    #[test]
    fn last_line_without_terminator_is_commented() {
        let result = toggle_c("a\nb", 2..2);
        assert_eq!(result.text, "a\n// b");
        assert_eq!(result.selection, 2..6);
    }

    #[test]
    fn empty_text_is_unchanged() {
        let result = toggle_c("", 0..0);
        assert_eq!(result.text, "");
        assert_eq!(result.selection, 0..0);
        assert_eq!(result.action, ToggleAction::Unchanged);
        assert!(!result.changed());
    }

    #[test]
    fn caret_on_empty_trailing_line_is_unchanged() {
        let result = toggle_c("a\n", 2..2);
        assert_eq!(result.text, "a\n");
        assert_eq!(result.selection, 2..2);
        assert_eq!(result.action, ToggleAction::Unchanged);
    }

    #[test]
    fn blank_lines_are_not_commented() {
        let result = toggle_c("a\n\nb\n", 0..5);
        assert_eq!(result.text, "// a\n\n// b\n");
        assert_eq!(result.selection, 0..11);
    }

    #[test]
    fn all_blank_selection_is_unchanged() {
        let result = toggle_c("  \n\t\n", 0..5);
        assert_eq!(result.action, ToggleAction::Unchanged);
        assert_eq!(result.text, "  \n\t\n");
    }

    #[test]
    fn uncomment_removes_one_padding_space() {
        let result = toggle_c("// a\n", 0..1);
        assert_eq!(result.text, "a\n");
        assert_eq!(result.selection, 0..2);
    }

    #[test]
    fn uncomment_keeps_extra_spaces() {
        let result = toggle_c("//  two\n", 0..1);
        assert_eq!(result.text, " two\n");
    }

    #[test]
    fn uncomment_without_a_space() {
        let result = toggle_c("//tight\n", 0..1);
        assert_eq!(result.text, "tight\n");
    }

    #[test]
    fn nested_markers_lose_one_layer() {
        let result = toggle_c("//// x\n", 0..1);
        assert_eq!(result.text, "// x\n");
    }

    #[test]
    fn is_commented_reports_the_block_state() {
        assert!(is_commented("// a\n// b\n", 0..9, LineSyntax::C_STYLE));
        assert!(!is_commented("// a\nb\n", 0..6, LineSyntax::C_STYLE));
        assert!(!is_commented("  \n\t\n", 0..5, LineSyntax::C_STYLE));
        assert!(is_commented("  // a\n\t// b\n", 0..16, LineSyntax::C_STYLE));
    }

    #[test]
    fn comment_does_not_stack_markers() {
        let result = comment("// a\nb\n", 0..6, LineSyntax::C_STYLE);
        assert_eq!(result.text, "// a\n// b\n");
        assert_eq!(result.selection, 0..10);
    }

    #[test]
    fn extension_dispatch_covers_android_formats() {
        assert_eq!(
            LineSyntax::for_extension("MainActivity.kt"),
            Some(LineSyntax::C_STYLE)
        );
        assert_eq!(
            LineSyntax::for_extension(".java"),
            Some(LineSyntax::C_STYLE)
        );
        assert_eq!(
            LineSyntax::for_extension("build.gradle.kts"),
            Some(LineSyntax::C_STYLE)
        );
        assert_eq!(
            LineSyntax::for_extension("local.properties"),
            Some(LineSyntax::HASH)
        );
        assert_eq!(
            LineSyntax::for_extension("script.sh"),
            Some(LineSyntax::HASH)
        );
        assert_eq!(
            LineSyntax::for_extension("query.sql"),
            Some(LineSyntax::DASH)
        );
        assert_eq!(LineSyntax::for_extension("layout.xml"), None);
        assert_eq!(LineSyntax::for_extension("data.json"), None);
    }

    #[test]
    fn extension_is_case_insensitive() {
        assert_eq!(
            LineSyntax::for_extension("Main.KT"),
            Some(LineSyntax::C_STYLE)
        );
        assert_eq!(
            LineSyntax::for_extension("  .Gradle  "),
            Some(LineSyntax::C_STYLE)
        );
    }

    #[test]
    fn toggle_for_extension_returns_none_for_xml() {
        assert_eq!(toggle_for_extension("<a/>", 0..4, "xml"), None);
        let result = toggle_for_extension("val x = 1", 0..9, "kt").unwrap();
        assert_eq!(result.text, "// val x = 1");
    }

    #[test]
    fn reversed_selection_is_normalized() {
        let result = toggle_c("a\nb\n", 4..0);
        assert_eq!(result.text, "// a\n// b\n");
        assert_eq!(result.selection, 0..10);
    }

    #[test]
    fn out_of_bounds_selection_is_clamped() {
        let result = toggle_c("abc", 100..200);
        assert_eq!(result.text, "// abc");
        assert_eq!(result.selection, 0..6);
    }

    #[test]
    fn offset_inside_multibyte_is_moved_back() {
        // `é` occupies bytes 1..3, so offset 2 floors to 1.
        let result = toggle_c("héllo\n", 2..2);
        assert_eq!(result.text, "// héllo\n");
        assert_eq!(result.selection, 0..10);
        assert!(result.text.is_char_boundary(result.selection.end));
    }

    #[test]
    fn empty_marker_is_unusable() {
        let syntax = LineSyntax::new("");
        assert!(!syntax.is_usable());
        let result = toggle("abc", 0..1, syntax);
        assert_eq!(result.action, ToggleAction::Unchanged);
        assert_eq!(result.text, "abc");
        assert!(!is_commented("// a\n", 0..5, syntax));
        assert_eq!(comment("abc", 0..1, syntax).text, "abc");
    }

    #[test]
    fn marker_must_start_the_content() {
        assert!(!is_commented("x // y\n", 0..6, LineSyntax::C_STYLE));
        let result = uncomment("x // y\n", 0..6, LineSyntax::C_STYLE);
        assert_eq!(result.action, ToggleAction::Unchanged);
        assert_eq!(result.text, "x // y\n");
    }

    #[test]
    fn tabs_count_as_indentation() {
        let result = toggle_c("\tval a = 1\n", 0..0);
        assert_eq!(result.text, "\t// val a = 1\n");
    }

    #[test]
    fn mixed_line_endings_survive() {
        let result = toggle_c("a\r\nb\nc\r", 0..7);
        assert_eq!(result.text, "// a\r\n// b\n// c\r");
        assert_eq!(result.selection, 0..16);
    }

    #[test]
    fn caret_at_text_start_comments_the_first_line() {
        let result = toggle_c("abc", 0..0);
        assert_eq!(result.text, "// abc");
        assert_eq!(result.selection, 0..6);
    }

    #[test]
    fn selected_line_range_expands_to_full_lines() {
        assert_eq!(selected_line_range("a\nbb\n", 1..3), 0..5);
        assert_eq!(selected_line_range("a\nbb\n", 1..2), 0..2);
        assert_eq!(selected_line_range("a\nbb\n", 3..3), 2..5);
        assert_eq!(selected_line_range("", 0..0), 0..0);
    }

    #[test]
    fn every_offset_on_a_mixed_sample_is_safe() {
        let text = "fun f() {\r\n\t// x = \"é\"\n}\r";
        let len = text.len();
        for start in 0..=len {
            for end in 0..=len {
                for result in [
                    toggle(text, start..end, LineSyntax::C_STYLE),
                    comment(text, start..end, LineSyntax::HASH),
                    uncomment(text, start..end, LineSyntax::DASH),
                ] {
                    assert!(result.selection.start <= result.selection.end);
                    assert!(result.selection.end <= result.text.len());
                    assert!(result.text.is_char_boundary(result.selection.start));
                    assert!(result.text.is_char_boundary(result.selection.end));
                }
            }
        }
    }
}
