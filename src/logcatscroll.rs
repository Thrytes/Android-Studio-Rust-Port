//! Logcat scroll state: follow the tail, break away on scroll up, jump to end.
//!
//! Logcat keeps streaming while the user reads. The view sticks to the newest
//! row until the user scrolls up, and scrolling back to the bottom resumes
//! following. This module is the pure model behind that behaviour
//! (catalog RS-197, "Scroll Logcat to end"):
//!
//! * [`LogScroll`] is a viewport over display rows. Every offset is clamped
//!   with saturating arithmetic, so a stale row count can never panic or wrap.
//!   The number of rows is passed in on every call because the log buffer -
//!   text, filtering and pause state - lives elsewhere.
//! * [`display_rows`] counts how many rows one log line needs after soft
//!   wrapping at a column width. Tabs advance to the next multiple of 8
//!   columns, East Asian wide characters and emoji take two columns,
//!   combining marks take none, and an embedded `\n` starts a hard row break.
//!
//! The module is std-only and self-contained so it compiles as its own crate
//! root.

use std::ops::Range;

/// One scrollable Logcat viewport, measured in display rows.
///
/// `offset` is the first visible row and `height` is how many rows fit.
/// `follow` means "stick to the newest row as lines arrive". It starts on,
/// because a fresh Logcat should show the tail, and turns off as soon as the
/// user scrolls up. Scrolling back to the bottom - or calling
/// [`LogScroll::scroll_to_end`] - turns it on again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogScroll {
    height: usize,
    offset: usize,
    follow: bool,
}

impl LogScroll {
    /// A viewport of `height` rows following the tail.
    pub fn new(height: usize) -> Self {
        Self {
            height,
            offset: 0,
            follow: true,
        }
    }

    /// Rows the viewport can show.
    pub fn height(&self) -> usize {
        self.height
    }

    /// Index of the first visible row.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Whether new rows keep the viewport pinned to the tail.
    pub fn following(&self) -> bool {
        self.follow
    }

    /// Largest valid offset for `total` rows: the start of the last page.
    pub fn max_offset(&self, total: usize) -> usize {
        total.saturating_sub(self.height)
    }

    /// Whether the last row is visible.
    pub fn at_end(&self, total: usize) -> bool {
        self.offset >= self.max_offset(total)
    }

    /// Rows currently visible, clipped to `total`.
    ///
    /// Empty when the viewport has no height or is scrolled past the content.
    pub fn visible(&self, total: usize) -> Range<usize> {
        let start = self.offset.min(total);
        let end = self.offset.saturating_add(self.height).min(total);
        start..end
    }

    /// Resize the viewport.
    ///
    /// Following keeps the tail in view; otherwise the top row stays put and
    /// is clamped if the new height leaves no room for it.
    pub fn set_height(&mut self, height: usize, total: usize) {
        self.height = height;
        self.clamp(total);
    }

    /// Tell the viewport that the log now holds `total` rows.
    ///
    /// Following moves to the new tail. Scrolled-up views keep their offset
    /// (clamped when rows were removed) so trimming the buffer cannot yank the
    /// user away from what they are reading.
    pub fn set_total(&mut self, total: usize) {
        self.clamp(total);
    }

    fn clamp(&mut self, total: usize) {
        let max = self.max_offset(total);
        self.offset = if self.follow {
            max
        } else {
            self.offset.min(max)
        };
    }

    /// Scroll to `offset`, clamped into range.
    ///
    /// Landing on the last page enables following; stopping short disables it.
    pub fn scroll_to(&mut self, offset: usize, total: usize) {
        let max = self.max_offset(total);
        self.offset = offset.min(max);
        self.follow = self.offset >= max;
    }

    /// Jump to the end of the log and resume following.
    ///
    /// This is the catalog action: the last page is shown and future lines stay
    /// visible.
    pub fn scroll_to_end(&mut self, total: usize) {
        self.scroll_to(self.max_offset(total), total);
    }

