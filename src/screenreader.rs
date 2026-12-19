//! Screen-reader announcements for the code editor (catalog RS-761).
//!
//! The editor has to be usable without sight: moving the caret speaks its
//! line and column, a selection speaks how much is selected and where, and a
//! syntax diagnostic under the caret is read as soon as the caret reaches it.
//! This module is the pure model behind those announcements - it builds the
//! sentences, orders them and de-duplicates them - so the wording can be
//! tested without any UI.
//!
//! # Coordinates
//!
//! [`Position`]s are 1-based lines and columns measured in characters, the
//! units a screen reader speaks ("line 3, column 5"). Editor offsets
//! ([`EditorState::caret`], [`EditorState::anchor`]) are 0-based character
//! offsets into the text. [`Diagnostic`] positions are 1-based line/column
//! pairs exactly as compiler tools print them.
//!
//! Line breaks may be `\n`, `\r\n` or a lone `\r`; each counts as one break.
//! Text that ends with a break has a final empty line, like an editor buffer.
//! Out-of-range offsets are clamped and impossible positions are reported as
//! `None`: no input makes this module panic.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

/// A 1-based line and column, measured in characters.
///
/// Ordering is lexicographic (line first, then column), so two positions can
/// be compared directly to decide whether one is before the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    /// A position from a 1-based line and column.
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// Byte ranges of every line in `text`, without the line endings.
///
/// The ranges partition the text with the breaks in between: for `"a\r\nb"`
/// they are `(0, 1)` and `(3, 4)`. A text ending in a break gets a final empty
/// range, matching how an editor shows a last empty line.
fn line_ranges(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                ranges.push((start, index));
                // CRLF is one break, not two.
                index += if bytes.get(index + 1) == Some(&b'\n') { 2 } else { 1 };
                start = index;
            }
            b'\n' => {
                ranges.push((start, index));
                index += 1;
                start = index;
            }
            _ => index += 1,
        }
    }
    ranges.push((start, bytes.len()));
    ranges
}

/// Byte offset of the `index`-th character boundary in `text`.
///
/// An index past the end maps to the text length, so slicing with it is safe.
fn char_boundary(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// The `[start, end)` character range of `text` as a string slice.
fn slice_chars(text: &str, start: usize, end: usize) -> &str {
    let (start, end) = if start <= end { (start, end) } else { (end, start) };
    &text[char_boundary(text, start)..char_boundary(text, end)]
}

/// Number of lines in `text`; always at least one.
pub fn line_count(text: &str) -> usize {
    line_ranges(text).len()
}

/// Text of 1-based `line`, without its ending, or `None` when out of range.
pub fn line_text(text: &str, line: usize) -> Option<&str> {
    if line == 0 {
        return None;
    }
    let (start, end) = *line_ranges(text).get(line - 1)?;
    Some(&text[start..end])
}

/// Position of a 0-based character `offset`.
///
/// An offset past the end is clamped to the end of the text. Columns count
/// characters, not bytes, so `"héllo"` reports column 3 at the `l`.
///
/// A CRLF pair is one line break spanning two offsets: the offset between the
/// CR and the LF already reports the next line at column 1, and
/// [`offset_of`] maps that position back to the first offset after the pair.
pub fn position_of(text: &str, offset: usize) -> Position {
    let mut line = 1;
    let mut column = 1;
    let mut consumed = 0;
    let mut last_was_cr = false;
    for ch in text.chars() {
        if consumed >= offset {
            break;
        }
        consumed += 1;
        match ch {
            '\r' => {
                line += 1;
                column = 1;
            }
            '\n' => {
                // The LF of a CRLF pair is part of the break already counted.
                if !last_was_cr {
                    line += 1;
                }
                column = 1;
            }
            _ => column += 1,
        }
        last_was_cr = ch == '\r';
    }
    Position { line, column }
}

/// 0-based character offset of `position`, or `None` when it cannot exist.
///
/// Line 0, column 0 or a column past the end of its line are rejected; line
/// ends are accepted, so the position just after the last character of a line
/// resolves to the offset of its line break.
pub fn offset_of(text: &str, position: Position) -> Option<usize> {
    if position.line == 0 || position.column == 0 {
        return None;
    }
    let (start, end) = *line_ranges(text).get(position.line - 1)?;
    let line_chars = text[start..end].chars().count();
    if position.column - 1 > line_chars {
        return None;
    }
    Some(text[..start].chars().count() + position.column - 1)
}

/// Spoken name of a character that does not read well as itself.
///
/// Letters, digits and anything not listed return `None`; callers fall back
/// to the character itself ([`echo_char`]).
pub fn speak_char(ch: char) -> Option<&'static str> {
    Some(match ch {
        ' ' => "space",
        '\t' => "tab",
        '\n' => "new line",
        '\r' => "carriage return",
        '!' => "exclamation mark",
        '"' => "quote",
        '#' => "hash",
        '$' => "dollar",
        '%' => "percent",
        '&' => "ampersand",
        '\'' => "apostrophe",
        '(' => "open parenthesis",
        ')' => "close parenthesis",
        '*' => "asterisk",
        '+' => "plus",
        ',' => "comma",
        '-' => "minus",
        '.' => "dot",
        '/' => "slash",
        ':' => "colon",
        ';' => "semicolon",
        '<' => "less than",
        '=' => "equals",
        '>' => "greater than",
        '?' => "question mark",
        '@' => "at",
        '[' => "open bracket",
        '\\' => "backslash",
        ']' => "close bracket",
        '^' => "caret",
        '_' => "underscore",
        '`' => "backtick",
        '{' => "open brace",
        '|' => "pipe",
        '}' => "close brace",
        '~' => "tilde",
        '…' => "ellipsis",
        '–' => "en dash",
        '—' => "em dash",
        '‘' => "open single quote",
        '’' => "apostrophe",
        '“' => "open quote",
        '”' => "close quote",
        '→' => "arrow",
        _ => return None,
    })
}

