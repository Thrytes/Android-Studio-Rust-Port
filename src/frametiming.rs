//! Frame timing analysis: correlate delayed frames with work on the
//! application or render threads.
//!
//! Catalog item RS-248. A frame trace lists rendered frames with their total
//! duration and how much time was spent on the application thread (input,
//! measure, layout, bind) and on the render thread (record and issue draw
//! commands). The helpers here parse traces in either of the shapes the
//! studio's profiler emits, flag frames over a budget, rank the worst ones
//! and attribute a delay to the thread that did the most work.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// One rendered frame and where its time went.
///
/// `duration_ms` is the frame interval measured by the system; `app_ms` and
/// `render_ms` are the portions attributable to the two main threads and do
/// not necessarily add up to the whole duration (GPU work, the compositor and
/// waiting time belong to neither).
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub num: u64,
    pub duration_ms: f64,
    pub app_ms: f64,
    pub render_ms: f64,
}

/// Parse a frame trace, skipping lines that do not describe a frame.
///
/// Two shapes are accepted, because traces arrive both from the studio's own
/// profiler and pasted from platform dumps:
///
/// ```text
/// Frame 12: 16.7ms (app 10.2ms, render 6.5ms)
/// 12 16.7 10.2 6.5
/// ```
///
/// Headers, separators and truncated lines are ignored instead of failing the
/// whole trace, so one bad line never hides the good ones.
pub fn parse(text: &str) -> Vec<Frame> {
    text.lines().filter_map(parse_line).collect()
}

/// Parse one trace line in either accepted shape.
fn parse_line(line: &str) -> Option<Frame> {
    let line = line.trim();
    // The labelled shape is the profiler's own output; everything else is
    // tried as a bare row of numbers.
    if let Some(rest) = line.strip_prefix("Frame ") {
        return parse_labelled(rest);
    }
    parse_bare(line)
}

/// Parse `12: 16.7ms (app 10.2ms, render 6.5ms)`.
fn parse_labelled(rest: &str) -> Option<Frame> {
    let (num, rest) = rest.split_once(':')?;
    let num = num.trim().parse::<u64>().ok()?;
    // The first `ms` ends the total duration; the thread split follows it in
    // parentheses.
    let (duration, rest) = rest.trim().split_once("ms")?;
    let duration_ms = duration.trim().parse::<f64>().ok()?;
    let rest = rest.trim().strip_prefix('(')?.strip_suffix(')')?;
    let (app, render) = rest.split_once(',')?;
    let app_ms = parse_thread(app, "app")?;
    let render_ms = parse_thread(render, "render")?;
    Some(Frame {
        num,
        duration_ms,
        app_ms,
        render_ms,
    })
}

/// Parse `app 10.2ms` for one thread.
fn parse_thread(part: &str, label: &str) -> Option<f64> {
    let part = part.trim().strip_prefix(label)?.trim();
    let value = part.strip_suffix("ms")?;
    value.trim().parse::<f64>().ok()
}

/// Parse `12 16.7 10.2 6.5`.
fn parse_bare(line: &str) -> Option<Frame> {
    let mut fields = line.split_whitespace();
    let num = fields.next()?.parse::<u64>().ok()?;
    let duration_ms = fields.next()?.parse::<f64>().ok()?;
    let app_ms = fields.next()?.parse::<f64>().ok()?;
    let render_ms = fields.next()?.parse::<f64>().ok()?;
    // A fifth field means this is not a frame row (table header, prose with
    // numbers, ...); rejecting it keeps the parse conservative.
    if fields.next().is_some() {
        return None;
    }
    Some(Frame {
        num,
        duration_ms,
        app_ms,
        render_ms,
    })
}

/// Frames whose duration is strictly above `budget_ms`.
///
/// A frame exactly at the budget is on time: the budget is a deadline, not a
/// target to undershoot.
pub fn slow_frames(frames: &[Frame], budget_ms: f64) -> Vec<&Frame> {
    frames
        .iter()
        .filter(|frame| frame.duration_ms > budget_ms)
        .collect()
}

/// Share of frames over the budget, rounded to two decimals.
///
/// An empty trace has no janky frames and returns 0.0 rather than dividing by
/// zero.
pub fn janky_ratio(frames: &[Frame], budget_ms: f64) -> f32 {
    if frames.is_empty() {
        return 0.0;
    }
    let slow = slow_frames(frames, budget_ms).len() as f32;
    let ratio = slow / frames.len() as f32;
    // The UI shows a percentage with two decimals; rounding here keeps float
    // noise out of both the display and equality checks.
    (ratio * 100.0).round() / 100.0
}