    /// Scroll by `delta` rows: positive toward the end, negative toward the
    /// start. Saturates instead of overflowing.
    pub fn scroll_by(&mut self, delta: i64, total: usize) {
        let magnitude = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
        let next = if delta >= 0 {
            self.offset.saturating_add(magnitude)
        } else {
            self.offset.saturating_sub(magnitude)
        };
        self.scroll_to(next, total);
    }

    /// Move up one screen (at least one row, even for an empty viewport).
    pub fn page_up(&mut self, total: usize) {
        let step = self.height.max(1);
        self.scroll_to(self.offset.saturating_sub(step), total);
    }

    /// Move down one screen (at least one row, even for an empty viewport).
    pub fn page_down(&mut self, total: usize) {
        let step = self.height.max(1);
        self.scroll_to(self.offset.saturating_add(step), total);
    }

    /// Jump to the first row.
    pub fn home(&mut self, total: usize) {
        self.scroll_to(0, total);
    }

    /// Jump to the last page and follow it.
    pub fn end(&mut self, total: usize) {
        self.scroll_to_end(total);
    }

    /// Scroll the minimum amount that makes `row` visible.
    ///
    /// Used when a search hit or a selected stack frame must be revealed. If
    /// the row already fits, only the follow flag is refreshed against the
    /// current row count.
    pub fn ensure_visible(&mut self, row: usize, total: usize) {
        let height = self.height.max(1);
        if row < self.offset {
            self.scroll_to(row, total);
        } else if row >= self.offset.saturating_add(height) {
            self.scroll_to(row.saturating_add(1).saturating_sub(height), total);
        } else {
            self.follow = self.at_end(total);
        }
    }

    /// Scrollbar thumb as `(start, length)` cells over a `track` of cells.
    ///
    /// The thumb is proportional to the visible fraction of `total`, at least
    /// one cell long while there is something to scroll, and placed by the
    /// current offset. A zero-length track or viewport has no thumb.
    pub fn thumb(&self, track: usize, total: usize) -> (usize, usize) {
        if track == 0 || self.height == 0 {
            return (0, 0);
        }
        if total <= self.height {
            return (0, track);
        }
        let length = (track as u128 * self.height as u128 / total as u128).max(1) as usize;
        let length = length.min(track);
        let max = self.max_offset(total);
        let start = if max == 0 {
            0
        } else {
            (self.offset as u128 * (track - length) as u128 / max as u128) as usize
        };
        (start.min(track - length), length)
    }
}

/// Display width of one character in terminal cells.
///
/// Zero for combining marks, zero-width spaces/joiners and control characters;
/// two for East Asian wide/fullwidth characters and emoji; one otherwise.
/// Tabs are not measured here: [`display_rows`] expands them because their
/// width depends on the current column.
pub fn char_width(c: char) -> usize {
    let code = c as u32;
    if is_zero_width(code) || c.is_control() {
        0
    } else if is_wide(code) {
        2
    } else {
        1
    }
}

fn is_zero_width(code: u32) -> bool {
    matches!(
        code,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xFEFF
    )
}

fn is_wide(code: u32) -> bool {
    matches!(
        code,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1F64F
            | 0x1F680..=0x1F6FF
            | 0x1F900..=0x1F9FF
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    )
}

/// Rows one hard line segment occupies at `width` columns.
///
/// A segment never occupies fewer than one row. A wide character that cannot
/// fit in the remaining columns moves to the next row; when it is wider than
/// the whole viewport it still gets a row of its own.
fn rows_for_segment(segment: &str, width: usize) -> usize {
    if width == 0 {
        return 1;
    }
    let mut rows = 1;
    let mut column = 0;
    for c in segment.chars() {
        let mut cells = if c == '\t' { 8 - column % 8 } else { char_width(c) };
        while cells > 0 {
            if column == width {
                rows += 1;
                column = 0;
            }
            let take = cells.min(width - column);
            column += take;
            cells -= take;
        }
    }
    rows
}

