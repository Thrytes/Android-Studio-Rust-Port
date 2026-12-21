//! Zoom, pan and hit-testing for the System Trace timeline.
//!
//! The GUI paints the timeline with egui, but the viewport math lives here so it
//! can be tested headlessly. The view is a half-open window
//! `[view_start_us, view_start_us + view_len_us)` over the trace's data range.
//! Spans are half-open microsecond intervals `[start_us, start_us + dur_us)`,
//! so a span's end is not part of it.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

/// Smallest view length, in microseconds. Below this, microsecond precision
/// stops being meaningful on screen and rounding makes panning jitter.
const MIN_VIEW_US: u64 = 100;

/// Largest view length, in microseconds (one hour). Prevents an accidental
/// zoom-out from turning the view into a meaningless multi-year window.
const MAX_VIEW_US: u64 = 3_600_000_000;

/// One named interval on a trace row.
#[derive(Debug, Clone)]
pub struct Span {
    pub label: String,
    pub start_us: u64,
    pub dur_us: u64,
}

impl Span {
    /// End of the span in microseconds, saturating instead of overflowing.
    ///
    /// Traces come from external producers, so `start_us + dur_us` can exceed
    /// `u64::MAX` on corrupt input; a saturating end keeps the timeline usable.
    fn end_us(&self) -> u64 {
        self.start_us.saturating_add(self.dur_us)
    }
}

/// One horizontal lane of the timeline, e.g. a thread.
#[derive(Debug, Clone)]
pub struct Row {
    pub name: String,
    pub spans: Vec<Span>,
}

/// The visible window over the trace, in microseconds.
#[derive(Debug, Clone)]
pub struct Timeline {
    pub rows: Vec<Row>,
    pub view_start_us: u64,
    pub view_len_us: u64,
}

impl Timeline {
    /// A timeline whose view covers every span exactly, with no padding.
    ///
    /// An empty timeline gets a 1 us view so `view_len_us` is never zero and
    /// every mapping below stays well defined.
    pub fn new(rows: Vec<Row>) -> Self {
        let mut timeline = Timeline {
            rows,
            view_start_us: 0,
            view_len_us: 1,
        };
        if let Some((lo, hi)) = timeline.data_range() {
            timeline.view_start_us = lo;
            timeline.view_len_us = (hi - lo).max(1);
        }
        timeline
    }

    /// Frame every span with 5% padding on each side.
    ///
    /// Padding is computed from the data span, not the current view, so `fit`
    /// is idempotent: calling it twice yields the same window. The start is
    /// saturated at 0 because traces commonly begin at time zero.
    pub fn fit(&mut self) {
        match self.data_range() {
            Some((lo, hi)) => {
                let span = hi - lo;
                // ceil(span * 5%) in u128 so a huge span cannot overflow.
                let pad = (span as u128 * 5).div_ceil(100) as u64;
                self.view_start_us = lo.saturating_sub(pad);
                self.view_len_us = span.saturating_add(pad.saturating_mul(2)).max(1);
            }
            // Nothing to frame: keep the documented 1 us fallback view.
            None => {
                self.view_start_us = 0;
                self.view_len_us = 1;
            }
        }
    }

    /// Zoom by `factor` (>1 zooms in, <1 zooms out) around `center_us`.
    ///
    /// The length is clamped to `MIN_VIEW_US..=MAX_VIEW_US`, then the start is
    /// clamped to the data range so the view never leaves the trace. Near an
    /// edge the center therefore drifts; that is the price of staying inside
    /// the data.
    pub fn zoom(&mut self, factor: f64, center_us: u64) {
        // A non-finite or non-positive factor would produce a NaN/zero length;
        // ignore it rather than corrupting the view.
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let len = (self.view_len_us as f64 / factor).round();
        let len = len.clamp(MIN_VIEW_US as f64, MAX_VIEW_US as f64) as u64;
        // Keep the time under the center at the same pixel: place the new
        // window symmetrically around it before clamping.
        self.view_len_us = len;
        self.view_start_us = center_us.saturating_sub(len / 2);
        self.clamp_to_data();
    }

    /// Shift the view by `delta_us` (negative pans left).
    ///
    /// Panning stops at both ends of the data range instead of scrolling into
    /// empty space.
    pub fn pan(&mut self, delta_us: i64) {
        let Some((lo, hi)) = self.data_range() else {
            return;
        };
        let max_start = hi.saturating_sub(self.view_len_us).max(lo);
        // i128 absorbs `view_start + i64::MAX` without overflowing either side.
        let target = self.view_start_us as i128 + delta_us as i128;
        self.view_start_us = target.clamp(lo as i128, max_start as i128) as u64;
    }