/// The `limit` slowest frames, longest first.
///
/// The sort is stable and compares only durations, so equal frames keep their
/// trace order.
pub fn worst(frames: &[Frame], limit: usize) -> Vec<&Frame> {
    let mut ranked: Vec<&Frame> = frames.iter().collect();
    ranked.sort_by(|a, b| {
        b.duration_ms
            .partial_cmp(&a.duration_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    ranked.truncate(limit);
    ranked
}

/// Thread responsible for a frame: whichever of app/render did at least as
/// much work.
///
/// The comparison is `>=`, so an exact split is attributed to the
/// application thread, the one a developer usually debugs first.
pub fn attribute(frame: &Frame) -> &'static str {
    if frame.app_ms >= frame.render_ms {
        "app"
    } else {
        "render"
    }
}

/// One-line report: frame count, janky count and share, worst duration.
///
/// Example: `120 frame(s): 12 janky (10%), worst 48.0ms`.
pub fn summary(frames: &[Frame], budget_ms: f64) -> String {
    let total = frames.len();
    let janky = slow_frames(frames, budget_ms).len();
    // Percent is rounded to the nearest integer because the line is meant to
    // be glanced at; `janky_ratio` carries the exact two-decimal value.
    let percent = (janky * 100 + total / 2).checked_div(total).unwrap_or(0);
    let worst_ms = worst(frames, 1)
        .first()
        .map_or(0.0, |frame| frame.duration_ms);
    format!("{total} frame(s): {janky} janky ({percent}%), worst {worst_ms:.1}ms")
}

/// Share of total frame time spent on the application thread.
///
/// An empty trace, or one whose durations sum to zero, returns 0.0 instead of
/// producing NaN.
pub fn app_share(frames: &[Frame]) -> f32 {
    let mut app = 0.0;
    let mut total = 0.0;
    for frame in frames {
        app += frame.app_ms;
        total += frame.duration_ms;
    }
    if total <= 0.0 {
        return 0.0;
    }
    (app / total) as f32
}

/// Time in a frame that neither main thread accounts for.
///
/// GPU work, the compositor and waiting all land here. Clamped at zero so a
/// trace whose thread times slightly exceed the interval cannot go negative.
pub fn unaccounted(frame: &Frame) -> f64 {
    (frame.duration_ms - frame.app_ms - frame.render_ms).max(0.0)
}

/// Time a frame ran past its budget; zero when it was on time.
pub fn overrun(frame: &Frame, budget_ms: f64) -> f64 {
    (frame.duration_ms - budget_ms).max(0.0)
}

/// Thread that owns a missed deadline: `app`, `render` or `compositor`.
///
/// The busiest of the two thread times and the unaccounted remainder gets the
/// blame; ties prefer the application thread, then the render thread, matching
/// the debug-first order. An on-time frame returns `none`.
pub fn attribute_overrun(frame: &Frame, budget_ms: f64) -> &'static str {
    if frame.duration_ms <= budget_ms {
        return "none";
    }
    let app = frame.app_ms.max(0.0);
    let render = frame.render_ms.max(0.0);
    let other = unaccounted(frame);
    if app >= render && app >= other {
        "app"
    } else if render >= other {
        "render"
    } else {
        "compositor"
    }
}

/// Overrun milliseconds attributed to app, render and compositor.
pub fn overrun_by_thread(frames: &[Frame], budget_ms: f64) -> (f64, f64, f64) {
    let mut app = 0.0;
    let mut render = 0.0;
    let mut compositor = 0.0;
    for frame in frames {
        let excess = overrun(frame, budget_ms);
        if excess <= 0.0 {
            continue;
        }
        match attribute_overrun(frame, budget_ms) {
            "app" => app += excess,
            "render" => render += excess,
            "compositor" => compositor += excess,
            _ => {}
        }
    }
    (app, render, compositor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(num: u64, duration_ms: f64, app_ms: f64, render_ms: f64) -> Frame {
        Frame {
            num,
            duration_ms,
            app_ms,
            render_ms,
        }
    }

    #[test]
    fn parses_formatted_line() {
        let frames = parse("Frame 12: 16.7ms (app 10.2ms, render 6.5ms)");
        assert_eq!(frames, vec![frame(12, 16.7, 10.2, 6.5)]);
    }

    #[test]
    fn parses_bare_numbers() {
        let frames = parse("12 16.7 10.2 6.5\n13 8 8 0");
        assert_eq!(
            frames,
            vec![frame(12, 16.7, 10.2, 6.5), frame(13, 8.0, 8.0, 0.0)]
        );
    }

    #[test]
    fn skips_malformed_lines() {
        let text = "\
Frame 1: 16.7ms (app 10.2ms, render 6.5ms)
not a frame
Frame x: 1ms (app 1ms, render 1ms)
2 8.0 4.0
Frame 3: 20ms (app 12ms, render 8ms) trailing
4 5 1 1 9
";
        assert_eq!(parse(text), vec![frame(1, 16.7, 10.2, 6.5)]);
    }

    #[test]
    fn slow_frames_filter_by_budget() {
        let frames = vec![
            frame(1, 8.0, 4.0, 4.0),
            frame(2, 16.0, 9.0, 7.0),
            frame(3, 16.1, 10.0, 6.1),
        ];
        let slow = slow_frames(&frames, 16.0);
        // Exactly at the budget is on time; only the frame above it is slow.
        assert_eq!(slow.len(), 1);
        assert_eq!(slow[0].num, 3);
    }

    #[test]
    fn janky_ratio_rounds_to_two_decimals() {
        let frames = vec![
            frame(1, 10.0, 5.0, 5.0),
            frame(2, 20.0, 10.0, 10.0),
            frame(3, 30.0, 20.0, 10.0),
        ];
        // 2 of 3 over a 16ms budget: 0.666... -> 0.67.
        assert_eq!(janky_ratio(&frames, 16.0), 0.67);
        assert_eq!(janky_ratio(&frames, 100.0), 0.0);
    }

    #[test]
    fn worst_is_sorted_and_capped() {
        let frames = vec![
            frame(1, 10.0, 5.0, 5.0),
            frame(2, 30.0, 20.0, 10.0),
            frame(3, 20.0, 10.0, 10.0),
        ];
        let top = worst(&frames, 2);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].num, 2);
        assert_eq!(top[1].num, 3);
        // A zero cap yields nothing, as does an empty trace.
        assert!(worst(&frames, 0).is_empty());
        assert!(worst(&[], 3).is_empty());
    }

    #[test]
    fn attributes_frame_to_busier_thread() {
        assert_eq!(attribute(&frame(1, 16.0, 12.0, 4.0)), "app");
        assert_eq!(attribute(&frame(2, 16.0, 4.0, 12.0)), "render");
        // A tie counts as application work: it is the thread a developer
        // debugs first.
        assert_eq!(attribute(&frame(3, 16.0, 8.0, 8.0)), "app");
    }

    #[test]
    fn summary_reports_counts_and_worst() {
        let frames = vec![
            frame(1, 8.0, 4.0, 4.0),
            frame(2, 48.0, 30.0, 18.0),
            frame(3, 20.0, 5.0, 15.0),
            frame(4, 10.0, 5.0, 5.0),
        ];
        // 2 of 4 over 16ms: 50%, and the 48ms frame is the worst.
        assert_eq!(
            summary(&frames, 16.0),
            "4 frame(s): 2 janky (50%), worst 48.0ms"
        );
    }

    #[test]
    fn app_share_is_thread_fraction() {
        let frames = vec![frame(1, 10.0, 5.0, 5.0), frame(2, 30.0, 15.0, 15.0)];
        // 20ms of app work over 40ms total.
        assert_eq!(app_share(&frames), 0.5);
    }

    #[test]
    fn empty_trace_is_safe() {
        assert!(parse("").is_empty());
        assert!(slow_frames(&[], 16.0).is_empty());
        assert_eq!(janky_ratio(&[], 16.0), 0.0);
        assert!(worst(&[], 5).is_empty());
        assert_eq!(summary(&[], 16.0), "0 frame(s): 0 janky (0%), worst 0.0ms");
        assert_eq!(app_share(&[]), 0.0);
        assert_eq!(overrun_by_thread(&[], 16.0), (0.0, 0.0, 0.0));
    }

    #[test]
    fn unaccounted_time_is_clamped() {
        assert_eq!(unaccounted(&frame(1, 20.0, 6.0, 4.0)), 10.0);
        // Thread times that exceed the interval cannot produce a negative.
        assert_eq!(unaccounted(&frame(2, 10.0, 8.0, 8.0)), 0.0);
    }

    #[test]
    fn overrun_blames_the_busiest_part() {
        // 4 ms over budget, all of it application work.
        assert_eq!(attribute_overrun(&frame(1, 20.0, 14.0, 3.0), 16.0), "app");
        // Render thread dominates.
        assert_eq!(
            attribute_overrun(&frame(2, 20.0, 2.0, 10.0), 16.0),
            "render"
        );
        // Neither thread explains the interval: compositor/GPU.
        assert_eq!(
            attribute_overrun(&frame(3, 20.0, 2.0, 2.0), 16.0),
            "compositor"
        );
        // On time.
        assert_eq!(attribute_overrun(&frame(4, 10.0, 9.0, 1.0), 16.0), "none");
        assert_eq!(overrun(&frame(4, 10.0, 9.0, 1.0), 16.0), 0.0);
    }

    #[test]
    fn overrun_totals_follow_attribution() {
        let frames = vec![
            frame(1, 20.0, 14.0, 3.0),
            frame(2, 20.0, 2.0, 10.0),
            frame(3, 20.0, 2.0, 2.0),
            frame(4, 10.0, 9.0, 1.0),
        ];
        assert_eq!(overrun_by_thread(&frames, 16.0), (4.0, 4.0, 4.0));
    }
}