/// Rows a log line occupies after soft wrapping at `width` columns.
///
/// `\n` starts a new hard line (a trailing one only terminates the last line,
/// it does not add an empty row), `\r\n` counts as one break, and tabs expand
/// to the next multiple of 8 columns. At `width == 0` every hard line is one
/// row, because nothing can wrap without columns.
pub fn display_rows(text: &str, width: usize) -> usize {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut rows = 0usize;
    for segment in body.split('\n') {
        let segment = segment.strip_suffix('\r').unwrap_or(segment);
        rows = rows.saturating_add(rows_for_segment(segment, width));
    }
    rows.max(1)
}

/// [`display_rows`] for every line, in order.
pub fn wrap_lines<S: AsRef<str>>(lines: &[S], width: usize) -> Vec<usize> {
    lines
        .iter()
        .map(|line| display_rows(line.as_ref(), width))
        .collect()
}

/// Total rows of all lines at `width`, saturating instead of overflowing.
pub fn total_rows<S: AsRef<str>>(lines: &[S], width: usize) -> usize {
    lines.iter().fold(0usize, |sum, line| {
        sum.saturating_add(display_rows(line.as_ref(), width))
    })
}

/// First display row of each line, from its row counts.
///
/// The result has the same length as `row_counts`; the first entry is always
/// zero. Feed the output to [`LogScroll::ensure_visible`] to reveal a line.
pub fn line_starts(row_counts: &[usize]) -> Vec<usize> {
    let mut starts = Vec::with_capacity(row_counts.len());
    let mut row = 0usize;
    for &count in row_counts {
        starts.push(row);
        row = row.saturating_add(count);
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- scroll model -----------------------------------------------------

    #[test]
    fn new_view_follows_the_tail() {
        let scroll = LogScroll::new(5);
        assert!(scroll.following());
        assert_eq!(scroll.offset(), 0);
    }

    #[test]
    fn scroll_to_end_jumps_to_the_last_page() {
        let mut scroll = LogScroll::new(10);
        scroll.scroll_to(0, 100);
        assert!(!scroll.following());
        scroll.scroll_to_end(100);
        assert_eq!(scroll.offset(), 90);
        assert!(scroll.following());
        assert_eq!(scroll.visible(100), 90..100);
    }

    #[test]
    fn scroll_up_breaks_follow() {
        let mut scroll = LogScroll::new(10);
        scroll.scroll_to_end(100);
        scroll.scroll_by(-3, 100);
        assert_eq!(scroll.offset(), 87);
        assert!(!scroll.following());
    }

    #[test]
    fn scrolling_back_to_bottom_resumes_follow() {
        let mut scroll = LogScroll::new(10);
        scroll.scroll_to_end(100);
        scroll.scroll_by(-3, 100);
        scroll.scroll_by(3, 100);
        assert_eq!(scroll.offset(), 90);
        assert!(scroll.following());
    }

    #[test]
    fn appending_while_following_stays_at_the_tail() {
        let mut scroll = LogScroll::new(10);
        scroll.set_total(50);
        assert_eq!(scroll.offset(), 40);
        scroll.set_total(51);
        assert_eq!(scroll.offset(), 41);
    }

    #[test]
    fn appending_while_scrolled_up_keeps_the_offset() {
        let mut scroll = LogScroll::new(10);
        scroll.scroll_to(20, 50);
        scroll.set_total(60);
        assert_eq!(scroll.offset(), 20);
        assert!(!scroll.following());
    }

    #[test]
    fn shrinking_content_clamps_the_offset() {
        let mut scroll = LogScroll::new(10);
        scroll.scroll_to(40, 100);
        scroll.set_total(30);
        assert_eq!(scroll.offset(), 20);
        assert!(scroll.at_end(30));
    }

    #[test]
    fn resizing_while_following_sticks_to_the_tail() {
        let mut scroll = LogScroll::new(10);
        scroll.set_total(100);
        scroll.set_height(20, 100);
        assert_eq!(scroll.offset(), 80);
        assert!(scroll.following());
    }

    #[test]
    fn resizing_while_scrolled_up_keeps_the_top_row() {
        let mut scroll = LogScroll::new(10);
        scroll.scroll_to(30, 100);
        scroll.set_height(20, 100);
        assert_eq!(scroll.offset(), 30);
        assert!(!scroll.following());
    }

    #[test]
    fn visible_range_is_clipped_to_content() {
        let mut scroll = LogScroll::new(10);
        scroll.scroll_to_end(7);
        assert_eq!(scroll.offset(), 0);
        assert_eq!(scroll.visible(7), 0..7);
    }

    #[test]
    fn zero_height_viewport_shows_nothing() {
        let mut scroll = LogScroll::new(0);
        scroll.set_total(10);
        assert_eq!(scroll.visible(10), 10..10);
        assert_eq!(scroll.thumb(10, 10), (0, 0));
    }

    #[test]
    fn scroll_by_saturates_at_both_ends() {
        let mut scroll = LogScroll::new(5);
        scroll.scroll_by(i64::MIN, 100);
        assert_eq!(scroll.offset(), 0);
        scroll.scroll_by(i64::MAX, 100);
        assert_eq!(scroll.offset(), 95);
    }

    #[test]
    fn page_keys_move_one_screen() {
        let mut scroll = LogScroll::new(5);
        scroll.set_total(100);
        scroll.page_up(100);
        assert_eq!(scroll.offset(), 90);
        scroll.page_down(100);
        assert_eq!(scroll.offset(), 95);
    }

    #[test]
    fn page_keys_move_at_least_one_row_when_empty() {
        let mut scroll = LogScroll::new(0);
        scroll.set_total(10);
        scroll.page_up(10);
        assert_eq!(scroll.offset(), 9);
    }

    #[test]
    fn home_and_end_move_to_the_edges() {
        let mut scroll = LogScroll::new(10);
        scroll.set_total(100);
        scroll.home(100);
        assert_eq!(scroll.offset(), 0);
        assert!(!scroll.following());
        scroll.end(100);
        assert_eq!(scroll.offset(), 90);
        assert!(scroll.following());
    }

    #[test]
    fn home_on_short_content_still_follows() {
        let mut scroll = LogScroll::new(10);
        scroll.home(4);
        assert_eq!(scroll.offset(), 0);
        // Nothing can scroll, so the whole content is the tail.
        assert!(scroll.following());
    }

    #[test]
    fn ensure_visible_scrolls_down_to_a_row() {
        let mut scroll = LogScroll::new(5);
        scroll.ensure_visible(20, 100);
        assert_eq!(scroll.offset(), 16);
        assert!(scroll.visible(100).contains(&20));
    }

    #[test]
    fn ensure_visible_scrolls_up_to_a_row() {
        let mut scroll = LogScroll::new(5);
        scroll.scroll_to_end(100);
        scroll.ensure_visible(10, 100);
        assert_eq!(scroll.offset(), 10);
        assert!(scroll.following() == false);
    }

    #[test]
    fn ensure_visible_keeps_a_visible_row() {
        let mut scroll = LogScroll::new(5);
        scroll.scroll_to(10, 100);
        scroll.ensure_visible(12, 100);
        assert_eq!(scroll.offset(), 10);
    }

    #[test]
    fn at_end_tracks_the_offset() {
        let mut scroll = LogScroll::new(10);
        scroll.scroll_to(90, 100);
        assert!(scroll.at_end(100));
        scroll.scroll_to(89, 100);
        assert!(!scroll.at_end(100));
    }

    #[test]
    fn thumb_fills_the_track_when_everything_fits() {
        let scroll = LogScroll::new(10);
        assert_eq!(scroll.thumb(10, 5), (0, 10));
    }

    #[test]
    fn thumb_is_proportional_and_follows_the_offset() {
        let mut scroll = LogScroll::new(5);
        scroll.set_total(20);
        // 5 of 20 rows visible -> a quarter of the 10-cell track.
        assert_eq!(scroll.thumb(10, 20), (8, 2));
        scroll.home(20);
        assert_eq!(scroll.thumb(10, 20), (0, 2));
    }

    #[test]
    fn thumb_has_a_one_cell_minimum() {
        let mut scroll = LogScroll::new(1);
        scroll.set_total(10_000);
        assert_eq!(scroll.thumb(10, 10_000).1, 1);
    }

    #[test]
    fn thumb_without_a_track_is_empty() {
        let scroll = LogScroll::new(5);
        assert_eq!(scroll.thumb(0, 100), (0, 0));
    }

    #[test]
    fn thumb_survives_absurd_sizes() {
        let mut scroll = LogScroll::new(usize::MAX / 2);
        scroll.set_total(usize::MAX);
        let (start, len) = scroll.thumb(usize::MAX, usize::MAX);
        assert!(len >= 1);
        assert!(start <= usize::MAX - len);
    }

    // --- wrapping ---------------------------------------------------------

    #[test]
    fn ascii_wraps_at_the_width() {
        assert_eq!(display_rows("hello", 4), 2);
        assert_eq!(display_rows("hell", 4), 1);
        assert_eq!(display_rows("hello", 5), 1);
    }

    #[test]
    fn empty_line_is_one_row() {
        assert_eq!(display_rows("", 80), 1);
        assert_eq!(display_rows("", 0), 1);
    }

    #[test]
    fn wide_characters_take_two_cells() {
        assert_eq!(display_rows("你好", 4), 1);
        assert_eq!(display_rows("你好", 3), 2);
    }

    #[test]
    fn combining_marks_take_no_cell() {
        assert_eq!(display_rows("e\u{301}", 1), 1);
        assert_eq!(display_rows("e\u{301}x", 1), 2);
    }

    #[test]
    fn tabs_advance_to_the_next_stop() {
        assert_eq!(display_rows("\tx", 9), 1);
        assert_eq!(display_rows("\tx", 8), 2);
        assert_eq!(display_rows("ab\tc", 10), 1);
    }

    #[test]
    fn embedded_newline_is_a_hard_break() {
        assert_eq!(display_rows("at Foo.bar(Foo.kt:10)\nat Baz.qux(Baz.kt:20)", 80), 2);
    }

    #[test]
    fn trailing_newline_only_terminates() {
        assert_eq!(display_rows("one\n", 80), 1);
        assert_eq!(display_rows("one\n\n", 80), 2);
    }

    #[test]
    fn crlf_counts_as_one_break() {
        assert_eq!(display_rows("a\r\nb", 80), 2);
    }

    #[test]
    fn zero_width_keeps_hard_lines() {
        assert_eq!(display_rows("abc", 0), 1);
        assert_eq!(display_rows("a\nb", 0), 2);
    }

    #[test]
    fn control_characters_do_not_panic() {
        assert_eq!(display_rows("\u{0}\u{7}\u{1b}[31mred", 80), 1);
        assert_eq!(char_width('\u{0}'), 0);
        assert_eq!(char_width('\u{1b}'), 0);
    }

    #[test]
    fn wrap_lines_and_total_agree() {
        let lines = [
            "D/OkHttp: --> GET https://example.com/api/notes",
            "",
            "E/AndroidRuntime: FATAL EXCEPTION: main\n\tat com.example.App.onCreate(App.kt:12)",
        ];
        let counts = wrap_lines(&lines, 40);
        assert_eq!(counts.len(), 3);
        assert_eq!(counts[1], 1);
        assert_eq!(counts[2], 3);
        assert_eq!(total_rows(&lines, 40), counts.iter().sum::<usize>());
    }

    #[test]
    fn line_starts_are_prefix_sums() {
        assert_eq!(line_starts(&[1, 2, 3]), [0, 1, 3]);
        assert_eq!(line_starts(&[]), Vec::<usize>::new());
        assert_eq!(line_starts(&[0, 1]), [0, 0]);
    }
}