    /// Map a timestamp to an x coordinate in `[0, width]`.
    ///
    /// Times outside the view map outside the width; callers that draw only
    /// need to cull those.
    pub fn to_x(&self, t_us: u64, width: f32) -> f32 {
        if width <= 0.0 || !width.is_finite() {
            return 0.0;
        }
        // Subtract in u64 first: converting both absolute times to f64 would
        // lose microseconds once the trace runs for hours.
        let offset = if t_us >= self.view_start_us {
            (t_us - self.view_start_us) as f64
        } else {
            -((self.view_start_us - t_us) as f64)
        };
        (offset / self.view_len_us.max(1) as f64 * width as f64) as f32
    }

    /// Map an x coordinate back to a timestamp, clamped to the view.
    ///
    /// `x` outside `[0, width]` is clamped to the nearest edge so hit-testing
    /// stays inside the visible window.
    pub fn from_x(&self, x: f32, width: f32) -> u64 {
        if width <= 0.0 || !width.is_finite() || !x.is_finite() {
            return self.view_start_us;
        }
        let x = (x as f64).clamp(0.0, width as f64);
        let offset = (x / width as f64 * self.view_len_us.max(1) as f64).round() as u64;
        self.view_start_us.saturating_add(offset)
    }

    /// The `(row, span)` under a point, or `None` for empty space.
    ///
    /// `row_height` is the fixed height of one lane in pixels. Spans are
    /// half-open, so clicking exactly on a span's end selects nothing.
    pub fn hit(&self, x: f32, y: f32, width: f32, row_height: f32) -> Option<(usize, usize)> {
        if row_height <= 0.0 || !row_height.is_finite() {
            return None;
        }
        if !x.is_finite() || !y.is_finite() || x < 0.0 || x > width || y < 0.0 {
            return None;
        }
        let row_index = (y / row_height) as usize;
        let row = self.rows.get(row_index)?;
        let t_us = self.from_x(x, width);
        row.spans
            .iter()
            .position(|span| t_us >= span.start_us && t_us < span.end_us())
            .map(|span| (row_index, span))
    }

    /// `[lo, hi)` covering every span, or `None` when there are no spans.
    fn data_range(&self) -> Option<(u64, u64)> {
        let mut lo = u64::MAX;
        let mut hi = 0;
        let mut any = false;
        for row in &self.rows {
            for span in &row.spans {
                lo = lo.min(span.start_us);
                hi = hi.max(span.end_us());
                any = true;
            }
        }
        any.then_some((lo, hi))
    }