/// What to say for one typed or deleted character.
///
/// Named symbols and whitespace use [`speak_char`]; letters and digits stay
/// themselves; other control characters become their code point so nothing
/// unprintable reaches the speech engine.
pub fn echo_char(ch: char) -> String {
    match speak_char(ch) {
        Some(name) => name.to_string(),
        None if ch.is_control() => format!("U+{:04X}", ch as u32),
        None => ch.to_string(),
    }
}

/// Longest line excerpt that is spoken before it is cut off.
const MAX_SPEECH: usize = 160;

/// Shorten text for speech, marking the cut with an ellipsis.
fn speakable(text: &str) -> String {
    let mut out = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index == MAX_SPEECH {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// Collapse line breaks, tabs and whitespace runs so a multi-line excerpt
/// reads as one sentence.
fn flatten(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Severity of a diagnostic, in the order the Problems view ranks them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    /// Spoken label, capitalised like the Problems view.
    pub fn label(self) -> &'static str {
        match self {
            Severity::Error => "Error",
            Severity::Warning => "Warning",
            Severity::Info => "Info",
        }
    }
}

/// One syntax or inspection diagnostic at a source range.
///
/// Lines and columns are 1-based. `end_line`/`end_column` mark the exclusive
/// end of the range; a range whose end is before its start (a malformed
/// tool report) is treated as starting and ending at the start position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub severity: Severity,
    pub message: String,
}

impl Diagnostic {
    /// The announced range, with 0 and inverted values normalised.
    fn normalized(&self) -> (Position, Position) {
        let start = Position::new(self.line.max(1), self.column.max(1));
        let mut end = Position::new(self.end_line.max(1), self.end_column.max(1));
        if end < start {
            end = start;
        }
        (start, end)
    }

    /// Whether `position` falls inside the diagnostic's (normalised) range.
    pub fn spans(&self, position: Position) -> bool {
        let (start, end) = self.normalized();
        position >= start && position <= end
    }

    /// The sentence a screen reader says for this diagnostic.
    pub fn announcement(&self) -> String {
        let (start, _) = self.normalized();
        if self.message.trim().is_empty() {
            format!("{} on line {}, column {}", self.severity.label(), start.line, start.column)
        } else {
            format!(
                "{} on line {}, column {}: {}",
                self.severity.label(),
                start.line,
                start.column,
                self.message.trim()
            )
        }
    }
}

