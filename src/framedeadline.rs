//! Frame deadline attribution for the frame timeline (RS-644).
//!
//! A timeline line records how long the app and the compositor each spent on
//! one frame, plus that frame's budget. When a frame misses its deadline this
//! module decides which side is responsible: the app when its work exceeded
//! the budget, otherwise the compositor, otherwise nobody.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// One frame from the timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub num: u64,
    pub app_ms: f32,
    pub compositor_ms: f32,
    pub budget_ms: f32,
    pub janky: bool,
}

/// Parse timeline lines like `frame=12 app=10.2 gpu=5.1 budget=16.7 janky=true`.
///
/// Fields are `key=value` tokens in any order, and the gpu time is the
/// compositor time. A line missing a required field, or carrying one that
/// fails to parse, is skipped. The result is sorted by frame number so file
/// order and timeline order do not matter.
pub fn parse(text: &str) -> Vec<Frame> {
    let mut frames: Vec<Frame> = text.lines().filter_map(parse_line).collect();
    frames.sort_by_key(|frame| frame.num);
    frames
}

/// Parse a single timeline line, or `None` when it is not a complete frame.
fn parse_line(line: &str) -> Option<Frame> {
    let mut num = None;
    let mut app_ms = None;
    let mut compositor_ms = None;
    let mut budget_ms = None;
    let mut janky = false;

    for token in line.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "frame" => num = value.parse().ok(),
            "app" => app_ms = value.parse().ok(),
            "gpu" => compositor_ms = value.parse().ok(),
            "budget" => budget_ms = value.parse().ok(),
            "janky" => janky = value.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    Some(Frame {
        num: num?,
        app_ms: app_ms?,
        compositor_ms: compositor_ms?,
        budget_ms: budget_ms?,
        janky,
    })
}

/// Name the side responsible for a missed deadline.
///
/// The app is checked first: when both sides exceed the budget the app's work
/// happens earlier in the pipeline, so it wins the attribution.
pub fn attribute(frame: &Frame) -> &'static str {
    if frame.app_ms > frame.budget_ms {
        "app"
    } else if frame.compositor_ms > frame.budget_ms {
        "compositor"
    } else {
        "none"
    }
}

/// Frames the timeline marked janky, in input order.
pub fn janky_frames(frames: &[Frame]) -> Vec<&Frame> {
    frames.iter().filter(|frame| frame.janky).collect()
}

/// Frame number and blamed side for every frame with an app or compositor miss.
pub fn attributed(frames: &[Frame]) -> Vec<(u64, &'static str)> {
    frames
        .iter()
        .map(|frame| (frame.num, attribute(frame)))
        .filter(|(_, side)| *side != "none")
        .collect()
}

/// One-line report: `12 frame(s), 3 janky: 2 app, 1 compositor`.
///
/// The attribution breakdown explains the jank count, so it only counts
/// frames flagged janky; a frame over budget without the flag is inconsistent
/// input and is left out rather than inflating the breakdown.
pub fn summary(frames: &[Frame]) -> String {
    let janky = janky_frames(frames);
    let mut app = 0;
    let mut compositor = 0;
    for frame in &janky {
        match attribute(frame) {
            "app" => app += 1,
            "compositor" => compositor += 1,
            _ => {}
        }
    }
    format!(
        "{} frame(s), {} janky: {app} app, {compositor} compositor",
        frames.len(),
        janky.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shorthand builder so the tests stay about the behavior, not the fields.
    fn frame(num: u64, app_ms: f32, compositor_ms: f32, budget_ms: f32, janky: bool) -> Frame {
        Frame {
            num,
            app_ms,
            compositor_ms,
            budget_ms,
            janky,
        }
    }

    #[test]
    fn parse_two_lines_sorted_by_frame() {
        let text = "frame=9 app=8.0 gpu=4.0 budget=16.7 janky=false\n\
                    frame=3 app=20.5 gpu=2.0 budget=16.7 janky=true\n";
        let frames = parse(text);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].num, 3);
        assert_eq!(frames[1].num, 9);
        assert!((frames[0].app_ms - 20.5).abs() < f32::EPSILON);
        assert!(frames[0].janky);
        assert!(!frames[1].janky);
    }

    #[test]
    fn attribute_app() {
        assert_eq!(attribute(&frame(1, 20.0, 4.0, 16.7, true)), "app");
    }

    #[test]
    fn attribute_compositor() {
        assert_eq!(attribute(&frame(1, 5.0, 18.0, 16.7, true)), "compositor");
    }

    #[test]
    fn attribute_none() {
        assert_eq!(attribute(&frame(1, 10.0, 5.0, 16.7, false)), "none");
    }

    #[test]
    fn app_wins_when_both_over_budget() {
        assert_eq!(attribute(&frame(1, 20.0, 20.0, 16.7, true)), "app");
    }

    #[test]
    fn janky_frames_keeps_only_flagged() {
        let frames = [
            frame(1, 1.0, 1.0, 16.7, false),
            frame(2, 20.0, 1.0, 16.7, true),
        ];
        let janky = janky_frames(&frames);
        assert_eq!(janky.len(), 1);
        assert_eq!(janky[0].num, 2);
    }

    #[test]
    fn attributed_skips_none() {
        let frames = [
            frame(7, 20.0, 1.0, 16.7, true),
            frame(8, 1.0, 20.0, 16.7, true),
            frame(9, 1.0, 1.0, 16.7, false),
        ];
        assert_eq!(attributed(&frames), vec![(7, "app"), (8, "compositor")]);
    }

    #[test]
    fn summary_counts_janky_breakdown() {
        let frames = [
            frame(1, 20.0, 4.0, 16.7, true),
            frame(2, 20.0, 4.0, 16.7, true),
            frame(3, 5.0, 18.0, 16.7, true),
            frame(4, 10.0, 5.0, 16.7, false),
        ];
        assert_eq!(summary(&frames), "4 frame(s), 3 janky: 2 app, 1 compositor");
    }

    #[test]
    fn summary_empty() {
        assert_eq!(summary(&[]), "0 frame(s), 0 janky: 0 app, 0 compositor");
    }
}