    /// Keep the view inside the data range after a zoom.
    ///
    /// When the view is wider than the data there is no window that contains
    /// it, so the data's start wins and the trace sits at the left edge.
    fn clamp_to_data(&mut self) {
        if let Some((lo, hi)) = self.data_range() {
            let max_start = hi.saturating_sub(self.view_len_us).max(lo);
            self.view_start_us = self.view_start_us.clamp(lo, max_start);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(label: &str, start_us: u64, dur_us: u64) -> Span {
        Span {
            label: label.to_string(),
            start_us,
            dur_us,
        }
    }

    fn row(name: &str, spans: Vec<Span>) -> Row {
        Row {
            name: name.to_string(),
            spans,
        }
    }

    /// One row spanning `0..1_000_000` us, the base for zoom/pan tests.
    fn wide_timeline() -> Timeline {
        Timeline::new(vec![row("main", vec![span("work", 0, 1_000_000)])])
    }

    #[test]
    fn fit_covers_spans_with_padding() {
        let mut timeline = Timeline::new(vec![
            row("main", vec![span("a", 100, 50)]),
            row("worker", vec![span("b", 300, 100)]),
        ]);
        // new() is exact, no padding.
        assert_eq!(timeline.view_start_us, 100);
        assert_eq!(timeline.view_len_us, 300);

        timeline.fit();
        // Data is 100..=400: 300 us long, 5% padding is 15 us per side.
        assert_eq!(timeline.view_start_us, 85);
        assert_eq!(timeline.view_len_us, 330);

        // Idempotent: padding comes from the data, not the current view.
        timeline.fit();
        assert_eq!(timeline.view_start_us, 85);
        assert_eq!(timeline.view_len_us, 330);
    }

    #[test]
    fn fit_saturates_at_zero() {
        let mut timeline = Timeline::new(vec![row("main", vec![span("a", 0, 100)])]);
        timeline.fit();
        assert_eq!(timeline.view_start_us, 0);
        assert_eq!(timeline.view_len_us, 110);
    }

    #[test]
    fn to_x_from_x_round_trip() {
        let timeline = wide_timeline();
        let width = 800.0;
        for x in [0.0_f32, 123.4, 400.0, 799.0] {
            let back = timeline.to_x(timeline.from_x(x, width), width);
            assert!((back - x).abs() < 0.02, "x={x} came back as {back}");
        }
        // The view edges map to the pixel edges.
        assert_eq!(timeline.to_x(timeline.view_start_us, width), 0.0);
        assert_eq!(
            timeline.to_x(timeline.view_start_us + timeline.view_len_us, width),
            width
        );
    }

    #[test]
    fn zoom_keeps_center_fixed() {
        let mut timeline = wide_timeline();
        let width = 1000.0;
        let before = timeline.to_x(500_000, width);

        timeline.zoom(2.0, 500_000);
        assert_eq!(timeline.view_len_us, 500_000);
        assert_eq!(timeline.view_start_us, 250_000);
        let after = timeline.to_x(500_000, width);
        assert!((after - before).abs() < 0.01, "center moved: {before} -> {after}");
    }

    #[test]
    fn zoom_out_clamps_to_data() {
        let mut timeline = wide_timeline();
        timeline.zoom(0.5, 500_000);
        // 2_000_000 us is wider than the data, so the start snaps to its left edge.
        assert_eq!(timeline.view_len_us, 2_000_000);
        assert_eq!(timeline.view_start_us, 0);
    }

    #[test]
    fn zoom_clamps_view_len() {
        let mut timeline = wide_timeline();

        timeline.zoom(1e9, 500_000);
        assert_eq!(timeline.view_len_us, MIN_VIEW_US);

        timeline.zoom(1e-9, 500_000);
        assert_eq!(timeline.view_len_us, MAX_VIEW_US);
    }

    #[test]
    fn zoom_ignores_invalid_factor() {
        let mut timeline = wide_timeline();
        for factor in [0.0, -2.0, f64::NAN, f64::INFINITY] {
            timeline.zoom(factor, 500_000);
            assert_eq!(timeline.view_len_us, 1_000_000);
            assert_eq!(timeline.view_start_us, 0);
        }
    }

    #[test]
    fn pan_clamps_at_both_ends() {
        let mut timeline = wide_timeline();
        timeline.view_len_us = 100_000;
        timeline.view_start_us = 0;

        timeline.pan(-1_000);
        assert_eq!(timeline.view_start_us, 0);

        timeline.pan(5_000);
        assert_eq!(timeline.view_start_us, 5_000);

        timeline.pan(i64::MAX);
        assert_eq!(timeline.view_start_us, 900_000);

        timeline.pan(-50_000);
        assert_eq!(timeline.view_start_us, 850_000);

        timeline.pan(i64::MIN);
        assert_eq!(timeline.view_start_us, 0);
    }

    fn hit_timeline() -> Timeline {
        Timeline::new(vec![
            row(
                "main",
                vec![span("a", 100, 200), span("b", 500, 100)],
            ),
            row("worker", vec![span("c", 0, 1_000)]),
        ])
    }

    #[test]
    fn hit_finds_span_under_point() {
        let timeline = hit_timeline();
        // View is 0..=1000 us over 1000 px, so x equals the timestamp.
        assert_eq!(timeline.hit(200.0, 5.0, 1000.0, 20.0), Some((0, 0)));
        assert_eq!(timeline.hit(550.0, 5.0, 1000.0, 20.0), Some((0, 1)));
        assert_eq!(timeline.hit(10.0, 25.0, 1000.0, 20.0), Some((1, 0)));
    }

    #[test]
    fn hit_returns_none_on_empty_space() {
        let timeline = hit_timeline();
        // Gap between the two spans on row 0.
        assert_eq!(timeline.hit(400.0, 5.0, 1000.0, 20.0), None);
        // A span's end is half-open, not a hit.
        assert_eq!(timeline.hit(300.0, 5.0, 1000.0, 20.0), None);
        // Below the last row.
        assert_eq!(timeline.hit(10.0, 45.0, 1000.0, 20.0), None);
        // Outside the widget.
        assert_eq!(timeline.hit(-1.0, 5.0, 1000.0, 20.0), None);
        assert_eq!(timeline.hit(10.0, -1.0, 1000.0, 20.0), None);
        assert_eq!(timeline.hit(10.0, 5.0, 0.0, 20.0), None);
        assert_eq!(timeline.hit(10.0, 5.0, 1000.0, 0.0), None);
    }

    #[test]
    fn empty_timeline_is_usable() {
        let mut timeline = Timeline::new(Vec::new());
        assert_eq!(timeline.view_start_us, 0);
        assert_eq!(timeline.view_len_us, 1);

        timeline.fit();
        assert_eq!(timeline.view_start_us, 0);
        assert_eq!(timeline.view_len_us, 1);

        timeline.pan(1_000);
        timeline.zoom(2.0, 0);
        assert_eq!(timeline.view_start_us, 0);

        assert_eq!(timeline.to_x(0, 100.0), 0.0);
        assert_eq!(timeline.from_x(0.0, 100.0), 0);
        assert_eq!(timeline.hit(50.0, 10.0, 100.0, 20.0), None);
    }
}