/// What an [`Announcement`] is about, so callers can style or filter it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnnouncementKind {
    Caret,
    Selection,
    Line,
    Diagnostic,
}

/// One sentence ready to be spoken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    pub kind: AnnouncementKind,
    pub text: String,
}

impl Announcement {
    /// An announcement of `kind` with `text`.
    pub fn new(kind: AnnouncementKind, text: impl Into<String>) -> Self {
        Self { kind, text: text.into() }
    }
}

/// One editor state to describe: text, caret, optional selection anchor and
/// the diagnostics known for the document.
///
/// Offsets are 0-based character offsets; the fields are public and every
/// combination, however stale or malformed, is handled without panicking.
#[derive(Debug, Clone, Copy)]
pub struct EditorState<'a> {
    pub text: &'a str,
    pub caret: usize,
    /// Fixed end of the selection. `Some` with an anchor different from the
    /// caret means a selection; the caret is its moving end.
    pub anchor: Option<usize>,
    pub diagnostics: &'a [Diagnostic],
}

impl<'a> EditorState<'a> {
    /// A state with the caret at `caret` and no selection or diagnostics.
    pub fn new(text: &'a str, caret: usize) -> Self {
        Self { text, caret, anchor: None, diagnostics: &[] }
    }

    /// Same state with a selection anchor.
    pub fn with_selection(mut self, anchor: usize) -> Self {
        self.anchor = Some(anchor);
        self
    }

    /// Same state with document diagnostics.
    pub fn with_diagnostics(mut self, diagnostics: &'a [Diagnostic]) -> Self {
        self.diagnostics = diagnostics;
        self
    }

    /// Caret position as a 1-based line and column.
    pub fn caret_position(&self) -> Position {
        position_of(self.text, self.caret)
    }

    /// Text of the line the caret is on, without its ending.
    pub fn current_line(&self) -> &'a str {
        line_text(self.text, self.caret_position().line).unwrap_or("")
    }

    /// The selection as ordered `(start, end)` character offsets.
    ///
    /// `None` when there is no anchor or the anchor equals the caret. Both
    /// ends are clamped to the text, and a reversed selection (anchor after
    /// caret) is returned in text order.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        let len = self.text.chars().count();
        let start = anchor.min(len).min(self.caret.min(len));
        let end = anchor.min(len).max(self.caret.min(len));
        if start == end {
            None
        } else {
            Some((start, end))
        }
    }

    /// The selected text, when there is a selection.
    pub fn selected_text(&self) -> Option<&'a str> {
        let (start, end) = self.selection()?;
        Some(slice_chars(self.text, start, end))
    }

    /// The sentence for the caret's line and column.
    pub fn announce_caret(&self) -> Announcement {
        let position = self.caret_position();
        Announcement::new(
            AnnouncementKind::Caret,
            format!("Line {}, column {}", position.line, position.column),
        )
    }

    /// The sentence for the caret's line, read as code would be.
    pub fn announce_line(&self) -> Announcement {
        let position = self.caret_position();
        let line = self.current_line();
        let text = if line.trim().is_empty() {
            format!("Line {}: blank", position.line)
        } else {
            format!("Line {}: {}", position.line, speakable(line))
        };
        Announcement::new(AnnouncementKind::Line, text)
    }

    /// The sentence for the current selection, or `None` without one.
    pub fn announce_selection(&self) -> Option<Announcement> {
        let (start, end) = self.selection()?;
        let selected = flatten(self.selected_text()?);
        let count = end - start;
        let unit = if count == 1 { "character" } else { "characters" };
        let from = position_of(self.text, start);
        let to = position_of(self.text, end);
        let text = if from.line == to.line {
            format!(
                "Selected {} {} on line {}, columns {} to {}: {}",
                count, unit, from.line, from.column, to.column, selected
            )
        } else {
            format!(
                "Selected {} {} from line {}, column {} to line {}, column {}: {}",
                count, unit, from.line, from.column, to.line, to.column, selected
            )
        };
        Some(Announcement::new(AnnouncementKind::Selection, text))
    }

    /// Diagnostics that overlap the caret, or - when none do - every
    /// diagnostic on the caret's line.
    pub fn diagnostics_at_caret(&self) -> Vec<&Diagnostic> {
        let position = self.caret_position();
        let mut chosen: Vec<&Diagnostic> =
            self.diagnostics.iter().filter(|d| d.spans(position)).collect();
        if chosen.is_empty() {
            chosen = self
                .diagnostics
                .iter()
                .filter(|d| d.line.max(1) == position.line)
                .collect();
        }
        chosen
    }

    /// One sentence per diagnostic at the caret.
    pub fn announce_diagnostics(&self) -> Vec<Announcement> {
        self.diagnostics_at_caret()
            .into_iter()
            .map(|diagnostic| {
                Announcement::new(AnnouncementKind::Diagnostic, diagnostic.announcement())
            })
            .collect()
    }

    /// Everything to say on arrival: selection or line, then caret, then
    /// diagnostics.
    pub fn announce(&self) -> Vec<Announcement> {
        let mut out = Vec::new();
        match self.announce_selection() {
            Some(selection) => out.push(selection),
            None => out.push(self.announce_line()),
        }
        out.push(self.announce_caret());
        out.extend(self.announce_diagnostics());
        out
    }
}

/// A bounded history of spoken announcements that drops immediate repeats.
///
/// Only the most recent entry is compared: moving away and back to the same
/// position speaks again, but re-announcing the same state does not.
#[derive(Debug, Clone)]
pub struct Announcer {
    capacity: usize,
    history: Vec<Announcement>,
}

impl Announcer {
    /// An announcer keeping at most `capacity` announcements.
    pub fn new(capacity: usize) -> Self {
        Self { capacity, history: Vec::new() }
    }

    /// Speak `announcement` unless it repeats the last one.
    ///
    /// Returns whether it was spoken. With a capacity of 0 nothing is kept,
    /// so there is never a repeat to suppress.
    pub fn speak(&mut self, announcement: Announcement) -> bool {
        if self.capacity == 0 {
            return true;
        }
        if self.history.last() == Some(&announcement) {
            return false;
        }
        self.history.push(announcement);
        if self.history.len() > self.capacity {
            self.history.remove(0);
        }
        true
    }

    /// The most recently spoken announcement.
    pub fn last(&self) -> Option<&Announcement> {
        self.history.last()
    }

    /// Spoken announcements, oldest first.
    pub fn history(&self) -> &[Announcement] {
        &self.history
    }

    /// Re-speak the last announcement (a "repeat" command), if any.
    pub fn repeat_last(&self) -> Option<Announcement> {
        self.history.last().cloned()
    }

    /// Forget the history; the next announcement is never a repeat.
    pub fn clear(&mut self) {
        self.history.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOTLIN: &str = "package com.example\r\n\
\r\n\
class Greeter(val name: String) {\r\n\
\tfun greet(): String {\r\n\
\t\treturn \"Hello, $name\"\r\n\
\t}\r\n\
}\r\n";

    fn diagnostic(line: usize, column: usize, severity: Severity, message: &str) -> Diagnostic {
        Diagnostic {
            line,
            column,
            end_line: line,
            end_column: column + 3,
            severity,
            message: message.to_string(),
        }
    }

    #[test]
    fn empty_text_is_one_line() {
        assert_eq!(line_count(""), 1);
        assert_eq!(line_text("", 1), Some(""));
        assert_eq!(line_text("", 2), None);
        assert_eq!(position_of("", 0), Position::new(1, 1));
        assert_eq!(position_of("", 99), Position::new(1, 1));
    }

    #[test]
    fn positions_count_lines_and_columns() {
        let text = "fun main() {\n    println()\n}\n";
        assert_eq!(position_of(text, 0), Position::new(1, 1));
        assert_eq!(position_of(text, 4), Position::new(1, 5));
        assert_eq!(position_of(text, 13), Position::new(2, 1));
        assert_eq!(position_of(text, 17), Position::new(2, 5));
        assert_eq!(position_of(text, text.chars().count()), Position::new(4, 1));
    }

    #[test]
    fn crlf_is_one_break_and_cr_is_not_lost() {
        let text = "a\r\nb\rc\nd";
        assert_eq!(position_of(text, 1), Position::new(1, 2)); // before CR
        assert_eq!(position_of(text, 2), Position::new(2, 1)); // between CR and LF
        assert_eq!(position_of(text, 3), Position::new(2, 1)); // after CRLF
        assert_eq!(position_of(text, 5), Position::new(3, 1)); // after lone CR
        assert_eq!(position_of(text, 7), Position::new(4, 1)); // after LF
        assert_eq!(line_count(text), 4);
        assert_eq!(line_text(text, 2), Some("b"));
        assert_eq!(line_text(text, 3), Some("c"));
    }

    #[test]
    fn columns_count_characters_not_bytes() {
        let text = "héllo ☃ wörld";
        // "héllo " is 6 characters but 7 bytes.
        assert_eq!(position_of(text, 6), Position::new(1, 7));
        assert_eq!(offset_of(text, Position::new(1, 7)), Some(6));
    }

    #[test]
    fn offset_of_round_trips_and_rejects_impossible_positions() {
        // Exact round-trip on text without CRLF pairs.
        let plain = "ab\ncd\né";
        for offset in 0..=plain.chars().count() {
            let position = position_of(plain, offset);
            assert_eq!(offset_of(plain, position), Some(offset), "offset {offset}");
        }
        // Inside a CRLF pair the position is the next line, so the inverse
        // lands after the pair; position space still round-trips exactly.
        let text = "a\r\nbb\nc";
        for offset in 0..=text.chars().count() {
            let position = position_of(text, offset);
            let back = offset_of(text, position).expect("known position");
            assert_eq!(position_of(text, back), position, "offset {offset}");
        }
        assert_eq!(offset_of(text, Position::new(0, 1)), None);
        assert_eq!(offset_of(text, Position::new(1, 0)), None);
        assert_eq!(offset_of(text, Position::new(9, 1)), None);
        assert_eq!(offset_of(text, Position::new(1, 9)), None);
    }

    #[test]
    fn line_text_handles_trailing_break_and_zero() {
        assert_eq!(line_count("a\n"), 2);
        assert_eq!(line_text("a\n", 1), Some("a"));
        assert_eq!(line_text("a\n", 2), Some(""));
        assert_eq!(line_text("a\n", 0), None);
        assert_eq!(line_text("a\n", 3), None);
    }

    #[test]
    fn speak_char_names_symbols_and_whitespace() {
        assert_eq!(speak_char(' '), Some("space"));
        assert_eq!(speak_char('\n'), Some("new line"));
        assert_eq!(speak_char('{'), Some("open brace"));
        assert_eq!(speak_char('>'), Some("greater than"));
        assert_eq!(speak_char('a'), None);
        assert_eq!(speak_char('7'), None);
        assert_eq!(echo_char('a'), "a");
        assert_eq!(echo_char('\t'), "tab");
        // Unnamed control characters fall back to their code point.
        assert_eq!(echo_char('\u{7}'), "U+0007");
    }

    #[test]
    fn announce_caret_reports_line_and_column() {
        let state = EditorState::new("one\ntwo\nthree", 5);
        assert_eq!(
            state.announce_caret(),
            Announcement::new(AnnouncementKind::Caret, "Line 2, column 2")
        );
    }

    #[test]
    fn announce_line_reads_the_current_line() {
        let state = EditorState::new(KOTLIN, 23); // inside "class Greeter..."
        let announcement = state.announce_line();
        assert_eq!(announcement.kind, AnnouncementKind::Line);
        assert_eq!(announcement.text, "Line 3: class Greeter(val name: String) {");

        let blank = EditorState::new(KOTLIN, 21); // the empty line 2
        assert_eq!(blank.announce_line().text, "Line 2: blank");
    }

    #[test]
    fn long_lines_are_shortened_for_speech() {
        let long = "x".repeat(MAX_SPEECH + 50);
        let state = EditorState::new(&long, 0);
        let text = state.announce_line().text;
        assert_eq!(text.chars().count(), "Line 1: ".chars().count() + MAX_SPEECH + 1);
        assert!(text.ends_with('…'));
    }

    #[test]
    fn selection_on_one_line_is_described() {
        let text = "val answer = 42";
        let state = EditorState::new(text, 14).with_selection(4); // "answer = 42"
        assert_eq!(state.selection(), Some((4, 14)));
        assert_eq!(state.selected_text(), Some("answer = 4"));
        let announcement = state.announce_selection().expect("selection");
        assert_eq!(announcement.kind, AnnouncementKind::Selection);
        assert_eq!(
            announcement.text,
            "Selected 10 characters on line 1, columns 5 to 15: answer = 4"
        );
    }

    #[test]
    fn multi_line_selection_is_described() {
        let text = "fun main() {\n    run()\n}";
        let state = EditorState::new(text, 24).with_selection(17); // run() through }
        let announcement = state.announce_selection().expect("selection");
        assert_eq!(
            announcement.text,
            "Selected 7 characters from line 2, column 5 to line 3, column 2: run() }"
        );
    }

    #[test]
    fn reversed_selection_is_returned_in_text_order() {
        let state = EditorState::new("abcdef", 1).with_selection(5);
        assert_eq!(state.selection(), Some((1, 5)));
        assert_eq!(state.selected_text(), Some("bcde"));
    }

    #[test]
    fn empty_selection_is_none() {
        let state = EditorState::new("abc", 2).with_selection(2);
        assert_eq!(state.selection(), None);
        assert_eq!(state.selected_text(), None);
        assert_eq!(state.announce_selection(), None);
        let no_anchor = EditorState::new("abc", 2);
        assert_eq!(no_anchor.selection(), None);
    }

    #[test]
    fn selection_clamps_stale_offsets() {
        let state = EditorState::new("abc", 99).with_selection(1);
        assert_eq!(state.selection(), Some((1, 3)));
        assert_eq!(state.selected_text(), Some("bc"));
    }

    #[test]
    fn diagnostic_spans_and_announces() {
        let diagnostic = Diagnostic {
            line: 3,
            column: 5,
            end_line: 3,
            end_column: 9,
            severity: Severity::Error,
            message: "Unresolved reference: foo".to_string(),
        };
        assert!(diagnostic.spans(Position::new(3, 5)));
        assert!(diagnostic.spans(Position::new(3, 9)));
        assert!(!diagnostic.spans(Position::new(3, 10)));
        assert!(!diagnostic.spans(Position::new(2, 5)));
        assert_eq!(
            diagnostic.announcement(),
            "Error on line 3, column 5: Unresolved reference: foo"
        );
    }

    #[test]
    fn malformed_diagnostic_is_normalized() {
        let diagnostic = Diagnostic {
            line: 0,
            column: 0,
            end_line: 0,
            end_column: 0,
            severity: Severity::Warning,
            message: String::new(),
        };
        assert!(diagnostic.spans(Position::new(1, 1)));
        assert!(!diagnostic.spans(Position::new(2, 1)));
        assert_eq!(diagnostic.announcement(), "Warning on line 1, column 1");

        let inverted = Diagnostic {
            line: 5,
            column: 5,
            end_line: 2,
            end_column: 1,
            severity: Severity::Info,
            message: "stale".to_string(),
        };
        assert!(inverted.spans(Position::new(5, 5)));
        assert!(!inverted.spans(Position::new(2, 1)));
    }

    #[test]
    fn diagnostics_at_caret_prefer_the_exact_span() {
        let diagnostics = [
            diagnostic(2, 1, Severity::Warning, "same line"),
            diagnostic(2, 10, Severity::Error, "under caret"),
        ];
        let state = EditorState::new("ab\ncdefghijkl", 12) // line 2, column 10
            .with_diagnostics(&diagnostics);
        let announced = state.announce_diagnostics();
        assert_eq!(announced.len(), 1);
        assert_eq!(announced[0].text, "Error on line 2, column 10: under caret");

        // No span at the caret: fall back to the caret's line.
        let state = EditorState::new("ab\ncdefghijkl", 8).with_diagnostics(&diagnostics);
        let announced = state.announce_diagnostics();
        assert_eq!(announced.len(), 2);

        // No diagnostic on the line at all.
        let state = EditorState::new("ab\ncdef\ngh", 9).with_diagnostics(&diagnostics);
        assert!(state.announce_diagnostics().is_empty());
    }

    #[test]
    fn announce_orders_selection_line_and_diagnostics() {
        let diagnostics = [diagnostic(1, 1, Severity::Error, "broken")];
        let state = EditorState::new("abc\ndef", 1)
            .with_selection(2)
            .with_diagnostics(&diagnostics);
        let kinds: Vec<_> = state.announce().iter().map(|a| a.kind).collect();
        assert_eq!(
            kinds,
            vec![AnnouncementKind::Selection, AnnouncementKind::Caret, AnnouncementKind::Diagnostic]
        );

        let plain = EditorState::new("abc\ndef", 1).with_diagnostics(&diagnostics);
        let kinds: Vec<_> = plain.announce().iter().map(|a| a.kind).collect();
        assert_eq!(kinds, vec![AnnouncementKind::Line, AnnouncementKind::Caret, AnnouncementKind::Diagnostic]);
    }

    #[test]
    fn announcer_dedupes_and_bounds_history() {
        let mut announcer = Announcer::new(2);
        let first = Announcement::new(AnnouncementKind::Caret, "Line 1, column 1");
        assert!(announcer.speak(first.clone()));
        assert!(!announcer.speak(first.clone()));
        let second = Announcement::new(AnnouncementKind::Caret, "Line 1, column 2");
        assert!(announcer.speak(second.clone()));
        let third = Announcement::new(AnnouncementKind::Line, "Line 1: x");
        assert!(announcer.speak(third.clone()));
        assert_eq!(announcer.history().len(), 2);
        assert_eq!(announcer.last(), Some(&third));
        assert_eq!(announcer.repeat_last(), Some(third));
        announcer.clear();
        assert!(announcer.speak(first.clone()));
        assert_eq!(announcer.history(), &[first]);
    }

    #[test]
    fn announcer_with_zero_capacity_keeps_nothing() {
        let mut announcer = Announcer::new(0);
        let announcement = Announcement::new(AnnouncementKind::Caret, "Line 1, column 1");
        assert!(announcer.speak(announcement.clone()));
        assert!(announcer.speak(announcement));
        assert!(announcer.history().is_empty());
        assert_eq!(announcer.repeat_last(), None);
    }

    #[test]
    fn every_caret_of_a_real_file_is_safe() {
        let diagnostics = [
            diagnostic(1, 1, Severity::Info, "package"),
            Diagnostic {
                line: 99,
                column: 99,
                end_line: 0,
                end_column: 0,
                severity: Severity::Error,
                message: String::new(),
            },
        ];
        let total = KOTLIN.chars().count();
        for caret in 0..=total + 3 {
            let state = EditorState::new(KOTLIN, caret)
                .with_selection(caret / 2)
                .with_diagnostics(&diagnostics);
            let position = state.caret_position();
            assert!(position.line >= 1 && position.column >= 1);
            let _ = state.current_line();
            let _ = state.selection();
            let _ = state.selected_text();
            let _ = state.announce();
            let _ = state.announce_caret();
            let _ = state.announce_line();
            let _ = state.announce_selection();
            let _ = state.announce_diagnostics();
            let _ = state.diagnostics_at_caret();
            let _ = offset_of(KOTLIN, position);
            let _ = position_of(KOTLIN, caret);
        }
    }

    #[test]
    fn arbitrary_text_and_offsets_never_panic() {
        let samples = [
            "",
            "\n",
            "\r\n\r\n",
            "a",
            "héllo ☃ 世界",
            "fun x() = \"{ braces }\" // )(\n\rbad",
        ];
        for text in samples {
            let total = text.chars().count();
            for offset in 0..=total + 2 {
                let position = position_of(text, offset);
                let _ = offset_of(text, position);
                let _ = line_text(text, position.line);
                let state = EditorState::new(text, offset);
                let _ = state.announce();
                for ch in text.chars() {
                    let _ = echo_char(ch);
                }
            }
        }
    }
}
